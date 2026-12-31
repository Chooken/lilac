//! Calls: one resolution path for every callee shape.
//!
//! `f(...)`, `Type.f(...)`, `value.f(...)`, `name: Type.f(...)`,
//! `@hook(...)`, `.Variant(...)` and intrinsics all end in either a call of a
//! [`FuncKey`] (generic arguments resolved, instance requested) or a value
//! (variant construction, folded literal, `@compile_error`).

use lilac_ast::{Expr, Type as AstType};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::intrinsics::{AtomicOp, Intrinsic, Slot};
use lilac_hir::{FuncKey, HirCallee, HirExpr, HirExprKind, MemberReceiver, SemanticKind};
use lilac_resolve::{DefId, DefKind};
use lilac_span::Span;
use lilac_ty::{Builtin, TypeId, TypeKind, TypeRef};

use crate::body::FnCx;
use crate::expr::{tail_span, Receiver};
use crate::literals::is_foldable_literal;
use crate::paths::shadowed_alias_note;
use crate::readonly::{self, borrow};
use crate::sigs::NEGATE_HOOK;
use crate::{Checker, Hook, Requirement};

/// A checked call.
pub(crate) enum Called {
    /// A call with its out-slot types.
    Call {
        /// Target.
        callee: HirCallee,
        /// Checked arguments.
        args: Vec<HirExpr>,
        /// Out-slot types (empty for `nothing`).
        outs: Vec<TypeRef>,
    },
    /// The call shape produced a plain value.
    Value(HirExpr),
}

