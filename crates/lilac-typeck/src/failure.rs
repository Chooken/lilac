//! Functions that can fail (`value: T else error: E`): `fail`, and the
//! three places a call of one is handled: a guard
//! (`a: A = f() else -> e: E { … }`, or `a = f() else …`), a capture `if`
//! (`if f() -> a: A { … } else -> e: E { … }`) and so a `loop if`. A call
//! anywhere else is `E057` ([`Checker::func_call`]).
//!
//! A function that can fail has one more out after its success and
//! failure outs, a `@bit8` flag (`HirFunc::failure`): set at entry and
//! cleared by `fail`. A guard or capture `if` binds every out of its call
//! to a hidden local, branches on the flag, and binds its captures from
//! those locals by position.

use lilac_ast::{Block, Expr, LetBinding, Param, Stmt};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::{HirBlock, HirCallee, HirExpr, HirExprKind, HirOld, HirStmt, LocalId, ValueSite};
use lilac_span::Span;
use lilac_ty::{Builtin, TypeId, TypeKind, TypeRef};

use crate::body::{empty_block, local_expr, moved_local, set_flag, FnCx};
use crate::calls::Called;
use crate::readonly::Slot;
use crate::reflect::{is_member_test, Facts};
use crate::Checker;

/// Whether an `else` is `break` and nothing more.
fn only_breaks(els: &Stmt) -> bool {
    match els {
        Stmt::Break { .. } => true,
        Stmt::Block(block) => matches!(block.stmts.as_slice(), [Stmt::Break { .. }]),
        _ => false,
    }
}

/// The checked call of a guard or capture `if`.
pub(crate) enum Subject {
    /// A call of a function that can fail.
    Fails(FailingCall),
    /// A call of a function that cannot.
    Call {
        /// The call, valued as its first out (the rest drop).
        call: HirExpr,
        /// Its outs.
        outs: Vec<TypeRef>,
        /// The function, for messages.
        name: String,
    },
    /// Not a call.
    Value(HirExpr),
}

/// What follows a guard's `else`.
#[derive(Clone, Copy)]
pub(crate) struct GuardElse<'a> {
    /// The failure-out bindings.
    pub captures: &'a [Param],
    /// Whether it is `else fail`.
    pub passes_on: bool,
    /// The block (or the `fail`).
    pub body: &'a Block,
}

/// What an `if` decides by ([`Checker::check_head`]).
pub(crate) enum Head {
    /// A call of a function that can fail.
    Fails(FailingCall),
    /// A `@bit8` condition, and what it proves.
    Cond(HirExpr, Facts),
}

/// A hidden local holding an out of a call that can fail, with its type.
pub(crate) type Bound = (LocalId, TypeRef);

/// `body` with what the `Let`s and `MultiLet`s of `stmts` bind in scope.
pub(crate) fn bound(stmts: Vec<HirStmt>, body: HirExpr) -> HirExpr {
    stmts.into_iter().rev().fold(body, |body, stmt| {
        let (locals, value) = match stmt {
            HirStmt::Let { local, value } => (vec![local], value),
            HirStmt::MultiLet { locals, call } => (locals, call),
            _ => lilac_error::bug!(body.span, "not a binding"),
        };
        HirExpr::new(
            body.ty,
            body.span,
            HirExprKind::Bind {
                locals,
                value: Box::new(value),
                body: Box::new(body),
                drops: Vec::new(),
            },
        )
    })
}

/// A call of a function that can fail, with every out.
pub(crate) struct FailingCall {
    /// The call (an `HirExprKind::Call` over every out).
    call: HirExpr,
    /// The success outs, the failure outs, then the flag.
    outs: Vec<TypeRef>,
    /// How many outs are success outs.
    success: usize,
    /// The function, for messages.
    name: String,
}

impl FailingCall {
    /// The call `call`, whose outs are `outs`, the first of them its success
    /// out. `name` is for messages.
    pub(crate) fn of_one(call: HirExpr, outs: Vec<TypeRef>, name: &str) -> Self {
        Self {
            call,
            outs,
            success: 1,
            name: name.to_owned(),
        }
    }

    /// How many outs are failure outs.
    fn failure(&self) -> usize {
        self.outs.len() - self.success - 1
    }
}

