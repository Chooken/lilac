//! Parameters that take any function (`work: function (item: ref E)
//! nothing`, with no `ref`), and the closures written for them.
//!
//! Such a parameter has a generic parameter of its own that nobody wrote
//! (`FuncDecl::implicit`), so the function is compiled for each type it is
//! given. What a call through it may do is its [`Bound`]. The types there
//! are: a closure's, a structure with a `@call` hook, and
//! `Resolved::plain_function`, a structure of one field, the address of a
//! plain function.
//!
//! A closure is a structure nobody declared, with a field for each variable
//! its body uses from around it, and a function that takes that structure
//! first. A closure that borrows is a scoped structure of references, one
//! that owns an ordinary one of values, so every check of what a value
//! borrows, holds or shares sees a closure's variables as fields.

use lilac_ast::{implicit_name, Closure, Expr, FuncBody, Param, Type as AstType, TypeShape};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::{
    ClosureSite, FuncKey, HirBlock, HirCallee, HirExpr, HirExprKind, HirFunc, HirOld, HirStmt,
    Layout, LocalId,
};
use lilac_resolve::{DefId, DefKind};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::Span;
use lilac_ty::{FuncSig, TypeId, TypeKind, TypeRef};

use crate::body::{local_expr, FnCx};
use crate::calls::Called;
use crate::readonly::{borrow, outs_fit, root_local, slots_fit};
use crate::{Checker, Instance, State, TypeState};

/// The hook that makes a structure callable.
pub(crate) const CALL_HOOK: &str = "@call";

/// The closure itself, in its function.
const CLOSURE: LocalId = LocalId(0);

/// What a parameter that takes any function says of it, in the types of its
/// own function.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bound {
    /// The function type.
    pub function: TypeId,
    /// Whether what is given may borrow (`scoped function`).
    pub scoped: bool,
}

/// What a function type says of a function: all of it, or what is known.
pub(crate) struct Wanted {
    /// Each parameter's type.
    pub params: Vec<Option<TypeRef>>,
    /// The outs.
    pub outs: Option<Vec<TypeRef>>,
    /// Whether the function may borrow.
    pub scoped: bool,
}

/// How a value is called.
enum Target {
    /// Through the address in its one field.
    Plain,
    /// By a function that takes the value first, as this type.
    Func(FuncKey, TypeRef),
    /// It is a generic parameter that takes any function: only a template
    /// has one.
    StandIn(TypeId),
}

/// A variable around a closure that its body names.
struct Capture {
    /// The variable, in the function around it.
    outer: LocalId,
    /// What stands for it inside, a reference (or a copy of an address).
    inner: LocalId,
}

/// What a closure's body does with a variable it captured.
#[derive(Default)]
struct Uses {
    /// How often it is named.
    named: usize,
    /// How often that only reads through it.
    read: usize,
    /// Whether something in it changes, or may.
    changed: bool,
    /// How often it is named in a statement that sets it, and where the
    /// first of those is.
    set: usize,
    set_at: Option<Span>,
}

/// The fields of a closure and what fills them.
#[derive(Default)]
struct Captured {
    /// Each field's name and type.
    fields: Vec<(String, TypeRef)>,
    /// Each field's value, in the function around the closure.
    values: Vec<HirExpr>,
    /// What the closure's function begins with: each variable, bound to its
    /// field.
    binds: Vec<HirStmt>,
    /// A variable the closure changes, if it changes any.
    changes: Option<String>,
}