impl Checker<'_> {
    /// `.Variant(payload)`: the expected enum's variant.
    #[allow(clippy::too_many_arguments)]
    fn tag_call(
        &mut self,
        fcx: &mut FnCx,
        name: &str,
        tag_span: Span,
        generic_args: &[AstType],
        args: &[Expr],
        span: Span,
        expected: Option<TypeId>,
    ) -> Result<Called, ErrorGuaranteed> {
        self.record_tag(tag_span, expected, None);
        if name.is_empty() {
            // The parser reported the `.` with no name.
            self.empty_names += 1;
            return Err(self.callee_failed(fcx, args, self.diags.already_reported()));
        }
        let Some(want) = expected else {
            let error =
                self.diags.emit(
                    Diagnostic::error(codes::E024, "tag construction needs an expected type")
                        .label(tag_span, true, "annotate the binding"),
                );
            return Err(self.callee_failed(fcx, args, error));
        };
        if want == TypeId::ERROR {
            // The expected type reported it.
            return Err(self.callee_failed(fcx, args, self.diags.already_reported()));
        }
        let tag = tail_span(tag_span, name);
        let assumed = fcx.assumption(want, name, Intrinsic::HasVariant);
        if assumed.is_none() && self.names_own_function(want, name) {
            return self.construct_call(fcx, name, tag_span, generic_args, args, span, expected);
        }
        if !generic_args.is_empty() {
            let error = self.generic_arity(span, name, 0, generic_args.len());
            return Err(self.callee_failed(fcx, args, error));
        }
        Ok(Called::Value(self.variant_value(
            want,
            name,
            Some((fcx, args)),
            span,
            tag,
            assumed.as_ref(),
        )))
    }

    /// Whether `.name(…)` where a `ty` is expected is a call of `ty`'s own
    /// function, not a variant. An either with neither is said to have no such
    /// variant.
    fn names_own_function(&self, ty: TypeId, name: &str) -> bool {
        if matches!(self.types.kind(ty), TypeKind::Param { .. }) {
            return true;
        }
        // What a generic's argument lacks is said where the generic is used.
        let is_argument = self.is_generic_derived(TypeRef::value(ty));
        let Some((def, _)) = self.type_parts(ty) else {
            return is_argument;
        };
        let member = self.res.member(def, name);
        let member = member.map(|member| &self.res.def(member).kind);
        match member {
            Some(DefKind::Variant { .. }) => false,
            Some(DefKind::Func(_)) => true,
            _ => is_argument || matches!(self.res.def(def).kind, DefKind::Object { .. }),
        }
    }

    /// A call. Its outs are the types it declares: a `ref` out is
    /// writable whatever it was given (`readonly.rs`).
    pub(crate) fn check_call(
        &mut self,
        fcx: &mut FnCx,
        callee: &Expr,
        generic_args: &[AstType],
        args: &[Expr],
        span: Span,
        expected: Option<TypeId>,
    ) -> Result<Called, ErrorGuaranteed> {
        let result = self.call(fcx, callee, generic_args, args, span, expected);
        if result.is_err() {
            self.diags.note_poison();
        }
        result
    }

    fn call(
        &mut self,
        fcx: &mut FnCx,
        callee: &Expr,
        generic_args: &[AstType],
        args: &[Expr],
        span: Span,
        expected: Option<TypeId>,
    ) -> Result<Called, ErrorGuaranteed> {
        match callee {
            Expr::Ident(name, name_span) => {
                self.check_named_call(fcx, name, *name_span, generic_args, args, span, expected)
            }
            Expr::Member {
                obj,
                field,
                span: member_span,
            } => {
                if let Some((name, name_span)) = self.qualified_name(fcx, callee) {
                    return self.check_named_call(
                        fcx,
                        &name,
                        name_span,
                        generic_args,
                        args,
                        span,
                        expected,
                    );
                }
                if let Some(receiver) = self.static_receiver(fcx, obj) {
                    let receiver = self.callee(fcx, args, receiver)?;
                    let recorded = self.record_static_member(receiver, *member_span, field);
                    self.callee(fcx, args, recorded)?;
                    return self.static_call(
                        fcx,
                        receiver,
                        field,
                        generic_args,
                        args,
                        span,
                        *member_span,
                        expected,
                    );
                }
                let receiver = self.check_expr(fcx, obj, None);
                if receiver.ty.is_error() {
                    // The receiver reported it.
                    return Err(self.callee_failed(fcx, args, self.diags.already_reported()));
                }
                self.method_call(
                    fcx,
                    receiver,
                    field,
                    generic_args,
                    args,
                    span,
                    *member_span,
                    expected,
                )
            }
            Expr::Tag(name, tag_span) => {
                self.tag_call(fcx, name, *tag_span, generic_args, args, span, expected)
            }
            Expr::TypeApp(ty) => {
                let resolved = self.resolve_type(ty);
                if resolved.is_error() {
                    // `resolve_type` reported it.
                    return Err(self.callee_failed(fcx, args, self.diags.already_reported()));
                }
                let name = self.show(resolved);
                Err(self.type_call(fcx, &name, args, span))
            }
            _ => {
                let checked = self.check_expr(fcx, callee, None);
                if !generic_args.is_empty() && !checked.ty.is_error() {
                    let error = self.diags.emit(
                        Diagnostic::error(
                            codes::E044,
                            "a function reference takes no generic arguments",
                        )
                        .label(
                            span,
                            true,
                            "its function is already one instance",
                        ),
                    );
                    return Err(self.callee_failed(fcx, args, error));
                }
                self.value_call(fcx, checked, "this expression", args, span)
            }
        }
    }

    /// Reports a call's name that names nothing: `E032` for an `@entry`'s
    /// `@root` item, else `E021` with what might have been meant.
    fn unresolved_callee(&mut self, fcx: &FnCx, name: &str, name_span: Span) -> ErrorGuaranteed {
        if self.in_entry() && name.starts_with("@root.") {
            return self.entry_unresolved(name, name_span);
        }
        let diagnostic = Diagnostic::error(codes::E021, format!("unresolved name `{name}`")).label(
            name_span,
            true,
            "not a local, item, or intrinsic",
        );
        let diagnostic = self.own_instance_help(fcx, diagnostic, name);
        let diagnostic = self.suggest_value(fcx, diagnostic, name, name_span, true);
        self.diags.emit(diagnostic)
    }

    #[allow(clippy::too_many_arguments)]
    fn check_named_call(
        &mut self,
        fcx: &mut FnCx,
        name: &str,
        name_span: Span,
        generic_args: &[AstType],
        args: &[Expr],
        span: Span,
        expected: Option<TypeId>,
    ) -> Result<Called, ErrorGuaranteed> {
        // `-x` is `@negate(x)`, an operator either way.
        if name == NEGATE_HOOK && generic_args.is_empty() && args.len() == 1 {
            if let Some(folded) = self.fold_negative(&args[0], span, expected) {
                return Ok(Called::Value(folded));
            }
            let operand = self.check_expr(fcx, &args[0], expected);
            if operand.ty.is_error() {
                // `check_expr` reported it.
                return Err(self.diags.already_reported());
            }
            let value = self.negate_call(operand, span);
            if value.ty.is_error() {
                // `negate_call` reported `E043`.
                return Err(self.diags.already_reported());
            }
            return Ok(Called::Value(value));
        }
        if let Some(local) = fcx.lookup(name) {
            self.record_local_use(fcx, local, name_span);
            if !generic_args.is_empty() {
                let error = self.generic_arity(span, name, 0, generic_args.len());
                return Err(self.callee_failed(fcx, args, error));
            }
            let callee = fcx.named(local, name_span);
            return self.value_call(fcx, callee, &format!("`{name}`"), args, span);
        }
        if name.starts_with('@') && !name.contains('.') {
            if let Some(intrinsic) = Intrinsic::lookup(name) {
                self.record_semantic(name_span, SemanticKind::BuiltinFunc);
                if !generic_args.is_empty() {
                    let error = self.generic_arity(span, name, 0, generic_args.len());
                    return Err(self.callee_failed(fcx, args, error));
                }
                return self.check_intrinsic(fcx, intrinsic, name, args, span, expected);
            }
            if let Some(called) = self.stand_in_hook_call(fcx, name, args, span) {
                return called;
            }
            let overloads = self.overloads(name).to_vec();
            if overloads.is_empty() {
                let mut diagnostic = Diagnostic::error(
                    codes::E021,
                    format!("unresolved name `{name}`"),
                )
                .label(name_span, true, "no hook or intrinsic with this name");
                if let Some(note) = Intrinsic::replaced(name) {
                    diagnostic = diagnostic.note(note);
                }
                let error = self.diags.emit(diagnostic);
                return Err(self.callee_failed(fcx, args, error));
            }
            return self.hook_call(fcx, name, &overloads, args, span);
        }
        if let Some(def) = self.own_member(name) {
            return self.own_call(fcx, def, name, name_span, generic_args, args, span);
        }
        let receiver = Expr::Ident(name.to_owned(), name_span);
        if let Some(receiver) = self.static_receiver(fcx, &receiver) {
            self.callee(fcx, args, receiver)?;
            return Err(self.type_call(fcx, name, args, span));
        }
        let is_root_call = self.in_entry() && name.starts_with("@root.");
        if let (true, Some(tried)) = (is_root_call, &self.options.tried) {
            let call = tried.call;
            self.work.entry_roots.push(call);
            return self.func_call(fcx, call, Vec::new(), &[], &[], span, None);
        }
        let found = self.lookup_item(name, name_span);
        let Some(def) = self.callee(fcx, args, found)? else {
            let error = self.unresolved_callee(fcx, name, name_span);
            return Err(self.callee_failed(fcx, args, error));
        };
        self.record_use(crate::paths::path_tail(name_span, name), def);
        if is_root_call {
            let checked = self.entry_root(fcx, def, span, generic_args, args);
            self.callee(fcx, args, checked)?;
        }
        match self.res.def(def).kind {
            DefKind::Func(_) => {
                return self.func_call(fcx, def, Vec::new(), generic_args, args, span, None);
            }
            // A constant or global holding a function reference.
            DefKind::Const { .. } | DefKind::Global { .. } => {
                if !generic_args.is_empty() {
                    let error = self.generic_arity(span, name, 0, generic_args.len());
                    return Err(self.callee_failed(fcx, args, error));
                }
                let callee = self.item_value(def, name_span);
                return self.value_call(fcx, callee, &format!("`{name}`"), args, span);
            }
            _ => {}
        }
        let error = self.diags.emit(
            Diagnostic::error(codes::E022, "this item is not callable").label(
                span,
                true,
                "only functions can be called",
            ),
        );
        Err(self.callee_failed(fcx, args, error))
    }

    /// A call through `callee`, a function reference (`ref function (…)`),
    /// described as `what` when it is not one (`E022`). No `self` is
    /// passed: the arguments are the function type's parameters. The callee
    /// is evaluated before the arguments.
    pub(crate) fn value_call(
        &mut self,
        fcx: &mut FnCx,
        callee: HirExpr,
        what: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        if callee.ty.is_error() {
            // Checking the callee reported it.
            return Err(self.callee_failed(fcx, args, self.diags.already_reported()));
        }
        let function = if callee.ty.is_ref {
            match self.types.kind(callee.ty.id) {
                TypeKind::Func {
                    params, returns, ..
                } => Some((params.clone(), returns.clone())),
                _ => None,
            }
        } else {
            None
        };
        let Some((params, returns)) = function else {
            if let Some(called) = self.call_function_value(fcx, &callee, what, args, span) {
                return called;
            }
            let shown = self.show(callee.ty);
            let error = self.emit_involving(
                Diagnostic::error(
                    codes::E022,
                    format!("{what} is a `{shown}`, not a function"),
                )
                .label(callee.span, true, "not callable")
                .help("only functions and function references (`ref function (…)`) can be called"),
                &[callee.ty.id],
            );
            return Err(self.callee_failed(fcx, args, error));
        };
        let args = self.check_args(fcx, &params, args, span)?;
        Ok(Called::Call {
            callee: HirCallee::Value(Box::new(callee)),
            args,
            outs: returns,
        })
    }

    /// A call whose callee failed (`error` reports it): still checks each
    /// argument, against the error type so a tag or literal does not ask
    /// for one, so errors inside the arguments are reported too.
    pub(crate) fn callee_failed(
        &mut self,
        fcx: &mut FnCx,
        args: &[Expr],
        error: ErrorGuaranteed,
    ) -> ErrorGuaranteed {
        for arg in args {
            let _ = self.check_expr(fcx, arg, Some(TypeId::ERROR));
        }
        error
    }

    /// `resolved`, a step of finding the callee, or
    /// [`Self::callee_failed`] when it failed.
    pub(crate) fn callee<T>(
        &mut self,
        fcx: &mut FnCx,
        args: &[Expr],
        resolved: Result<T, ErrorGuaranteed>,
    ) -> Result<T, ErrorGuaranteed> {
        resolved.map_err(|error| self.callee_failed(fcx, args, error))
    }

    /// Calls function `def` (of a type instantiated at `type_args`, if a
    /// member), with an optional `ref` receiver as the first argument. A
    /// generic one called with no `generic_args` takes them from its
    /// arguments ([`Checker::infer_arguments`]).
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub(crate) fn func_call(
        &mut self,
        fcx: &mut FnCx,
        def: DefId,
        type_args: Vec<TypeRef>,
        generic_args: &[AstType],
        args: &[Expr],
        span: Span,
        receiver: Option<HirExpr>,
    ) -> Result<Called, ErrorGuaranteed> {
        let own = self.res.def(def).generic_params.len();
        let implicit = self.implicit_count(def);
        let own = own - implicit;
        let infers = implicit > 0 || (generic_args.is_empty() && own > 0);
        if generic_args.len() != own && !(generic_args.is_empty() && own > 0) {
            let name = self.function_name(def);
            let error = self.generic_arity(span, &name, own, generic_args.len());
            return Err(self.callee_failed(fcx, args, error));
        }
        let mut key_args = type_args;
        for (position, arg) in generic_args.iter().enumerate() {
            let arg = self.generic_argument(def, position, arg);
            if arg.is_error() {
                // `generic_argument` reported it.
                return Err(self.callee_failed(fcx, args, self.diags.already_reported()));
            }
            key_args.push(arg);
        }
        let skip = usize::from(receiver.is_some());
        // The arguments are checked once: here, when they say the generic
        // arguments.
        let mut inferred = None;
        if infers {
            let written = generic_args.len();
            let (known, values) =
                self.infer_arguments(fcx, def, (&key_args, written), args, span, skip)?;
            key_args = known;
            inferred = Some(values);
        }
        let args = if infers { &[][..] } else { args };
        let key = FuncKey {
            def,
            args: key_args,
        };
        let sig = self.request_call(key.clone(), span);
        let sig = self.callee(fcx, args, sig)?;
        if receiver.is_some() && sig.params.is_empty() {
            // `method_call` checked the method takes `self`: only an error
            // type in its signature (reported) gets here.
            return Err(self.callee_failed(fcx, args, self.diags.already_reported()));
        }
        let mut hir_args: Vec<HirExpr> = receiver.into_iter().collect();
        let fixed = &sig.params[skip..];
        let variadic = self.res.def(def).func().is_some_and(|decl| decl.variadic);
        let (args, extra) = if variadic && args.len() > fixed.len() {
            args.split_at(fixed.len())
        } else {
            (args, &[][..])
        };
        hir_args.extend(match inferred {
            Some(values) => self.fit_args(fcx, fixed, values, span)?,
            None => self.check_args(fcx, fixed, args, span)?,
        });
        let mut failed = false;
        for arg in extra {
            match self.check_variadic_arg(fcx, arg) {
                Ok(value) => hir_args.push(value),
                Err(_) => failed = true,
            }
        }
        if failed {
            // `check_variadic_arg` reported it.
            return Err(self.diags.already_reported());
        }
        hir_args.shrink_to_fit();
        let can_fail = self
            .res
            .def(def)
            .func()
            .is_some_and(|decl| decl.failures.is_some());
        if can_fail && fcx.handled != Some(span) {
            let name = self.function_name(def);
            return Err(self.diags.emit(
                Diagnostic::error(
                    codes::E057,
                    format!("`{name}` can fail, and the failure is not handled"),
                )
                .label(span, true, "this call can fail")
                .help(
                    "handle it where it happens: `value: T = call else { return }`, \
                     `if call -> value: T { ... }`, or `loop if call -> value: T { ... }`",
                ),
            ));
        }
        Ok(Called::Call {
            callee: HirCallee::Func(key),
            args: hir_args,
            outs: sig.returns,
        })
    }

    /// How many of the function `def`'s generic parameters nobody wrote
    /// (`FuncDecl::implicit`).
    pub(crate) fn implicit_count(&self, def: DefId) -> usize {
        self.res.def(def).func().map_or(0, |decl| decl.implicit)
    }

    /// `Type.member(...)`: a static function, or a variant with a payload.
    #[allow(clippy::too_many_arguments)]
    fn static_call(
        &mut self,
        fcx: &mut FnCx,
        receiver: Receiver,
        field: &str,
        generic_args: &[AstType],
        args: &[Expr],
        span: Span,
        member_span: Span,
        expected: Option<TypeId>,
    ) -> Result<Called, ErrorGuaranteed> {
        if let Receiver::Type(ty) = receiver {
            let assumed = fcx.assumption(ty.id, field, Intrinsic::HasFunction);
            if let Some(assumed) = assumed.filter(|_| !ty.is_ref) {
                return self.assumed_call(fcx, assumed, None, generic_args.len(), args, span);
            }
            let assumed = fcx.assumption(ty.id, field, Intrinsic::HasVariant);
            if let Some(assumed) = assumed.filter(|_| !ty.is_ref) {
                if !generic_args.is_empty() {
                    let error = self.generic_arity(span, field, 0, generic_args.len());
                    return Err(self.callee_failed(fcx, args, error));
                }
                let tag = tail_span(member_span, field);
                let payload = Some((fcx, args));
                let value = self.variant_value(ty.id, field, payload, span, tag, Some(&assumed));
                return Ok(Called::Value(value));
            }
        }
        let ty = match receiver {
            Receiver::Type(ty) => ty,
            Receiver::Bare(def) => {
                let is_variant = self.res.member(def, field).is_some_and(|member| {
                    matches!(self.res.def(member).kind, DefKind::Variant { .. })
                });
                if !is_variant {
                    let name = self.res.def(def).name.clone();
                    let count = self.res.def(def).generic_params.len();
                    let error = self.generic_arity(span, &name, count, 0);
                    return Err(self.callee_failed(fcx, args, error));
                }
                let ty = self.infer_bare(def, expected, span);
                self.callee(fcx, args, ty)?
            }
        };
        let owner = self.show(ty);
        let Some((def, type_args)) = self.type_parts(ty.id).filter(|_| !ty.is_ref) else {
            let mut diagnostic = Diagnostic::error(
                codes::E092,
                format!("cannot call static member `{field}` on `{owner}`"),
            )
            .label(span, true, "static calls need a structure type");
            if self.is_generic_derived(ty) {
                let probed = self.probe_args(fcx, args);
                diagnostic =
                    diagnostic.note(self.required_method_note(field, None, &probed, expected));
            }
            let error = self.missing(diagnostic, true, field, owner, None, &[ty.id]);
            return Err(self.callee_failed(fcx, args, error));
        };
        let Some(member) = self.res.member(def, field) else {
            let mut diagnostic = Diagnostic::error(
                codes::E021,
                format!("no member `{field}` on `{owner}`"),
            )
            .label(span, true, "no such member");
            diagnostic =
                self.suggest_member(diagnostic, def, field, tail_span(member_span, field), true);
            if self.is_generic_derived(ty) {
                let probed = self.probe_args(fcx, args);
                diagnostic =
                    diagnostic.note(self.required_method_note(field, None, &probed, expected));
            }
            let error = self.missing(diagnostic, true, field, owner, Some(def), &[]);
            return Err(self.callee_failed(fcx, args, error));
        };
        let member_name = tail_span(member_span, field);
        match &self.res.def(member).kind {
            DefKind::Variant { .. } => {
                if !generic_args.is_empty() {
                    let error = self.generic_arity(span, field, 0, generic_args.len());
                    return Err(self.callee_failed(fcx, args, error));
                }
                Ok(Called::Value(self.variant_value(
                    ty.id,
                    field,
                    Some((fcx, args)),
                    span,
                    member_name,
                    None,
                )))
            }
            DefKind::Func(_) => {
                if self.private_denied(member, def, span) {
                    // `private_denied` reported `E026`.
                    return Err(self.callee_failed(fcx, args, self.diags.already_reported()));
                }
                self.record_use(member_name, member);
                self.func_call(fcx, member, type_args, generic_args, args, span, None)
            }
            _ => {
                let error = self.diags.emit(
                    Diagnostic::error(codes::E022, format!("`{field}` is not callable")).label(
                        span,
                        true,
                        "only functions can be called",
                    ),
                );
                Err(self.callee_failed(fcx, args, error))
            }
        }
    }

    /// `diagnostic` (a method `field` the receiver lacks), with the note
    /// naming the method a generic-derived receiver must have.
    fn method_requirement(
        &mut self,
        fcx: &mut FnCx,
        diagnostic: Diagnostic,
        receiver: &HirExpr,
        field: &str,
        args: &[Expr],
        expected: Option<TypeId>,
    ) -> Diagnostic {
        if !self.is_generic_derived(receiver.ty.deref()) {
            return diagnostic;
        }
        let probed = self.probe_args(fcx, args);
        diagnostic.note(self.required_method_note(field, Some(receiver.ty), &probed, expected))
    }

    /// `E022` for `value.name(…)` where `name` is a function of the value's
    /// type `ty`, which is called on the type: `Float.sin(x)`. `takes_value`
    /// says that its first parameter is such a value.
    fn not_a_method(
        &self,
        ty: TypeRef,
        name: &str,
        takes_value: bool,
        member_span: Span,
    ) -> Diagnostic {
        let owner = self.show_id(ty.id);
        // As the program most likely names it: with no namespace.
        let path = owner.find('[').unwrap_or(owner.len());
        let short = &owner[owner[..path].rfind('.').map_or(0, |dot| dot + 1)..];
        let first = if takes_value {
            ", with the value as its first argument"
        } else {
            ""
        };
        let help = format!("write `{short}.{name}(…)`{first}");
        Diagnostic::error(
            codes::E022,
            format!("`{name}` is a function of the type `{owner}`, not of a value"),
        )
        .label(member_span, true, "called on a value")
        .help(help)
    }

    /// `value.method(...)`: the receiver is passed as `ref Self`.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn method_call(
        &mut self,
        fcx: &mut FnCx,
        receiver: HirExpr,
        field: &str,
        generic_args: &[AstType],
        args: &[Expr],
        span: Span,
        member_span: Span,
        expected: Option<TypeId>,
    ) -> Result<Called, ErrorGuaranteed> {
        let base = receiver.ty.deref();
        let assumed = fcx
            .assumption(base.id, field, Intrinsic::HasMethod)
            .or_else(|| fcx.assumption(base.id, field, Intrinsic::HasField));
        if let Some(assumed) = assumed {
            let receiver = Some(receiver);
            return self.assumed_call(fcx, assumed, receiver, generic_args.len(), args, span);
        }
        let recorded = self.record_member(member_span, field, Some(MemberReceiver::Value(base)));
        self.callee(fcx, args, recorded)?;
        let owner = self.show_id(base.id);
        let shadowed = self.shadowed_alias(fcx, &receiver);
        let Some((def, type_args)) = self.type_parts(base.id) else {
            let diagnostic = Diagnostic::error(
                codes::E092,
                format!("cannot call method `{field}` on `{owner}`"),
            )
            .label(span, true, "methods need a structure");
            let diagnostic = shadowed_alias_note(diagnostic, shadowed);
            let diagnostic =
                self.method_requirement(fcx, diagnostic, &receiver, field, args, expected);
            let error = self.missing(diagnostic, true, field, owner, None, &[base.id]);
            return Err(self.callee_failed(fcx, args, error));
        };
        let Some(member) = self.res.member(def, field) else {
            let mut diagnostic = Diagnostic::error(
                codes::E021,
                format!("no member `{field}` on `{owner}`"),
            )
            .label(member_span, true, "no such member");
            diagnostic =
                self.suggest_member(diagnostic, def, field, tail_span(member_span, field), true);
            diagnostic = shadowed_alias_note(diagnostic, shadowed);
            diagnostic = self.method_requirement(fcx, diagnostic, &receiver, field, args, expected);
            let error = self.missing(diagnostic, true, field, owner, Some(def), &[]);
            return Err(self.callee_failed(fcx, args, error));
        };
        if let DefKind::Field(_) = self.res.def(member).kind {
            return self.field_call(
                fcx,
                receiver,
                (def, member),
                field,
                generic_args,
                args,
                span,
                member_span,
            );
        }
        if !matches!(self.res.def(member).kind, DefKind::Func(_)) {
            let error = self.diags.emit(
                Diagnostic::error(codes::E022, format!("`{field}` is not callable")).label(
                    member_span,
                    true,
                    "only functions can be called",
                ),
            );
            return Err(self.callee_failed(fcx, args, error));
        }
        if self.private_denied(member, def, member_span) {
            // `private_denied` reported `E026`.
            return Err(self.callee_failed(fcx, args, self.diags.already_reported()));
        }
        self.record_use(tail_span(member_span, field), member);
        let template = self.sig_of(member);
        let template = self.callee(fcx, args, template)?;
        let of_owner = |c: &Self, ty: &TypeRef| c.type_parts(ty.id).is_some_and(|(d, _)| d == def);
        let first = template.params.first();
        let takes_ref = first.is_some_and(|first| first.is_ref && of_owner(self, first));
        // `self: T` takes the receiver by value: it moves (or copies) in.
        let takes_value = !takes_ref
            && first.is_some_and(|first| !first.is_ref && of_owner(self, first))
            && self
                .res
                .def(member)
                .func()
                .and_then(|decl| decl.params.first())
                .is_some_and(|param| param.name == "self");
        if !takes_ref && !takes_value {
            let takes_owner = first.is_some_and(|first| of_owner(self, first));
            let diagnostic = self.not_a_method(base, field, takes_owner, member_span);
            let error = self.diags.emit(diagnostic);
            return Err(self.callee_failed(fcx, args, error));
        }
        // A bare `self` may change the receiver; `self: readonly T` only
        // reads it, so a readonly one may be passed.
        let reads = first.is_some_and(|first| first.is_readonly);
        let receiver = if takes_value {
            self.auto_deref(receiver)
        } else if receiver.ty.is_ref {
            receiver
        } else {
            borrow(receiver)
        };
        // The receiver's type as its methods write it: `List[T]`.
        let owner = |c: &Self| {
            let decl = c.res.def(def);
            if decl.generic_params.is_empty() {
                decl.name.clone()
            } else {
                format!("{}[{}]", decl.name, decl.generic_params.join(", "))
            }
        };
        if !takes_value && !reads && receiver.ty.is_readonly {
            let owner = owner(self);
            let name_span = tail_span(member_span, field);
            let error = self.readonly_receiver(fcx, &receiver, field, &owner, name_span);
            return Err(self.callee_failed(fcx, args, error));
        }
        self.func_call(
            fcx,
            member,
            type_args,
            generic_args,
            args,
            span,
            Some(receiver),
        )
    }

    /// `value.field(...)` where `field` (the member `owner.member`) is a
    /// field: a call through the function reference it holds, which passes
    /// no `self`. The field is read before the arguments are evaluated.
    #[allow(clippy::too_many_arguments)]
    fn field_call(
        &mut self,
        fcx: &mut FnCx,
        receiver: HirExpr,
        (owner, member): (DefId, DefId),
        field: &str,
        generic_args: &[AstType],
        args: &[Expr],
        span: Span,
        member_span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        if self.private_denied(member, owner, member_span) {
            // `private_denied` reported `E026`.
            return Err(self.callee_failed(fcx, args, self.diags.already_reported()));
        }
        self.record_use(tail_span(member_span, field), member);
        if !generic_args.is_empty() {
            let error = self.generic_arity(span, field, 0, generic_args.len());
            return Err(self.callee_failed(fcx, args, error));
        }
        let base = self.auto_deref(receiver);
        let fields = self.fields_of(base.ty.id).unwrap_or_default();
        let Some(index) = fields.iter().position(|(name, _)| name == field) else {
            // The field is a member, so its type has no layout: laying it
            // out failed, which reported its error.
            let error = self.diags.already_reported();
            return Err(self.callee_failed(fcx, args, error));
        };
        let callee = HirExpr::new(
            fields[index].1,
            member_span,
            HirExprKind::Field {
                base: Box::new(base),
                index: u32::try_from(index).unwrap_or(u32::MAX),
            },
        );
        self.value_call(fcx, callee, &format!("field `{field}`"), args, span)
    }

    /// Emits a missing-member diagnostic and records the requirement.
    /// `involved` is the receiver type when it has no members of its own
    /// (a type's member set does not depend on its arguments).
    fn missing(
        &mut self,
        diagnostic: Diagnostic,
        method: bool,
        name: &str,
        owner: String,
        owner_def: Option<DefId>,
        involved: &[TypeId],
    ) -> ErrorGuaranteed {
        self.emit_requirement(
            diagnostic,
            Requirement::Missing {
                method,
                name: name.to_owned(),
                owner,
                owner_def,
            },
            involved,
        )
    }

    /// Argument types for a required-signature note (diagnostics discarded).
    fn probe_args(&mut self, fcx: &mut FnCx, args: &[Expr]) -> Vec<Option<TypeRef>> {
        args.iter().map(|arg| self.probe(fcx, arg)).collect()
    }

    /// The type an expression would have, without keeping the diagnostics about it.
    pub(crate) fn probe_type(&mut self, fcx: &mut FnCx, expr: &Expr) -> Option<TypeRef> {
        self.probe(fcx, expr)
    }

    /// [`Self::probe_type`].
    fn probe(&mut self, fcx: &mut FnCx, expr: &Expr) -> Option<TypeRef> {
        let outer = self.diags.hold();
        let ty = self.check_expr(fcx, expr, None).ty;
        self.diags.release_outside(outer, expr.span());
        (!ty.is_error()).then_some(ty)
    }

    /// `Type(args)`: a type is not callable; its static functions are.
    fn type_call(
        &mut self,
        fcx: &mut FnCx,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> ErrorGuaranteed {
        let error = self.diags.emit(
            Diagnostic::error(codes::E056, format!("type `{name}` is not callable"))
                .label(span, true, "a type, not a function")
                .help(format!(
                    "call a static function: `{name}.new(...)`, or declare `variable: {name}.new(...)`"
                )),
        );
        self.callee_failed(fcx, args, error)
    }

    /// The declared type of `name: Type.function(args)`: `Type`, which a
    /// namespace is not.
    pub(crate) fn construct_type(&mut self, ty: &AstType, function: &str) -> TypeRef {
        let path = match &ty.shape {
            lilac_ast::TypeShape::Named { name, args } if args.is_empty() => name.as_str(),
            _ => return self.resolve_type(ty),
        };
        if !self.names_namespace(path) {
            return self.resolve_type(ty);
        }
        self.diags.emit(
            Diagnostic::error(codes::E056, format!("`{path}` is a namespace, not a type"))
                .label(ty.span, true, "the declaration shorthand needs a type here")
                .help(format!(
                    "the name before `(` is a static function of the type before it; \
                     to call `{path}.{function}`, write `variable: Type = {path}.{function}(...)`"
                )),
        );
        TypeRef::ERROR
    }

    /// `name: Type.function(args)` as a value.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn check_construct(
        &mut self,
        fcx: &mut FnCx,
        function: &str,
        member_span: Span,
        generic_args: &[AstType],
        args: &[Expr],
        span: Span,
        expected: Option<TypeId>,
    ) -> HirExpr {
        let called = self.construct_call(
            fcx,
            function,
            member_span,
            generic_args,
            args,
            span,
            expected,
        );
        match called {
            // It cannot fail here (`func_call`), so its one out is the value.
            Ok(Called::Call { callee, args, outs }) => HirExpr::new(
                outs.first().copied().unwrap_or(TypeRef::ERROR),
                span,
                HirExprKind::Call {
                    callee,
                    args,
                    rest: outs.get(1..).unwrap_or_default().to_vec(),
                },
            ),
            Ok(Called::Value(value)) => value,
            Err(_) => HirExpr::poison(span),
        }
    }

    /// `name: Type.function(args)`, or `.function(args)` where a type is
    /// expected: a call of `function`, a static function
    /// of the type `expected` (no `self`), whose success outs must
    /// be exactly one value of that type. It may fail when a guard handles
    /// it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn construct_call(
        &mut self,
        fcx: &mut FnCx,
        function: &str,
        member_span: Span,
        generic_args: &[AstType],
        args: &[Expr],
        span: Span,
        expected: Option<TypeId>,
    ) -> Result<Called, ErrorGuaranteed> {
        let Some(want) = expected.filter(|want| *want != TypeId::ERROR) else {
            // The declared type reported it.
            return Err(self.callee_failed(fcx, args, self.diags.already_reported()));
        };
        let ty = TypeRef::value(want);
        let receiver = Receiver::Type(ty);
        let owner = self
            .type_parts(want)
            .map(|(def, _)| MemberReceiver::Constructor(def));
        if let Err(error) = self.record_member(member_span, function, owner) {
            return Err(self.callee_failed(fcx, args, error));
        }
        let name = tail_span(member_span, function);
        if let Some(error) = self.construct_member_error(ty, function, name) {
            return Err(self.callee_failed(fcx, args, error));
        }
        let called = self.static_call(
            fcx,
            receiver,
            function,
            generic_args,
            args,
            span,
            member_span,
            expected,
        );
        // `static_call` reported an error (a variant was ruled out above).
        let Called::Call { callee, args, outs } = called? else {
            lilac_error::bug!(span, "the shorthand's function is a variant");
        };
        let success = self.success_outs(&callee).unwrap_or(outs.len());
        let successes = &outs[..success];
        if successes != [ty] {
            let owner = self.show(ty);
            let returns = if successes.is_empty() {
                "nothing".to_owned()
            } else {
                let names: Vec<String> = successes.iter().map(|out| self.show(*out)).collect();
                format!("`{}`", names.join(", "))
            };
            let mut involved = vec![want];
            involved.extend(successes.iter().map(|out| out.id));
            return Err(self.emit_involving(
                Diagnostic::error(
                    codes::E056,
                    format!("`{owner}.{function}` returns {returns}, not one `{owner}`"),
                )
                .label(name, true, format!("must return exactly one `{owner}`"))
                .help(format!(
                    "only a function that makes a `{owner}` can be called this way; give what it returns a type of its own: `value: T = {owner}.{function}(...)`"
                )),
                &involved,
            ));
        }
        Ok(Called::Call { callee, args, outs })
    }

    /// Why member `function` of `ty` cannot be the shorthand's function: it
    /// is a variant, or a method taking `self`. A missing member is left to
    /// [`Self::static_call`].
    fn construct_member_error(
        &mut self,
        ty: TypeRef,
        function: &str,
        name: Span,
    ) -> Option<ErrorGuaranteed> {
        let (def, _) = self.type_parts(ty.id)?;
        let member = self.res.member(def, function)?;
        let owner = self.show(ty);
        let (message, label, help) = match &self.res.def(member).kind {
            DefKind::Variant { .. } => (
                format!("`{function}` is a variant of `{owner}`, not a static function"),
                "a variant",
                format!("write `variable: {owner} = .{function}`, with its payload if it has one"),
            ),
            DefKind::Func(decl)
                if decl
                    .params
                    .first()
                    .is_some_and(lilac_ast::Param::is_receiver) =>
            {
                (
                    format!("`{owner}.{function}` takes `self`"),
                    "a method",
                    "only a static function, one without `self`, can be called through its type"
                        .to_owned(),
                )
            }
            _ => return None,
        };
        Some(
            self.diags.emit(
                Diagnostic::error(codes::E056, message)
                    .label(name, true, label)
                    .help(help),
            ),
        )
    }

    /// `@hook(args)`: exact-match overload selection.
    fn hook_call(
        &mut self,
        fcx: &mut FnCx,
        name: &str,
        overloads: &[Hook],
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        let Some(hook) = self.select_overload(fcx, overloads, args) else {
            let error = self.diags.emit(
                Diagnostic::error(
                    codes::E022,
                    format!("no overload of `{name}` takes {} arguments", args.len()),
                )
                .label(span, true, "arity mismatch here"),
            );
            return Err(self.callee_failed(fcx, args, error));
        };
        self.use_hook(&hook.key, span);
        let args = self.check_exact_args(fcx, &hook.sig.params, args, span)?;
        Ok(Called::Call {
            callee: HirCallee::Func(hook.key),
            args,
            outs: hook.sig.returns,
        })
    }

    /// `@hook(args)` (or `-x`) through a stand-in a `@has_hook` assumes:
    /// the one whose parameters are the arguments' (probed) types, a
    /// number literal fitting any. `None` when no stand-in takes them.
    fn stand_in_hook_call(
        &mut self,
        fcx: &mut FnCx,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Result<Called, ErrorGuaranteed>> {
        let stand_ins: Vec<_> = self
            .stand_in_hooks(name)
            .into_iter()
            .filter(|(_, sig)| sig.params.len() == args.len())
            .collect();
        if stand_ins.is_empty() {
            return None;
        }
        let probed: Vec<Option<TypeRef>> = args
            .iter()
            .map(|arg| {
                if matches!(arg, Expr::Number(..)) {
                    None
                } else {
                    self.probe(fcx, arg)
                }
            })
            .collect();
        let (callee, sig) = stand_ins.into_iter().find(|(_, sig)| {
            sig.params
                .iter()
                .zip(&probed)
                .all(|(param, got)| match got {
                    None => true,
                    Some(got) if param.is_ref => got.is_ref && got.id == param.id,
                    Some(got) => got.id == param.id,
                })
        })?;
        Some(
            self.check_exact_args(fcx, &sig.params, args, span)
                .map(|args| Called::Call {
                    callee,
                    args,
                    outs: sig.returns,
                }),
        )
    }

    /// The overload whose arity and (probed) argument types match.
    fn select_overload(
        &mut self,
        fcx: &mut FnCx,
        overloads: &[Hook],
        args: &[Expr],
    ) -> Option<Hook> {
        let candidates: Vec<&Hook> = overloads
            .iter()
            .filter(|hook| hook.sig.params.len() == args.len())
            .collect();
        let first = (*candidates.first()?).clone();
        if candidates.len() == 1 {
            return Some(first);
        }
        let probed: Vec<Option<TypeRef>> = args
            .iter()
            .map(|arg| {
                if matches!(arg, Expr::Number(..)) {
                    None
                } else {
                    self.probe(fcx, arg)
                }
            })
            .collect();
        let found = candidates.into_iter().find(|hook| {
            hook.sig
                .params
                .iter()
                .zip(&probed)
                .all(|(param, got)| match got {
                    None => true,
                    Some(got) if param.is_readonly => got.id == param.id,
                    Some(got) if param.is_ref => got.is_ref && got.id == param.id,
                    Some(got) => got.id == param.id,
                })
        });
        Some(found.cloned().unwrap_or(first))
    }

    /// Arguments of an ordinary call: each converts to its parameter type.
    pub(crate) fn check_args(
        &mut self,
        fcx: &mut FnCx,
        params: &[TypeRef],
        args: &[Expr],
        span: Span,
    ) -> Result<Vec<HirExpr>, ErrorGuaranteed> {
        if let Err(error) = self.arity(params.len(), args.len(), span) {
            return Err(self.callee_failed(fcx, args, error));
        }
        let values = args
            .iter()
            .zip(params)
            .map(|(arg, param)| self.check_expr(fcx, arg, Some(param.id)))
            .collect();
        self.fit_args(fcx, params, values, span)
    }

    /// Checked arguments, as many as `params`, each converted to its
    /// parameter's type.
    fn fit_args(
        &mut self,
        fcx: &FnCx,
        params: &[TypeRef],
        values: Vec<HirExpr>,
        span: Span,
    ) -> Result<Vec<HirExpr>, ErrorGuaranteed> {
        let mut checked = Vec::with_capacity(values.len());
        let mut failed = false;
        for (value, param) in values.into_iter().zip(params) {
            self.note_slot(value.span, *param, true);
            if value.ty.is_error() {
                failed = true;
                continue;
            }
            if param.is_ref && !param.is_readonly {
                if !value.ty.is_ref {
                    self.ref_mismatch(*param, &value, span);
                    failed = true;
                    continue;
                }
                if value.ty.is_readonly && value.ty.id == param.id {
                    self.readonly_as_ref(fcx, &value, span);
                    failed = true;
                    continue;
                }
            }
            let value = self.coerce(value, *param, span);
            failed |= value.ty.is_error();
            checked.push(value);
        }
        if failed {
            // Each failed argument reported it.
            Err(self.diags.already_reported())
        } else {
            Ok(checked)
        }
    }

    /// Arguments of a hook call: exact types only (references deref).
    fn check_exact_args(
        &mut self,
        fcx: &mut FnCx,
        params: &[TypeRef],
        args: &[Expr],
        span: Span,
    ) -> Result<Vec<HirExpr>, ErrorGuaranteed> {
        if let Err(error) = self.arity(params.len(), args.len(), span) {
            return Err(self.callee_failed(fcx, args, error));
        }
        let mut checked = Vec::with_capacity(args.len());
        let mut failed = false;
        for (arg, param) in args.iter().zip(params) {
            let value = self.check_expr(fcx, arg, Some(param.id));
            self.note_slot(value.span, *param, true);
            if value.ty.is_error() {
                failed = true;
                continue;
            }
            let fits = if param.is_ref && !param.is_readonly {
                value.ty.is_ref && value.ty.id == param.id
            } else {
                value.ty.id == param.id
            };
            if !fits {
                if param.is_ref && !param.is_readonly {
                    self.ref_mismatch(*param, &value, span);
                } else {
                    self.mismatch(*param, value.ty, span, arg.span());
                }
                failed = true;
                continue;
            }
            let value = if param.is_readonly {
                self.readonly_arg(value, *param, span)
            } else if param.is_ref {
                if value.ty.is_readonly {
                    self.readonly_as_ref(fcx, &value, span);
                    failed = true;
                    continue;
                }
                value
            } else {
                self.auto_deref(value)
            };
            checked.push(value);
        }
        if failed {
            // Each failed argument reported it.
            Err(self.diags.already_reported())
        } else {
            Ok(checked)
        }
    }

    /// One argument in a variadic extern's `...`: it has no parameter type, so
    /// it must carry its own, and C must not promote it (`E028`).
    fn check_variadic_arg(
        &mut self,
        fcx: &mut FnCx,
        arg: &Expr,
    ) -> Result<HirExpr, ErrorGuaranteed> {
        if is_foldable_literal(arg) {
            return Err(self.diags.emit(
                Diagnostic::error(codes::E028, "a variadic argument needs a type")
                    .label(arg.span(), true, "this literal has no type to pass")
                    .help("give it one with `as`, e.g. `0x1b6 as @bit32`"),
            ));
        }
        let value = self.check_expr(fcx, arg, None);
        if value.ty.is_error() {
            // The argument reported it.
            return Err(self.diags.already_reported());
        }
        let passes = value.ty.is_ref
            || ["@bit32", "@bit64", "@bit_native", "@fbit64"]
                .iter()
                .any(|name| self.types.builtin(name) == Some(value.ty.id));
        if passes {
            return Ok(value);
        }
        let ty = self.show(value.ty);
        Err(self.diags.emit(
            Diagnostic::error(codes::E028, format!("`{ty}` cannot be a variadic argument"))
                .label(arg.span(), true, "not passable through `...`")
                .help("C promotes narrow integers and floats; pass a `@bit32`, `@bit64`, `@bit_native`, `@fbit64` or a `ref`, widening explicitly with `as`"),
        ))
    }

    pub(crate) fn arity(
        &mut self,
        expected: usize,
        found: usize,
        span: Span,
    ) -> Result<(), ErrorGuaranteed> {
        if expected == found {
            return Ok(());
        }
        let diagnostic = Diagnostic::error(
            codes::E022,
            format!("wrong number of arguments: expected {expected}, found {found}"),
        )
        .label(span, true, "arity mismatch here");
        Err(self.emit_requirement(diagnostic, Requirement::Arity { expected, found }, &[]))
    }

    // ---- intrinsics -------------------------------------------------------

    fn check_intrinsic(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        name: &str,
        args: &[Expr],
        span: Span,
        expected: Option<TypeId>,
    ) -> Result<Called, ErrorGuaranteed> {
        let is_conversion = matches!(
            intrinsic,
            Intrinsic::Truncate
                | Intrinsic::ExtendZero
                | Intrinsic::ExtendSign
                | Intrinsic::IntToFloat
                | Intrinsic::UintToFloat
                | Intrinsic::FloatToInt
                | Intrinsic::FloatToUint
                | Intrinsic::FloatConvert
        );
        if let Some(vector) = expected.filter(|id| is_conversion && self.is_vector(*id)) {
            return self.check_vector_convert(fcx, intrinsic, name, args, span, vector);
        }
        if intrinsic.is_special() {
            return self.check_special_intrinsic(fcx, intrinsic, name, args, span, expected);
        }
        let signature = intrinsic.signature();
        let arity = self.intrinsic_arity(name, signature.params.len(), args.len(), span);
        self.callee(fcx, args, arity)?;
        let exact = matches!(
            intrinsic,
            Intrinsic::Int(..)
                | Intrinsic::Float(..)
                | Intrinsic::Lanes(..)
                | Intrinsic::FbitToBits(_)
                | Intrinsic::BitsToFbit(_)
                | Intrinsic::Atomic(..)
        );
        let mut checked = Vec::with_capacity(args.len());
        let mut failed = false;
        for (arg, slot) in args.iter().zip(signature.slots()) {
            match self.intrinsic_arg(fcx, arg, slot, exact, span) {
                Some(value) => checked.push(value),
                None => failed = true,
            }
        }
        if failed {
            // `intrinsic_arg` reported it.
            return Err(self.diags.already_reported());
        }
        // Every atomic but a load changes what its `ref` points to.
        let writes = matches!(intrinsic, Intrinsic::Atomic(op, ..) if op != AtomicOp::Load);
        if let Some(pointer) = checked.first().filter(|arg| writes && arg.ty.is_readonly) {
            return Err(self.readonly_write(fcx, pointer, name));
        }
        let outs = match signature.result {
            None => Vec::new(),
            Some(Slot::Builtin(ty)) => vec![ty.value()],
            Some(Slot::Ref(ty)) => vec![TypeRef::reference(ty.id())],
            Some(Slot::Vector(ty, count)) => {
                let id = self.types.intern_vector(ty.id(), count.into());
                vec![TypeRef::value(id)]
            }
            Some(Slot::ExpectedBit | Slot::AnyBit) => match expected {
                Some(want) if self.is_bit(want) => vec![TypeRef::value(want)],
                _ => {
                    return Err(self.diags.emit(
                        Diagnostic::error(
                            codes::E024,
                            format!("`{name}` needs an expected bit type"),
                        )
                        .label(span, true, "annotate the binding"),
                    ));
                }
            },
            Some(Slot::ExpectedFloat | Slot::AnyFloat) => match expected {
                Some(want) if self.is_float(want) => vec![TypeRef::value(want)],
                _ => {
                    return Err(self.diags.emit(
                        Diagnostic::error(
                            codes::E024,
                            format!("`{name}` needs an expected float type"),
                        )
                        .label(span, true, "annotate the binding"),
                    ));
                }
            },
            Some(slot) => {
                lilac_error::bug!(
                    span,
                    "`{name}` returns `{slot}`, which is checked specially"
                );
            }
        };
        Ok(Called::Call {
            callee: HirCallee::Intrinsic(intrinsic),
            args: checked,
            outs,
        })
    }

    /// An intrinsic typeck checks specially (`Intrinsic::is_special`):
    /// its signature only describes its operands.
    fn check_special_intrinsic(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        name: &str,
        args: &[Expr],
        span: Span,
        expected: Option<TypeId>,
    ) -> Result<Called, ErrorGuaranteed> {
        match intrinsic {
            Intrinsic::SizeOf | Intrinsic::AlignOf => {
                self.intrinsic_arity(name, 1, args.len(), span)?;
                let ty = self.size_of_operand(fcx, &args[0])?;
                let kind = if intrinsic == Intrinsic::SizeOf {
                    HirExprKind::SizeOf(ty)
                } else {
                    HirExprKind::AlignOf(ty)
                };
                Ok(Called::Value(HirExpr::new(
                    Builtin::BitNative.value(),
                    span,
                    kind,
                )))
            }
            Intrinsic::Uninitialized => self.check_uninitialized(args, span, expected),
            Intrinsic::ArrayAt => self.check_array_at(fcx, args, span),
            Intrinsic::TypeName => self.check_type_name(fcx, args, span),
            Intrinsic::Build => self.check_build(fcx, args, span),
            Intrinsic::VariantCount | Intrinsic::VariantName => {
                self.check_variant_list(fcx, intrinsic, name, args, span)
            }
            Intrinsic::TypeDoc | Intrinsic::FieldDoc | Intrinsic::VariantDoc => {
                self.check_doc(fcx, intrinsic, name, args, span)
            }
            Intrinsic::VectorSplat
            | Intrinsic::VectorExtract
            | Intrinsic::VectorInsert
            | Intrinsic::VectorShuffle
            | Intrinsic::VectorSelect
            | Intrinsic::VectorReinterpret
            | Intrinsic::VectorReduce(_)
            | Intrinsic::VectorLoad
            | Intrinsic::VectorStore => {
                self.check_vector_call(fcx, intrinsic, name, args, span, expected)
            }
            Intrinsic::EmbedFile => self.check_embed_file(name, args, span),
            Intrinsic::Fields => {
                let error = self.fields_as_value(span);
                Err(self.callee_failed(fcx, args, error))
            }
            Intrinsic::ArrayLen => self.check_array_len(fcx, args, span),
            Intrinsic::FormatArgsHoles | Intrinsic::FormatArgsPiece | Intrinsic::FormatArgsHole => {
                self.check_format_consumer(fcx, intrinsic, name, args, span)
            }
            _ if intrinsic.is_reflection() => self.check_reflect(fcx, intrinsic, name, args, span),
            _ if intrinsic.is_requirement() => {
                self.check_requirement(fcx, intrinsic, name, args, span)
            }
            _ if intrinsic.is_memory() => {
                self.check_memory(fcx, intrinsic, name, args, span, expected)
            }
            Intrinsic::Panic | Intrinsic::CheckFailed => {
                self.check_panic(fcx, intrinsic, name, args, span)
            }
            Intrinsic::Tag | Intrinsic::FromTag | Intrinsic::IsTag => {
                self.check_tag_intrinsic(fcx, intrinsic, name, args, span)
            }
            Intrinsic::TestCount | Intrinsic::TestName | Intrinsic::TestFunction => {
                self.check_test_intrinsic(fcx, intrinsic, name, args, span)
            }
            _ if intrinsic.is_layout() => {
                self.check_layout_intrinsic(fcx, intrinsic, name, args, span)
            }
            Intrinsic::MemEql => {
                let arity = self.intrinsic_arity(name, 2, args.len(), span);
                self.callee(fcx, args, arity)?;
                let (left, right) = self.check_sides(fcx, &args[0], &args[1]);
                if left.ty.is_error() || right.ty.is_error() {
                    // `check_expr` reported it.
                    return Err(self.diags.already_reported());
                }
                let (left, right) = (self.auto_deref(left), self.auto_deref(right));
                let value = self.bit_equality(left, right, span, name);
                if value.ty.is_error() {
                    // `bit_equality` reported the mismatch.
                    return Err(self.diags.already_reported());
                }
                Ok(Called::Value(value))
            }
            Intrinsic::CompileError => {
                self.intrinsic_arity(name, 1, args.len(), span)?;
                let Expr::Str(msg, msg_span) = &args[0] else {
                    return Err(self.diags.emit(
                        Diagnostic::error(
                            codes::E022,
                            "`@compile_error` needs a string literal message",
                        )
                        .label(args[0].span(), true, "message goes here"),
                    ));
                };
                Ok(Called::Value(HirExpr::new(
                    expected.map_or(TypeRef::ERROR, TypeRef::value),
                    span,
                    HirExprKind::CompileError {
                        msg: String::from_utf8_lossy(msg).into_owned(),
                        msg_span: *msg_span,
                    },
                )))
            }
            _ => lilac_error::bug!(span, "`{name}` is not checked specially"),
        }
    }

    /// `@embed_file("path")`: the loader read the file.
    fn check_embed_file(
        &mut self,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        self.intrinsic_arity(name, 1, args.len(), span)?;
        let Expr::Str(_, path_span) = &args[0] else {
            return Err(self.diags.emit(
                Diagnostic::error(codes::E022, "`@embed_file` needs a string literal path")
                    .label(args[0].span(), true, "the path goes here")
                    .note("the file is read while compiling, so its path must be known then"),
            ));
        };
        let file = self.res.embedded.get(path_span);
        let why = match file.map(|file| &file.bytes) {
            Some(Ok(bytes)) => {
                return Ok(Called::Value(HirExpr::new(
                    Builtin::ByteBuffer.value(),
                    span,
                    HirExprKind::Str(bytes.to_vec()),
                )));
            }
            Some(Err(why)) => *why,
            None => "it was not loaded",
        };
        let path = file.map_or("", |file| file.path.as_str());
        Err(self.diags.emit(
            Diagnostic::error(codes::E104, format!("cannot embed `{path}`: {why}"))
                .label(*path_span, true, "named here")
                .note("a path is relative to the folder of the source file it is written in"),
        ))
    }

    /// `@panic(message)` and `@check_failed(message)`: the message is what `@compiler_print` takes
    /// (`@byte_buffer` without a hook), slot rules included, so with a
    /// format hook a literal, an f-string or one value is a message.
    fn check_panic(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        let arity = self.intrinsic_arity(name, 1, args.len(), span);
        self.callee(fcx, args, arity)?;
        let want = TypeRef::value(
            self.panic_hook_message()
                .unwrap_or_else(|| Builtin::ByteBuffer.id()),
        );
        let value = self.check_expr(fcx, &args[0], Some(want.id));
        let value = self.coerce(value, want, args[0].span());
        if value.ty.is_error() {
            // `check_expr` or `coerce` reported it.
            return Err(self.diags.already_reported());
        }
        Ok(Called::Call {
            callee: HirCallee::Intrinsic(intrinsic),
            args: vec![value],
            outs: Vec::new(),
        })
    }

    pub(crate) fn intrinsic_arity(
        &mut self,
        name: &str,
        want: usize,
        found: usize,
        span: Span,
    ) -> Result<(), ErrorGuaranteed> {
        if want == found {
            return Ok(());
        }
        Err(self.diags.emit(
            Diagnostic::error(
                codes::E022,
                format!("wrong number of arguments to `{name}`: expected {want}, found {found}"),
            )
            .label(span, true, "arity mismatch here"),
        ))
    }

    pub(crate) fn intrinsic_arg(
        &mut self,
        fcx: &mut FnCx,
        arg: &Expr,
        slot: Slot,
        exact: bool,
        span: Span,
    ) -> Option<HirExpr> {
        match slot {
            Slot::Builtin(ty) => {
                let id = ty.id();
                if exact {
                    return self.exact_arg(fcx, arg, id);
                }
                let value = self.check_expr(fcx, arg, Some(id));
                if value.ty.is_error() {
                    return None;
                }
                let value = self.coerce(value, TypeRef::value(id), arg.span());
                (!value.ty.is_error()).then_some(value)
            }
            Slot::Vector(ty, count) => {
                let id = self.types.intern_vector(ty.id(), count.into());
                self.exact_arg(fcx, arg, id)
            }
            Slot::Ref(ty) => {
                let id = ty.id();
                let name = ty.name();
                let value = self.check_expr(fcx, arg, None);
                if value.ty.is_error() {
                    return None;
                }
                if value.ty.is_ref && value.ty.id == id {
                    return Some(value);
                }
                let mut diagnostic = Diagnostic::error(
                    codes::E010,
                    format!("mismatched types: expected ref {name}"),
                )
                .label(span, false, format!("expected `ref {name}` here"))
                .label(arg.span(), true, "needs an explicit `ref`");
                if !value.ty.is_ref && value.ty.id == id && value.is_place() {
                    let help = "write `ref` to pass a reference to it";
                    diagnostic = readonly::write_ref(diagnostic, &value, false, help);
                }
                let requirement = Requirement::Mismatch { expected_ref: true };
                self.emit_requirement(diagnostic, requirement, &[value.ty.id]);
                None
            }
            Slot::AnyBit | Slot::ExpectedBit | Slot::AnyFloat | Slot::ExpectedFloat => {
                let float = matches!(slot, Slot::AnyFloat | Slot::ExpectedFloat);
                let value = self.check_expr(fcx, arg, None);
                if value.ty.is_error() {
                    return None;
                }
                // A condition is its `@bit8` here (`@extend_zero(a and b)`).
                let value = self.auto_deref(value);
                let value = self.condition_bits(value);
                let fits = if float {
                    self.is_float(value.ty.id)
                } else {
                    self.is_bit(value.ty.id)
                };
                if fits {
                    return Some(value);
                }
                let container = if float {
                    "a float container"
                } else {
                    "a bit container"
                };
                let diagnostic = Diagnostic::error(
                    codes::E010,
                    format!(
                        "mismatched types: expected {container}, found {}",
                        self.show_id(value.ty.id)
                    ),
                )
                .label(arg.span(), true, format!("not {container}"));
                let requirement = Requirement::Mismatch {
                    expected_ref: false,
                };
                self.emit_requirement(diagnostic, requirement, &[value.ty.id]);
                None
            }
            _ => lilac_error::bug!(span, "slot `{slot}` is checked specially"),
        }
    }

    /// An operand of exactly the type `id`, which converts nothing; `None`
    /// after an error.
    pub(crate) fn exact_arg(&mut self, fcx: &mut FnCx, arg: &Expr, id: TypeId) -> Option<HirExpr> {
        let value = self.check_expr(fcx, arg, Some(id));
        if value.ty.is_error() {
            return None;
        }
        let value = self.auto_deref(value);
        if value.ty.id == id {
            return Some(value);
        }
        let diagnostic = Diagnostic::error(
            codes::E010,
            format!(
                "mismatched types: expected {}, found {}",
                self.show_id(id),
                self.show_id(value.ty.id)
            ),
        )
        .label(arg.span(), true, "wrong operand type here");
        let requirement = Requirement::Mismatch {
            expected_ref: false,
        };
        self.emit_requirement(diagnostic, requirement, &[value.ty.id, id]);
        None
    }

    /// `@size_of`'s and `@align_of`'s operand: a type (`@bit32`, `T`, `Box[T]`, `ref T`) or a
    /// value (its type).
    pub(crate) fn size_of_operand(
        &mut self,
        fcx: &mut FnCx,
        arg: &Expr,
    ) -> Result<TypeRef, ErrorGuaranteed> {
        let as_type = match arg {
            Expr::RefOf { value, .. } => self.static_receiver(fcx, value).map(|receiver| {
                receiver.and_then(|receiver| match receiver {
                    Receiver::Type(ty) => Ok(TypeRef::reference(ty.id)),
                    Receiver::Bare(def) => Err(self.bare_arity(def, arg.span())),
                })
            }),
            _ => self.static_receiver(fcx, arg).map(|receiver| {
                receiver.and_then(|receiver| match receiver {
                    Receiver::Type(ty) => Ok(ty),
                    Receiver::Bare(def) => Err(self.bare_arity(def, arg.span())),
                })
            }),
        };
        if let Some(ty) = as_type {
            return ty;
        }
        let value = self.check_expr(fcx, arg, None);
        if value.ty.is_error() {
            // The argument reported it.
            return Err(self.diags.already_reported());
        }
        Ok(value.ty)
    }

    /// `@uninitialized()`: a value of the expected type.
    fn check_uninitialized(
        &mut self,
        args: &[Expr],
        span: Span,
        expected: Option<TypeId>,
    ) -> Result<Called, ErrorGuaranteed> {
        self.intrinsic_arity("@uninitialized", 0, args.len(), span)?;
        let Some(ty) = expected.map(TypeRef::value) else {
            return Err(self.diags.emit(
                Diagnostic::error(codes::E024, "`@uninitialized` needs an expected type")
                    .label(span, true, "nothing says what this is")
                    .help("set a variable or a field of the type you mean with it"),
            ));
        };
        Ok(Called::Call {
            callee: HirCallee::Intrinsic(Intrinsic::Uninitialized),
            args: Vec::new(),
            outs: vec![ty],
        })
    }

    fn bare_arity(&mut self, def: DefId, span: Span) -> ErrorGuaranteed {
        let name = self.res.def(def).name.clone();
        let count = self.res.def(def).generic_params.len();
        self.generic_arity(span, &name, count, 0)
    }
}
