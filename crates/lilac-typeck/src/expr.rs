//! Expressions, places, and the one coercion rule.
//!
//! [`Checker::coerce`] is the single place a value meets an expected type:
//! a `ref T` flowing into a `T` slot is dereferenced (an explicit `Deref`
//! node), an exact match passes, and anything else takes exactly one
//! `@conversion` (`E043` when there is none).

use lilac_ast::{
    BinOp, Expr, MatchArm, MatchArmBody, Stmt, StructField, Type as AstType, TypeShape,
};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::{
    FuncKey, HirCallee, HirExpr, HirExprKind, HirValueArm, Intrinsic, MemberReceiver, SemanticKind,
};
use lilac_resolve::{DefId, DefKind, Visibility};
use lilac_span::hash::HashSet;
use lilac_span::Span;
use lilac_ty::{Builtin, TypeId, TypeKind, TypeRef};

use crate::body::FnCx;
use crate::calls::Called;
use crate::failure::{bound, Head};
use crate::literals::is_foldable_literal;
use crate::paths::{path_expr, path_tail, shadowed_alias_note};
use crate::readonly::{self, is_readonly_place, is_through_readonly, Slot};
use crate::reflect::{stand_in_field, Assumption, Facts};
use crate::sigs::{BINARY_HOOKS, CAST_HOOK, CONVERSION_HOOK, EQL_HOOK, NEGATE_HOOK};
use crate::stored::Holder;
use crate::{Checker, Env, Requirement};

/// The trailing `name` token inside a member-access span.
pub(crate) fn tail_span(span: Span, name: &str) -> Span {
    let len = u32::try_from(name.len()).unwrap_or(u32::MAX);
    Span::new(span.hi.0.saturating_sub(len), span.hi.0, span.file)
}

/// What a static receiver (`Name.member`) names.
#[derive(Clone, Copy)]
pub(crate) enum Receiver {
    /// A concrete type.
    Type(TypeRef),
    /// A generic type written without arguments (`Optional.Some(x)`).
    Bare(DefId),
}

/// How a name is used as a value: whether it is `ref`'s operand or a place
/// (`behind_ref`: a function named there is its address, no `E077`), and
/// the generic arguments naming one of a generic function's instances
/// (`ref id[@bit32]`; none for a plain name).
#[derive(Clone, Copy)]
pub(crate) struct Naming<'a> {
    /// Under `ref`, or a place.
    pub(crate) behind_ref: bool,
    /// Where a function value is expected, so only the `ref` is missing.
    pub(crate) wants_function: bool,
    /// The function's own generic arguments.
    pub(crate) generic_args: &'a [AstType],
}

impl Naming<'_> {
    /// A plain value.
    pub(crate) const VALUE: Naming<'static> = Naming {
        behind_ref: false,
        wants_function: false,
        generic_args: &[],
    };
    /// `ref`'s operand, or a place.
    pub(crate) const PLACE: Naming<'static> = Naming {
        behind_ref: true,
        wants_function: false,
        generic_args: &[],
    };
}

/// An `as` being checked.
#[derive(Clone, Copy)]
struct Cast {
    /// The word itself.
    keyword: Span,
    /// The `as T` after a postfix operand, which a conversion method's call
    /// may replace.
    replaceable: Option<Span>,
}

