//! Making a value of any type (`docs/saving-plan.md`): `@build(T, source)` is
//! a new `T`, as if its literal were written out, with each field what the
//! source's `@read_field[F](self, name)` gives, in order. It is a call of
//! `@builtin.build[T, S, E]`, a function that can fail, and this writes the
//! body of each instance:
//!
//! ```text
//! name: String = source.@read_field[String]("name") else fail
//! health: Int = source.@read_field[Int]("health") else fail
//! value = Player { name = name, health = health }
//! ```
//!
//! So what was made before a field failed is dropped by the ordinary rules,
//! and nobody sees half a value. Of an either, `@read_variant[T](self)` says
//! which variant.
//!
//! `@variant_count(T)` and `@variant_name(T, index)` list an either's
//! variants, so that a source can find one by its name.

use lilac_ast::Expr;
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::intrinsics::{Intrinsic, Slot};
use lilac_hir::{
    FuncKey, HirArm, HirBlock, HirCallee, HirExpr, HirExprKind, HirOld, HirPattern, HirStmt,
    HirValueArm, LocalId,
};
use lilac_resolve::{READ_FIELD, READ_VARIANT};
use lilac_span::Span;
use lilac_ty::{Builtin, TypeId, TypeRef};

use crate::body::{empty_block, local_expr, moved_local, set_flag, FnCx};
use crate::calls::Called;
use crate::failure::{Bound, FailingCall};
use crate::fields::text;
use crate::readonly::borrow;
use crate::{Checker, Requirement};

/// The function that `@build` calls.
const BUILD: &str = "@builtin.build";

/// A function of the source, with what it is given.
type Asked = (FuncKey, Vec<HirExpr>);

/// What `@build` makes.
enum Made {
    /// A structure of these fields.
    Structure(Vec<(String, TypeRef)>),
    /// An either of these variants.
    Either(Vec<(String, Option<TypeRef>)>),
}