/// Parameters that take any function, and what is given to them.
impl Checker<'_> {
    /// The type of the parameter `param` of `def` when it takes any
    /// function: its hidden generic parameter, whose [`Bound`] is noted.
    pub(crate) fn implicit_param(&mut self, def: DefId, param: &Param) -> Option<TypeRef> {
        let TypeShape::Function(func) = &param.ty.shape else {
            return None;
        };
        if !param.ty.takes_any_function() {
            return None;
        }
        let index = self.env.param(&implicit_name(&param.name))?;
        let function = self.resolve_function(func);
        let value = self.function_value(&param.ty, TypeRef::value(function));
        if value.is_error() {
            return Some(value);
        }

        let bound = Bound {
            function,
            scoped: func.is_scoped,
        };
        self.decls.bounds.insert((def, index), bound);
        Some(self.env_param(index))
    }

    /// What `ty` may be called as, when it is a parameter that takes any
    /// function.
    pub(crate) fn bound_of(&self, ty: TypeId) -> Option<Bound> {
        let TypeKind::Param { owner, index, .. } = self.types.kind(ty) else {
            return None;
        };
        let key = (*owner, *index as usize);
        self.decls.bounds.get(&key).copied()
    }

    /// Notes how the parameter `id`, declared `param`, is called: as it is
    /// declared, whatever the function was given.
    pub(crate) fn note_function_param(&mut self, fcx: &mut FnCx, id: LocalId, param: &Param) {
        if !param.ty.takes_any_function() {
            return;
        }
        let Some(index) = self.env.param(&implicit_name(&param.name)) else {
            return;
        };
        let owner = self.env.params[index].owner;
        let Some(bound) = self.decls.bounds.get(&(owner, index)).copied() else {
            return;
        };
        let function = TypeRef::value(bound.function);
        let args = self.env.args.clone();
        let function = self.types.substitute(function, &args);
        let bound = Bound {
            function: function.id,
            ..bound
        };
        fcx.stated.insert(id, bound);
    }

    /// The slots of the function type `ty`.
    pub(crate) fn function_slots(&self, ty: TypeId) -> Option<FuncSig> {
        match self.types.kind(ty) {
            TypeKind::Func {
                params, returns, ..
            } => Some(FuncSig {
                params: params.clone(),
                returns: returns.clone(),
            }),
            _ => None,
        }
    }

    /// The slots of a value of `ty` that is called, when it is one.
    pub(crate) fn called_slots(&mut self, ty: TypeId, span: Span) -> Option<FuncSig> {
        let (_, slots) = self.callable(ty, span)?.ok()?;
        Some(slots)
    }

    /// How a value of `ty` is called, and with what; `None` when it is
    /// nothing to call.
    fn callable(
        &mut self,
        ty: TypeId,
        span: Span,
    ) -> Option<Result<(Target, FuncSig), ErrorGuaranteed>> {
        if let Some(bound) = self.bound_of(ty) {
            let slots = self.function_slots(bound.function)?;
            return Some(Ok((Target::StandIn(bound.function), slots)));
        }
        let (def, args) = self.type_parts(ty)?;
        if Some(def) == self.res.plain_function() {
            let slots = self.function_slots(args.first()?.id)?;
            return Some(Ok((Target::Plain, slots)));
        }

        let call = match self.res.closure_of(def) {
            Some(ids) => ids.call,
            None => *self
                .res
                .def(def)
                .hooks()
                .iter()
                .find(|hook| self.res.def(**hook).name == CALL_HOOK)?,
        };
        let key = FuncKey { def: call, args };
        let mut sig = match self.request(key.clone(), span) {
            Ok(sig) if !sig.params.is_empty() => sig,
            // Its shape was reported where it is declared.
            Ok(_) => return Some(Err(self.diags.already_reported())),
            Err(error) => return Some(Err(error)),
        };
        let receiver = sig.params.remove(0);
        Some(Ok((Target::Func(key, receiver), sig)))
    }

    /// A call of `callee`, which is no function reference, described as
    /// `what`; `None` when it is nothing to call either.
    pub(crate) fn call_function_value(
        &mut self,
        fcx: &mut FnCx,
        callee: &HirExpr,
        what: &str,
        args: &[Expr],
        span: Span,
    ) -> Option<Result<Called, ErrorGuaranteed>> {
        let (target, actual) = match self.callable(callee.ty.id, callee.span)? {
            Ok(found) => found,
            Err(error) => return Some(Err(self.callee_failed(fcx, args, error))),
        };
        // One declared as `function (…) …` is called as that says.
        let stated = match &callee.kind {
            HirExprKind::Local(id) => fcx.stated.get(id),
            _ => None,
        };
        let slots = stated
            .and_then(|stated| self.function_slots(stated.function))
            .unwrap_or(actual);

        let mut receiver = None;
        if let Target::Func(_, first) = &target {
            let given = if callee.ty.is_ref {
                callee.clone()
            } else {
                borrow(callee.clone())
            };
            if given.ty.is_readonly && !first.is_readonly {
                let error = if self.threads.refused.contains(&callee.ty.id) {
                    // Refused as shared, for the same reason.
                    self.diags.already_reported()
                } else {
                    self.changes_readonly_function(fcx, &given, what, span)
                };
                return Some(Err(self.callee_failed(fcx, args, error)));
            }
            receiver = Some(given);
        }

        let checked = match self.check_args(fcx, &slots.params, args, span) {
            Ok(checked) => checked,
            Err(error) => return Some(Err(error)),
        };
        let callee = match target {
            Target::Func(key, _) => HirCallee::Func(key),
            Target::StandIn(ty) => HirCallee::Assumed {
                name: CALL_HOOK.to_owned(),
                ty,
            },
            Target::Plain => {
                let base = self.auto_deref(callee.clone());
                HirCallee::Value(Box::new(self.plain_address(base)))
            }
        };
        Some(Ok(Called::Call {
            callee,
            args: receiver.into_iter().chain(checked).collect(),
            outs: slots.returns,
        }))
    }

    /// The address in `base`, a plain function as a value.
    fn plain_address(&self, base: HirExpr) -> HirExpr {
        let fields = self.fields_of(base.ty.id).unwrap_or_default();
        let ty = fields.first().map_or(TypeRef::ERROR, |(_, ty)| *ty);
        let span = base.span;
        let kind = HirExprKind::Field {
            base: Box::new(base),
            index: 0,
        };
        HirExpr::new(ty, span, kind)
    }

    /// `E082` for a call at `span` that changes what `callee`, readonly
    /// here, keeps.
    fn changes_readonly_function(
        &mut self,
        fcx: &FnCx,
        callee: &HirExpr,
        what: &str,
        span: Span,
    ) -> ErrorGuaranteed {
        let diagnostic = Diagnostic::error(
            codes::E082,
            format!("calling {what} changes what it keeps, and it is readonly here"),
        )
        .label(span, true, "called here");
        let diagnostic = self.readonly_origin(Some(fcx), callee, diagnostic);
        self.diags.emit(diagnostic)
    }

    /// The function `arg` is, for a slot that takes any function that is as
    /// `wanted` says: a closure, a plain function's name or address, or a
    /// value that is called. Its type is the slot's from here on. What is
    /// wrong with it is reported, and the value poison.
    pub(crate) fn check_function(
        &mut self,
        fcx: &mut FnCx,
        arg: &Expr,
        wanted: &Wanted,
    ) -> HirExpr {
        let value = if let Expr::Closure(closure) = arg {
            self.check_closure(fcx, closure, wanted)
        } else {
            let names = matches!(
                arg,
                Expr::Ident(..) | Expr::Member { .. } | Expr::TypeApp(_) | Expr::Instance { .. }
            );
            let outer = std::mem::replace(&mut self.bare_function, names.then(|| arg.span()));
            let value = self.check_expr(fcx, arg, None);
            self.bare_function = outer;
            self.wrap_plain(value)
        };
        if value.ty.is_error() {
            return value;
        }

        let actual = match self.callable(value.ty.id, value.span) {
            Some(Ok((_, slots))) => slots,
            // `callable` met an error reported before.
            Some(Err(_)) => return HirExpr::poison(value.span),
            None => {
                self.not_a_function(&value);
                return HirExpr::poison(value.span);
            }
        };
        if !fits_wanted(&actual, wanted) {
            self.wrong_function(&actual, wanted, value.span);
            return HirExpr::poison(value.span);
        }
        let declared = root_local(&value).and_then(|id| fcx.stated.get(&id));
        let declared = declared.is_some_and(|bound| bound.scoped);
        if !wanted.scoped && (declared || self.borrows(value.ty.id)) {
            let diagnostic = Diagnostic::error(
                codes::E072,
                "this function is kept, so it cannot be one that borrows",
            )
            .label(value.span, true, "it borrows the variables it uses")
            .help(
                "write the closure here, so it owns what it uses, or take a `scoped function` \
                 where it is only called",
            );
            // One declared to borrow does whatever it is given.
            let involved = if declared { &[][..] } else { &[value.ty.id] };
            self.emit_involving(diagnostic, involved);
            return HirExpr::poison(value.span);
        }

        value
    }

    /// Whether a function of type `ty` borrows.
    fn borrows(&self, ty: TypeId) -> bool {
        self.is_scoped(ty) || self.bound_of(ty).is_some_and(|bound| bound.scoped)
    }

    /// `E010` for `value` where a function goes.
    fn not_a_function(&mut self, value: &HirExpr) -> ErrorGuaranteed {
        let found = self.show(value.ty);
        let diagnostic =
            Diagnostic::error(codes::E010, format!("expected a function, found `{found}`"))
                .label(value.span, true, "not a function")
                .help(
                    "a function's name, a closure (`(a) => …`) or a value whose \
                     structure has a `@call` hook goes here",
                );
        self.emit_involving(diagnostic, &[value.ty.id])
    }

    /// `E010` for a function with other slots than its place says.
    pub(crate) fn wrong_function(
        &mut self,
        actual: &FuncSig,
        wanted: &Wanted,
        span: Span,
    ) -> ErrorGuaranteed {
        let found = (actual.params.clone(), actual.returns.clone());
        let found = self.types.intern_func(found.0, found.1);
        let params: Vec<TypeRef> = wanted
            .params
            .iter()
            .enumerate()
            .map(|(index, want)| want.or(actual.params.get(index).copied()))
            .map(|ty| ty.unwrap_or(TypeRef::ERROR))
            .collect();
        let outs = wanted.outs.clone();
        let outs = outs.unwrap_or_else(|| actual.returns.clone());
        let want = self.types.intern_func(params, outs);

        let (want_text, found_text) = (self.show_id(want), self.show_id(found));
        let message = format!("expected `{want_text}`, found `{found_text}`");
        let diagnostic = Diagnostic::error(codes::E010, message).label(
            span,
            true,
            "a function with other parameters or outs",
        );
        self.emit_involving(diagnostic, &[want, found])
    }

    /// `value` as a function value: a plain function's address goes in
    /// `Resolved::plain_function`.
    fn wrap_plain(&mut self, value: HirExpr) -> HirExpr {
        if !value.ty.is_ref || !self.types.is_func(value.ty.id) {
            return value;
        }
        let Some(def) = self.res.plain_function() else {
            return value;
        };
        let function = TypeRef::value(value.ty.id);
        let ty = self.type_of_def(def, vec![function]);
        self.types.set_display_name(def, "function");
        let fields = vec![("function".to_owned(), value.ty)];
        self.lay_out_function(ty.id, fields, value.span);
        HirExpr::new(ty, value.span, HirExprKind::Struct(vec![value]))
    }

    /// Gives the type `ty` of a function value its fields.
    fn lay_out_function(&mut self, ty: TypeId, fields: Vec<(String, TypeRef)>, span: Span) {
        let spans = vec![span; fields.len()];
        let layout = Layout::Object { fields };
        // One too large is reported there.
        let state = match self.lay_out_type(ty, &layout, &spans) {
            Ok(()) => TypeState::Done,
            Err(_) => TypeState::Failed,
        };
        self.out.layouts.insert(ty, layout);
        self.layouts.type_states.insert(ty, state);
    }

    /// The value of a local whose type is written as the function type `ty`,
    /// with what that says of it; `None` when `ty` is another type.
    pub(crate) fn check_function_local(
        &mut self,
        fcx: &mut FnCx,
        ty: &AstType,
        value: &Expr,
    ) -> Option<(Bound, HirExpr)> {
        let TypeShape::Function(func) = &ty.shape else {
            return None;
        };
        if !ty.takes_any_function() {
            return None;
        }

        let function = self.resolve_function(func);
        let declared = self.function_value(ty, TypeRef::value(function));
        let args = self.env.args.clone();
        let declared = if declared.is_error() || args.is_empty() {
            declared
        } else {
            self.types.substitute(declared, &args)
        };
        let Some(slots) = self.function_slots(declared.id) else {
            // `function_value` reported it.
            let bound = Bound {
                function: declared.id,
                scoped: func.is_scoped,
            };
            return Some((bound, HirExpr::poison(value.span())));
        };

        let wanted = Wanted {
            params: slots.params.into_iter().map(Some).collect(),
            outs: Some(slots.returns),
            scoped: func.is_scoped,
        };
        let bound = Bound {
            function: declared.id,
            scoped: func.is_scoped,
        };
        Some((bound, self.check_function(fcx, value, &wanted)))
    }

    /// Whether a `@call` hook is its structure's only one and takes `self`
    /// by reference, as a value is called where it is.
    pub(crate) fn call_hook_ok(&self, key: &FuncKey, sig: &FuncSig) -> bool {
        let Some(owner) = self.res.def(key.def).parent else {
            return false;
        };
        let hooks = self.res.def(owner).hooks().iter();
        let count = hooks
            .filter(|id| self.res.def(**id).name == CALL_HOOK)
            .count();
        let of_owner = |ty: TypeId| self.type_parts(ty).is_some_and(|(def, _)| def == owner);
        let first = sig.params.first();
        count == 1
            && matches!(self.res.def(owner).kind, DefKind::Object { .. })
            && first.is_some_and(|first| first.is_ref && of_owner(first.id))
    }
}