impl Checker<'_> {
    /// Checks an expression; `expected` guides literals, tags and generic
    /// argument inference (it never converts by itself: see `coerce`). A
    /// `ref` variable, field or call result stands for what it points to
    /// ([`Checker::implicit_deref`]); `ref` reaches the reference.
    pub(crate) fn check_expr(
        &mut self,
        fcx: &mut FnCx,
        expr: &Expr,
        expected: Option<TypeId>,
    ) -> HirExpr {
        let value = self.check_named(fcx, expr, expected);
        if value.ty.is_error() {
            self.diags.note_poison();
        }
        // `ref r` is the reference itself.
        let value = if let Expr::RefOf { .. } = expr {
            value
        } else {
            self.implicit_deref(value)
        };
        if self.options.meaning {
            let span = expr.span();
            if let Some(want) = expected {
                self.note_slot(span, TypeRef::value(want), false);
            }
            let ty = value.ty;
            self.out
                .meaning
                .values
                .push(lilac_hir::ValueSite { span, ty });
        }
        value
    }

    /// [`Checker::check_expr`] before a reference it names is read
    /// through.
    fn check_named(&mut self, fcx: &mut FnCx, expr: &Expr, expected: Option<TypeId>) -> HirExpr {
        match expr {
            Expr::Ident(name, span) => self.check_ident(fcx, name, *span, expected),
            Expr::Tag(name, span) => self.check_tag(fcx, name, *span, expected),
            Expr::Number(bytes, span) => self.check_number(bytes, *span, expected),
            Expr::Str(bytes, span) => HirExpr::new(
                Builtin::ByteBuffer.value(),
                *span,
                HirExprKind::Str(bytes.clone()),
            ),
            Expr::Char(scalar, span) => HirExpr::new(
                Builtin::Bit32.value(),
                *span,
                HirExprKind::Int(u64::from(u32::from(*scalar))),
            ),
            Expr::RefOf { value, span } => self.check_ref_of(fcx, value, *span),
            Expr::Not { .. } => {
                let bits = self.check_condition(fcx, expr, "not").0;
                self.condition_value(bits, expected)
            }
            Expr::Cast(operand, target, keyword) => self.check_cast(fcx, operand, target, *keyword),
            Expr::Member { obj, field, span } => {
                if let Some((name, span)) = self.qualified_name(fcx, expr) {
                    return self.check_ident(fcx, &name, span, expected);
                }
                self.check_member(fcx, obj, field, *span, expected)
            }
            Expr::Call {
                callee,
                generic_args,
                args,
                span,
            } => match self.check_call(fcx, callee, generic_args, args, *span, expected) {
                // A call used as a value is its first out; the rest drop.
                Ok(Called::Call { callee, args, outs }) => {
                    self.call_value(callee, args, &outs, *span, expected)
                }
                Ok(Called::Value(value)) => value,
                Err(_) => HirExpr::poison(*span),
            },
            Expr::Construct {
                function,
                member_span,
                generic_args,
                args,
                span,
            } => self.check_construct(
                fcx,
                function,
                *member_span,
                generic_args,
                args,
                *span,
                expected,
            ),
            Expr::BinOp { lhs, op, rhs, span } => {
                self.check_binop(fcx, lhs, *op, rhs, *span, expected)
            }
            Expr::IfValue { .. } => self.check_if_value(fcx, expr, expected),
            Expr::MatchValue {
                scrutinee,
                arms,
                els,
                span,
            } => self.check_match_value(fcx, scrutinee, arms, els.as_deref(), *span, expected),
            Expr::StructLit { ty, fields, span } => {
                self.check_struct_lit(fcx, ty, fields, *span, expected)
            }
            Expr::Listed { ty, values, span } => self.check_listed(fcx, ty, values, *span),
            Expr::FString { parts, span } => self.check_fstring(fcx, parts, *span, expected),
            Expr::TypeApp(ty) => self.check_type_app(fcx, ty, false),
            Expr::Instance {
                callee,
                generic_args,
                span,
            } => self.check_instance_value(fcx, callee, generic_args, *span, false),
            Expr::Closure(closure) => self.closure_out_of_place(closure, expected),
            Expr::Error { span } => HirExpr::poison(*span),
        }
    }

    /// A call used as a value: its first out; the rest drop.
    fn call_value(
        &mut self,
        callee: HirCallee,
        args: Vec<HirExpr>,
        outs: &[TypeRef],
        span: Span,
        expected: Option<TypeId>,
    ) -> HirExpr {
        // `@panic` and `@trap` never return, so as a value they are
        // whatever is expected (`if c then @panic(m) else x`).
        let never = matches!(
            callee,
            HirCallee::Intrinsic(Intrinsic::Panic | Intrinsic::CheckFailed | Intrinsic::Trap)
        );
        if let (true, Some(want)) = (never, expected) {
            return HirExpr::new(
                self.types.value_type(want),
                span,
                HirExprKind::Call {
                    callee,
                    args,
                    rest: Vec::new(),
                },
            );
        }
        if let (true, Some(want)) = (self.never_returns(&callee), expected) {
            let rest = Vec::new();
            let call = HirExprKind::Call { callee, args, rest };
            let call = HirExpr::new(TypeRef::ERROR, span, call);
            let ty = self.types.value_type(want);
            return HirExpr::new(ty, span, HirExprKind::Never(Box::new(call)));
        }
        let Some((&first, rest)) = outs.split_first() else {
            self.diags.emit(
                Diagnostic::error(codes::E022, "this call returns no value").label(
                    span,
                    true,
                    "a value is expected here",
                ),
            );
            return HirExpr::poison(span);
        };
        HirExpr::new(
            first,
            span,
            HirExprKind::Call {
                callee,
                args,
                rest: rest.to_vec(),
            },
        )
    }

    /// Whether `callee` is a function whose out is `never`.
    pub(crate) fn never_returns(&self, callee: &HirCallee) -> bool {
        let HirCallee::Func(key) = callee else {
            return false;
        };
        matches!(&self.res.def(key.def).kind, DefKind::Func(decl) if decl.never)
    }

    /// Fits `expr` into a `want` slot: deref, exact, or one conversion.
    pub(crate) fn coerce(&mut self, expr: HirExpr, want: TypeRef, want_span: Span) -> HirExpr {
        self.coerce_or_fix(expr, want, want_span, None)
    }

    /// [`Checker::coerce`], where `cast` may run a `@cast` too.
    fn coerce_or_fix(
        &mut self,
        expr: HirExpr,
        want: TypeRef,
        want_span: Span,
        cast: Option<Cast>,
    ) -> HirExpr {
        if cast.is_none() {
            self.note_slot(expr.span, want, true);
        }
        if expr.ty.is_error() || want.is_error() {
            return expr;
        }
        if want.is_readonly {
            return self.readonly_arg(expr, want, want_span);
        }
        if want.is_ref {
            if expr.ty.is_ref && expr.ty.id == want.id {
                if expr.ty.is_readonly {
                    self.readonly_into_ref(&expr, want_span);
                    return HirExpr::poison(expr.span);
                }
                return expr;
            }
            // A function that reads a parameter (`readonly T`) takes
            // whatever one of `ref T` does, the same pointer.
            if expr.ty.is_ref && !expr.ty.is_readonly && self.function_fits(expr.ty, want) {
                return HirExpr::new(want, expr.span, HirExprKind::Retype(Box::new(expr)));
            }
            self.ref_mismatch(want, &expr, want_span);
            return HirExpr::poison(expr.span);
        }
        // A format slot: a literal is a format, and so is any one value.
        if let Some(writer) = self.format_writer(want.id) {
            if expr.ty.id != want.id {
                return self.format_slot(expr, writer);
            }
        }
        if expr.ty.is_ref && expr.ty.id != want.id {
            let span = expr.span;
            self.mismatch(want, expr.ty, want_span, span);
            return HirExpr::poison(span);
        }
        let expr = self.auto_deref(expr);
        if expr.ty.id == want.id {
            return expr;
        }
        if let Some(converted) = self.try_convert(expr.clone(), want.id) {
            self.record_cast(cast, &converted);
            return converted;
        }
        if cast.is_some() {
            if let Some(converted) = self.convert_with(CAST_HOOK, expr.clone(), want.id) {
                self.record_cast(cast, &converted);
                return converted;
            }
        }
        let from = self.show_id(expr.ty.id);
        let target = self.show_id(want.id);
        let source = expr.ty.id;
        let diagnostic = Diagnostic::error(
            codes::E043,
            format!("no conversion from {from} to {target}"),
        )
        .label(want_span, false, format!("expected `{target}` here"))
        .label(expr.span, true, "conversion attempted here");
        let diagnostic = self.offer_cast(diagnostic, &expr, want.id);
        let replaced = cast.and_then(|cast| cast.replaceable);
        let diagnostic = self.conversion_methods(diagnostic, source, want.id, replaced);
        self.emit_requirement(
            diagnostic,
            Requirement::Conversion { from: source },
            &[expr.ty.id, want.id],
        );
        HirExpr::poison(expr.span)
    }

    /// A mismatch for `value` given to a `want` slot that is a `ref`: a
    /// place of the type gets a fix writing `ref` before it, since a `ref`
    /// variable reads as what it points to and is passed with `ref`.
    pub(crate) fn ref_mismatch(&mut self, want: TypeRef, value: &HirExpr, want_span: Span) {
        let span = value.span;
        let mut diagnostic = self.mismatch_diagnostic(want, value.ty, want_span, span);
        if !value.ty.is_ref && value.ty.id == want.id && value.is_place() {
            let help = "write `ref` to pass a reference to it";
            diagnostic = readonly::write_ref(diagnostic, value, want.is_readonly, help);
        }
        self.emit_mismatch(diagnostic, want, value.ty);
    }

    /// Names the methods of `from`'s type that take only `self` and give a
    /// `to`: the conversions it offers where no `@conversion` is exact
    /// (`Standard`'s `to_int32_truncated`, `to_float64_rounded`). Each that
    /// cannot fail is a fix replacing `cast`, when the error is an `as`.
    fn conversion_methods(
        &mut self,
        mut diagnostic: Diagnostic,
        from: TypeId,
        to: TypeId,
        cast: Option<Span>,
    ) -> Diagnostic {
        let Some((def, args)) = self.type_parts(from) else {
            return diagnostic;
        };
        if !args.is_empty() {
            return diagnostic;
        }
        let mut members: Vec<(String, DefId)> = self
            .res
            .def(def)
            .members()
            .map(|(name, id)| (name.to_owned(), id))
            .collect();
        members.sort();
        let mut methods = Vec::new();
        for (name, member) in members {
            let found = self.res.def(member);
            let (DefKind::Func(decl), Visibility::Public) = (&found.kind, found.vis) else {
                continue;
            };
            let fails = match &decl.failures {
                None => false,
                Some(outs) if outs.is_empty() => true,
                Some(_) => continue,
            };
            if !decl.generic_params.is_empty()
                || decl.params.len() != 1
                || decl.returns.len() != 1
                || !decl.params[0].is_receiver()
            {
                continue;
            }
            let Ok(sig) = self.sig_of(member) else {
                continue;
            };
            let out = sig.returns[0];
            if sig.params[0].id == from && out.id == to && !out.is_ref {
                methods.push((name, fails));
            }
        }
        if methods.is_empty() {
            return diagnostic;
        }
        let listed: Vec<String> = methods
            .iter()
            .map(|(name, fails)| {
                if *fails {
                    format!("`{name}()` (which can fail)")
                } else {
                    format!("`{name}()`")
                }
            })
            .collect();
        let (shown_from, shown_to) = (self.show_id(from), self.show_id(to));
        diagnostic = diagnostic.help(format!(
            "`{shown_from}` converts to `{shown_to}` with a method: {}",
            listed.join(", ")
        ));
        if let Some(cast) = cast {
            for (name, _) in methods.iter().filter(|(_, fails)| !fails) {
                diagnostic = diagnostic.offer(
                    cast,
                    format!(".{name}()"),
                    format!("replace the `as` with `.{name}()`"),
                );
            }
        }
        diagnostic
    }

    /// Records the hook an `as` runs, so the editor shows it there.
    fn record_cast(&mut self, cast: Option<Cast>, converted: &HirExpr) {
        let (Some(cast), HirExprKind::Call { callee, .. }) = (cast, &converted.kind) else {
            return;
        };
        if let HirCallee::Func(key) = callee {
            self.record_use(cast.keyword, key.def);
        }
    }

    /// Says that `as` converts `expr` to `to`, when a `@cast` does, with a
    /// fix where nothing has to be put in parentheses.
    fn offer_cast(&self, diagnostic: Diagnostic, expr: &HirExpr, to: TypeId) -> Diagnostic {
        let (from, to) = (TypeRef::value(expr.ty.id), TypeRef::value(to));
        let casts = |hook: &crate::Hook| hook.sig.params.len() == 1 && hook.sig.returns == [to];
        if !self.decls.hooks.taking(CAST_HOOK, 0, from.id).any(casts) {
            return diagnostic;
        }

        let name = self.name_in(expr.span.file, to.id);
        let is_operator = match &expr.kind {
            HirExprKind::Call {
                callee: HirCallee::Func(key),
                ..
            } => matches!(self.res.def(key.def).kind, DefKind::Hook(_)),
            _ => false,
        };
        if is_operator {
            return diagnostic.help(format!(
                "`(…) as {name}` converts it, and may lose something: see `lilac explain E043`"
            ));
        }

        let end = Span::new(expr.span.hi.0, expr.span.hi.0, expr.span.file);
        diagnostic.offer(
            end,
            format!(" as {name}"),
            format!("write `as {name}` to convert it, which may lose something"),
        )
    }

    /// How `file` names `ty`: by its own name where that is enough.
    fn name_in(&self, file: lilac_span::FileId, ty: TypeId) -> String {
        let shown = self.show_id(ty);
        let Some((def, _)) = self.type_parts(ty) else {
            return shown;
        };
        let name = &self.res.def(def).name;
        let is_visible = matches!(self.res.lookup(file, name), Some(lilac_resolve::Lookup::One(found)) if *found == def);
        if is_visible && !shown.contains('[') {
            return name.clone();
        }

        shown
    }

    /// Wraps a by-value `expr` in its `@conversion` to `to`, if one exists.
    pub(crate) fn try_convert(&mut self, expr: HirExpr, to: TypeId) -> Option<HirExpr> {
        self.convert_with(CONVERSION_HOOK, expr, to)
    }

    /// Wraps a by-value `expr` in the `hook` that makes a `to` of it, if one
    /// exists.
    fn convert_with(&mut self, hook: &str, expr: HirExpr, to: TypeId) -> Option<HirExpr> {
        let (from, to) = (TypeRef::value(expr.ty.id), TypeRef::value(to));
        let found = self.find_hook(hook, from.id, expr.span, |sig| {
            sig.params == [from] && sig.returns == [to]
        });
        let (callee, arg) = if let Some((callee, _)) = found {
            (callee, expr)
        } else {
            // One that only reads its source borrows it, as a `readonly`
            // parameter does.
            let reads = TypeRef::reference_of(from.id, true);
            let (callee, _) = self.find_hook(hook, from.id, expr.span, |sig| {
                sig.params == [reads] && sig.returns == [to]
            })?;
            (callee, crate::readonly::borrow(expr))
        };
        Some(HirExpr::new(
            to,
            arg.span,
            HirExprKind::Call {
                callee,
                args: vec![arg],
                rest: Vec::new(),
            },
        ))
    }

    /// `*expr` when `expr` names a reference: a `ref` local, parameter,
    /// field, global or call result stands for what it points to wherever
    /// it is named (`r + 3`, `twice(r)`, `r = 5`), and only `ref r` is the
    /// reference ([`Checker::check_ref_of`] takes the `*` off again). Never
    /// through an opaque reference, which has nothing to read.
    pub(crate) fn implicit_deref(&self, expr: HirExpr) -> HirExpr {
        let named = matches!(
            expr.kind,
            HirExprKind::Local(_)
                | HirExprKind::Field { .. }
                | HirExprKind::Call { .. }
                | HirExprKind::Global(_)
                | HirExprKind::Assumed { .. }
        );
        if !named {
            return expr;
        }
        self.auto_deref(expr)
    }

    /// `*expr` when `expr` is a reference, never through an opaque one
    /// (`ref unknown`, a function reference: [`lilac_ty::Types::is_opaque_ref`]).
    pub(crate) fn auto_deref(&self, expr: HirExpr) -> HirExpr {
        if !expr.ty.is_ref || self.types.is_opaque_ref(expr.ty) {
            return expr;
        }
        HirExpr::new(
            expr.ty.deref(),
            expr.span,
            HirExprKind::Deref(Box::new(expr)),
        )
    }

    // ---- names -----------------------------------------------------------

    fn check_ident(
        &mut self,
        fcx: &mut FnCx,
        name: &str,
        span: Span,
        expected: Option<TypeId>,
    ) -> HirExpr {
        self.check_name(fcx, name, span, self.naming_value(expected))
    }

    /// A plain value where `expected` is.
    fn naming_value(&self, expected: Option<TypeId>) -> Naming<'static> {
        Naming {
            wants_function: expected.is_some_and(|ty| self.types.is_func(ty)),
            ..Naming::VALUE
        }
    }

    /// A name or path as a value. Under `ref` (or as a place, `naming`) a
    /// function named here is its address without `E077`; `naming`'s
    /// generic arguments name a generic function's instance.
    fn check_name(&mut self, fcx: &mut FnCx, name: &str, span: Span, naming: Naming) -> HirExpr {
        if let Some(local) = fcx.lookup(name) {
            self.record_local_use(fcx, local, span);
            return fcx.named(local, span);
        }
        if let Some(index) = self.value_param(name) {
            return self.read_value_param(index, span);
        }
        if self.env.param(name).is_some() {
            self.diags.emit(
                Diagnostic::error(codes::E021, format!("cannot use type `{name}` as a value"))
                    .label(span, true, "name a variable instead"),
            );
            return HirExpr::poison(span);
        }
        if let Some(def) = self.own_member(name) {
            return self.own_value(def, name, span, naming);
        }
        let Ok(found) = self.lookup_item(name, span) else {
            return HirExpr::poison(span);
        };
        let Some(def) = found else {
            let diagnostic = Diagnostic::error(codes::E021, format!("unresolved name `{name}`"))
                .label(span, true, "not a local or item");
            let diagnostic = if self.is_owner_param(name) {
                self.owner_param_note(diagnostic, name)
            } else {
                let diagnostic = self.own_instance_help(fcx, diagnostic, name);
                let takes_function = naming.behind_ref || naming.wants_function;
                self.suggest_value(fcx, diagnostic, name, span, takes_function)
            };
            self.diags.emit(diagnostic);
            return HirExpr::poison(span);
        };
        self.record_use(path_tail(span, name), def);
        match &self.res.def(def).kind {
            DefKind::Func(_) => self.func_value(def, Vec::new(), name, span, naming),
            DefKind::Const { .. } | DefKind::Global { .. } => self.item_value(def, span),
            DefKind::Object { .. } | DefKind::Enum { .. } | DefKind::Alias(_) => {
                self.diags.emit(
                    Diagnostic::error(codes::E021, format!("cannot use type `{name}` as a value"))
                        .label(span, true, "name a variable instead"),
                );
                HirExpr::poison(span)
            }
            DefKind::Hook(_) => {
                self.diags.emit(
                    Diagnostic::error(
                        codes::E021,
                        format!("cannot use function `{name}` as a value"),
                    )
                    .label(span, true, "hooks are not function values"),
                );
                HirExpr::poison(span)
            }
            DefKind::Field(_) | DefKind::Variant { .. } => {
                self.diags.emit(
                    Diagnostic::error(codes::E021, format!("unresolved name `{name}`")).label(
                        span,
                        true,
                        "not a local or item",
                    ),
                );
                HirExpr::poison(span)
            }
        }
    }

    /// The constant or global `def` named at `span` as a value.
    pub(crate) fn item_value(&mut self, def: DefId, span: Span) -> HirExpr {
        if let DefKind::Const { .. } = self.res.def(def).kind {
            return self.const_value(def, span);
        }
        let ty = self.const_type(def);
        if ty.is_error() {
            // The type's own error was reported at the declaration.
            return HirExpr::poison(span);
        }
        if self.is_waiting_global(def) && !self.out.globals.contains_key(&def) {
            self.work.constants.push(def);
        }
        HirExpr::new(ty, span, HirExprKind::Global(def))
    }

    /// The function `def` (of a type instantiated at `type_args`, if a
    /// member) as a value: its address, a `ref function (…)` whose
    /// parameters are the function's own, a method's receiver first. An
    /// `export` or `extern` is a C function, so its value is a `ref export
    /// function (…)`, the C symbol's address. Named without `ref`
    /// (`naming` not behind `ref`) it is `E077`, and still that value;
    /// `naming`'s generic arguments (exactly the function's own, `E044`)
    /// follow `type_args`.
    pub(crate) fn func_value(
        &mut self,
        def: DefId,
        type_args: Vec<TypeRef>,
        name: &str,
        span: Span,
        naming: Naming,
    ) -> HirExpr {
        let Some(decl) = self.res.def(def).func() else {
            lilac_error::bug!(span, "`{name}` is not a function");
        };
        let (variadic, fails) = (decl.variadic, decl.failures.is_some());
        let c_abi = decl.is_export || decl.is_extern;
        if variadic {
            self.diags.emit(
                Diagnostic::error(
                    codes::E028,
                    format!("cannot use variadic extern `{name}` as a function value"),
                )
                .label(span, true, "function types have no `...`")
                .help("call it directly, or wrap it in a function with fixed parameters"),
            );
            return HirExpr::poison(span);
        }
        if fails {
            self.diags.emit(
                Diagnostic::error(
                    codes::E057,
                    format!("`{name}` can fail, so it cannot be a function value"),
                )
                .label(span, true, "a function value cannot fail")
                .help("call it here, or wrap the call in a function that handles it"),
            );
            return HirExpr::poison(span);
        }
        let implicit = self.implicit_count(def);
        if implicit > 0 {
            let message = format!("`{name}` takes any function, so it has no one address");
            let diagnostic = Diagnostic::error(codes::E044, message)
                .label(span, true, "compiled for each function it is given")
                .help(format!(
                    "write a function that calls `{name}` with the one meant, and use that"
                ));
            self.diags.emit(diagnostic);
            return HirExpr::poison(span);
        }
        let own = self.res.def(def).generic_params.len();
        let given = naming.generic_args;
        if given.len() != own {
            let noun = if own == 1 { "argument" } else { "arguments" };
            let mut diagnostic = Diagnostic::error(
                codes::E044,
                format!("wrong number of generic arguments for `{name}`"),
            )
            .label(
                span,
                true,
                format!("expected {own} generic {noun}, found {}", given.len()),
            );
            if given.is_empty() {
                diagnostic = diagnostic.help(format!(
                    "a function value is one instance: give `{name}` its arguments, `{name}[…]`"
                ));
            }
            self.diags.emit(diagnostic);
            return HirExpr::poison(span);
        }
        let mut args = type_args;
        for (position, arg) in given.iter().enumerate() {
            let arg = self.generic_argument(def, position, arg);
            if arg.is_error() {
                // `generic_argument` reported it.
                return HirExpr::poison(span);
            }
            args.push(arg);
        }
        let taken = |arg: &Span| arg.lo.0 <= span.lo.0 && span.hi.0 <= arg.hi.0;
        if !naming.behind_ref && !self.bare_function.as_ref().is_some_and(taken) {
            self.diags.emit(
                Diagnostic::error(
                    codes::E077,
                    format!("`{name}` is a function, a value only behind `ref`"),
                )
                .label(span, true, "write `ref` before it")
                .fix_if(
                    naming.wants_function,
                    Span::new(span.lo.0, span.lo.0, span.file),
                    "ref ",
                    "a function value is a reference to its code: add `ref`",
                ),
            );
        }
        let key = FuncKey { def, args };
        let Ok(sig) = self.request_call(key.clone(), span) else {
            return HirExpr::poison(span);
        };
        let id = self.types.intern_func_abi(sig.params, sig.returns, c_abi);
        HirExpr::new(TypeRef::reference(id), span, HirExprKind::FuncRef(key))
    }

    /// `E044` for a call-level generic-argument count mismatch.
    pub(crate) fn generic_arity(
        &mut self,
        span: Span,
        what: &str,
        expected: usize,
        found: usize,
    ) -> ErrorGuaranteed {
        let noun = if expected == 1 {
            "argument"
        } else {
            "arguments"
        };
        self.diags.emit(
            Diagnostic::error(
                codes::E044,
                format!("wrong number of generic arguments for `{what}`"),
            )
            .label(
                span,
                true,
                format!("expected {expected} generic {noun}, found {found}"),
            ),
        )
    }

    /// Records the static member access `Type.field` ending `access` for
    /// the editor ([`Self::record_member`]).
    pub(crate) fn record_static_member(
        &mut self,
        receiver: Receiver,
        access: Span,
        field: &str,
    ) -> Result<(), ErrorGuaranteed> {
        let def = match receiver {
            Receiver::Type(ty) if !ty.is_ref => self.type_parts(ty.id).map(|(def, _)| def),
            Receiver::Type(_) => None,
            Receiver::Bare(def) => Some(def),
        };
        self.record_member(access, field, def.map(MemberReceiver::Type))
    }

    /// What `Name` names when it is the receiver of a static member access:
    /// a type (or generic parameter), or `None` when it is a value.
    pub(crate) fn static_receiver(
        &mut self,
        fcx: &FnCx,
        obj: &Expr,
    ) -> Option<Result<Receiver, ErrorGuaranteed>> {
        match obj {
            Expr::TypeApp(ty) => {
                let resolved = self.resolve_type(ty);
                Some(if resolved.is_error() {
                    // `resolve_type` reported it.
                    Err(self.diags.already_reported())
                } else {
                    Ok(Receiver::Type(resolved))
                })
            }
            Expr::Ident(name, span) => {
                if fcx.lookup(name).is_some()
                    || self.own_member(name).is_some()
                    || self.value_param(name).is_some()
                {
                    return None;
                }
                if let Some(index) = self.env.param(name) {
                    self.record_semantic(*span, SemanticKind::UserType);
                    let ty = match self.env.args.get(index) {
                        Some(arg) => *arg,
                        None => self.env_param(index),
                    };
                    return Some(Ok(Receiver::Type(ty)));
                }
                if let Some(id) = self.types.builtin(name) {
                    return Some(Ok(Receiver::Type(TypeRef::value(id))));
                }
                let def = match self.lookup_item(name, *span) {
                    Ok(Some(def)) if self.res.def(def).is_type() => def,
                    Ok(Some(def)) if matches!(self.res.def(def).kind, DefKind::Alias(_)) => {
                        self.record_use(path_tail(*span, name), def);
                        let ty = self.plain_alias_type(def, name, *span);
                        if ty.is_error() {
                            // Reported at the alias.
                            return Some(Err(self.diags.already_reported()));
                        }
                        return Some(self.ensure_type(ty, *span).map(|()| Receiver::Type(ty)));
                    }
                    Ok(_) => return None,
                    Err(guaranteed) => return Some(Err(guaranteed)),
                };
                self.record_use(path_tail(*span, name), def);
                if !self.res.def(def).generic_params.is_empty() {
                    return Some(Ok(Receiver::Bare(def)));
                }
                let ty = self.type_of_def(def, Vec::new());
                Some(self.ensure_type(ty, *span).map(|()| Receiver::Type(ty)))
            }
            Expr::Member { .. } => {
                let (name, span) = self.qualified_name(fcx, obj)?;
                self.static_receiver(fcx, &Expr::Ident(name, span))
            }
            _ => None,
        }
    }

    // ---- places and members ---------------------------------------------

    /// Checks an assignable place: a local, a global, a field chain, or
    /// what a call's returned `ref` points to.
    pub(crate) fn check_place(
        &mut self,
        fcx: &mut FnCx,
        expr: &Expr,
    ) -> Result<HirExpr, ErrorGuaranteed> {
        match expr {
            Expr::Ident(name, span) => {
                if let Some(local) = fcx.lookup(name) {
                    self.record_local_use(fcx, local, *span);
                    let local = fcx.named(local, *span);
                    return Ok(self.implicit_deref(local));
                }
                let item = self.check_name(fcx, name, *span, Naming::PLACE);
                let item = self.item_place(item, name)?;
                Ok(self.implicit_deref(item))
            }
            Expr::Member { obj, field, span } => {
                if let Some((path, span)) = self.qualified_name(fcx, expr) {
                    let item = self.check_name(fcx, &path, span, Naming::PLACE);
                    let item = self.item_place(item, &path)?;
                    return Ok(self.implicit_deref(item));
                }
                // `Type.NAME`: a constant or variant, never a place.
                if let Some(receiver) = self.static_receiver(fcx, obj) {
                    let item = match receiver {
                        Ok(receiver) => {
                            self.static_member(fcx, receiver, field, *span, None, Naming::PLACE)
                        }
                        Err(_) => HirExpr::poison(*span),
                    };
                    return self.item_place(item, field);
                }
                let base = self.check_place(fcx, obj)?;
                if base.ty.is_error() {
                    return Ok(HirExpr::poison(*span));
                }
                let shadowed = self.shadowed_alias(fcx, &base);
                let field = self.field_access(fcx, base, field, *span, None, false, shadowed);
                Ok(self.implicit_deref(field))
            }
            Expr::Call { span, .. } => {
                let call = self.check_expr(fcx, expr, None);
                if call.ty.is_error() {
                    return Ok(call);
                }
                // What the returned `ref` points to (read through already).
                if let HirExprKind::Deref(_) = call.kind {
                    return Ok(call);
                }
                if call.ty.is_ref && !self.types.is_opaque_ref(call.ty) {
                    return Ok(self.auto_deref(call));
                }
                let label = if call.ty.is_ref {
                    "this call returns an opaque `ref`, which has nothing to write through"
                } else {
                    "this call returns a value, not a `ref`"
                };
                Err(self.diags.emit(
                    Diagnostic::error(codes::E086, "cannot assign to a call's result")
                        .label(*span, true, label),
                ))
            }
            _ => Err(self.diags.emit(
                Diagnostic::error(codes::E086, "cannot assign to this expression").label(
                    expr.span(),
                    true,
                    "only variables, fields and calls returning a `ref` are assignable",
                ),
            )),
        }
    }

    /// An item named as an assignable place: only a global is one.
    fn item_place(&mut self, item: HirExpr, name: &str) -> Result<HirExpr, ErrorGuaranteed> {
        match item.kind {
            HirExprKind::Global(_) => Ok(item),
            // `check_ident` reported why the name is no value.
            HirExprKind::Poison => Err(self.diags.already_reported()),
            _ => Err(self.diags.emit(
                Diagnostic::error(codes::E086, format!("cannot assign to `{name}`")).label(
                    item.span,
                    true,
                    "only variables, globals and fields are assignable",
                ),
            )),
        }
    }

    /// `base.field` on an object (through a reference if needed).
    /// `shadowed` is the alias a local `base` hides ([`Self::shadowed_alias`]).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn field_access(
        &mut self,
        fcx: &FnCx,
        base: HirExpr,
        field: &str,
        span: Span,
        expected: Option<TypeId>,
        annotate: bool,
        shadowed: Option<(String, Span)>,
    ) -> HirExpr {
        let base = self.auto_deref(base);
        // A `ref` read from a field of a readonly value is readonly too.
        let readonly = is_through_readonly(&base);
        if let Some(assumed) = fcx.assumed_field(&base, field) {
            let mut value = stand_in_field(assumed, base, span);
            value.ty = value.ty.with_readonly(readonly);
            return value;
        }
        let receiver = MemberReceiver::Value(base.ty);
        if self.record_member(span, field, Some(receiver)).is_err() {
            return HirExpr::poison(span);
        }
        let ty = base.ty.id;
        if let Some(fields) = self.fields_of(ty) {
            if let Some(index) = fields.iter().position(|(name, _)| name == field) {
                if let Some((owner, _)) = self.type_parts(ty) {
                    if let Some(member) = self.res.member(owner, field) {
                        if self.private_denied(member, owner, span) {
                            return HirExpr::poison(span);
                        }
                        self.record_use(tail_span(span, field), member);
                    }
                }
                return HirExpr::new(
                    fields[index].1.with_readonly(readonly),
                    span,
                    HirExprKind::Field {
                        base: Box::new(base),
                        index: u32::try_from(index).unwrap_or(u32::MAX),
                    },
                );
            }
        } else if self.is_field_member(ty, field) {
            // The type has no layout: laying it out failed, which reported
            // its error.
            self.diags.already_reported();
            return HirExpr::poison(span);
        }
        let owner = self.show_id(ty);
        let mut diagnostic = Diagnostic::error(
            codes::E021,
            format!("no field `{field}` on `{owner}`"),
        )
        .label(span, true, "no such member");
        if let Some((def, _)) = self.type_parts(ty) {
            diagnostic = self.suggest_member(diagnostic, def, field, tail_span(span, field), false);
            // A constant belongs to the type, not to its values.
            if let Some(member) = self.res.member(def, field) {
                if matches!(self.res.def(member).kind, DefKind::Const { .. }) {
                    let name = &self.res.def(def).name;
                    diagnostic = diagnostic.help(format!(
                        "`{field}` is a constant of `{name}`: write `{name}.{field}`"
                    ));
                }
            }
        }
        diagnostic = shadowed_alias_note(diagnostic, shadowed);
        if annotate && self.is_generic_derived(base.ty) {
            diagnostic = diagnostic.note(self.required_field_note(field, expected));
        }
        let owner_def = self.type_parts(ty).map(|(def, _)| def);
        let involved = if owner_def.is_some() { &[][..] } else { &[ty] };
        self.emit_requirement(
            diagnostic,
            Requirement::Missing {
                method: false,
                name: field.to_owned(),
                owner,
                owner_def,
            },
            involved,
        );
        HirExpr::poison(span)
    }

    /// `E026` for a private member used outside its type's namespace. A
    /// member `private` reaches like a top-level one: the type's own
    /// namespace and those inside it (`Resolved::reaches`), so types in one
    /// folder (`Shared` and `Weak`) build and read each other.
    pub(crate) fn private_denied(&mut self, member: DefId, owner: DefId, access: Span) -> bool {
        if !self.private_hidden(member, owner) {
            return false;
        }
        let def = self.res.def(member);
        let decl = def.span;
        let path = match self.res.namespace_path(self.res.def(owner).ns) {
            "" => "the root namespace".to_owned(),
            path => format!("`{path}`"),
        };
        let diagnostic =
            Diagnostic::error(codes::E026, format!("`{}` is a private member", def.name))
                .label(
                    access,
                    true,
                    "accessed from outside its structure's namespace",
                )
                .label(decl, false, "declared private here")
                .note(format!(
                    "only code in {path} and the namespaces inside it can use it"
                ));
        self.diags.emit(diagnostic);
        true
    }

    /// Whether `member` of `owner` is private and out of reach here
    /// ([`Self::private_denied`], which reports it).
    pub(crate) fn private_hidden(&self, member: DefId, owner: DefId) -> bool {
        self.res.def(member).vis == Visibility::Private
            && self.env.owner != Some(owner)
            && !self.res.reaches(self.file_ns(), self.res.def(owner).ns)
            && !self.reports_on(owner)
    }

    /// `obj.field` as a value: a field read, or a variant of a named enum.
    fn check_member(
        &mut self,
        fcx: &mut FnCx,
        obj: &Expr,
        field: &str,
        span: Span,
        expected: Option<TypeId>,
    ) -> HirExpr {
        if let Some(receiver) = self.static_receiver(fcx, obj) {
            let Ok(receiver) = receiver else {
                return HirExpr::poison(span);
            };
            let naming = self.naming_value(expected);
            return self.static_member(fcx, receiver, field, span, expected, naming);
        }
        let base = self.check_expr(fcx, obj, None);
        if base.ty.is_error() {
            return base;
        }
        let shadowed = self.shadowed_alias(fcx, &base);
        self.field_access(fcx, base, field, span, expected, true, shadowed)
    }

    /// `Type.name` as a value: a constant of the type, a function of it
    /// (its address, `E077` unless `naming` is behind `ref`), or a variant.
    fn static_member(
        &mut self,
        fcx: &FnCx,
        receiver: Receiver,
        field: &str,
        span: Span,
        expected: Option<TypeId>,
        naming: Naming,
    ) -> HirExpr {
        if let Some(stand_in) = fcx.assumed_constant(receiver, field, span) {
            return stand_in;
        }
        if let Receiver::Type(ty) = receiver {
            let assumed = fcx.assumption(ty.id, field, Intrinsic::HasVariant);
            if let Some(assumed) = assumed.filter(|_| !ty.is_ref) {
                let tag = tail_span(span, field);
                return self.variant_value(ty.id, field, None, span, tag, Some(&assumed));
            }
        }
        if self.record_static_member(receiver, span, field).is_err() {
            return HirExpr::poison(span);
        }
        if let Some(constant) = self.member_constant(receiver, field, span) {
            return constant;
        }
        if let Some(function) = self.member_function(receiver, field, span, naming) {
            return function;
        }
        let ty = match receiver {
            Receiver::Type(ty) => ty,
            Receiver::Bare(def) => match self.infer_bare(def, expected, span) {
                Ok(ty) => ty,
                Err(_) => return HirExpr::poison(span),
            },
        };
        if !ty.is_error() && self.variants_of(ty.id).is_none() {
            return self.missing_constant(ty, field, span);
        }
        self.variant_value(ty.id, field, None, span, tail_span(span, field), None)
    }

    /// `Type.NAME` when `NAME` is a constant declared in the type's body
    /// (`Int.MAX`): the constant, whatever the type's arguments (one
    /// constant serves every instance). `None` when the type has no such
    /// constant.
    fn member_constant(&mut self, receiver: Receiver, field: &str, span: Span) -> Option<HirExpr> {
        let owner = match receiver {
            Receiver::Type(ty) if !ty.is_ref => self.type_parts(ty.id)?.0,
            Receiver::Type(_) => return None,
            Receiver::Bare(def) => def,
        };
        let member = self.res.member(owner, field)?;
        if !matches!(self.res.def(member).kind, DefKind::Const { .. }) {
            return None;
        }
        if self.private_denied(member, owner, span) {
            return Some(HirExpr::poison(span));
        }
        self.record_use(tail_span(span, field), member);
        Some(self.const_value(member, span))
    }

    /// `Type.f` when `f` is a function of the type: its address
    /// ([`Self::func_value`]), at the type's arguments; a method's receiver
    /// is the value's first parameter. `None` when the type has no such
    /// function.
    fn member_function(
        &mut self,
        receiver: Receiver,
        field: &str,
        span: Span,
        naming: Naming,
    ) -> Option<HirExpr> {
        let (owner, type_args) = match receiver {
            Receiver::Type(ty) if !ty.is_ref => self.type_parts(ty.id)?,
            Receiver::Type(_) => return None,
            Receiver::Bare(def) => (def, Vec::new()),
        };
        let member = self.res.member(owner, field)?;
        if !matches!(self.res.def(member).kind, DefKind::Func(_)) {
            return None;
        }
        if self.private_denied(member, owner, span) {
            return Some(HirExpr::poison(span));
        }
        self.record_use(tail_span(span, field), member);
        if let Receiver::Bare(def) = receiver {
            // `Box.make` names no instance of `Box`.
            let name = self.res.def(def).name.clone();
            let count = self.res.def(def).generic_params.len();
            self.generic_arity(span, &name, count, 0);
            return Some(HirExpr::poison(span));
        }
        Some(self.func_value(member, type_args, field, span, naming))
    }

    /// `E021` for `Type.NAME` on a type with no variants (an object, a
    /// builtin, a generic parameter) and no constant `NAME`.
    fn missing_constant(&mut self, ty: TypeRef, field: &str, span: Span) -> HirExpr {
        let owner = self.show(ty);
        let mut diagnostic = Diagnostic::error(
            codes::E021,
            format!("no constant `{field}` on `{owner}`"),
        )
        .label(span, true, "no such constant");
        let owner_def = self.type_parts(ty.id).map(|(def, _)| def);
        if let Some(def) = owner_def {
            let names = self.member_names(def, |kind| matches!(kind, DefKind::Const { .. }));
            let at = tail_span(span, field);
            let renamed = self.renamed_member(&diagnostic, def, field, at);
            diagnostic = renamed.unwrap_or_else(|| {
                let names = names.iter().map(String::as_str);
                crate::suggest::suggest(diagnostic, field, at, names)
            });
            // A field or method of that name is reached another way.
            diagnostic = match self.res.member(def, field).map(|id| &self.res.def(id).kind) {
                Some(DefKind::Field(_)) => diagnostic.help(format!(
                    "`{field}` is a field: read it from a value of `{owner}`"
                )),
                Some(DefKind::Func(_)) => diagnostic.help(format!(
                    "`{field}` is a function: call it, `{owner}.{field}(...)`"
                )),
                _ => diagnostic,
            };
        }
        let involved = if owner_def.is_some() {
            &[][..]
        } else {
            &[ty.id]
        };
        self.emit_requirement(
            diagnostic,
            Requirement::Missing {
                method: false,
                name: field.to_owned(),
                owner,
                owner_def,
            },
            involved,
        );
        HirExpr::poison(span)
    }

    /// The instance of generic `def` the expected type names (`E044` if none).
    pub(crate) fn infer_bare(
        &mut self,
        def: DefId,
        expected: Option<TypeId>,
        span: Span,
    ) -> Result<TypeRef, ErrorGuaranteed> {
        if let Some(id) = expected {
            if let TypeKind::Instance { base, .. } = self.types.kind(id) {
                if *base == def {
                    return Ok(TypeRef::value(id));
                }
            }
        }
        let name = self.res.def(def).name.clone();
        let count = self.res.def(def).generic_params.len();
        Err(self.generic_arity(span, &name, count, 0))
    }

    /// Builds variant `name` of enum `ty`, checking the payload argument.
    /// Checks a bare tag `.name` at `span` against the `expected` enum.
    fn check_tag(
        &mut self,
        fcx: &FnCx,
        name: &str,
        span: Span,
        expected: Option<TypeId>,
    ) -> HirExpr {
        self.record_tag(span, expected, None);
        if name.is_empty() {
            // The parser reported the `.` with no name.
            self.empty_names += 1;
            return HirExpr::poison(span);
        }
        let tag = tail_span(span, name);
        let Some(want) = expected.filter(|id| *id != TypeId::ERROR) else {
            if expected.is_none() {
                self.diags.emit(
                    Diagnostic::error(codes::E024, "tag literal needs an expected either type")
                        .label(span, true, "annotate the binding"),
                );
            }
            return HirExpr::poison(span);
        };
        let assumed = fcx.assumption(want, name, Intrinsic::HasVariant);
        self.variant_value(want, name, None, span, tag, assumed.as_ref())
    }

    /// Variant `name` of either `ty`, its `payload` checked: the stand-in
    /// a `@has_variant` states when one is `assumed`.
    pub(crate) fn variant_value(
        &mut self,
        ty: TypeId,
        name: &str,
        payload: Option<(&mut FnCx, &[Expr])>,
        span: Span,
        tag_span: Span,
        assumed: Option<&Assumption>,
    ) -> HirExpr {
        let found = match assumed {
            Some(assumed) => Ok((None, assumed.ty)),
            None => self
                .variant(ty, name, tag_span)
                .map(|(index, payload)| (Some(index), payload)),
        };
        let Ok((index, payload_ty)) = found else {
            return HirExpr::poison(span);
        };
        self.record_semantic(tag_span, SemanticKind::Variant);
        if index.is_some() {
            self.record_variant_use(ty, name, tag_span);
        }
        let value = match (payload_ty, payload) {
            (None, None | Some((_, []))) => None,
            (None, Some(_)) => {
                self.diags.emit(
                    Diagnostic::error(codes::E022, format!("variant `.{name}` takes no payload"))
                        .label(span, true, "arity mismatch here"),
                );
                return HirExpr::poison(span);
            }
            (Some(_), None) => {
                self.diags.emit(
                    Diagnostic::error(
                        codes::E022,
                        format!("variant `.{name}` needs a payload; write `.{name}(...)`"),
                    )
                    .label(span, true, "payload missing here"),
                );
                return HirExpr::poison(span);
            }
            (Some(want), Some((fcx, args))) => {
                let [arg] = args else {
                    self.diags.emit(
                        Diagnostic::error(
                            codes::E022,
                            format!("variant `.{name}` needs exactly one payload value"),
                        )
                        .label(span, true, "arity mismatch here"),
                    );
                    return HirExpr::poison(span);
                };
                let value = self.check_expr(fcx, arg, Some(want.id));
                Some(Box::new(self.coerce(value, want, arg.span())))
            }
        };
        let kind = match index {
            Some(index) => HirExprKind::Variant {
                index,
                payload: value,
            },
            None => HirExprKind::AssumedVariant {
                name: name.to_owned(),
                payload: value,
            },
        };
        HirExpr::new(TypeRef::value(ty), span, kind)
    }

    // ---- references and casts ---------------------------------------------

    /// `ref operand`: a place's address, or a function's (`ref f`, `ref
    /// A.B.f`, `ref Type.f`), which is already a `ref function (…)`.
    fn check_ref_of(&mut self, fcx: &mut FnCx, value: &Expr, span: Span) -> HirExpr {
        let Ok(place) = self.check_place_for_ref(fcx, value) else {
            return HirExpr::poison(span);
        };
        if place.ty.is_error() {
            return place;
        }
        if let HirExprKind::FuncRef(_) = place.kind {
            return HirExpr { span, ..place };
        }
        // `ref r` of a `ref` variable (or field, or call) is the reference
        // it holds, never a reference to it.
        if let HirExprKind::Deref(_) = place.kind {
            return HirExpr {
                span,
                ..crate::readonly::borrow(place)
            };
        }
        if place.ty.is_ref {
            let mut diagnostic = Diagnostic::error(codes::E087, "cannot take `ref` of a reference")
                .label(
                    span,
                    true,
                    "double references are invalid unless wrapped inside a structure",
                );
            if self.types.is_func(place.ty.id) {
                diagnostic = diagnostic.help(match value {
                    Expr::Ident(name, _) => {
                        format!("`{name}` is already a function reference: use `{name}`")
                    }
                    _ => "this is already a function reference: use it without `ref`".to_owned(),
                });
            }
            self.diags.emit(diagnostic);
            return HirExpr::poison(span);
        }
        HirExpr::new(
            TypeRef::reference_of(place.ty.id, is_readonly_place(&place)),
            span,
            HirExprKind::RefOf(Box::new(place)),
        )
    }

    /// What `ref value` takes the address of: a local, global or field
    /// chain, or a function named by a name, path or `Type.f`.
    fn check_place_for_ref(
        &mut self,
        fcx: &mut FnCx,
        value: &Expr,
    ) -> Result<HirExpr, ErrorGuaranteed> {
        match value {
            Expr::Ident(name, span) if fcx.lookup(name).is_none() => {
                let item = self.check_name(fcx, name, *span, Naming::PLACE);
                self.addressable_item(item, name)
            }
            Expr::Member { obj, field, span } => {
                if let Some((path, path_span)) = self.qualified_name(fcx, value) {
                    let item = self.check_name(fcx, &path, path_span, Naming::PLACE);
                    return self.addressable_item(item, &path);
                }
                if let Some(receiver) = self.static_receiver(fcx, obj) {
                    let item = match receiver {
                        Ok(receiver) => {
                            self.static_member(fcx, receiver, field, *span, None, Naming::PLACE)
                        }
                        Err(_) => HirExpr::poison(*span),
                    };
                    return self.addressable_item(item, field);
                }
                let base = self.check_place(fcx, obj)?;
                if base.ty.is_error() {
                    return Ok(HirExpr::poison(*span));
                }
                self.no_bound_method(&base, field, *span)?;
                let shadowed = self.shadowed_alias(fcx, &base);
                let field = self.field_access(fcx, base, field, *span, None, false, shadowed);
                Ok(self.implicit_deref(field))
            }
            Expr::Ident(..) => self.check_place(fcx, value),
            // What a call's returned `ref` points to.
            Expr::Call { span, .. } => {
                let call = self.check_expr(fcx, value, None);
                if call.ty.is_error() || matches!(call.kind, HirExprKind::Deref(_)) {
                    return Ok(call);
                }
                let label = if call.ty.is_ref {
                    "this call returns an opaque `ref`, which is already an address"
                } else {
                    "this call returns a value, which has no address"
                };
                Err(self.diags.emit(
                    Diagnostic::error(codes::E086, "cannot take `ref` of a call's result")
                        .label(*span, true, label),
                ))
            }
            Expr::TypeApp(ty) => Ok(self.check_type_app(fcx, ty, true)),
            Expr::Instance {
                callee,
                generic_args,
                span,
            } => Ok(self.check_instance_value(fcx, callee, generic_args, *span, true)),
            _ => Err(self.diags.emit(
                Diagnostic::error(codes::E086, "cannot take `ref` of this expression").label(
                    value.span(),
                    true,
                    "only variables, globals, fields and functions have addresses",
                ),
            )),
        }
    }

    /// `Name[args]` as a value: a generic function's instance (`ref
    /// id[@bit32]`, [`Self::check_instance`]); a type is no value (`E021`).
    fn check_type_app(&mut self, fcx: &mut FnCx, ty: &AstType, behind_ref: bool) -> HirExpr {
        let TypeShape::Named { name, args } = &ty.shape else {
            // A function type (the parser reads one as an operand, for the
            // reflection tests) is no value.
            self.diags.emit(
                Diagnostic::error(codes::E077, "a function type is not a value")
                    .label(ty.span, true, "a type here")
                    .help("name a function instead: `ref f`"),
            );
            return HirExpr::poison(ty.span);
        };
        let callee = path_expr(name, ty.name_span);
        self.check_instance_value(fcx, &callee, args, ty.span, behind_ref)
    }

    /// `callee[generic_args]`, the instance of a generic function they name
    /// (`ref id[@bit32]`, `ref Box[@bit8].convert[@bit32]`), as a value:
    /// its address ([`Self::func_value`], `E077` unless `behind_ref`).
    /// Nothing else takes generic arguments without a call (`E044`).
    fn check_instance_value(
        &mut self,
        fcx: &mut FnCx,
        callee: &Expr,
        generic_args: &[AstType],
        span: Span,
        behind_ref: bool,
    ) -> HirExpr {
        let naming = Naming {
            behind_ref,
            wants_function: false,
            generic_args,
        };
        let (item, name) = match callee {
            Expr::Ident(name, at) => (self.check_name(fcx, name, *at, naming), name.clone()),
            Expr::Member {
                obj,
                field,
                span: at,
            } => {
                if let Some((path, path_span)) = self.qualified_name(fcx, callee) {
                    (self.check_name(fcx, &path, path_span, naming), path)
                } else if let Some(receiver) = self.static_receiver(fcx, obj) {
                    let item = match receiver {
                        Ok(receiver) => self.static_member(fcx, receiver, field, *at, None, naming),
                        Err(_) => HirExpr::poison(*at),
                    };
                    (item, field.clone())
                } else {
                    // `value.f[T]`: a field, or a method, which is no value.
                    let base = self.check_expr(fcx, obj, None);
                    if base.ty.is_error() || self.no_bound_method(&base, field, *at).is_err() {
                        return HirExpr::poison(span);
                    }
                    let shadowed = self.shadowed_alias(fcx, &base);
                    let item = self.field_access(fcx, base, field, *at, None, false, shadowed);
                    (item, field.clone())
                }
            }
            _ => {
                let _ = self.check_expr(fcx, callee, None);
                self.diags.emit(
                    Diagnostic::error(
                        codes::E044,
                        "generic arguments without a call need a generic function's name",
                    )
                    .label(span, true, "not a function's name")
                    .help("a function value has no generic arguments: call it without them"),
                );
                return HirExpr::poison(span);
            }
        };
        match item.kind {
            HirExprKind::FuncRef(_) => HirExpr { span, ..item },
            // Checking the name reported it.
            HirExprKind::Poison => HirExpr::poison(span),
            _ => {
                if !item.ty.is_error() {
                    self.generic_arity(span, &name, 0, generic_args.len());
                }
                HirExpr::poison(span)
            }
        }
    }

    /// An item named under `ref`: a global or a function has an address.
    fn addressable_item(&mut self, item: HirExpr, name: &str) -> Result<HirExpr, ErrorGuaranteed> {
        match item.kind {
            HirExprKind::Global(_) | HirExprKind::FuncRef(_) => Ok(item),
            // `check_name` reported why the name is no value.
            HirExprKind::Poison => Err(self.diags.already_reported()),
            _ => Err(self.diags.emit(
                Diagnostic::error(codes::E086, format!("cannot take `ref` of `{name}`")).label(
                    item.span,
                    true,
                    "only variables, globals, fields and functions have addresses",
                ),
            )),
        }
    }

    /// `E086` for `ref value.method`: there are no bound methods, so a
    /// method's address is taken from its type, `ref Type.method`.
    fn no_bound_method(
        &mut self,
        base: &HirExpr,
        field: &str,
        span: Span,
    ) -> Result<(), ErrorGuaranteed> {
        let ty = self.auto_deref(base.clone()).ty;
        if ty.is_ref {
            return Ok(());
        }
        let Some((owner, _)) = self.type_parts(ty.id) else {
            return Ok(());
        };
        let is_field = self
            .fields_of(ty.id)
            .is_some_and(|fields| fields.iter().any(|(name, _)| name == field));
        let is_function = self
            .res
            .member(owner, field)
            .is_some_and(|member| matches!(self.res.def(member).kind, DefKind::Func(_)));
        if is_field || !is_function {
            return Ok(());
        }
        let shown = self.show_id(ty.id);
        Err(self.diags.emit(
            Diagnostic::error(
                codes::E086,
                format!("cannot take `ref` of method `{field}` of a value"),
            )
            .label(span, true, "a function value holds no receiver")
            .help(format!(
                "there are no bound methods: `ref {shown}.{field}` is the method, taking the receiver as its first parameter"
            )),
        ))
    }

    /// `operand as T`: one `@conversion` or `@cast` (or a literal pinned to
    /// `T`). A cast
    /// between `ref unknown` and any `ref T` (a function reference too) is
    /// a pure retype; any other cast between two `ref` types is `E010`.
    fn check_cast(
        &mut self,
        fcx: &mut FnCx,
        operand: &Expr,
        target_ty: &AstType,
        keyword: Span,
    ) -> HirExpr {
        let target = self.resolve_type(target_ty);
        let span = operand.span();
        if target.is_error() {
            let _ = self.check_expr(fcx, operand, Some(TypeId::ERROR));
            return HirExpr::poison(span);
        }
        if target.is_ref {
            let value = self.check_expr(fcx, operand, None);
            if value.ty.is_error() {
                return value;
            }
            let unknown = Builtin::Unknown.id();
            if value.ty.is_ref
                && (value.ty.id == unknown || target.id == unknown || value.ty.id == target.id)
            {
                // A readonly reference is never cast to a `ref` of its own
                // type; through `ref unknown` is the explicit way out
                // (refs are sharp).
                if value.ty.is_readonly && value.ty.id == target.id {
                    self.readonly_into_ref(&value, target_ty.span);
                    return HirExpr::poison(span);
                }
                return HirExpr::new(target, span, HirExprKind::Retype(Box::new(value)));
            }
            if value.ty.is_ref && self.types.is_func(value.ty.id) && self.types.is_func(target.id) {
                let (from, to) = (self.show(value.ty), self.show(target));
                self.emit_involving(
                    Diagnostic::error(
                        codes::E010,
                        format!("cannot cast `{from}` to `{to}`"),
                    )
                    .label(span, true, format!("a `{from}`"))
                    .label(target_ty.span, false, "a different function type")
                    .help("a function reference casts only to and from `ref unknown`; a cast through it is sound only when every slot has the same representation"),
                    &[value.ty.id, target.id],
                );
                return HirExpr::poison(span);
            }
            let mut diagnostic = self.mismatch_diagnostic(target, value.ty, target_ty.span, span);
            let fits = target.id == unknown || value.ty.id == target.id;
            if fits && !value.ty.is_ref && value.is_place() {
                // A `ref` variable reads as what it points to: `ref r` is
                // the reference to cast.
                let help = "write `ref` to cast a reference to it";
                diagnostic = if value.ty.id == target.id {
                    readonly::write_ref(diagnostic, &value, false, help)
                } else {
                    // `ref unknown` takes any place, so the type says nothing.
                    let at = value.span;
                    let before = Span::new(at.lo.0, at.lo.0, at.file);
                    diagnostic.offer(before, "ref ", help)
                };
            }
            self.emit_mismatch(diagnostic, target, value.ty);
            return HirExpr::poison(span);
        }
        let value = self.check_expr(fcx, operand, Some(target.id));
        if value.ty.is_error() {
            return value;
        }
        if value.ty.is_ref {
            self.mismatch(target, value.ty, target_ty.span, span);
            return HirExpr::poison(span);
        }
        // A method call can replace `as T` only after a postfix operand.
        let replaceable = matches!(
            operand,
            Expr::Ident(..) | Expr::Call { .. } | Expr::Member { .. }
        )
        .then(|| Span::new(span.hi.0, target_ty.span.hi.0, span.file));
        let cast = Cast {
            keyword,
            replaceable,
        };
        self.coerce_or_fix(value, target, target_ty.span, Some(cast))
    }

    // ---- operators --------------------------------------------------------

    fn check_binop(
        &mut self,
        fcx: &mut FnCx,
        lhs: &Expr,
        op: BinOp,
        rhs: &Expr,
        span: Span,
        expected: Option<TypeId>,
    ) -> HirExpr {
        match op {
            BinOp::And | BinOp::Or => {
                let bits = self.check_logic(fcx, lhs, op == BinOp::And, rhs, span).0;
                return self.condition_value(bits, expected);
            }
            BinOp::EqEq => {
                let equal = self.check_equality(fcx, lhs, rhs, span, "==");
                let built_in = matches!(equal.kind, HirExprKind::Eq(..) | HirExprKind::PartsEq(..));
                return if built_in {
                    self.condition_value(equal, expected)
                } else {
                    equal
                };
            }
            BinOp::NotEq => {
                let eq = self.check_equality(fcx, lhs, rhs, span, "!=");
                // An `@eql` hook's out (a `Bool`) is a condition here.
                let eq = self.cond_of(eq, "!=");
                if eq.ty.is_error() {
                    return eq;
                }
                let bits =
                    HirExpr::new(Builtin::Bit8.value(), span, HirExprKind::Not(Box::new(eq)));
                return self.condition_value(bits, expected);
            }
            _ => {}
        }
        if let Some(folded) = self.fold_binop(lhs, op, rhs, span, expected) {
            return folded;
        }
        let (left, right) = self.check_sides(fcx, lhs, rhs);
        if left.ty.is_error() || right.ty.is_error() {
            return HirExpr::poison(span);
        }
        let (left, right) = (self.auto_deref(left), self.auto_deref(right));
        let (left, right) = self.fit_literals(fcx, hook_name(op), [lhs, rhs], [left, right]);
        self.operator_call(op, left, right, span, None)
    }

    /// The checked `sides` of an operator, one that is a literal taking the
    /// type `hook` wants beside the other ([`Self::fit_literal`]).
    fn fit_literals(
        &mut self,
        fcx: &mut FnCx,
        hook: &str,
        sides: [&Expr; 2],
        [mut left, mut right]: [HirExpr; 2],
    ) -> (HirExpr, HirExpr) {
        match sides.map(is_literal) {
            [false, true] => right = self.fit_literal(fcx, hook, &left, sides[1], right, 1),
            [true, false] => left = self.fit_literal(fcx, hook, &right, sides[0], left, 0),
            _ => {}
        }
        (left, right)
    }

    /// `left op right` through the operator's hook ([`Self::operator_hook`];
    /// `E043` at `span` when there is none). `compound` is the
    /// compound assignment's operator span, which the error labels instead.
    pub(crate) fn operator_call(
        &mut self,
        op: BinOp,
        left: HirExpr,
        right: HirExpr,
        span: Span,
        compound: Option<Span>,
    ) -> HirExpr {
        let hook = hook_name(op);
        match self.operator_hook(hook, [left, right], span) {
            Ok(call) => call,
            Err([left, right]) => self.no_operator_hook(op, &left, &right, span, compound),
        }
    }

    /// The types, by their names, of one field holding a `ty` by value that
    /// have a `hook` taking two of them: what to use for an operator a raw
    /// type lacks. Found by shape, so any library's numbers count; at most
    /// three, in name order.
    fn wrappers_with(&self, hook: &str, ty: TypeId) -> Vec<String> {
        let mut found: Vec<String> = self
            .overloads(hook)
            .iter()
            .filter_map(|overload| {
                let [left, right] = overload.sig.params.as_slice() else {
                    return None;
                };
                if left.id != right.id {
                    return None;
                }
                let fields = self.fields_of(left.id)?;
                let [(_, field)] = fields.as_slice() else {
                    return None;
                };
                (field.id == ty && !field.is_ref).then(|| self.show_id(left.id))
            })
            .collect();
        found.sort();
        found.dedup();
        found.truncate(3);
        found
    }

    /// The call of the operator hook `hook` on `operands`, found by their
    /// exact types: each parameter takes its operand by value, or by `ref`,
    /// which borrows it as a method borrows its receiver. The operands come
    /// back when no overload takes them.
    pub(crate) fn operator_hook<const N: usize>(
        &mut self,
        hook: &str,
        operands: [HirExpr; N],
        span: Span,
    ) -> Result<HirExpr, [HirExpr; N]> {
        let types = operands.each_ref().map(|operand| operand.ty);
        let found = self.find_hook(hook, types[0].id, span, |sig| {
            sig.returns.len() == 1
                && sig.params.len() == types.len()
                && sig
                    .params
                    .iter()
                    .zip(&types)
                    .all(|(param, ty)| param.id == ty.id && (param.is_ref || !ty.is_ref))
        });
        let Some((callee, sig)) = found else {
            return Err(operands);
        };
        let args: Vec<HirExpr> = sig
            .params
            .iter()
            .zip(operands)
            .map(|(param, operand)| operand_arg(*param, operand))
            .collect();
        // A `ref` operand may be changed: a readonly one needs a hook that
        // declares it `readonly` (hooks opt in).
        let changed = sig
            .params
            .iter()
            .zip(&args)
            .find(|(param, arg)| param.is_ref && !param.is_readonly && arg.ty.is_readonly);
        if let Some((_, operand)) = changed {
            self.readonly_operand(operand, hook, "operand", span);
            return Ok(HirExpr::poison(span));
        }
        Ok(HirExpr::new(
            sig.returns[0],
            span,
            HirExprKind::Call {
                callee,
                args,
                rest: Vec::new(),
            },
        ))
    }

    /// `E043` for `left op right` with no hook that takes them.
    fn no_operator_hook(
        &mut self,
        op: BinOp,
        left: &HirExpr,
        right: &HirExpr,
        span: Span,
        compound: Option<Span>,
    ) -> HirExpr {
        let hook = hook_name(op);
        let mut diagnostic = Diagnostic::error(
            codes::E043,
            format!(
                "no {hook} for ({}, {})",
                self.show_id(left.ty.id),
                self.show_id(right.ty.id)
            ),
        )
        .label(compound.unwrap_or(span), true, "no exact operator overload");
        if compound.is_some() {
            let symbol = op_symbol(op);
            diagnostic = diagnostic.note(format!("`x {symbol}= e` is `x = x {symbol} e`"));
        }
        if left.ty == right.ty && !left.ty.is_ref {
            let wrappers = self.wrappers_with(hook, left.ty.id);
            if let Some(help) = raw_operator_help(hook, left.ty.id, &wrappers) {
                diagnostic = diagnostic.help(help);
            }
        }
        self.emit_requirement(
            diagnostic,
            Requirement::Mismatch {
                expected_ref: false,
            },
            &[left.ty.id, right.ty.id],
        );
        HirExpr::poison(span)
    }

    /// `-operand` (`@negate(operand)`): the `@negate` hook of the operand's
    /// type, as [`Self::operator_hook`] finds it (`E043` when none).
    pub(crate) fn negate_call(&mut self, operand: HirExpr, span: Span) -> HirExpr {
        let operand = self.auto_deref(operand);
        match self.operator_hook(NEGATE_HOOK, [operand], span) {
            Ok(call) => call,
            Err([operand]) => {
                let id = operand.ty.id;
                let ty = self.show_id(id);
                let diagnostic = Diagnostic::error(codes::E043, format!("no @negate for {ty}"))
                    .label(span, true, "no exact operator overload")
                    .help(format!(
                        "`-` needs a `@negate: function (value: {ty}) {ty}` hook"
                    ));
                self.emit_requirement(
                    diagnostic,
                    Requirement::Mismatch {
                        expected_ref: false,
                    },
                    &[id],
                );
                HirExpr::poison(span)
            }
        }
    }

    /// `lhs == rhs` (or `!=`, named by `what`): the `@eql` hook of the
    /// exact operand types, else two values of one type part by part
    /// ([`Self::equality_of_parts`]).
    fn check_equality(
        &mut self,
        fcx: &mut FnCx,
        lhs: &Expr,
        rhs: &Expr,
        span: Span,
        what: &str,
    ) -> HirExpr {
        let (left, right) = self.check_sides(fcx, lhs, rhs);
        if left.ty.is_error() || right.ty.is_error() {
            return HirExpr::poison(span);
        }
        let (left, right) = (self.auto_deref(left), self.auto_deref(right));
        let (left, right) = self.fit_literals(fcx, EQL_HOOK, [lhs, rhs], [left, right]);
        self.equality_call(left, right, span, what)
    }

    /// `literal`, operand `at` of an operator with `value`, already checked
    /// as `checked`. When no overload of `hook` takes it as that and exactly
    /// one takes the value with another type the literal can be, it is that
    /// type: `version == 2` with an `@eql` of a `Version` and an `Int`, or
    /// `position * 2.0` with a `@mul` of a `Position` and a `Float32`.
    pub(crate) fn fit_literal(
        &mut self,
        fcx: &mut FnCx,
        hook: &str,
        value: &HirExpr,
        literal: &Expr,
        checked: HirExpr,
        at: usize,
    ) -> HirExpr {
        let id = value.ty.id;
        if checked.ty.is_error() || checked.ty.id == id {
            return checked;
        }
        let others: Vec<TypeId> = self
            .decls
            .hooks
            .taking(hook, 1 - at, id)
            .filter(|hook| hook.sig.params.len() == 2)
            .map(|hook| hook.sig.params[at].id)
            .collect();
        if others.contains(&checked.ty.id) {
            return checked;
        }
        let mut fitting = others
            .into_iter()
            .filter(|other| *other != id && self.takes_literal(*other, literal));
        let (Some(other), None) = (fitting.next(), fitting.next()) else {
            return checked;
        };
        let literal = self.check_expr(fcx, literal, Some(other));
        self.coerce(literal, TypeRef::value(other), checked.span)
    }

    /// Whether a `ty` can be set from `literal`.
    fn takes_literal(&self, ty: TypeId, literal: &Expr) -> bool {
        match literal {
            Expr::Number(text, _) => {
                let float = crate::literals::is_float_literal(text);
                (if float {
                    self.is_float(ty)
                } else {
                    self.is_bit(ty)
                }) || self.conversion_source(ty, float).is_some()
            }
            Expr::Call { args, .. } => args.iter().all(|arg| self.takes_literal(ty, arg)),
            Expr::Char(..) => self.is_bit(ty) || self.converts(Builtin::Bit32.id(), ty),
            Expr::Str(..) => {
                let text = Builtin::ByteBuffer.id();
                ty == text || self.converts(text, ty)
            }
            _ => false,
        }
    }

    /// Whether a `@conversion` makes a `to` from a `from`.
    pub(crate) fn converts(&self, from: TypeId, to: TypeId) -> bool {
        let mut hooks = self.decls.hooks.taking(CONVERSION_HOOK, 0, from);
        hooks.any(|hook| {
            hook.sig.params.len() == 1
                && matches!(hook.sig.returns.as_slice(), [out] if out.id == to)
        })
    }

    /// [`Self::check_equality`] of two checked operands.
    pub(crate) fn equality_call(
        &mut self,
        left: HirExpr,
        right: HirExpr,
        span: Span,
        what: &str,
    ) -> HirExpr {
        match self.operator_hook(EQL_HOOK, [left, right], span) {
            Ok(call) => call,
            Err([left, right]) => self.equality_of_parts(left, right, span, what),
        }
    }

    /// `left == right` as bits (`==` with no `@eql` hook in the type, and
    /// `@mem_eql`, named by `what`): both sides need one type.
    pub(crate) fn bit_equality(
        &mut self,
        left: HirExpr,
        right: HirExpr,
        span: Span,
        what: &str,
    ) -> HirExpr {
        if left.ty.id != right.ty.id {
            let (l, r) = (self.show_id(left.ty.id), self.show_id(right.ty.id));
            let mut diagnostic = Diagnostic::error(
                codes::E010,
                format!("mismatched types: `{what}` needs identical types, found {l} and {r}"),
            )
            .label(left.span, false, format!("left side `{l}` here"))
            .label(right.span, true, format!("right side `{r}` here"));
            if what != "@mem_eql" {
                diagnostic = diagnostic.help(format!(
                    "to compare them, define `@eql: function (lhs: {l}, rhs: {r}) @bit8`"
                ));
            }
            self.diags.emit(diagnostic);
            return HirExpr::poison(span);
        }
        HirExpr::new(
            Builtin::Bit8.value(),
            span,
            HirExprKind::Eq(Box::new(left), Box::new(right)),
        )
    }

    /// Checks both operands once: non-literal sides first, so a literal side
    /// takes the other side's type (an error type too, so a side that
    /// failed leaves the literal silent).
    pub(crate) fn check_sides(
        &mut self,
        fcx: &mut FnCx,
        lhs: &Expr,
        rhs: &Expr,
    ) -> (HirExpr, HirExpr) {
        let (left_lit, right_lit) = (needs_context(lhs), needs_context(rhs));
        // Beside another literal `-1` keeps a type of its own, which the
        // other one takes.
        let left_lit = left_lit || (!right_lit && is_negative_literal(lhs));
        let right_lit = right_lit || (!left_lit && is_negative_literal(rhs));
        if left_lit && right_lit {
            let left = self.check_expr(fcx, lhs, None);
            let right = self.check_expr(fcx, rhs, None);
            return (left, right);
        }
        let left = (!left_lit).then(|| self.check_expr(fcx, lhs, None));
        let right = (!right_lit).then(|| self.check_expr(fcx, rhs, None));
        let anchor = |side: &Option<HirExpr>| side.as_ref().map(|e| e.ty.id);
        let left = if let Some(left) = left {
            left
        } else {
            let want = anchor(&right);
            self.check_expr(fcx, lhs, want)
        };
        let right = if let Some(right) = right {
            right
        } else {
            self.check_expr(fcx, rhs, Some(left.ty.id))
        };
        // A condition beside a `@bit8` is its own (`not x == 0x0`).
        let bit8 = Builtin::Bit8.value();
        match (left.ty == bit8, right.ty == bit8) {
            (true, false) => (left, self.condition_bits(right)),
            (false, true) => (self.condition_bits(left), right),
            _ => (left, right),
        }
    }

    // ---- value control flow -------------------------------------------------

    /// `if cond [-> captures] then x else [-> captures =>] y`: each side in
    /// a scope that first binds its captures, when `cond` is a call that
    /// can fail.
    fn check_if_value(
        &mut self,
        fcx: &mut FnCx,
        value: &Expr,
        expected: Option<TypeId>,
    ) -> HirExpr {
        let Expr::IfValue {
            cond,
            captures,
            then,
            else_captures,
            els,
            span,
        } = value
        else {
            lilac_error::bug!(value.span(), "not an `if` value");
        };
        let span = *span;
        let first_capture = captures.first().or(else_captures.first());
        let mut head = Vec::new();
        let (cond, facts, successes, failures) = match self.check_head(fcx, cond, first_capture) {
            Head::Cond(cond, facts) => (cond, facts, Vec::new(), Vec::new()),
            Head::Fails(call) => {
                let (flag, successes, failures) =
                    self.split_outs(fcx, &call, captures, else_captures, &mut head);
                (flag, Facts::default(), successes, failures)
            }
        };
        if !self.only_declarations(&head) {
            return HirExpr::poison(span);
        }
        let mark = self.assume(fcx, &facts.when_true);
        fcx.open(then.span());
        let then_binds = self.bind_captures(fcx, captures, &successes);
        let then = self.check_expr(fcx, then, expected);
        fcx.close();
        self.unassume(fcx, mark);
        // A `then` that failed leaves the error type: the `else` stays silent.
        let els_expected = expected.or(Some(self.types.read_type(then.ty).id));
        let mark = self.assume(fcx, &facts.when_false);
        fcx.open(els.span());
        let els_binds = self.bind_captures(fcx, else_captures, &failures);
        let els = self.check_expr(fcx, els, els_expected);
        fcx.close();
        self.unassume(fcx, mark);
        let result = match expected {
            Some(want) => self.types.value_type(want),
            None if !then.ty.is_error() => self.types.read_type(then.ty),
            None if !els.ty.is_error() => self.types.read_type(els.ty),
            None => return HirExpr::poison(span),
        };
        if expected.is_none()
            && !then.ty.is_error()
            && !els.ty.is_error()
            && then.ty.id != els.ty.id
        {
            self.diags.emit(
                Diagnostic::error(
                    codes::E010,
                    format!(
                        "mismatched types: `if` branches produce {} and {}",
                        self.show_id(then.ty.id),
                        self.show_id(els.ty.id)
                    ),
                )
                .label(span, true, "branches disagree here"),
            );
            return HirExpr::poison(span);
        }
        let then = bound(then_binds, self.coerce(then, result, span));
        let els = bound(els_binds, self.coerce(els, result, span));
        let choice = HirExpr::new(
            result,
            span,
            HirExprKind::If {
                cond: Box::new(cond),
                then: Box::new(then),
                els: Box::new(els),
            },
        );
        bound(head, choice)
    }

    /// `E095` for a `match` value with no `else` whose arms leave variants
    /// out (`None`: what it matches has none).
    fn check_no_else(&mut self, scrutinee: &HirExpr, missing: Option<Vec<String>>) {
        let label = match missing {
            Some(missing) if missing.is_empty() => return,
            Some(missing) => {
                let names: Vec<String> = missing.iter().map(|name| format!("`.{name}`")).collect();
                let verb = if names.len() == 1 { "has" } else { "have" };
                format!("{} {verb} no arm", names.join(", "))
            }
            None => format!("a `{}` has no variants", self.show_id(scrutinee.ty.id)),
        };
        self.emit_involving(
            Diagnostic::error(
                codes::E095,
                "a `match` value needs an `else`, or an arm for every variant",
            )
            .label(scrutinee.span, true, label)
            .help("write `match … { … } else value`"),
            &[scrutinee.ty.id],
        );
    }

    fn check_match_value(
        &mut self,
        fcx: &mut FnCx,
        scrutinee: &Expr,
        arms: &[MatchArm],
        els: Option<&Expr>,
        span: Span,
        expected: Option<TypeId>,
    ) -> HirExpr {
        let errors = self.diags.errors();
        let scrutinee = self.check_scrutinee(fcx, scrutinee);
        let mut patterns_hold = self.diags.errors() == errors;
        let mut checked = Vec::with_capacity(arms.len());
        let mut first: Option<TypeRef> = None;
        let mut failed = false;
        for arm in arms {
            fcx.open(arm.span);
            let errors = self.diags.errors();
            let (pattern, capture, by_ref) = self.check_pattern(fcx, arm, arms, &scrutinee);
            patterns_hold &= self.diags.errors() == errors;
            let value = match &arm.body {
                MatchArmBody::Inline(stmt) => {
                    if let Stmt::ExprStmt(value) = stmt.as_ref() {
                        self.check_expr(fcx, value, expected.or(first.map(|t| t.id)))
                    } else {
                        self.diags.emit(
                            Diagnostic::error(codes::E022, "match arm does not produce a value")
                                .label(arm.span, true, "no value here"),
                        );
                        failed = true;
                        HirExpr::poison(arm.span)
                    }
                }
                MatchArmBody::Block(_) => {
                    self.diags.emit(
                        Diagnostic::error(codes::E022, "match arm block cannot produce a value")
                            .label(arm.span, true, "no value here"),
                    );
                    failed = true;
                    HirExpr::poison(arm.span)
                }
            };
            fcx.close();
            if first.is_none() && !value.ty.is_error() {
                first = Some(self.types.read_type(value.ty));
            }
            checked.push((pattern, capture, by_ref, value, arm.span));
        }
        let els = els.map(|els| self.check_expr(fcx, els, expected.or(first.map(|t| t.id))));
        if els.is_none() && patterns_hold && !scrutinee.ty.is_error() {
            let patterns = checked.iter().map(|(pattern, ..)| pattern);
            let missing = self.missing_variants(scrutinee.ty.id, patterns);
            self.check_no_else(&scrutinee, missing);
        }
        let els_ty = els.as_ref().map_or(TypeRef::ERROR, |els| els.ty);
        let result = match (expected, first) {
            (Some(want), _) => self.types.value_type(want),
            (None, Some(first)) => first,
            (None, None) if !els_ty.is_error() => self.types.read_type(els_ty),
            _ => return HirExpr::poison(span),
        };
        if expected.is_none() && !failed {
            let disagree = checked
                .iter()
                .map(|(_, _, _, value, _)| value.ty)
                .chain(std::iter::once(els_ty))
                .any(|ty| !ty.is_error() && ty.id != result.id);
            if disagree {
                self.diags.emit(
                    Diagnostic::error(codes::E010, "match arms produce different types").label(
                        span,
                        true,
                        "arms disagree here",
                    ),
                );
                return HirExpr::poison(span);
            }
        }
        let arms = checked
            .into_iter()
            .map(|(pattern, capture, by_ref, value, arm_span)| HirValueArm {
                pattern,
                capture,
                value: self.coerce(value, result, arm_span),
                moves: false,
                by_ref,
                drops: Vec::new(),
            })
            .collect();
        let els = match els {
            Some(els) => self.coerce(els, result, span),
            None => trap(result, span),
        };
        HirExpr::new(
            result,
            span,
            HirExprKind::Match {
                scrutinee: Box::new(scrutinee),
                arms,
                els: Box::new(els),
            },
        )
    }

    // ---- literals of composite types ---------------------------------------

    /// `Type { field = value, ... }` (arguments named or inferred).
    #[allow(clippy::too_many_lines)]
    fn check_struct_lit(
        &mut self,
        fcx: &mut FnCx,
        ty: &AstType,
        fields: &[StructField],
        span: Span,
        expected: Option<TypeId>,
    ) -> HirExpr {
        let plain = match &ty.shape {
            TypeShape::Named { name, args }
                if args.is_empty() && self.env.param(name).is_none() =>
            {
                Some(name.as_str())
            }
            _ => None,
        };
        let object = if let Some(name) = plain {
            let Ok(found) = self.lookup_item(name, ty.name_span) else {
                return self.struct_lit_failed(fcx, fields, span);
            };
            match found {
                // An alias names its type whole (a generic one with its
                // arguments), so there is nothing to infer.
                Some(def) if matches!(self.res.def(def).kind, DefKind::Alias(_)) => {
                    let tail = path_tail(ty.name_span, name);
                    self.record_use(tail, def);
                    self.record_semantic(tail, SemanticKind::UserType);
                    let target = self.plain_alias_type(def, name, ty.name_span);
                    if target.is_error() || self.ensure_type(target, span).is_err() {
                        return self.struct_lit_failed(fcx, fields, span);
                    }
                    target
                }
                Some(def) if self.res.def(def).is_type() => {
                    let tail = path_tail(ty.name_span, name);
                    self.record_use(tail, def);
                    self.record_semantic(tail, SemanticKind::UserType);
                    if self.res.def(def).generic_params.is_empty() {
                        let object = self.type_of_def(def, Vec::new());
                        if self.ensure_type(object, span).is_err() {
                            return self.struct_lit_failed(fcx, fields, span);
                        }
                        object
                    } else {
                        let inferred = expected.filter(|id| {
                            matches!(self.types.kind(*id), TypeKind::Instance { base, .. } if *base == def)
                        });
                        let Some(id) = inferred else {
                            // An expected type that failed reported it.
                            if expected != Some(TypeId::ERROR) {
                                self.diags.emit(
                                    Diagnostic::error(
                                        codes::E023,
                                        format!("cannot infer generic arguments for `{name}`"),
                                    )
                                    .label(
                                        span,
                                        true,
                                        format!(
                                            "write `{name}[...] {{ ... }}` or annotate the binding"
                                        ),
                                    ),
                                );
                            }
                            return self.struct_lit_failed(fcx, fields, span);
                        };
                        TypeRef::value(id)
                    }
                }
                _ => {
                    let diagnostic = Diagnostic::error(
                        codes::E023,
                        format!("unknown type `{name}`"),
                    )
                    .label(ty.span, true, "no such type in scope");
                    let diagnostic = self.suggest_type(diagnostic, name, ty.name_span);
                    self.diags.emit(diagnostic);
                    return self.struct_lit_failed(fcx, fields, span);
                }
            }
        } else {
            let resolved = self.resolve_type(ty);
            if resolved.is_error() {
                return self.struct_lit_failed(fcx, fields, span);
            }
            resolved.deref()
        };
        if matches!(self.types.kind(object.id), TypeKind::Array { .. }) {
            return self.array_literal(object, fields, span);
        }
        if self.is_vector(object.id) {
            return self.vector_literal(object, fields, span);
        }
        let display = self.show_id(object.id);
        if self.is_union(object.id) {
            self.diags.emit(
                Diagnostic::error(
                    codes::E088,
                    format!("`{display}` is a `tagless either`, not a structure"),
                )
                .label(span, true, "built with `{ ... }`")
                .help(format!(
                    "build one payload instead: `{display}.name(value)`"
                )),
            );
            return self.struct_lit_failed(fcx, fields, span);
        }
        let Some(layout) = self.fields_of(object.id) else {
            self.diags.emit(
                Diagnostic::error(codes::E092, format!("`{display}` is not a structure")).label(
                    span,
                    true,
                    "only structures construct with `{ ... }`",
                ),
            );
            return self.struct_lit_failed(fcx, fields, span);
        };
        let owner = self.type_parts(object.id).map(|(def, _)| def);
        let mut values: Vec<Option<HirExpr>> = vec![None; layout.len()];
        let mut seen = HashSet::default();
        let mut failed = false;
        for (place, field) in fields.iter().enumerate() {
            if !seen.insert(field.name.as_str()) {
                self.diags.emit(
                    Diagnostic::error(
                        codes::E020,
                        format!("duplicate field `{}` in structure literal", field.name),
                    )
                    .label(field.span, true, "redefined here"),
                );
                failed = true;
                continue;
            }
            // Most literals write their fields in order, and a table has
            // thousands.
            let in_order = layout
                .get(place)
                .is_some_and(|(name, _)| *name == field.name);
            let index = if in_order {
                Some(place)
            } else {
                layout.iter().position(|(name, _)| *name == field.name)
            };
            let Some(index) = index else {
                let is_member = owner
                    .and_then(|owner| self.res.member(owner, &field.name))
                    .is_some();
                let (code, msg) = if is_member {
                    (
                        codes::E022,
                        format!("`{}` is not a field of `{display}`", field.name),
                    )
                } else {
                    (
                        codes::E021,
                        format!("no field `{}` on `{display}`", field.name),
                    )
                };
                let mut diagnostic = Diagnostic::error(code, msg).label(
                    field.span,
                    true,
                    "only fields initialize here",
                );
                if !is_member {
                    let at = leading_field(field);
                    let renamed = owner
                        .and_then(|def| self.renamed_member(&diagnostic, def, &field.name, at));
                    diagnostic = renamed.unwrap_or_else(|| {
                        let fields = layout.iter().map(|(name, _)| name.as_str());
                        crate::suggest::suggest(diagnostic, &field.name, at, fields)
                    });
                }
                self.diags.emit(diagnostic);
                failed = true;
                continue;
            };
            if let Some(owner) = owner {
                if let Some(member) = self.res.member(owner, &field.name) {
                    if self.private_denied(member, owner, field.span) {
                        failed = true;
                        continue;
                    }
                    self.record_use(leading_field(field), member);
                }
            }
            let want = layout[index].1;
            let value = self.check_expr(fcx, &field.value, Some(want.id));
            // A scoped structure's `readonly` field takes a reference or a
            // place; a `ref` one never takes a readonly reference.
            let value = self.hold(value, want, field.span, Slot::Field);
            failed |= value.ty.is_error();
            values[index] = Some(value);
        }
        let mut missing: Vec<&str> = layout
            .iter()
            .zip(&values)
            .filter(|(_, value)| value.is_none())
            .map(|((name, _), _)| name.as_str())
            .filter(|name| !seen.contains(*name))
            .collect();
        missing.sort_unstable();
        if let Some(first) = missing.first() {
            let missing = Diagnostic::error(
                codes::E022,
                format!("structure literal missing field `{first}` of `{display}`"),
            )
            .label(span, true, "add the missing field");
            let listed = fields.is_empty() && owner.is_some_and(|def| self.maker_of(def).is_some());
            self.diags.emit(if listed {
                Diagnostic::error(codes::E022, "there are no values between the braces")
                    .label(span, true, "list at least one")
                    .help(format!(
                        "make an empty `{display}` with one of its functions"
                    ))
            } else {
                missing
            });
            failed = true;
        }
        if failed {
            return HirExpr::poison(span);
        }
        HirExpr::new(
            object,
            span,
            HirExprKind::Struct(
                values
                    .into_iter()
                    .map(|value| value.unwrap_or_else(|| HirExpr::poison(span)))
                    .collect(),
            ),
        )
    }

    /// A structure literal whose type failed (reported): still checks each
    /// field's value, against the error type so a tag or literal does not
    /// ask for one, so errors inside the values are reported too.
    fn struct_lit_failed(&mut self, fcx: &mut FnCx, fields: &[StructField], span: Span) -> HirExpr {
        for field in fields {
            let _ = self.check_expr(fcx, &field.value, Some(TypeId::ERROR));
        }
        HirExpr::poison(span)
    }

    // ---- module constants ---------------------------------------------------

    /// A use of constant `def`: its value is inlined where it is used.
    pub(crate) fn const_value(&mut self, def: DefId, span: Span) -> HirExpr {
        self.use_builtin_const(def);
        if self.waits_for_use(def) && !self.out.consts.contains_key(&def) {
            self.work.constants.push(def);
        }
        let ty = self.const_type(def);
        HirExpr::new(ty, span, HirExprKind::Const(def))
    }

    /// Where a constant or global is checked: its file, and for a member
    /// constant its type, whose private members it reaches. A type's
    /// generic parameters are not in scope: one constant serves every
    /// instance.
    fn const_env(&self, def: DefId) -> Env {
        Env {
            file: Some(self.res.def(def).file),
            owner: self.res.def(def).parent,
            ..Env::default()
        }
    }

    /// Whether `def` is a `thread_local` global.
    pub(crate) fn is_thread_local(&self, def: DefId) -> bool {
        matches!(
            self.res.def(def).kind,
            DefKind::Global {
                thread_local: true,
                ..
            }
        )
    }

    /// The declared type of a constant or global.
    pub(crate) fn const_type(&mut self, def: DefId) -> TypeRef {
        if let Some(ty) = self.decls.const_types.get(&def) {
            return *ty;
        }
        let (DefKind::Const { ty, .. } | DefKind::Global { ty, .. }) = &self.res.def(def).kind
        else {
            return TypeRef::ERROR;
        };
        // Its type has a length that is worked out from it, which says so.
        if self.lengths.stating.contains(&def) {
            self.lengths.circle = Some(def);
            return TypeRef::ERROR;
        }
        let ty = ty.clone();
        let env = self.const_env(def);
        self.lengths.stating.push(def);
        let (mut resolved, written) = self.with_env(env, |c| c.resolve_written(&ty));
        self.lengths.stating.pop();
        if matches!(self.res.def(def).kind, DefKind::Global { .. }) {
            let name = self.res.def(def).name.clone();
            self.stored_ref(written, &ty, Holder::Global { name: &name });
        }
        let what = if matches!(self.res.def(def).kind, DefKind::Global { .. }) {
            "a global"
        } else {
            "a constant"
        };
        if self.scoped_place(written, ty.span, what).is_err() {
            resolved = TypeRef::ERROR;
        }
        self.decls.const_types.insert(def, resolved);
        resolved
    }

    /// Checks every constant's initializer, then rejects reference cycles.
    /// `@builtin` constants are checked on first use instead
    /// ([`Checker::use_builtin_const`]), and a library's may wait for one
    /// ([`Checker::waits_for_use`]).
    pub(crate) fn check_consts(&mut self) {
        for def in self.res.ids() {
            if matches!(self.res.def(def).kind, DefKind::Const { .. })
                && !self.is_builtin(def)
                && !self.waits_for_use(def)
                && !self.out.consts.contains_key(&def)
            {
                self.check_const(def);
            }
        }
        // Constants may still be met; `run` looks once none is left.
        if self.options.check_unused {
            self.check_constant_cycles();
        }
        for def in self.checked_ids() {
            if matches!(self.res.def(def).kind, DefKind::Global { .. }) {
                self.check_global(def);
            }
        }
    }

    /// `E022` for each checked constant whose value needs itself.
    pub(crate) fn check_constant_cycles(&mut self) {
        let mut done = HashSet::default();
        // In the program's order, so that a circle is always said at the same one.
        let consts = self.res.ids();
        let consts: Vec<DefId> = consts
            .filter(|def| self.out.consts.contains_key(def))
            .collect();
        for def in consts {
            self.const_cycle(def, &mut Vec::new(), &mut done);
        }
    }

    /// Checks one global's type and initializer into the output. Lowering
    /// requires the initializer to be constant.
    pub(crate) fn check_global(&mut self, def: DefId) {
        let DefKind::Global {
            value,
            thread_local,
            ..
        } = &self.res.def(def).kind
        else {
            return;
        };
        let (value, thread_local) = (value.clone(), *thread_local);
        let ty = self.const_type(def);
        let span = self.res.def(def).span;
        let env = self.const_env(def);
        if ty.is_error() {
            // The type reported it. The initializer is still checked, against
            // the error type, so errors inside it are reported too; the
            // global stays out of the output, as nothing can lower it.
            if let Some(value) = value {
                self.with_env(env, |c| {
                    let mut fcx = FnCx::new(Span::dummy());
                    let _ = c.check_expr(&mut fcx, &value, Some(TypeId::ERROR));
                });
            }
            return;
        }
        let value = value.map(|value| {
            self.with_env(env, |c| {
                let mut fcx = FnCx::new(Span::dummy());
                let hir = c.check_expr(&mut fcx, &value, Some(ty.id));
                c.coerce(hir, ty, value.span())
            })
        });
        self.out.globals.insert(
            def,
            lilac_hir::HirGlobal {
                ty,
                value,
                constant: None,
                thread_local,
                span,
            },
        );
    }

    /// Checks one constant's initializer into the output.
    fn check_const(&mut self, def: DefId) {
        let DefKind::Const { value, .. } = &self.res.def(def).kind else {
            return;
        };
        let value = value.clone();
        let ty = self.const_type(def);
        let env = self.const_env(def);
        self.lengths.checking.push(def);
        let locals = std::mem::take(&mut self.lengths.body_locals);
        let mut hir = self.with_env(env, |c| {
            let mut fcx = FnCx::new(Span::dummy());
            let hir = c.check_expr(&mut fcx, &value, Some(ty.id));
            let hir = c.coerce(hir, ty, value.span());
            if !fcx.locals.is_empty() {
                c.wait_for_constant(def, fcx, hir.span);
            }
            hir
        });
        // Nobody can go by a value whose type is unknown. What is wrong in it was said.
        if ty.is_error() {
            hir = HirExpr::poison(value.span());
        }
        self.lengths.body_locals = locals;
        self.lengths.checking.pop();
        self.out.consts.insert(def, hir);
    }

    /// Checks the constant `def` unless it is checked already.
    pub(crate) fn ensure_const(&mut self, def: DefId) {
        if matches!(self.res.def(def).kind, DefKind::Global { .. }) {
            if !self.out.globals.contains_key(&def) {
                self.check_global(def);
            }
        } else if !self.out.consts.contains_key(&def) {
            self.check_const(def);
        }
    }

    /// Checks a `@builtin` constant the first time code names it, so its
    /// type is laid out only in programs that use it. They never refer to
    /// each other, so this cannot recurse into itself.
    fn use_builtin_const(&mut self, def: DefId) {
        if self.is_builtin(def) && !self.out.consts.contains_key(&def) {
            self.check_const(def);
        }
    }

    /// Whether `def` is declared in the generated `@builtin` namespace.
    pub(crate) fn is_builtin(&self, def: DefId) -> bool {
        self.res
            .namespace_path(self.res.def(def).ns)
            .starts_with("@builtin")
    }

    fn const_cycle(&mut self, def: DefId, stack: &mut Vec<DefId>, done: &mut HashSet<DefId>) {
        if done.contains(&def) {
            return;
        }
        if stack.contains(&def) {
            let span = self
                .out
                .consts
                .get(&def)
                .map_or(Span::dummy(), |value| value.span);
            self.diags
                .emit(Diagnostic::error(codes::E022, "cyclic constant").label(
                    span,
                    true,
                    "constants cannot refer to themselves",
                ));
            done.insert(def);
            return;
        }
        let mut used = Vec::new();
        if let Some(value) = self.out.consts.get(&def) {
            value.walk(&mut |expr| {
                if let HirExprKind::Const(other) = expr.kind {
                    used.push(other);
                }
            });
        }
        stack.push(def);
        for other in used {
            self.const_cycle(other, stack, done);
        }
        stack.pop();
        done.insert(def);
    }
}