impl Checker<'_> {
    /// Whether `key` is an instance of the function `@build` calls whose body
    /// [`Self::build_body`] writes: one of real types.
    pub(crate) fn is_build(&self, key: &FuncKey) -> bool {
        key.args.len() == 3
            && self.res.lookup_path(BUILD) == Some(key.def)
            && !key.args.iter().any(|ty| self.types.contains_param(ty.id))
    }

    /// `@build(T, source)`.
    pub(crate) fn check_build(
        &mut self,
        fcx: &mut FnCx,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        self.intrinsic_arity("@build", 2, args.len(), span)?;
        let ty = self.test_type(fcx, &args[0]);
        let source = self.check_expr(fcx, &args[1], None);
        let ty = ty?;
        if source.ty.is_error() {
            return Err(self.diags.already_reported());
        }
        let Some(source) = self.walked_place(source, "source") else {
            return Err(self.diags.already_reported());
        };
        if fcx.handled != Some(span) {
            return Err(self.diags.emit(
                Diagnostic::error(
                    codes::E057,
                    "`@build` can fail, and the failure is not handled",
                )
                .label(span, true, "this call can fail")
                .help("handle it where it happens: `value: T = @build(T, source) else fail`"),
            ));
        }

        let from = source.ty.id;
        let Some(error) = self.build_error(from, span) else {
            return Err(self.diags.already_reported());
        };
        // Behind an `@sees_all_fields` that said no it is never made.
        let is_open = self.types.contains_param(ty.id) || self.is_left_out();
        if !is_open {
            match self.made(ty, false, span) {
                None => return Err(self.diags.already_reported()),
                Some(Made::Either(_)) if self.body_function(from, READ_VARIANT).is_none() => {
                    let (shown_from, shown) = (self.show_id(from), self.show(ty));
                    self.emit_requirement(
                        Diagnostic::error(
                            codes::E098,
                            format!("`{shown_from}` has no `@read_variant`, so `@build` can't make a `{shown}`, an either"),
                        )
                        .label(span, true, "made from this source")
                        .help("add `@read_variant[T]: function (self) index: @bit_native else error: E` to its body"),
                        Requirement::Field,
                        &[from, ty.id],
                    );
                    return Err(self.diags.already_reported());
                }
                Some(_) => {}
            }
        }

        let Some(def) = self.res.lookup_path(BUILD) else {
            lilac_error::bug!(span, "the driver adds `{BUILD}`");
        };
        let key = FuncKey {
            def,
            args: vec![ty, TypeRef::value(from), error],
        };
        let sig = self.request_call(key.clone(), span)?;
        Ok(Called::Call {
            callee: HirCallee::Func(key),
            args: vec![borrow(source)],
            outs: sig.returns,
        })
    }

    /// What the source `from` fails with, by its `@read_field`; `E098` when it
    /// has none.
    fn build_error(&mut self, from: TypeId, span: Span) -> Option<TypeRef> {
        let Some(reader) = self.body_function(from, READ_FIELD) else {
            let shown = self.show_id(from);
            self.emit_requirement(
                Diagnostic::error(
                    codes::E098,
                    format!("`{shown}` has no `@read_field`, so `@build` can't make anything from it"),
                )
                .label(span, true, "made from this source")
                .help("add `@read_field[T]: function (self, name: @byte_buffer) value: T else error: E` to its body"),
                Requirement::Field,
                &[from],
            );
            return None;
        };
        // The declaration was checked (`check_body_function`).
        let sig = self.sig_of(reader.def).ok()?;
        Some(self.types.substitute(sig.returns[1], &reader.args))
    }

    /// The parts of the type `ty` for `@build`; `E098` at `span` when it can't
    /// be made here. `is_seen` when the code that asks for it was found to
    /// reach every field.
    fn made(&mut self, ty: TypeRef, is_seen: bool, span: Span) -> Option<Made> {
        let shown = self.show(ty);
        let problem = if ty.is_ref || self.is_union(ty.id) {
            Err(format!(
                "`@build` makes a structure or an either; `{shown}` is neither"
            ))
        } else if let Some(variants) = self.variants_of(ty.id) {
            match variants
                .iter()
                .find(|(_, payload)| payload.is_some_and(|ty| ty.is_ref))
            {
                Some((name, _)) => Err(no_reference(&shown, name)),
                None => Ok(Made::Either(variants)),
            }
        } else if let (Some(fields), Some((owner, _))) =
            (self.fields_of(ty.id), self.type_parts(ty.id))
        {
            let hidden = fields
                .iter()
                .find(|(name, _)| !is_seen && !self.sees_field(owner, name));
            if let Some((name, _)) = hidden {
                Err(format!(
                    "`@build` can't make a `{shown}` here: its field `{name}` is private"
                ))
            } else if let Some((name, _)) = fields.iter().find(|(_, field)| field.is_ref) {
                Err(no_reference(&shown, name))
            } else {
                Ok(Made::Structure(fields))
            }
        } else {
            Err(format!(
                "`@build` makes a structure or an either; `{shown}` is neither"
            ))
        };
        match problem {
            Ok(made) => Some(made),
            Err(message) => {
                self.emit_requirement(
                    Diagnostic::error(codes::E098, message).label(
                        span,
                        true,
                        format!("a `{shown}`"),
                    ),
                    Requirement::Field,
                    &[ty.id],
                );
                None
            }
        }
    }

    /// The body of the instance `key`: `source` is its parameter, and its outs
    /// are `value`, then the error, then `flag`.
    pub(crate) fn build_body(
        &mut self,
        fcx: &mut FnCx,
        key: &FuncKey,
        source: LocalId,
        (value, flag): (LocalId, Option<LocalId>),
        span: Span,
    ) -> HirBlock {
        let ty = key.args[0];
        let mut stmts = Vec::new();
        if let Some(flag) = flag {
            stmts.push(set_flag(flag, true, span));
        }

        // The call that asked for this one checked the type.
        match self.made(ty, true, span) {
            None => {}
            Some(Made::Structure(fields)) => {
                self.build_structure(fcx, key, (source, value), fields, flag, &mut stmts, span);
            }
            Some(Made::Either(variants)) => {
                self.read_variant(fcx, key, (source, value), variants, &mut stmts, span);
            }
        }
        HirBlock { stmts, span }
    }

    /// The structure of `fields`, into `value`. Every field that fails leaves
    /// through one place, after a loop that never goes round:
    ///
    /// ```text
    /// name: String          // nothing yet
    /// loop {
    ///     name = source.@read_field[String]("name") else -> error { break }
    ///     ...
    ///     value = Player { name = name, ... }
    ///     return
    /// }
    /// fail
    /// ```
    ///
    /// So the code for dropping a field is there once, behind its drop flag.
    /// With a way out for each field it would be there for every field after
    /// it, which is a million times for a structure of a thousand.
    #[allow(clippy::too_many_arguments)]
    fn build_structure(
        &mut self,
        fcx: &mut FnCx,
        build: &FuncKey,
        (source, value): (LocalId, LocalId),
        fields: Vec<(String, TypeRef)>,
        flag: Option<LocalId>,
        out: &mut Vec<HirStmt>,
        span: Span,
    ) {
        let ty = build.args[0];
        let (error, error_ty) = (fcx.fail_outs[0], build.args[2]);
        let mut steps = Vec::new();
        let mut values = Vec::with_capacity(fields.len());
        for (name, field) in fields {
            let kept = fcx.hidden(field, span);
            out.push(HirStmt::Let {
                local: kept,
                value: HirExpr::new(field, span, HirExprKind::Unset),
            });
            let Some((call, name)) = self.asks_for(build, (source, &name), field, span) else {
                return;
            };
            let Some((mut bound, is_there)) = self.asked(fcx, (call, name), &mut steps, span)
            else {
                return;
            };
            let (why, _) = bound.remove(1);
            let (found, _) = bound.remove(0);
            steps.push(HirStmt::If {
                cond: is_there,
                then: empty_block(span),
                els: HirBlock {
                    stmts: vec![
                        set_out(error, moved_local(why, error_ty, span), span),
                        HirStmt::Break(span),
                    ],
                    span,
                },
            });
            steps.push(set_out(kept, moved_local(found, field, span), span));
            values.push(moved_local(kept, field, span));
        }

        let made = HirExpr::new(ty, span, HirExprKind::Struct(values));
        steps.push(set_out(value, made, span));
        steps.push(HirStmt::Return(span));
        out.push(HirStmt::Loop(HirBlock { stmts: steps, span }));
        if let Some(flag) = flag {
            out.push(set_flag(flag, false, span));
        }
        out.push(HirStmt::Fail(span));
    }

    /// Asks the source for the field `name`, a `field`, in `out`: the local
    /// that has it.
    fn read_field(
        &mut self,
        fcx: &mut FnCx,
        build: &FuncKey,
        (source, name): (LocalId, &str),
        field: TypeRef,
        out: &mut Vec<HirStmt>,
        span: Span,
    ) -> Option<Bound> {
        let (call, name) = self.asks_for(build, (source, name), field, span)?;
        self.ask(fcx, (call, name), out, span)
    }

    /// The call that asks the source for the field `name`, a `field`.
    fn asks_for(
        &mut self,
        build: &FuncKey,
        (source, name): (LocalId, &str),
        field: TypeRef,
        span: Span,
    ) -> Option<(Asked, &'static str)> {
        let from = build.args[1].id;
        let mut key = self.body_function(from, READ_FIELD)?;
        key.args.push(field);
        self.note_field_call(
            &HirCallee::Func(key.clone()),
            build.args[0].id,
            (name, field),
        );
        let args = vec![
            local_expr(source, TypeRef::reference(from), span),
            text(name, span),
        ];
        Some(((key, args), READ_FIELD))
    }

    /// The variant that the source says, with what is in it, into `value`.
    fn read_variant(
        &mut self,
        fcx: &mut FnCx,
        build: &FuncKey,
        (source, value): (LocalId, LocalId),
        variants: Vec<(String, Option<TypeRef>)>,
        out: &mut Vec<HirStmt>,
        span: Span,
    ) {
        let (ty, from) = (build.args[0], build.args[1].id);
        // The call that asked for this one saw that it has one.
        let Some(mut key) = self.body_function(from, READ_VARIANT) else {
            return;
        };
        key.args.push(ty);
        let args = vec![local_expr(source, TypeRef::reference(from), span)];
        let Some((index, index_ty)) = self.ask(fcx, ((key, args), READ_VARIANT), out, span) else {
            return;
        };

        let mut arms = Vec::with_capacity(variants.len());
        for (position, (name, payload)) in variants.into_iter().enumerate() {
            let mut stmts = Vec::new();
            let held = match payload {
                None => Some(None),
                Some(payload) => self
                    .read_field(fcx, build, (source, &name), payload, &mut stmts, span)
                    .map(|(local, ty)| Some(Box::new(moved_local(local, ty, span)))),
            };
            let Some(payload) = held else {
                return;
            };
            let kind = HirExprKind::Variant {
                index: u32::try_from(position).unwrap_or(u32::MAX),
                payload,
            };
            stmts.push(set_out(value, HirExpr::new(ty, span, kind), span));
            arms.push(HirArm {
                pattern: HirPattern::Int(position as u64),
                capture: None,
                moves: false,
                by_ref: false,
                body: HirBlock { stmts, span },
            });
        }
        // A source that gives another number is wrong itself.
        let mut els = empty_block(span);
        els.stmts.push(HirStmt::Expr(trap(ty, span)));
        out.push(HirStmt::Match {
            scrutinee: local_expr(index, index_ty, span),
            arms,
            els,
        });
    }

    /// The call `key(args)` in `out`: the locals that have what it gives and
    /// why it failed, and which of the two it is.
    fn asked(
        &mut self,
        fcx: &mut FnCx,
        ((key, args), name): (Asked, &str),
        out: &mut Vec<HirStmt>,
        span: Span,
    ) -> Option<(Vec<Bound>, HirExpr)> {
        let outs = self.request_call(key.clone(), span).ok()?.returns;
        let kind = HirExprKind::Call {
            callee: HirCallee::Func(key),
            args,
            rest: outs[1..].to_vec(),
        };
        let call = FailingCall::of_one(HirExpr::new(outs[0], span, kind), outs, name);
        Some(self.bind_outs(fcx, &call, out))
    }

    /// `key(args) else fail` in `out`: the local that has what it gives.
    fn ask(
        &mut self,
        fcx: &mut FnCx,
        call: (Asked, &str),
        out: &mut Vec<HirStmt>,
        span: Span,
    ) -> Option<Bound> {
        let (mut bound, is_there) = self.asked(fcx, call, out, span)?;
        let (why, ty) = bound.pop()?;
        let mut stmts = vec![set_out(fcx.fail_outs[0], moved_local(why, ty, span), span)];
        self.check_fail(fcx, span, &mut stmts);
        out.push(HirStmt::If {
            cond: is_there,
            then: empty_block(span),
            els: HirBlock { stmts, span },
        });
        bound.pop()
    }

    /// `@variant_count(T)` or `@variant_name(T, index)`.
    pub(crate) fn check_variant_list(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        let is_count = intrinsic == Intrinsic::VariantCount;
        self.intrinsic_arity(name, if is_count { 1 } else { 2 }, args.len(), span)?;
        let ty = self.test_type(fcx, &args[0]);
        let index = args.get(1).map(|index| {
            self.intrinsic_arg(fcx, index, Slot::Builtin(Builtin::BitNative), false, span)
        });
        let ty = ty?;
        let result = if is_count {
            Builtin::BitNative.value()
        } else {
            Builtin::ByteBuffer.value()
        };
        let known = |kind| Ok(Called::Value(HirExpr::new(result, span, kind)));
        if self.types.contains_param(ty.id) {
            return known(HirExprKind::Unanswered);
        }
        let variants = match self.variants_of(ty.id) {
            Some(variants) if !ty.is_ref && !self.is_union(ty.id) => variants,
            _ => Vec::new(),
        };
        let Some(index) = index else {
            return known(HirExprKind::Int(variants.len() as u64));
        };
        let Some(index) = index else {
            // `intrinsic_arg` reported it.
            return Err(self.diags.already_reported());
        };
        let names = variants.iter().map(|(variant, _)| variant.as_str());
        Ok(Called::Value(one_of(index, names, span)))
    }
}