/// Closures.
impl Checker<'_> {
    /// `E105` for a closure where nothing says what function is wanted.
    pub(crate) fn closure_out_of_place(
        &mut self,
        closure: &Closure,
        expected: Option<TypeId>,
    ) -> HirExpr {
        if expected.is_some_and(|expected| self.types.is_func(expected)) {
            let message = "a closure has no address, which a `ref function` is";
            let diagnostic = Diagnostic::error(codes::E105, message)
                .label(closure.keyword, true, "a `ref function` goes here")
                .help(
                    "write a function of its own and give its address, `ref name`, or take a \
                     `function (…) …`, with no `ref`",
                );
            self.diags.emit(diagnostic);
            return HirExpr::poison(closure.span);
        }
        let diagnostic =
            Diagnostic::error(codes::E105, "a closure needs a place that takes a function")
                .label(closure.keyword, true, "nothing here says what it is for")
                .help(
                    "pass it to a parameter of type `function (…) …` or `scoped function \
                     (…) …`, or name it: `add: function (a: Int, b: Int) Int => a + b`",
                );
        self.diags.emit(diagnostic);
        HirExpr::poison(closure.span)
    }

    /// The closure written in the function `fcx`: a value of its own type,
    /// whose function is checked here, in the environment around it.
    fn check_closure(&mut self, fcx: &mut FnCx, closure: &Closure, wanted: &Wanted) -> HirExpr {
        let span = closure.span;
        let Some(ids) = self.res.closure(span) else {
            return self.closure_out_of_place(closure, None);
        };
        if closure.decl.failures.is_some() {
            let diagnostic = Diagnostic::error(codes::E057, "a closure cannot fail")
                .label(closure.keyword, true, "declared with `else` outs")
                .help("handle the failure in it, or give back a `Result`");
            self.diags.emit(diagnostic);
            return HirExpr::poison(span);
        }
        let Some(params) = self.closure_params(closure, wanted) else {
            return HirExpr::poison(span);
        };

        let def = if wanted.scoped {
            ids.scoped
        } else {
            ids.owning
        };
        let args = self.env.args.clone();
        let ty = self.type_of_def(def, args.clone());
        self.types.set_display_name(def, "closure");
        let key = FuncKey {
            def: ids.call,
            args,
        };
        self.enter_closure(&key, span);

        let mut inner = FnCx::new(span);
        inner.assumed.clone_from(&fcx.assumed);
        let receiver = inner.hidden(TypeRef::reference(ty.id), closure.keyword);
        let captures = capture(fcx, &mut inner, closure);
        inner.open(span);
        let outer_key = self.env.key.replace(key.clone());
        let mut locals = vec![receiver];
        for (param, ty) in closure.decl.params.iter().zip(params) {
            locals.push(self.closure_slot(&mut inner, param, ty, true));
        }
        let body = self.closure_body(&mut inner, closure, &locals[1..], wanted);
        self.env.key = outer_key;
        let Some((mut body, returns)) = body else {
            return HirExpr::poison(span);
        };

        let used = self.closure_fields(fcx, &mut inner, &captures, &mut body, closure, wanted);
        let Some(used) = used else {
            return HirExpr::poison(span);
        };
        self.lay_out_function(ty.id, used.fields, span);
        inner.locals[receiver.0 as usize].ty = TypeRef::reference_of(ty.id, used.changes.is_none());
        if let Some(name) = used.changes {
            self.threads.changes.insert(ty.id, name);
        }
        body.stmts.splice(0..0, used.binds);

        self.leave_closure(HirFunc {
            key,
            params: locals,
            returns,
            failure: None,
            locals: inner.locals,
            body: Some(body),
            inline: matches!(closure.decl.body, Some(FuncBody::Inline(_))),
            flags: Vec::new(),
            slots: Vec::new(),
            ruled_out: inner.ruled_out,
            span,
        });
        HirExpr::new(ty, span, HirExprKind::Struct(used.values))
    }

    /// The type of each parameter of `closure`: as written, else as wanted.
    fn closure_params(&mut self, closure: &Closure, wanted: &Wanted) -> Option<Vec<TypeRef>> {
        let params = &closure.decl.params;
        if params.len() != wanted.params.len() {
            let count = |count: usize| match count {
                1 => "1 parameter".to_owned(),
                count => format!("{count} parameters"),
            };
            let (want, found) = (count(wanted.params.len()), count(params.len()));
            let message = format!("a function with {want} goes here, and this closure has {found}");
            let diagnostic = Diagnostic::error(codes::E022, message).label(
                closure.keyword,
                true,
                format!("has {found}"),
            );
            self.diags.emit(diagnostic);
            return None;
        }

        let mut types = Vec::with_capacity(params.len());
        for (param, want) in params.iter().zip(&wanted.params) {
            types.push(match want {
                _ if !matches!(param.ty.shape, TypeShape::Omitted) => {
                    self.resolve_slot_type(&param.ty)
                }
                // Nothing may have come to a value of the type before.
                Some(want) => match self.ensure_type(*want, param.span) {
                    Ok(()) => *want,
                    Err(_) => TypeRef::ERROR,
                },
                None => {
                    let name = &param.name;
                    let message = format!("cannot tell what type `{name}` has");
                    let diagnostic = Diagnostic::error(codes::E105, message)
                        .label(param.span, true, "nothing here says")
                        .help(format!("write it: `{name}: Type`"));
                    self.diags.emit(diagnostic);
                    TypeRef::ERROR
                }
            });
        }
        types.iter().all(|ty| !ty.is_error()).then_some(types)
    }

    /// Declares the parameter or out `slot` of a closure.
    fn closure_slot(
        &mut self,
        inner: &mut FnCx,
        slot: &Param,
        ty: TypeRef,
        is_param: bool,
    ) -> LocalId {
        if slot.name.is_empty() {
            return inner.hidden(ty, slot.span);
        }
        let id = self.declare(inner, &slot.name, ty, slot.span);
        if is_param {
            inner.params.insert(id);
        } else {
            inner.signature_only.insert(id);
        }
        id
    }

    /// Checks a closure's body: its block, and its outs.
    fn closure_body(
        &mut self,
        inner: &mut FnCx,
        closure: &Closure,
        params: &[LocalId],
        wanted: &Wanted,
    ) -> Option<(HirBlock, Vec<LocalId>)> {
        let decl = &closure.decl;
        let mut returns = Vec::new();
        for out in &decl.returns {
            let ty = self.resolve_slot_type(&out.ty);
            returns.push(self.closure_slot(inner, out, ty, false));
        }

        let expr = match decl.body.as_ref()? {
            FuncBody::Inline(expr) => expr,
            FuncBody::Block(block) => {
                let wanted = wanted.outs.iter().flatten().next();
                if let Some(out) = wanted.filter(|_| !closure.writes_outs) {
                    self.out_without_name(closure, *out);
                    return None;
                }
                let mut stmts = Vec::new();
                self.note_begins(closure.keyword, &mut stmts);
                self.note_given(inner, params, &mut stmts);
                self.check_stmts(inner, &block.stmts, &mut stmts);
                let span = block.span;
                return Some((HirBlock { stmts, span }, returns));
            }
        };

        let span = expr.span();
        let gives_nothing = if closure.writes_outs {
            decl.returns.is_empty()
        } else {
            wanted.outs.as_ref().is_some_and(Vec::is_empty)
        };
        if gives_nothing {
            let mut stmts = Vec::new();
            self.check_expr_stmt(inner, expr, &mut stmts);
            return Some((HirBlock { stmts, span }, returns));
        }
        if !closure.writes_outs {
            let Some(outs) = &wanted.outs else {
                return Some(self.closure_value(inner, expr));
            };
            returns.extend(outs.iter().map(|ty| inner.hidden(*ty, span)));
        }
        Some((self.check_inline_body(inner, expr, &returns), returns))
    }

    /// The body `=> expr` of a closure whose out nothing says: the value
    /// does.
    fn closure_value(&mut self, inner: &mut FnCx, expr: &Expr) -> (HirBlock, Vec<LocalId>) {
        let span = expr.span();
        let value = self.check_expr(inner, expr, None);
        let out = inner.hidden(value.ty, span);
        let assign = HirStmt::Assign {
            place: local_expr(out, value.ty, span),
            value,
            old: HirOld::Full,
        };
        let stmts = vec![assign];
        (HirBlock { stmts, span }, vec![out])
    }

    /// `E105` for a closure with a block where a function that gives an
    /// `out` goes.
    fn out_without_name(&mut self, closure: &Closure, out: TypeRef) -> ErrorGuaranteed {
        let shown = self.show(out);
        let diagnostic = Diagnostic::error(codes::E105, "this closure does not name its out")
            .label(
                closure.keyword,
                true,
                format!("a function that gives a `{shown}` goes here"),
            )
            .help(format!(
                "name the out, `(…) result: {shown} {{ … }}`, or give one value, \
                 `(…) => value`"
            ));
        self.diags.emit(diagnostic)
    }

    /// Registers the closure's function before its body is checked, so what
    /// the body asks for is traced through it.
    fn enter_closure(&mut self, key: &FuncKey, span: Span) {
        let parent = self.env.key.clone();
        let recursion = parent
            .as_ref()
            .and_then(|parent| self.work.instances.get(parent))
            .map(|parent| parent.recursion.clone())
            .unwrap_or_default();
        let origin = (parent, span);
        let instance = Instance {
            sig: FuncSig {
                params: Vec::new(),
                returns: Vec::new(),
            },
            origin: Some(origin.clone()),
            recursion,
            serial: self.work.generic_instances,
            state: State::Done,
        };
        self.work.instances.insert(key.clone(), instance);
        self.generics.origins.insert(key.clone(), vec![origin]);
    }

    /// Records the finished function of a closure, after its ownership is
    /// decided.
    fn leave_closure(&mut self, mut func: HirFunc) {
        let slots =
            |ids: &[LocalId]| -> Vec<TypeRef> { ids.iter().map(|id| func.local(*id).ty).collect() };
        let sig = FuncSig {
            params: slots(&func.params),
            returns: slots(&func.returns),
        };
        if let Some(instance) = self.work.instances.get_mut(&func.key) {
            instance.sig = sig;
        }
        if !self.diags.holds_error() {
            self.check_places(&mut func);
        }

        if let Some(&index) = self.work.func_index.get(&func.key) {
            self.out.funcs[index] = func;
            return;
        }
        self.record_func(func);
    }

    /// The fields of a closure: a variable for each of `captures` its `body`
    /// uses. One it only reads is readonly, in the body too.
    fn closure_fields(
        &mut self,
        outer: &FnCx,
        inner: &mut FnCx,
        captures: &[Capture],
        body: &mut HirBlock,
        closure: &Closure,
        wanted: &Wanted,
    ) -> Option<Captured> {
        let mut uses: HashMap<LocalId, Uses> = HashMap::default();
        for capture in captures {
            uses.insert(capture.inner, Uses::default());
        }
        let mut lent = HashSet::default();
        body.walk_exprs(&mut |expr| self.note_uses(expr, &mut uses, &mut lent));
        note_assigned(body, &mut uses);

        let mut fields = Captured::default();
        let mut only_read = HashSet::default();
        let mut uses_shown = Vec::new();
        let mut failed = false;
        for capture in captures {
            let id = capture.inner;
            let found = &uses[&id];
            if found.named == 0 {
                // Something else in it has that name: a field, or a local
                // of its own.
                inner.locals[id.0 as usize].name.clear();
                continue;
            }
            if !self.types.is_opaque_ref(inner.ty(id)) {
                if found.changed || found.named > found.read {
                    let local = &inner.locals[id.0 as usize];
                    // A closure it calls changes a variable of its own.
                    let name = self.threads.changes.get(&local.ty.id);
                    let name = name.unwrap_or(&local.name);
                    if !local.ty.is_readonly {
                        fields.changes.get_or_insert_with(|| name.clone());
                    }
                } else {
                    only_read.insert(id);
                    let local = &mut inner.locals[id.0 as usize];
                    local.ty = local.ty.with_readonly(true);
                }
            }

            let local = &inner.locals[id.0 as usize];
            uses_shown.push((local.name.clone(), !local.ty.is_readonly));
            if !wanted.scoped && found.named == found.set {
                if let Some(at) = found.set_at {
                    self.changes_own_copy(outer, capture, closure, at);
                }
            }
            let value = if wanted.scoped {
                Some(borrow_capture(outer, inner, capture, closure.span))
            } else {
                self.own_capture(outer, capture, closure)
            };
            match value {
                // Its declaration has the error, and a field of no type has no size.
                Some(value) if value.ty.is_error() => {
                    self.diags.note_poison();
                    failed = true;
                }
                Some(value) => fields.add(inner, id, value, closure.keyword),
                None => failed = true,
            }
        }
        self.out.closures.push(ClosureSite {
            keyword: closure.keyword,
            borrows: wanted.scoped,
            uses: uses_shown,
        });
        if failed {
            return None;
        }

        if fields.changes.is_none() {
            only_read.insert(CLOSURE);
        }
        let mut only_read = |expr: &mut HirExpr| {
            if matches!(expr.kind, HirExprKind::Local(id) if only_read.contains(&id)) {
                expr.ty = expr.ty.with_readonly(true);
            }
        };
        body.walk_exprs_mut(&mut only_read);
        for bind in &mut fields.binds {
            if let HirStmt::Let { value, .. } = bind {
                value.walk_mut(&mut only_read);
            }
        }
        Some(fields)
    }

    /// `W001` for a closure that is kept and sets a variable, at `at`, that
    /// it never reads: only its own copy changes, and nothing sees that.
    fn changes_own_copy(&mut self, outer: &FnCx, capture: &Capture, closure: &Closure, at: Span) {
        let name = &outer.locals[capture.outer.0 as usize].name;
        let message =
            format!("this changes the closure's own copy of `{name}`, which nothing reads");
        let diagnostic = Diagnostic::warning(codes::W001, message)
            .label(at, true, "set here")
            .label(
                closure.keyword,
                false,
                "this closure is kept, so it has copies of what it uses",
            )
            .label(
                outer.decl_span(capture.outer),
                false,
                "this one stays as it is",
            )
            .help(format!(
                "to change `{name}` itself, share it: a `Shared`, an atomic or a `Sync.Channel`"
            ));
        self.diags.warn(diagnostic);
    }

    /// The value a closure that owns what it uses takes of a variable;
    /// `None` after `E106` for one that borrows.
    fn own_capture(
        &mut self,
        outer: &FnCx,
        capture: &Capture,
        closure: &Closure,
    ) -> Option<HirExpr> {
        let value = outer.named(capture.outer, closure.span);
        let ty = value.ty;
        if self.types.is_opaque_ref(ty) || !(ty.is_ref || self.borrows(ty.id)) {
            return Some(value);
        }

        let name = outer.locals[capture.outer.0 as usize].name.clone();
        let shown = self.show(ty);
        let help = if ty.is_ref {
            "put the value it needs in a variable before it, and use that"
        } else {
            "use what it borrows from instead"
        };
        let message =
            format!("this closure is kept, so it cannot use `{name}`, which only borrows");
        let diagnostic = Diagnostic::error(codes::E106, message)
            .label(closure.keyword, true, format!("uses `{name}`"))
            .label(
                outer.decl_span(capture.outer),
                false,
                format!("`{name}` is a `{shown}`"),
            )
            .help(help);
        self.diags.emit(diagnostic);
        None
    }

    /// Counts how `expr` names or changes one of the captured variables
    /// `uses`. An expression comes before those in it, so a `ref` given
    /// where it is only read is in `lent` by the time it does.
    fn note_uses(
        &self,
        expr: &HirExpr,
        uses: &mut HashMap<LocalId, Uses>,
        lent: &mut HashSet<*const HirExpr>,
    ) {
        match &expr.kind {
            HirExprKind::Local(id) => {
                if let Some(found) = uses.get_mut(id) {
                    found.named += 1;
                }
            }
            HirExprKind::Deref(inner) => note_read(inner, uses),
            HirExprKind::RefOf(place) => {
                if !expr.ty.is_readonly && !lent.contains(&std::ptr::from_ref(expr)) {
                    note_changed(place, uses);
                }
            }
            HirExprKind::Call { callee, args, .. } => {
                let params = self.params_of(callee);
                for (arg, param) in args.iter().zip(&params) {
                    if param.is_readonly {
                        note_read(arg, uses);
                        lent.insert(std::ptr::from_ref(arg));
                    }
                }
            }
            HirExprKind::Format(format) => {
                for hole in &format.holes {
                    let params = self.params_of(&hole.format);
                    if params.first().is_some_and(|param| param.is_readonly) {
                        note_read(&hole.value, uses);
                        lent.insert(std::ptr::from_ref(&hole.value));
                    }
                }
            }
            _ => {}
        }
    }

    /// The parameters of `callee`, as far as they are known.
    fn params_of(&self, callee: &HirCallee) -> Vec<TypeRef> {
        let slots = match callee {
            HirCallee::Func(key) => {
                let instance = self.work.instances.get(key);
                instance.map(|instance| instance.sig.clone())
            }
            HirCallee::Value(value) => self.function_slots(value.ty.id),
            HirCallee::Assumed { ty, .. } => self.function_slots(*ty),
            HirCallee::Intrinsic(_) => None,
        };
        slots.map_or_else(Vec::new, |slots| slots.params)
    }

    /// `E106` for the variable `place` stands for, set to point elsewhere at
    /// `span` in a closure: only the closure's own copy would change.
    pub(crate) fn repoints_capture(
        &mut self,
        fcx: &FnCx,
        place: &HirExpr,
        span: Span,
    ) -> Result<(), ErrorGuaranteed> {
        let HirExprKind::Local(id) = place.kind else {
            return Ok(());
        };
        if !fcx.captured.contains_key(&id) {
            return Ok(());
        }
        let name = &fcx.locals[id.0 as usize].name;
        let message = format!("a closure cannot make `{name}` point elsewhere");
        let diagnostic = Diagnostic::error(codes::E106, message)
            .label(span, true, "set here")
            .label(
                fcx.decl_span(id),
                false,
                "a variable of the function around it",
            )
            .help("give the reference back as the closure's out, and set it where it is called");
        Err(self.diags.emit(diagnostic))
    }
}