/// `operand` as an operator hook's `param`: a borrow of it for a `ref`
/// parameter (unless it is one already), else the value itself.
fn operand_arg(param: TypeRef, operand: HirExpr) -> HirExpr {
    if !param.is_ref {
        return operand;
    }
    if operand.ty.is_ref {
        return operand;
    }
    let HirExpr { ty, span, kind, .. } = operand;
    match kind {
        // `auto_deref` read it through a `ref`: pass that on.
        HirExprKind::Deref(inner) => *inner,
        kind => crate::readonly::borrow(HirExpr::new(ty, span, kind)),
    }
}

/// The hook a binary operator calls.
pub(crate) fn hook_name(op: BinOp) -> &'static str {
    let index = match op {
        BinOp::Add => 0,
        BinOp::Sub => 1,
        BinOp::Mul => 2,
        BinOp::Div => 3,
        BinOp::Mod => 4,
        BinOp::Lt => 5,
        BinOp::Gt => 6,
        BinOp::LtEq => 7,
        _ => 8,
    };
    BINARY_HOOKS[index]
}

/// The help for an operator on two raw numbers of one builtin type, which
/// have no operator hooks: the types that wrap it and have them
/// (`wrappers`), and the intrinsic that does the operation (`@i_add_32`).
fn raw_operator_help(hook: &str, ty: TypeId, wrappers: &[String]) -> Option<String> {
    let builtin = Builtin::ALL
        .into_iter()
        .find(|builtin| builtin.id() == ty)?;
    let (family, width) = match builtin {
        Builtin::Bit8 => ("i", "8"),
        Builtin::Bit16 => ("i", "16"),
        Builtin::Bit32 => ("i", "32"),
        Builtin::Bit64 => ("i", "64"),
        Builtin::BitNative => ("i", "native"),
        Builtin::FBit16 => ("f", "16"),
        Builtin::FBit32 => ("f", "32"),
        Builtin::FBit64 => ("f", "64"),
        Builtin::FBit128 => ("f", "128"),
        _ => return None,
    };
    let intrinsic = format!("@{family}_{}_{width}", hook.strip_prefix('@')?);
    Intrinsic::lookup(&intrinsic)?;
    let name = builtin.name();
    let quoted: Vec<String> = wrappers
        .iter()
        .map(|wrapper| format!("`{wrapper}`"))
        .collect();
    Some(match quoted.as_slice() {
        [] => format!("`{name}` has no operators; call `{intrinsic}`"),
        [one] => format!("`{name}` has no operators; use {one}, which wraps it, or call `{intrinsic}`"),
        [rest @ .., last] => format!(
            "`{name}` has no operators; use a type that wraps it, such as {} or {last}, or call `{intrinsic}`",
            rest.join(", ")
        ),
    })
}