/// The one of `texts` at the place `index`. Past the last traps.
pub(crate) fn one_of<'a>(
    index: HirExpr,
    texts: impl Iterator<Item = &'a str>,
    span: Span,
) -> HirExpr {
    let arms = texts.enumerate().map(|(position, one)| HirValueArm {
        pattern: HirPattern::Int(position as u64),
        capture: None,
        moves: false,
        by_ref: false,
        value: text(one, span),
        drops: Vec::new(),
    });
    let result = Builtin::ByteBuffer.value();
    let kind = HirExprKind::Match {
        scrutinee: Box::new(index),
        arms: arms.collect(),
        els: Box::new(trap(result, span)),
    };
    HirExpr::new(result, span, kind)
}

/// Why the field or variant `name` of `owner` can't be made.
fn no_reference(owner: &str, name: &str) -> String {
    format!("`@build` can't make a `{owner}`: `{name}` is a reference, and nothing says to what")
}

/// `out = value`, once.
fn set_out(out: LocalId, value: HirExpr, span: Span) -> HirStmt {
    HirStmt::Assign {
        place: local_expr(out, value.ty, span),
        value,
        old: HirOld::Full,
    }
}

/// `@trap()` where a `ty` is expected.
fn trap(ty: TypeRef, span: Span) -> HirExpr {
    let kind = HirExprKind::Call {
        callee: HirCallee::Intrinsic(Intrinsic::Trap),
        args: Vec::new(),
        rest: Vec::new(),
    };
    HirExpr::new(ty, span, kind)
}