impl Captured {
    /// Adds a field of `value` for the captured variable `id` of the
    /// closure `inner`.
    fn add(&mut self, inner: &FnCx, id: LocalId, value: HirExpr, span: Span) {
        let this = local_expr(CLOSURE, inner.ty(CLOSURE), span);
        let this = HirExpr::new(this.ty.deref(), span, HirExprKind::Deref(Box::new(this)));
        let field = HirExprKind::Field {
            base: Box::new(this),
            index: u32::try_from(self.fields.len()).unwrap_or(u32::MAX),
        };
        let field = HirExpr::new(value.ty, span, field);
        let bound = if value.ty.is_ref {
            field
        } else {
            HirExpr::new(inner.ty(id), span, HirExprKind::RefOf(Box::new(field)))
        };

        self.binds.push(HirStmt::Let {
            local: id,
            value: bound,
        });
        let name = inner.locals[id.0 as usize].name.clone();
        self.fields.push((name, value.ty));
        self.values.push(value);
    }
}

/// Declares what stands for each variable of `outer` that `closure` names: a
/// reference to it, so it is read and changed by its name.
fn capture(outer: &FnCx, inner: &mut FnCx, closure: &Closure) -> Vec<Capture> {
    let mut captures = Vec::new();
    for name in closure.names.iter() {
        let Some(id) = outer.lookup(name) else {
            continue;
        };
        let ty = outer.ty(id);
        let ty = if ty.is_ref || ty.is_error() {
            ty
        } else {
            TypeRef::reference_of(ty.id, outer.fixed.contains(&id))
        };
        let local = inner.hidden(ty, outer.locals[id.0 as usize].span);
        inner.locals[local.0 as usize].name.clone_from(name);
        inner.local_scopes[local.0 as usize] = outer.scope_of(id);
        inner.scopes[0].insert(name.clone(), local);
        inner.captured.insert(local, outer.ty(id));
        if outer.params.contains(&id) {
            inner.params.insert(local);
        }
        if let Some(stated) = outer.stated.get(&id) {
            inner.stated.insert(local, *stated);
        }
        captures.push(Capture {
            outer: id,
            inner: local,
        });
    }
    captures
}