/// Whether `expr` takes its type from the other side of a binary operator:
/// a number literal (or arithmetic over them) or a tag (`.None`,
/// `.Some(x)`).
fn needs_context(expr: &Expr) -> bool {
    match expr {
        Expr::Tag(..) => true,
        Expr::Call { callee, .. } => matches!(**callee, Expr::Tag(..)),
        _ => is_foldable_literal(expr),
    }
}

/// Whether `expr` takes its type from where it is used.
pub(crate) fn takes_expected_type(expr: &Expr) -> bool {
    needs_context(expr) || is_literal(expr)
}

/// Whether `expr` is one literal: a number (negative too), a character or
/// a string.
pub(crate) fn is_literal(expr: &Expr) -> bool {
    matches!(expr, Expr::Number(..) | Expr::Char(..) | Expr::Str(..)) || is_negative_literal(expr)
}

/// Whether `expr` is a number literal behind a `-` (`@negate(1)`).
fn is_negative_literal(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Call { callee, generic_args, args, .. }
            if generic_args.is_empty()
                && matches!(&**callee, Expr::Ident(name, _) if name == NEGATE_HOOK)
                && matches!(args.as_slice(), [Expr::Number(..)])
    )
}

/// The name token of a struct-literal field (fields begin at their name).
fn leading_field(field: &StructField) -> Span {
    crate::sigs::leading(field.span, &field.name)
}

/// How a compound assignment's operator is written (`+` for `+=`).
fn op_symbol(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        _ => "%",
    }
}

/// What an exhaustive `match` value is when no arm runs: the tag is no
/// variant's (zeroed memory, or C's), so it traps.
fn trap(ty: TypeRef, span: Span) -> HirExpr {
    let callee = HirCallee::Intrinsic(Intrinsic::Trap);
    let (args, rest) = (Vec::new(), Vec::new());
    HirExpr::new(ty, span, HirExprKind::Call { callee, args, rest })
}
