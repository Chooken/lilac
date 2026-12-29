//! Walking a structure's fields (`docs/fields-plan.md`): the statement
//! `@fields(value, visitor)` becomes one call of the hook
//! `@field(visitor, name, ref field)` per field the call can see, each
//! overload picked by the field's exact type, as a format hole's
//! `@format` is, or the visitor's own generic `@field[T]` where there is
//! none; an either's call of the visitor's `@variant` comes first, then its
//! payload's. `@type_name(T)` folds to `T` as written.

use lilac_ast::Expr;
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::{FuncKey, HirArm, HirBlock, HirCallee, HirExpr, HirExprKind, HirPattern, HirStmt};
use lilac_resolve::{DefId, DefKind, FIELD, VARIANT};
use lilac_span::Span;
use lilac_ty::{Builtin, FuncSig, TypeId, TypeRef};

use crate::body::{empty_block, local_expr, push_statement, FnCx};
use crate::calls::Called;
use crate::readonly::{borrow, is_readonly_value};
use crate::{Checker, Requirement};

/// The longest type name `@type_name` gives, in bytes: far past any type a
/// program spells, short of one whose text doubles at each level.
const TYPE_NAME_LIMIT: usize = 1 << 16;

impl Checker<'_> {
    /// `@type_name(T)`: `T` as written, a `@byte_buffer` constant; not yet
    /// known in a template.
    pub(crate) fn check_type_name(
        &mut self,
        fcx: &mut FnCx,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        self.intrinsic_arity("@type_name", 1, args.len(), span)?;
        let ty = self.size_of_operand(fcx, &args[0])?;
        if ty.is_error() {
            // `size_of_operand` reported it.
            return Err(self.diags.already_reported());
        }
        let kind = if self.types.contains_param(ty.id) {
            HirExprKind::Unanswered
        } else {
            HirExprKind::Str(self.types.display_bounded(ty, TYPE_NAME_LIMIT).into_bytes())
        };
        Ok(Called::Value(HirExpr::new(
            Builtin::ByteBuffer.value(),
            span,
            kind,
        )))
    }

    /// `@fields` used as a value: it is a statement.
    pub(crate) fn fields_as_value(&mut self, span: Span) -> ErrorGuaranteed {
        self.diags.emit(
            Diagnostic::error(codes::E098, "`@fields` is a statement, not a value")
                .label(span, true, "used as a value here")
                .help("call it on a line of its own: `@fields(ref value, ref visitor)`"),
        )
    }

    /// `@fields(value, visitor)` as a statement: each field `@fields` can
    /// see, in order, as `@field(visitor, "name", ref value.name)` in `out`
    /// (a `ref` field passed as the reference it holds). A call that a
    /// place reads through runs once, first. In a template nothing is
    /// walked until an instance knows the type.
    pub(crate) fn check_fields(
        &mut self,
        fcx: &mut FnCx,
        args: &[Expr],
        span: Span,
        out: &mut Vec<HirStmt>,
    ) {
        let arity = self.intrinsic_arity("@fields", 2, args.len(), span);
        let checked: Vec<HirExpr> = args
            .iter()
            .map(|arg| self.check_expr(fcx, arg, None))
            .collect();
        if arity.is_err() || checked.iter().any(|arg| arg.ty.is_error()) {
            // `intrinsic_arity` or `check_expr` reported it.
            return;
        }
        let mut checked = checked.into_iter();
        let (Some(value), Some(visitor)) = (checked.next(), checked.next()) else {
            return;
        };
        let (Some(value), Some(visitor)) = (
            self.walked_place(value, "value"),
            self.walked_place(visitor, "visitor"),
        ) else {
            return;
        };
        let (target, walker) = (value.ty.id, visitor.ty.id);
        if self.types.contains_param(target) || self.types.contains_param(walker) {
            return;
        }
        // Behind an `@sees_all_fields` that said no, for one.
        if self.is_left_out() {
            return;
        }
        if let Some(variants) = self.variants_of(target).filter(|_| !self.is_union(target)) {
            let mut stmts = Vec::new();
            let value = self.bind_call_refs(fcx, value, &mut stmts);
            let visitor = self.bind_call_refs(fcx, visitor, &mut stmts);
            stmts.push(self.walk_variants(fcx, value, &visitor, variants, span));
            push_statement(stmts, span, out);
            return;
        }
        let Some(fields) = self.walked_fields(target, value.span) else {
            return;
        };
        let mut stmts = Vec::new();
        let value = self.bind_call_refs(fcx, value, &mut stmts);
        let visitor = self.bind_call_refs(fcx, visitor, &mut stmts);
        for (index, name, field) in fields {
            let place = HirExpr::new(
                field,
                span,
                HirExprKind::Field {
                    base: Box::new(value.clone()),
                    index,
                },
            );
            let operand = if field.is_ref { place } else { borrow(place) };
            if let Some(call) =
                self.field_hook_call(&visitor, &name, (operand, field), target, span)
            {
                stmts.push(HirStmt::Expr(call));
            }
        }
        push_statement(stmts, span, out);
    }

    /// The `match` of the either `value`: for the variant it holds, the
    /// visitor's `@variant`, then `@field` for the payload.
    fn walk_variants(
        &mut self,
        fcx: &mut FnCx,
        value: HirExpr,
        visitor: &HirExpr,
        variants: Vec<(String, Option<TypeRef>)>,
        span: Span,
    ) -> HirStmt {
        let target = value.ty.id;
        let is_readonly = is_readonly_value(&value);
        let chooser = self.body_function(visitor.ty.id, VARIANT);
        if chooser.is_none() {
            let (walker, shown) = (self.show_id(visitor.ty.id), self.show_id(target));
            self.emit_requirement(
                Diagnostic::error(
                    codes::E098,
                    format!("`{walker}` has no `@variant`, so it can't walk `{shown}`, an either"),
                )
                .label(span, true, "walks an either")
                .help("add `@variant: function (self, name: @byte_buffer, index: @bit_native) nothing` to the visitor's body"),
                Requirement::Field,
                &[visitor.ty.id, target],
            );
        }

        let mut arms = Vec::with_capacity(variants.len());
        for (index, (name, payload)) in variants.into_iter().enumerate() {
            let mut stmts = Vec::new();
            if let Some(key) = &chooser {
                if self.request_call(key.clone(), span).is_ok() {
                    let number = HirExpr::new(
                        Builtin::BitNative.value(),
                        span,
                        HirExprKind::Int(index as u64),
                    );
                    let args = vec![borrow(visitor.clone()), text(&name, span), number];
                    stmts.push(HirStmt::Expr(call(
                        HirCallee::Func(key.clone()),
                        args,
                        span,
                    )));
                }
            }
            let capture = payload.map(|payload| {
                let held = if payload.is_ref {
                    payload
                } else if is_readonly {
                    TypeRef::readonly(payload.id)
                } else {
                    TypeRef::reference(payload.id)
                };
                let local = fcx.hidden(held, span);
                let operand = local_expr(local, held, span);
                if let Some(call) =
                    self.field_hook_call(visitor, &name, (operand, payload), target, span)
                {
                    stmts.push(HirStmt::Expr(call));
                }
                local
            });
            arms.push(HirArm {
                pattern: HirPattern::Variant(u32::try_from(index).unwrap_or(u32::MAX)),
                capture,
                moves: false,
                by_ref: payload.is_some_and(|payload| !payload.is_ref),
                body: HirBlock { stmts, span },
            });
        }
        HirStmt::Match {
            scrutinee: value,
            arms,
            els: empty_block(span),
        }
    }

    /// The function `name` in the body of the type `ty`, at the type's own
    /// arguments ([`lilac_resolve::READ_FIELD`] and the others).
    pub(crate) fn body_function(&self, ty: TypeId, name: &str) -> Option<FuncKey> {
        let (def, args) = self.type_parts(ty)?;
        let def = self.res.member(def, name)?;
        matches!(self.res.def(def).kind, DefKind::Func(_)).then_some(FuncKey { def, args })
    }

    /// `E022` for a `@field[T]`, `@variant`, `@read_field[T]` or
    /// `@read_variant[T]` of another shape than what calls it writes.
    pub(crate) fn check_body_function(
        &mut self,
        def: DefId,
        sig: &FuncSig,
    ) -> Result<(), ErrorGuaranteed> {
        let data = self.res.def(def);
        let (name, at, own) = (data.name.clone(), data.name_span, data.generic_params.len());
        let fails = data
            .func()
            .and_then(|decl| decl.failures.as_ref().map(Vec::len));
        let Some(owner) = data.parent else {
            return Ok(());
        };
        let this = self.template_of(owner).id;
        let first = self.res.def(owner).generic_params.len();
        let is_own = |c: &Self, ty: TypeRef| matches!(c.types.kind(ty.id), lilac_ty::TypeKind::Param { index, .. } if *index as usize == first);
        let is_self = |ty: &TypeRef| ty.is_ref && ty.id == this;
        let buffer = Builtin::ByteBuffer.value();
        let (params, returns) = (sig.params.as_slice(), sig.returns.as_slice());
        let (fits, shape) = match name.as_str() {
            FIELD => (
                own == 1
                    && fails.is_none()
                    && returns.is_empty()
                    && matches!(params, [this, label, value]
                        if is_self(this) && *label == buffer && value.is_ref && is_own(self, *value)),
                "@field[T]: function (self, name: @byte_buffer, value: readonly T) nothing",
            ),
            VARIANT => (
                own == 0
                    && fails.is_none()
                    && returns.is_empty()
                    && matches!(params, [this, label, index]
                        if is_self(this) && *label == buffer && *index == Builtin::BitNative.value()),
                "@variant: function (self, name: @byte_buffer, index: @bit_native) nothing",
            ),
            lilac_resolve::READ_FIELD => (
                own == 1
                    && fails == Some(1)
                    && matches!(params, [this, label] if is_self(this) && *label == buffer)
                    && matches!(returns, [value, error, _]
                        if !value.is_ref && is_own(self, *value) && !error.is_ref),
                "@read_field[T]: function (self, name: @byte_buffer) value: T else error: E",
            ),
            lilac_resolve::READ_VARIANT => (
                own == 1
                    && fails == Some(1)
                    && matches!(params, [this] if is_self(this))
                    && matches!(returns, [index, error, _]
                        if *index == Builtin::BitNative.value() && !error.is_ref),
                "@read_variant[T]: function (self) index: @bit_native else error: E",
            ),
            _ => return Ok(()),
        };
        if fits {
            return Ok(());
        }
        Err(self.diags.emit(
            Diagnostic::error(codes::E022, format!("this `{name}` has the wrong shape"))
                .label(at, true, "called by what the compiler writes out")
                .help(format!("write it as `{shape}`")),
        ))
    }

    /// Notes that the function being checked calls `called` for the field
    /// `name` of `owner`, so that a trace can say so.
    pub(crate) fn note_field_call(
        &mut self,
        called: &HirCallee,
        owner: TypeId,
        (name, ty): (&str, TypeRef),
    ) {
        let (Some(from), HirCallee::Func(called)) = (self.env.key.clone(), called) else {
            return;
        };
        let field = format!("`{}.{name}`, a `{}`", self.show_id(owner), self.show(ty));
        let fields = self
            .out
            .field_calls
            .entry((from, called.clone()))
            .or_default();
        if !fields.contains(&field) {
            fields.push(field);
        }
    }

    /// Whether `@fields` walks all of a `ty` from here (`@sees_all_fields`).
    /// `None` when a type parameter decides.
    pub(crate) fn sees_all_fields(&mut self, ty: TypeRef) -> Option<bool> {
        if self.types.contains_param(ty.id) {
            return None;
        }
        if ty.is_ref || self.is_union(ty.id) {
            return Some(false);
        }
        if let Some(variants) = self.variants_of(ty.id) {
            let has_reference = variants
                .iter()
                .any(|(_, payload)| payload.is_some_and(|payload| payload.is_ref));
            let is_reported = self
                .type_parts(ty.id)
                .is_some_and(|(owner, _)| self.reports_on(owner));
            return Some(!(has_reference && is_reported));
        }
        let (Some(fields), Some((owner, _))) = (self.fields_of(ty.id), self.type_parts(ty.id))
        else {
            return Some(false);
        };
        Some(fields.iter().all(|(name, _)| self.sees_field(owner, name)))
    }

    /// Whether the code being checked reaches the field `name` of `owner`.
    pub(crate) fn sees_field(&self, owner: DefId, name: &str) -> bool {
        self.res
            .member(owner, name)
            .is_none_or(|member| !self.private_hidden(member, owner))
    }

    /// The place `@fields` walks for `operand` (`what` names it): a place
    /// as it is, a `ref` of one as the place. `E098` for anything else.
    pub(crate) fn walked_place(&mut self, operand: HirExpr, what: &str) -> Option<HirExpr> {
        if operand.ty.is_ref && !self.types.is_opaque_ref(operand.ty) {
            if let HirExprKind::RefOf(inner) = operand.kind {
                return Some(*inner);
            }
            let ty = TypeRef::value(operand.ty.id);
            return Some(HirExpr::new(
                ty,
                operand.span,
                HirExprKind::Deref(Box::new(operand)),
            ));
        }
        if operand.is_place() && !operand.ty.is_ref {
            return Some(operand);
        }
        self.diags.emit(
            Diagnostic::error(
                codes::E098,
                format!("`@fields` walks a place; this {what} is not one"),
            )
            .label(operand.span, true, "a value with no place")
            .help("name it first: `value: T = …`, then `@fields(ref value, ref visitor)`"),
        );
        None
    }

    /// The fields of the structure `ty` the call can see: `(index, name,
    /// type)`. `E098` when `ty` is not a structure.
    fn walked_fields(&mut self, ty: TypeId, span: Span) -> Option<Vec<(u32, String, TypeRef)>> {
        let fields = self
            .fields_of(ty)
            .filter(|_| !self.is_union(ty))
            .zip(self.type_parts(ty));
        let Some((fields, (owner, _))) = fields else {
            let shown = self.show_id(ty);
            self.emit_requirement(
                Diagnostic::error(
                    codes::E098,
                    format!("`@fields` walks a structure; `{shown}` is not one"),
                )
                .label(span, true, format!("a `{shown}`"))
                .help(
                    "walk a structure's fields; give the visitor an `@field` for this type instead",
                ),
                Requirement::Field,
                &[ty],
            );
            return None;
        };
        Some(
            fields
                .into_iter()
                .enumerate()
                .filter(|(_, (name, _))| self.sees_field(owner, name))
                .filter(|(_, (_, field))| !field.is_ref || !self.reports_on(owner))
                .map(|(index, (name, field))| {
                    (u32::try_from(index).unwrap_or(u32::MAX), name, field)
                })
                .collect(),
        )
    }

    /// `@field(visitor, "name", operand)`, through the overload for the
    /// visitor's and the field's types, else the visitor's own `@field[T]`;
    /// `E098` when there is neither. The field is `declared` so.
    fn field_hook_call(
        &mut self,
        visitor: &HirExpr,
        name: &str,
        (operand, declared): (HirExpr, TypeRef),
        owner: TypeId,
        span: Span,
    ) -> Option<HirExpr> {
        let walker = visitor.ty.id;
        let field = operand.ty.id;
        let hook = self.find_hook("@field", walker, span, |sig| {
            sig.returns.is_empty()
                && sig.params.len() == 3
                && sig.params[0].is_ref
                && sig.params[0].id == walker
                && sig.params[1] == Builtin::ByteBuffer.value()
                && sig.params[2].is_ref
                && sig.params[2].id == field
        });
        let hook = hook.or_else(|| self.generic_field(walker, declared, span));
        let Some((callee, sig)) = hook else {
            let (shown_walker, shown_field) = (self.show_id(walker), self.show_id(field));
            let shown_owner = self.show_id(owner);
            let slot = self.show(operand.ty);
            if self.body_function(walker, FIELD).is_some() {
                // Only a reference gets past it.
                self.emit_requirement(
                    Diagnostic::error(
                        codes::E098,
                        format!("`{shown_walker}` can't take `{shown_owner}.{name}`, a `{slot}`"),
                    )
                    .label(span, true, format!("walks `{name}`"))
                    .note("its `@field[T]` is for values, and this field is only the address of something"),
                    Requirement::Field,
                    &[walker, field],
                );
                return None;
            }
            self.emit_requirement(
                Diagnostic::error(
                    codes::E098,
                    format!("`{shown_walker}` has no `@field` for `{shown_owner}.{name}`, a `{shown_field}`"),
                )
                .label(span, true, format!("walks `{name}`"))
                .help(format!(
                    "add `@field: function (visitor: ref {shown_walker}, name: @byte_buffer, value: {slot}) nothing`"
                )),
                Requirement::Field,
                &[walker, field],
            );
            return None;
        };
        let walker_arg = borrow(visitor.clone());
        for (argument, param, noun) in [
            (&walker_arg, sig.params[0], "visitor"),
            (&operand, sig.params[2], "value"),
        ] {
            if argument.ty.is_readonly && !param.is_readonly {
                self.readonly_operand(argument, "@field", noun, span);
                return None;
            }
        }
        self.note_field_call(&callee, owner, (name, declared));
        Some(call(
            callee,
            vec![walker_arg, text(name, span), operand],
            span,
        ))
    }

    /// The visitor `walker`'s own `@field[T]` for a field of type `field`,
    /// which no hook takes.
    fn generic_field(
        &mut self,
        walker: TypeId,
        field: TypeRef,
        span: Span,
    ) -> Option<(HirCallee, FuncSig)> {
        // A `ref` field's operand is that reference; an opaque one is no `T`.
        let mut key = self.body_function(walker, FIELD)?;
        if field.is_ref {
            return None;
        }
        key.args.push(TypeRef::value(field.id));
        let sig = self.request_call(key.clone(), span).ok()?;
        Some((HirCallee::Func(key), sig))
    }
}

/// `name` as a `@byte_buffer`.
pub(crate) fn text(name: &str, span: Span) -> HirExpr {
    HirExpr::new(
        Builtin::ByteBuffer.value(),
        span,
        HirExprKind::Str(name.as_bytes().to_vec()),
    )
}

/// A call that gives nothing.
fn call(callee: HirCallee, args: Vec<HirExpr>, span: Span) -> HirExpr {
    let rest = Vec::new();
    HirExpr::new(
        TypeRef::ERROR,
        span,
        HirExprKind::Call { callee, args, rest },
    )
}