/// The reference to a variable that a closure which borrows takes.
fn borrow_capture(outer: &FnCx, inner: &FnCx, capture: &Capture, span: Span) -> HirExpr {
    let value = outer.named(capture.outer, span);
    let ty = inner.ty(capture.inner);
    if value.ty.is_ref {
        return HirExpr { ty, ..value };
    }
    HirExpr::new(ty, span, HirExprKind::RefOf(Box::new(value)))
}

/// Whether `actual` can be called wherever a function as `wanted` can, as
/// far as that says.
pub(crate) fn fits_wanted(actual: &FuncSig, wanted: &Wanted) -> bool {
    let fits = |(want, found): (&Option<TypeRef>, &TypeRef)| {
        want.is_none_or(|want| slots_fit(&[*found], &[want]))
    };
    let outs = wanted.outs.as_ref();
    wanted.params.len() == actual.params.len()
        && wanted.params.iter().zip(&actual.params).all(fits)
        && outs.is_none_or(|outs| outs_fit(&actual.returns, outs))
}

/// Counts `expr` as only read when it is a captured variable.
fn note_read(expr: &HirExpr, uses: &mut HashMap<LocalId, Uses>) {
    if let HirExprKind::Local(id) = expr.kind {
        if let Some(found) = uses.get_mut(&id) {
            found.read += 1;
        }
    }
}