impl Checker<'_> {
    /// How many of a call's outs are success outs, when its callee can fail.
    pub(crate) fn success_outs(&self, callee: &HirCallee) -> Option<usize> {
        match callee {
            HirCallee::Func(key) => {
                let decl = self.res.def(key.def).func()?;
                decl.failures.as_ref().map(|_| decl.returns.len())
            }
            HirCallee::Assumed { ty, .. } => match self.types.kind(*ty) {
                TypeKind::Func {
                    returns,
                    failures: Some(_),
                    ..
                } => Some(returns.len()),
                _ => None,
            },
            HirCallee::Value(_) | HirCallee::Intrinsic(_) => None,
        }
    }

    /// `fail`: clears the flag and leaves.
    pub(crate) fn check_fail(&mut self, fcx: &FnCx, span: Span, out: &mut Vec<HirStmt>) {
        let Some(flag) = fcx.fail_flag else {
            self.diags.emit(
                Diagnostic::error(codes::E058, "`fail` outside a function that can fail")
                    .label(span, true, "this function cannot fail")
                    .help(
                        "declare failure outs after `else` in the signature: \
                         `function (...) value: T else error: E` (or `else nothing`)",
                    ),
            );
            out.push(HirStmt::Return(span));
            return;
        };
        out.push(set_flag(flag, false, span));
        out.push(HirStmt::Fail(span));
    }

    /// Checks `value`, the call of a guard or capture `if`: the one call
    /// allowed to fail here.
    fn check_subject(
        &mut self,
        fcx: &mut FnCx,
        value: &Expr,
        expected: Option<TypeId>,
    ) -> Result<Subject, ErrorGuaranteed> {
        let span = value.span();
        let outer = fcx.handled.replace(span);
        let result = match value {
            Expr::Call {
                callee,
                generic_args,
                args,
                span,
            } => self.check_call(fcx, callee, generic_args, args, *span, expected),
            Expr::Construct {
                function,
                member_span,
                generic_args,
                args,
                span,
            } => self.construct_call(
                fcx,
                function,
                *member_span,
                generic_args,
                args,
                *span,
                expected,
            ),
            _ => {
                fcx.handled = outer;
                return Ok(Subject::Value(self.check_expr(fcx, value, expected)));
            }
        };
        fcx.handled = outer;
        let (callee, args, outs) = match result? {
            Called::Call { callee, args, outs } => (callee, args, outs),
            Called::Value(value) => return Ok(Subject::Value(value)),
        };
        let name = match &callee {
            HirCallee::Func(key) => self.function_name(key.def),
            HirCallee::Value(_) => "this function reference".to_owned(),
            HirCallee::Assumed { name, .. } => name.clone(),
            HirCallee::Intrinsic(_) => match value {
                Expr::Call { callee, .. } => match &**callee {
                    Expr::Ident(name, _) => name.clone(),
                    _ => "this intrinsic".to_owned(),
                },
                _ => "this intrinsic".to_owned(),
            },
        };
        let success = self.success_outs(&callee);
        let call = HirExpr::new(
            outs.first().copied().unwrap_or(TypeRef::ERROR),
            span,
            HirExprKind::Call {
                callee,
                args,
                rest: outs.get(1..).unwrap_or_default().to_vec(),
            },
        );
        Ok(match success {
            Some(success) => Subject::Fails(FailingCall {
                call,
                outs,
                success,
                name,
            }),
            None => Subject::Call { call, outs, name },
        })
    }

    /// `if cond [-> captures] { } [else [-> captures] …]`: a capture `if`
    /// when `cond` is a call that can fail, else a plain one. As a
    /// `loop`'s statement (`FnCx::implicit_break`), a chain with no final
    /// `else` ends with `else break`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn check_if(
        &mut self,
        fcx: &mut FnCx,
        cond: &Expr,
        captures: &[Param],
        then: &Block,
        else_captures: &[Param],
        els: Option<&Stmt>,
        span: Span,
        out: &mut Vec<HirStmt>,
    ) {
        // Taken here so no `if` inside the condition or the `then` block
        // sees it, and given back to the `else` only when it continues the
        // chain.
        let implicit = std::mem::take(&mut fcx.implicit_break);
        if let Some(els) =
            els.filter(|els| implicit && else_captures.is_empty() && only_breaks(els))
        {
            let end = els.span().hi.0;
            self.out
                .needless_breaks
                .push(Span::new(then.span.hi.0, end, then.span.file));
        }
        let implicit =
            (implicit && matches!(els, None | Some(Stmt::If { .. }))).then(|| cond.span());
        let first_capture = captures.first().or(else_captures.first());
        let (cond, facts) = match self.check_head(fcx, cond, first_capture) {
            Head::Cond(cond, facts) => (cond, facts),
            Head::Fails(call) => {
                self.check_capture_if(
                    fcx,
                    &call,
                    captures,
                    then,
                    else_captures,
                    els,
                    implicit,
                    span,
                    out,
                );
                fcx.proved.clear();
                return;
            }
        };
        let mark = self.assume(fcx, &facts.when_true);
        let then = self.captured_block(fcx, then, captures, &[]);
        self.unassume(fcx, mark);
        let mark = self.assume(fcx, &facts.when_false);
        let els = self.else_block(fcx, els, else_captures, &[], implicit, span);
        self.unassume(fcx, mark);
        fcx.proved = facts.after(&then, &els);
        out.push(HirStmt::If { cond, then, els });
    }

    /// What an `if` decides by: a call that can fail, or a condition, on
    /// which `first_capture` is `E062`.
    pub(crate) fn check_head(
        &mut self,
        fcx: &mut FnCx,
        cond: &Expr,
        first_capture: Option<&Param>,
    ) -> Head {
        let mut facts = Facts::default();
        let cond = if matches!(cond, Expr::Call { .. }) && !is_member_test(cond) {
            match self.check_subject(fcx, cond, None) {
                Ok(Subject::Fails(call)) => return Head::Fails(call),
                Ok(Subject::Call { call, name, .. }) if first_capture.is_some() => {
                    self.no_captures(first_capture, &call, &name);
                    HirExpr::poison(call.span)
                }
                Ok(Subject::Call { call, outs, .. }) if outs.is_empty() => {
                    self.diags.emit(
                        Diagnostic::error(codes::E022, "this call returns no value").label(
                            call.span,
                            true,
                            "a condition is expected here",
                        ),
                    );
                    HirExpr::poison(call.span)
                }
                Ok(Subject::Call { call, .. } | Subject::Value(call)) => {
                    if self.options.meaning {
                        let (span, ty) = (call.span, call.ty);
                        self.out.meaning.values.push(ValueSite { span, ty });
                    }
                    let (cond, proved) = self.read_through(call, "if");
                    facts = proved;
                    cond
                }
                Err(_) => HirExpr::poison(cond.span()),
            }
        } else {
            let (cond, proved) = self.check_condition(fcx, cond, "if");
            facts = proved;
            cond
        };
        if !cond.ty.is_error() {
            self.no_captures(first_capture, &cond, "the condition");
        }
        Head::Cond(cond, facts)
    }

    /// Captures on `cond`, which cannot fail, are `E062`.
    fn no_captures(&mut self, captured: Option<&Param>, cond: &HirExpr, name: &str) {
        let Some(first) = captured else {
            return;
        };
        let name = if name.starts_with("the ") {
            name.to_owned()
        } else {
            format!("`{name}`")
        };
        self.diags.emit(
            Diagnostic::error(
                codes::E062,
                format!("{name} cannot fail, so it has no captures"),
            )
            .label(first.span, true, "nothing to capture")
            .label(cond.span, false, "this cannot fail")
            .help("bind its value before the `if`: `value: T = ...`"),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn check_capture_if(
        &mut self,
        fcx: &mut FnCx,
        call: &FailingCall,
        captures: &[Param],
        then: &Block,
        else_captures: &[Param],
        els: Option<&Stmt>,
        implicit: Option<Span>,
        span: Span,
        out: &mut Vec<HirStmt>,
    ) {
        let mut stmts = Vec::new();
        let (flag, successes, failures) =
            self.split_outs(fcx, call, captures, else_captures, &mut stmts);
        let then = self.captured_block(fcx, then, captures, &successes);
        let els = self.else_block(fcx, els, else_captures, &failures, implicit, span);
        stmts.push(HirStmt::If {
            cond: flag,
            then,
            els,
        });
        out.push(HirStmt::Block(HirBlock { stmts, span }));
    }

    /// Binds every out of `call`, an `if`'s, to a hidden local, in `out`: the
    /// flag as a condition, then the success and the failure outs.
    pub(crate) fn split_outs(
        &mut self,
        fcx: &mut FnCx,
        call: &FailingCall,
        captures: &[Param],
        else_captures: &[Param],
        out: &mut Vec<HirStmt>,
    ) -> (HirExpr, Vec<Bound>, Vec<Bound>) {
        self.capture_count(captures, call.success, "success", call);
        self.capture_count(else_captures, call.failure(), "failure", call);
        let (mut successes, flag) = self.bind_outs(fcx, call, out);
        let failures = successes.split_off(call.success);
        (flag, successes, failures)
    }

    /// `bindings = value else [-> captures] { … }`: the bindings take the
    /// success outs in the current scope (or the place `target` the first),
    /// and `els`, which must leave, runs on failure.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn check_guard(
        &mut self,
        fcx: &mut FnCx,
        bindings: &[LetBinding],
        target: Option<&Expr>,
        value: &Expr,
        els: GuardElse,
        span: Span,
        out: &mut Vec<HirStmt>,
    ) {
        let GuardElse {
            captures,
            passes_on,
            body: els,
        } = els;
        let declared: Vec<TypeRef> = match (bindings, value) {
            ([only], Expr::Construct { function, .. }) => {
                vec![self.construct_type(&only.ty, function)]
            }
            _ => bindings
                .iter()
                .map(|b| self.resolve_slot_type(&b.ty))
                .collect(),
        };
        let place = target.map(|target| {
            let place = self.check_place(fcx, target);
            place.unwrap_or_else(|_| HirExpr::poison(target.span()))
        });
        let expected = match declared.as_slice() {
            [] => place.as_ref().map(|place| place.ty.id),
            [only] if !only.is_error() => Some(only.id),
            _ => None,
        };
        let call = self.guard_call(fcx, value, expected);
        let errors = self.diags.errors();
        let (els_finishes, successes) = if let Some(call) = &call {
            if let ([only], [declared]) = (bindings, declared.as_slice()) {
                self.record_repeated_type(&only.ty, value, &call.call, *declared);
            }
            self.capture_count_bindings(bindings, call);
            self.capture_count(captures, call.failure(), "failure", call);
            if let Some(target) = target.filter(|_| call.success == 0) {
                self.too_many(target.span(), 1, 0, "success", call);
            }
            let (mut successes, flag) = self.bind_outs(fcx, call, out);
            let failures = successes.split_off(call.success);
            let els = if passes_on {
                self.pass_on(fcx, call, &failures, els.span)
            } else {
                self.captured_block(fcx, els, captures, &failures)
            };
            let finishes = !els.never_finishes();
            out.push(HirStmt::If {
                cond: flag,
                then: empty_block(span),
                els,
            });
            (finishes, successes)
        } else {
            let els = self.captured_block(fcx, els, captures, &[]);
            let finishes = !els.never_finishes();
            out.push(HirStmt::Block(els));
            (finishes, Vec::new())
        };
        // A statement that failed to check may be the one that leaves.
        if els_finishes && self.diags.errors() == errors {
            self.diags.emit(
                Diagnostic::error(codes::E059, "a guard's `else` block must leave")
                    .label(els.span, true, "this block can finish")
                    .help(
                        "end it with `return`, `fail`, `break`, `continue`, `@panic`, `@trap` \
                         or a call that never returns; \
                         the bindings have no value after it",
                    ),
            );
        }
        for (index, (binding, want)) in bindings.iter().zip(&declared).enumerate() {
            let value = match successes.get(index) {
                Some((local, got)) => self.hold(
                    moved_local(*local, *got, binding.span),
                    *want,
                    binding.ty.span,
                    Slot::Variable,
                ),
                None => HirExpr::poison(binding.span),
            };
            let local = self.declare_binding(fcx, binding, *want);
            out.push(HirStmt::Let { local, value });
        }
        if let (Some(target), Some(place), Some((local, ty))) = (target, place, successes.first()) {
            if !place.ty.is_error() {
                let value = moved_local(*local, *ty, value.span());
                self.assign_checked(fcx, place, value, target.span(), span, out);
            }
        }
        // The success outs nothing takes drop with the current scope.
        let taken = bindings.len() + usize::from(target.is_some());
        out.extend(Self::bind_rest(fcx, &successes, taken));
    }

    /// A guard's call, which must be one that can fail (`E062`).
    fn guard_call(
        &mut self,
        fcx: &mut FnCx,
        value: &Expr,
        expected: Option<TypeId>,
    ) -> Option<FailingCall> {
        match self.check_subject(fcx, value, expected) {
            Ok(Subject::Fails(call)) => Some(call),
            Ok(Subject::Call { call, name, .. }) => {
                self.diags.emit(
                    Diagnostic::error(codes::E062, format!("`{name}` cannot fail"))
                        .label(call.span, true, "this call cannot fail")
                        .help("remove the `else` block"),
                );
                None
            }
            Ok(Subject::Value(value)) => {
                if !value.ty.is_error() {
                    self.diags.emit(
                        Diagnostic::error(codes::E062, "a guard needs a call that can fail")
                            .label(value.span, true, "not a call that can fail")
                            .help("remove the `else` block"),
                    );
                }
                None
            }
            Err(_) => None,
        }
    }

    /// `else fail` at `span`: the function fails with the failure outs
    /// `failures` of `call`, whose types must be its own failure outs'
    /// (`E062`).
    fn pass_on(
        &mut self,
        fcx: &mut FnCx,
        call: &FailingCall,
        failures: &[Bound],
        span: Span,
    ) -> HirBlock {
        let mut stmts = Vec::new();
        let outs: Vec<Bound> = fcx
            .fail_outs
            .iter()
            .map(|out| (*out, fcx.ty(*out)))
            .collect();
        let types = |outs: &[Bound]| outs.iter().map(|(_, ty)| *ty).collect::<Vec<_>>();
        let (want, got) = (types(&outs), types(failures));
        if fcx.fail_flag.is_none() || want == got {
            for ((out, ty), (local, _)) in outs.iter().zip(failures) {
                stmts.push(HirStmt::Assign {
                    place: local_expr(*out, *ty, span),
                    value: moved_local(*local, *ty, span),
                    old: HirOld::Full,
                });
            }
        } else if !want.iter().chain(&got).any(|ty| ty.is_error()) {
            let (want_text, got_text) = (self.outs_text(&want), self.outs_text(&got));
            let captures = if got.is_empty() { "" } else { "-> name: Type " };
            let ids: Vec<TypeId> = want.iter().chain(&got).map(|ty| ty.id).collect();
            self.emit_involving(
                Diagnostic::error(
                    codes::E062,
                    format!("`else fail` passes on {got_text}, but this function fails with {want_text}"),
                )
                .label(span, true, "these failures differ")
                .label(
                    call.call.span,
                    false,
                    format!("`{}` fails with {got_text}", call.name),
                )
                .help(format!("write `else {captures}{{ … }}`, set this function's failure outs, then `fail`")),
                &ids,
            );
        }
        self.check_fail(fcx, span, &mut stmts);
        HirBlock { stmts, span }
    }

    /// Failure outs as a signature writes them, in backticks.
    fn outs_text(&self, outs: &[TypeRef]) -> String {
        if outs.is_empty() {
            return "`nothing`".to_owned();
        }
        let shown: Vec<String> = outs.iter().map(|ty| self.show(*ty)).collect();
        format!("`{}`", shown.join(", "))
    }

    /// Binds every out of `call` to a hidden local, in `out`: the locals (but
    /// the flag's), and the flag as a condition. What a scoped out borrows from a
    /// temporary lives as long as they do.
    pub(crate) fn bind_outs(
        &mut self,
        fcx: &mut FnCx,
        call: &FailingCall,
        out: &mut Vec<HirStmt>,
    ) -> (Vec<Bound>, HirExpr) {
        let span = call.call.span;
        let mut bound = call.call.clone();
        self.extend_call(fcx, &mut bound, &call.outs, out);
        let hidden: Vec<LocalId> = call.outs.iter().map(|ty| fcx.hidden(*ty, span)).collect();
        let flag = hidden.last().copied().unwrap_or(LocalId(0));
        out.push(HirStmt::MultiLet {
            locals: hidden.clone(),
            call: bound,
        });
        let cond = local_expr(flag, Builtin::Bit8.value(), span);
        let outs = call.outs[..call.outs.len() - 1].iter().copied();
        (hidden.into_iter().zip(outs).collect(), cond)
    }

    /// `block` as a scope that first binds `captures` from `locals`
    /// by position; a capture with no local is poison (its
    /// error reported). Every local moves out here: the ones no capture
    /// takes move into hidden locals that drop with this scope.
    fn captured_block(
        &mut self,
        fcx: &mut FnCx,
        block: &Block,
        captures: &[Param],
        locals: &[Bound],
    ) -> HirBlock {
        if captures.is_empty() && locals.is_empty() {
            return self.check_block(fcx, block);
        }
        fcx.open(block.span);
        let mut stmts = self.bind_captures(fcx, captures, locals);
        let inner = self.check_block(fcx, block);
        fcx.close();
        stmts.push(HirStmt::Block(inner));
        HirBlock {
            stmts,
            span: block.span,
        }
    }

    /// Binds `captures` from `locals` by position in the
    /// current scope, then moves the rest of `locals` into hidden locals.
    pub(crate) fn bind_captures(
        &mut self,
        fcx: &mut FnCx,
        captures: &[Param],
        locals: &[Bound],
    ) -> Vec<HirStmt> {
        let mut stmts = Vec::new();
        for (index, capture) in captures.iter().enumerate() {
            let declared = self.resolve_slot_type(&capture.ty);
            let value = match locals.get(index) {
                Some((local, ty)) => self.hold(
                    moved_local(*local, *ty, capture.span),
                    declared,
                    capture.ty.span,
                    Slot::Variable,
                ),
                None => HirExpr::poison(capture.span),
            };
            let local = self.declare(fcx, &capture.name, declared, capture.span);
            stmts.push(HirStmt::Let { local, value });
        }
        stmts.extend(Self::bind_rest(fcx, locals, captures.len()));
        stmts
    }

    /// Moves `locals` from index `from` on into hidden locals of the current
    /// scope, so each drops with it.
    fn bind_rest(fcx: &mut FnCx, locals: &[Bound], from: usize) -> Vec<HirStmt> {
        locals
            .iter()
            .skip(from)
            .map(|(local, ty)| {
                let span = fcx.locals[local.0 as usize].span;
                HirStmt::Let {
                    local: fcx.hidden(*ty, span),
                    value: moved_local(*local, *ty, span),
                }
            })
            .collect()
    }

    /// An `if`'s `else`: a block binding `captures` (and moving the rest of
    /// `locals`) when there are any. `implicit` is the span of the
    /// `else break` a `loop`'s `if` chain ends with: a missing `else`
    /// breaks there, and an `else if` passes it on.
    #[allow(clippy::too_many_arguments)]
    fn else_block(
        &mut self,
        fcx: &mut FnCx,
        els: Option<&Stmt>,
        captures: &[Param],
        locals: &[Bound],
        implicit: Option<Span>,
        span: Span,
    ) -> HirBlock {
        fcx.implicit_break = implicit.is_some();
        let block = match (els, implicit) {
            (Some(Stmt::Block(block)), _) => self.captured_block(fcx, block, captures, locals),
            (Some(els), _) if locals.is_empty() => self.check_stmt_block(fcx, els),
            (None, Some(at)) if locals.is_empty() => HirBlock {
                stmts: vec![HirStmt::Break(at)],
                span: at,
            },
            (None, None) if locals.is_empty() => empty_block(span),
            _ => {
                let span = els.map_or(implicit.unwrap_or(span), Stmt::span);
                fcx.open(span);
                let mut stmts = self.bind_captures(fcx, captures, locals);
                match (els, implicit) {
                    (Some(els), _) => {
                        stmts.push(HirStmt::Block(self.check_stmt_block(fcx, els)));
                    }
                    (None, Some(at)) => stmts.push(HirStmt::Break(at)),
                    (None, None) => {}
                }
                fcx.close();
                HirBlock { stmts, span }
            }
        };
        fcx.implicit_break = false;
        block
    }

    /// More `captures` than `count` outs on this `side` is `E062`.
    fn capture_count(&mut self, captures: &[Param], count: usize, side: &str, call: &FailingCall) {
        if let Some(extra) = captures.get(count) {
            self.too_many(extra.span, captures.len(), count, side, call);
        }
    }

    /// More guard bindings than success outs is `E062`.
    fn capture_count_bindings(&mut self, bindings: &[LetBinding], call: &FailingCall) {
        if let Some(extra) = bindings.get(call.success) {
            self.too_many(extra.span, bindings.len(), call.success, "success", call);
        }
    }

    fn too_many(
        &mut self,
        extra: Span,
        found: usize,
        count: usize,
        side: &str,
        call: &FailingCall,
    ) {
        let outs = if count == 1 { "out" } else { "outs" };
        self.diags.emit(
            Diagnostic::error(
                codes::E062,
                format!(
                    "`{}` has {count} {side} {outs}, but {found} are bound",
                    call.name
                ),
            )
            .label(extra, true, "no out for this binding")
            .label(call.call.span, false, "this call"),
        );
    }
}