/// Notes that `place`, or something in it, may change.
fn note_changed(place: &HirExpr, uses: &mut HashMap<LocalId, Uses>) {
    let mut place = place;
    loop {
        match &place.kind {
            HirExprKind::Field { base, .. } => place = base,
            HirExprKind::Deref(inner) | HirExprKind::Move(inner) => place = inner,
            HirExprKind::Local(id) => {
                if let Some(found) = uses.get_mut(id) {
                    found.changed = true;
                }
                return;
            }
            _ => return,
        }
    }
}

/// Notes a statement that sets `place` to `value`.
fn note_set(place: &HirExpr, value: &HirExpr, uses: &mut HashMap<LocalId, Uses>) {
    let Some(id) = root_local(place) else {
        return;
    };
    let Some(found) = uses.get_mut(&id) else {
        return;
    };
    found.set_at.get_or_insert(place.span);
    let mut count = |expr: &HirExpr| {
        found.set += usize::from(matches!(expr.kind, HirExprKind::Local(named) if named == id));
    };
    place.walk(&mut count);
    value.walk(&mut count);
}

/// Notes every place `block` assigns, or captures a reference to.
fn note_assigned(block: &HirBlock, uses: &mut HashMap<LocalId, Uses>) {
    for stmt in &block.stmts {
        match stmt {
            HirStmt::Assign { place, value, .. } => {
                note_changed(place, uses);
                note_set(place, value, uses);
            }
            HirStmt::If { then, els, .. } => {
                note_assigned(then, uses);
                note_assigned(els, uses);
            }
            HirStmt::Loop(body) | HirStmt::Block(body) => note_assigned(body, uses),
            HirStmt::Match {
                scrutinee,
                arms,
                els,
            } => {
                if arms.iter().any(|arm| arm.by_ref) {
                    note_changed(scrutinee, uses);
                }
                for arm in arms {
                    note_assigned(&arm.body, uses);
                }
                note_assigned(els, uses);
            }
            _ => {}
        }
    }
}
