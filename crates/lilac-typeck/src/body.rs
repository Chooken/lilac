//! Function bodies: locals and block scopes, and statements.
//!
//! Locals live in a per-function table ([`FnCx::locals`]); names resolve
//! through a stack of block scopes. Redeclaring a name in the same block is
//! `E020`; a nested block may shadow. Parameters and return slots share the
//! body's outermost scope.

use lilac_ast::{
    BinOp, Block, Expr, FuncBody, FuncDecl, MatchArm, MatchArmBody, MatchPattern, Param, Stmt,
};
use lilac_error::{codes, Diagnostic};
use lilac_hir::intrinsics::Intrinsic;
use lilac_hir::{
    FuncKey, HirArm, HirBlock, HirExpr, HirExprKind, HirFailure, HirFunc, HirLocal, HirOld,
    HirPattern, HirStmt, LocalId, LocalKind, MatchSite, SemanticKind,
};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::Span;
use lilac_ty::{Builtin, FuncSig, TypeId, TypeRef};

use crate::calls::Called;
use crate::closures::Bound;
use crate::expr::{hook_name, is_literal, tail_span};
use crate::failure::GuardElse;
use crate::readonly::{is_readonly_place, is_readonly_value, Slot};
use crate::reflect::Assumption;
use crate::sigs::leading;
use crate::sink::has_error;
use crate::{Checker, Requirement, State};

/// Per-function checking state.
pub(crate) struct FnCx {
    /// Every local, indexed by [`LocalId`].
    pub locals: Vec<HirLocal>,
    /// Block scopes, innermost last.
    pub scopes: Vec<HashMap<String, LocalId>>,
    /// Each scope's source range, parallel to `scopes`.
    pub scope_spans: Vec<Span>,
    /// The range each local is in scope over, by [`LocalId`].
    pub local_scopes: Vec<Span>,
    /// Parameter locals (colored as parameters).
    pub params: HashSet<LocalId>,
    /// Named results, and parameters of a function without a body: names
    /// only its signature has ([`LocalKind::Signature`]).
    pub signature_only: HashSet<LocalId>,
    /// The locals set once, by `=>`.
    pub fixed: HashSet<LocalId>,
    /// `loop` nesting depth.
    pub loops: u32,
    /// The span of the call a guard or capture `if` is checking: the one
    /// call that may fail without an error.
    pub handled: Option<Span>,
    /// The flag out of a function that can fail (`HirFunc::failure`).
    pub fail_flag: Option<LocalId>,
    /// Its failure outs.
    pub fail_outs: Vec<LocalId>,
    /// Set while a `loop`'s own statement is an `if` chain: the chain's
    /// last `if`, when it has no `else`, breaks when nothing ran
    /// (`Checker::check_if` takes it).
    pub implicit_break: bool,
    /// The members reflection tests assume over the code being checked,
    /// innermost last (`reflect.rs`).
    pub assumed: Vec<Assumption>,
    /// The assumption of the member test just checked, when its answer
    /// is not known true (`Checker::check_condition` takes it).
    pub tested: Option<Assumption>,
    /// What the `if` just checked proves of the code after it, where one side
    /// of it never gets there (`Checker::check_stmts` takes it).
    pub proved: Vec<Assumption>,
    /// What becomes [`HirFunc::ruled_out`].
    pub ruled_out: HashSet<Span>,
    /// What each local declared with a function type (`function (…) …`, no
    /// `ref`) is taken as, whatever function it holds.
    pub stated: HashMap<LocalId, Bound>,
    /// In a closure, what stands for the variables around it, and the type
    /// each has there.
    pub captured: HashMap<LocalId, TypeRef>,
}

impl FnCx {
    /// A function whose outermost scope (its parameters) covers `span`.
    pub(crate) fn new(span: Span) -> Self {
        Self {
            locals: Vec::new(),
            scopes: vec![HashMap::default()],
            scope_spans: vec![span],
            local_scopes: Vec::new(),
            params: HashSet::default(),
            signature_only: HashSet::default(),
            fixed: HashSet::default(),
            loops: 0,
            handled: None,
            fail_flag: None,
            fail_outs: Vec::new(),
            implicit_break: false,
            assumed: Vec::new(),
            tested: None,
            proved: Vec::new(),
            ruled_out: HashSet::default(),
            stated: HashMap::default(),
            captured: HashMap::default(),
        }
    }

    /// The local `id`, named at `span`.
    pub(crate) fn named(&self, id: LocalId, span: Span) -> HirExpr {
        HirExpr {
            fixed: self.fixed.contains(&id),
            ..local_expr(id, self.ty(id), span)
        }
    }

    /// A fresh local not bound to any name.
    pub(crate) fn hidden(&mut self, ty: TypeRef, span: Span) -> LocalId {
        let id = LocalId(u32::try_from(self.locals.len()).unwrap_or(u32::MAX));
        let scope = self.scope_spans.last().copied().unwrap_or_else(Span::dummy);
        self.local_scopes.push(scope);
        self.locals.push(HirLocal {
            name: String::new(),
            ty,
            span,
        });
        id
    }

    /// The local `name` denotes, innermost scope first.
    pub(crate) fn lookup(&self, name: &str) -> Option<LocalId> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
    }

    pub(crate) fn ty(&self, id: LocalId) -> TypeRef {
        self.locals[id.0 as usize].ty
    }

    /// Opens a block scope over `span`.
    pub(crate) fn open(&mut self, span: Span) {
        self.scopes.push(HashMap::default());
        self.scope_spans.push(span);
    }

    /// Closes the innermost block scope.
    pub(crate) fn close(&mut self) {
        self.scopes.pop();
        self.scope_spans.pop();
    }

    /// The range `id` is in scope over.
    pub(crate) fn scope_of(&self, id: LocalId) -> Span {
        self.local_scopes
            .get(id.0 as usize)
            .copied()
            .unwrap_or_else(Span::dummy)
    }

    /// What declares `id`.
    pub(crate) fn kind_of(&self, id: LocalId) -> LocalKind {
        if self.signature_only.contains(&id) {
            LocalKind::Signature
        } else if self.params.contains(&id) {
            LocalKind::Param
        } else {
            LocalKind::Local
        }
    }

    /// The local's name. Empty for a hidden one.
    pub(crate) fn local_name(&self, id: LocalId) -> &str {
        &self.locals[id.0 as usize].name
    }

    /// The name token of `id`'s declaration (slots begin at their name).
    pub(crate) fn decl_span(&self, id: LocalId) -> Span {
        let local = &self.locals[id.0 as usize];
        leading(local.span, &local.name)
    }
}

/// `flag = 1` (or `0`): a function that can fail sets its flag out at
/// entry, and `fail` clears it.
pub(crate) fn set_flag(flag: LocalId, set: bool, span: Span) -> HirStmt {
    let ty = Builtin::Bit8.value();
    HirStmt::Assign {
        place: local_expr(flag, ty, span),
        value: HirExpr::new(ty, span, HirExprKind::Int(u64::from(set))),
        old: HirOld::Full,
    }
}

/// A local place expression.
pub(crate) fn local_expr(id: LocalId, ty: TypeRef, span: Span) -> HirExpr {
    HirExpr::new(ty, span, HirExprKind::Local(id))
}

/// The statements of `stmts`, one source statement's, in `out`: as a block of
/// their own when they keep a temporary with a hook, so it drops with the
/// statement (`mutex.lock().value() += 1` unlocks right after).
pub(crate) fn push_statement(stmts: Vec<HirStmt>, span: Span, out: &mut Vec<HirStmt>) {
    let keeps = |stmt: &HirStmt| matches!(stmt, HirStmt::Let { value, .. } if !value.ty.is_ref);
    if stmts.iter().any(keeps) {
        out.push(HirStmt::Block(HirBlock { stmts, span }));
    } else {
        out.extend(stmts);
    }
}

/// Whether `value` is written as a structure literal, or as a call through a type
/// or of the expected type's function.
fn names_its_type(value: &Expr) -> bool {
    match value {
        Expr::StructLit { .. } | Expr::Listed { .. } => true,
        Expr::Call { callee, .. } => matches!(**callee, Expr::Member { .. } | Expr::Tag(..)),
        _ => false,
    }
}

/// Whether `place` is a `ref` variable a `*` reads through: a local, a
/// field or a global, which `r = ref place` rebinds.
fn is_variable(place: &HirExpr) -> bool {
    matches!(
        place.kind,
        HirExprKind::Local(_)
            | HirExprKind::Field { .. }
            | HirExprKind::Global(_)
            | HirExprKind::Assumed { base: Some(_), .. }
    )
}

/// A hidden local moved out (it is never read again).
pub(crate) fn moved_local(id: LocalId, ty: TypeRef, span: Span) -> HirExpr {
    HirExpr::new(
        ty,
        span,
        HirExprKind::Move(Box::new(local_expr(id, ty, span))),
    )
}

impl Checker<'_> {
    /// Notes a variable declared as a `ty`, `declared`, whose `value` makes one
    /// through the type itself, so the declaration may say it once.
    pub(crate) fn record_repeated_type(
        &mut self,
        ty: &lilac_ast::Type,
        value: &Expr,
        checked: &HirExpr,
        declared: TypeRef,
    ) {
        if declared.is_ref || checked.ty != declared || !names_its_type(value) {
            return;
        }
        // `x: T { … }` says it once: the literal starts at the type.
        if value.span().lo.0 < ty.span.hi.0 {
            return;
        }
        let makes_one = match &checked.kind {
            HirExprKind::Struct(_) => true,
            _ if matches!(value, Expr::Listed { .. }) => true,
            HirExprKind::Call {
                callee: lilac_hir::HirCallee::Func(key),
                ..
            } => {
                let def = self.res.def(key.def);
                let owner = self.type_parts(declared.id).map(|(owner, _)| owner);
                let is_static = matches!(&def.kind, lilac_resolve::DefKind::Func(decl)
                    if decl.returns.len() == 1
                        && !decl.params.first().is_some_and(Param::is_receiver));
                is_static && def.parent.is_some() && def.parent == owner
            }
            _ => false,
        };
        if makes_one {
            self.out.repeated_types.push((ty.span, value.span()));
        }
    }

    /// Checks one queued instance's body and records its `HirFunc`.
    pub(crate) fn check_instance(&mut self, key: &FuncKey) {
        let Some(instance) = self.work.instances.get(key) else {
            return;
        };
        if instance.state != State::Queued {
            return;
        }
        let sig = instance.sig.clone();
        let def = self.res.def(key.def);
        let Some(decl) = def.func().cloned() else {
            return;
        };
        let span = def.span;
        let env = self.env_of(key.def, key.args.clone(), Some(key.clone()));
        let outer = self.diags.hold();
        let entry_unresolved = std::mem::take(&mut self.work.entry_unresolved);
        let entry_roots = std::mem::take(&mut self.work.entry_roots);
        let locals = std::mem::take(&mut self.lengths.body_locals);
        self.lengths.checking.push(key.def);
        // One checked inside another body is needed at once.
        let is_urgent = outer.is_body();
        let func = self.with_env(env, |c| {
            let mut func = c.check_func(key, &decl, &sig, span);
            if is_urgent && !c.diags.holds_error() {
                c.check_places(&mut func);
            }
            func
        });
        let met_failure = self.diags.met_failure();
        let held = self.diags.release(outer);
        self.lengths.checking.pop();
        self.lengths.body_locals = locals;
        let roots = std::mem::replace(&mut self.work.entry_roots, entry_roots);
        if std::mem::replace(&mut self.work.entry_unresolved, entry_unresolved) {
            // An `@entry` naming a missing root item, outside an executable:
            // nothing enters the program, so the hook is left out.
            if let Some(instance) = self.work.instances.get_mut(key) {
                instance.state = State::Dropped;
            }
            self.report(held);
            return;
        }
        self.out.roots.extend(roots);
        let is_template = key.args.iter().any(|arg| self.types.contains_param(arg.id));
        if met_failure && !has_error(&held) && !is_template {
            // What failed elsewhere was reported there: debug builds check it.
            let _ = self.diags.already_reported();
        }
        let failed = met_failure || has_error(&held);
        if let Some(instance) = self.work.instances.get_mut(key) {
            instance.state = if failed {
                State::BodyFailed
            } else {
                State::Done
            };
        }
        // Ownership is decided on bodies that checked: an error left poison and
        // error types it would only repeat.
        if failed || is_urgent {
            self.settle(key, held);
            self.record_func(func);
        } else {
            self.wait_for_ownership(func, held);
        }
    }

    fn check_func(&mut self, key: &FuncKey, decl: &FuncDecl, sig: &FuncSig, span: Span) -> HirFunc {
        let mut fcx = FnCx::new(span);
        let slot = |c: &mut Self, fcx: &mut FnCx, param: &Param, ty: TypeRef, is_param: bool| {
            let name = if param.name.is_empty() && param.ty.is_self() {
                "self".to_owned()
            } else {
                param.name.clone()
            };
            let id = fcx.hidden(ty, param.span);
            fcx.locals[id.0 as usize].name.clone_from(&name);
            if !name.is_empty() {
                if is_param {
                    fcx.params.insert(id);
                }
                if !is_param || decl.body.is_none() {
                    fcx.signature_only.insert(id);
                }
                let decl_span = fcx.decl_span(id);
                c.record_local(fcx, id, decl_span);
                if fcx.scopes[0].insert(name.clone(), id).is_some() {
                    c.diags.emit(
                        Diagnostic::error(codes::E020, format!("duplicate definition of `{name}`"))
                            .label(param.span, true, "redefined here"),
                    );
                }
            }
            id
        };
        let params: Vec<LocalId> = decl
            .params
            .iter()
            .zip(&sig.params)
            .map(|(param, ty)| slot(self, &mut fcx, param, *ty, true))
            .collect();
        let mut returns: Vec<LocalId> = decl
            .returns
            .iter()
            .chain(decl.failures.iter().flatten())
            .zip(&sig.returns)
            .map(|(param, ty)| slot(self, &mut fcx, param, *ty, false))
            .collect();
        for (param, id) in decl.params.iter().zip(&params) {
            self.note_function_param(&mut fcx, *id, param);
        }
        let failure = match (&decl.failures, sig.returns.get(returns.len())) {
            (Some(_), Some(ty)) => {
                let flag = fcx.hidden(*ty, span);
                fcx.fail_outs = returns[decl.returns.len()..].to_vec();
                returns.push(flag);
                fcx.fail_flag = Some(flag);
                Some(HirFailure {
                    success: decl.returns.len(),
                    flag,
                })
            }
            _ => None,
        };
        let assumed = self.assume_condition(&mut fcx, key);
        let body = match &decl.body {
            None => None,
            Some(_) if self.is_build(key) => {
                let failure = failure.map(|failure| failure.flag);
                Some(self.build_body(&mut fcx, key, params[0], (returns[0], failure), span))
            }
            Some(FuncBody::Block(block)) => {
                let mut stmts = Vec::new();
                if let Some(failure) = failure {
                    // Set until a `fail` clears it.
                    stmts.push(set_flag(failure.flag, true, block.span));
                }
                self.note_begins(span, &mut stmts);
                self.note_given(&fcx, &params, &mut stmts);
                self.check_stmts(&mut fcx, &block.stmts, &mut stmts);
                Some(HirBlock::new(stmts, block.span))
            }
            // `=> exit(1)` of a function that never returns is a statement.
            Some(FuncBody::Inline(expr)) if decl.never => {
                let mut stmts = Vec::new();
                self.check_expr_stmt(&mut fcx, expr, &mut stmts);
                Some(HirBlock::new(stmts, expr.span()))
            }
            Some(FuncBody::Inline(expr)) => Some(self.check_inline_body(&mut fcx, expr, &returns)),
        };
        self.unassume(&mut fcx, assumed);
        HirFunc {
            key: key.clone(),
            params,
            returns,
            failure,
            locals: fcx.locals,
            body,
            inline: matches!(decl.body, Some(FuncBody::Inline(_))),
            flags: Vec::new(),
            slots: Vec::new(),
            ruled_out: fcx.ruled_out,
            span,
        }
    }

    /// `=> expr` is `{ out = expr }` over the single return slot.
    pub(crate) fn check_inline_body(
        &mut self,
        fcx: &mut FnCx,
        expr: &Expr,
        returns: &[LocalId],
    ) -> HirBlock {
        let span = expr.span();
        let [out] = returns else {
            self.diags.emit(
                Diagnostic::error(
                    codes::E022,
                    "inline `=>` bodies need exactly one return type",
                )
                .label(span, true, "here"),
            );
            return HirBlock {
                stmts: Vec::new(),
                span,
            };
        };
        let ty = fcx.ty(*out);
        let value = self.check_expr(fcx, expr, Some(ty.id));
        let value = self.hold(value, ty, span, Slot::Out);
        if value.ty.is_ref {
            // One that cannot last is reported there.
            let _ = self.lasting_reference(&value, span);
        }
        HirBlock {
            stmts: vec![HirStmt::Assign {
                place: local_expr(*out, ty, span),
                value,
                old: HirOld::Full,
            }],
            span,
        }
    }

    /// Checks a `{ }` block as a new scope.
    pub(crate) fn check_block(&mut self, fcx: &mut FnCx, block: &Block) -> HirBlock {
        fcx.open(block.span);
        let mut stmts = Vec::new();
        self.check_stmts(fcx, &block.stmts, &mut stmts);
        fcx.close();
        HirBlock::new(stmts, block.span)
    }

    /// Checks a block's statements in order. The rest of the block after a
    /// statement that never finishes is still checked, and recorded as
    /// unreachable (`HirProgram::unreachable`). An `if` whose one side leaves
    /// says what holds for the rest ([`Facts::after`]).
    pub(crate) fn check_stmts(&mut self, fcx: &mut FnCx, stmts: &[Stmt], out: &mut Vec<HirStmt>) {
        let mut reached = true;
        let start = self.assume(fcx, &[]);
        for (index, stmt) in stmts.iter().enumerate() {
            self.note_statement(stmt, out);
            let from = out.len();
            self.check_stmt(fcx, stmt, out);
            let proved = std::mem::take(&mut fcx.proved);
            if let (Stmt::If { .. }, Some(HirStmt::If { cond, .. })) = (stmt, out.last()) {
                let mark = self.assume(fcx, &proved);
                if self.is_ruled_out_since(mark) {
                    fcx.ruled_out.insert(cond.span);
                }
            }
            if reached && out.last().is_some_and(HirStmt::ends_path) {
                reached = false;
                if let (Some(first), Some(last)) = (stmts.get(index + 1), stmts.last()) {
                    let (first, last) = (first.span(), last.span());
                    self.out
                        .unreachable
                        .push(Span::new(first.lo.0, last.hi.0, first.file));
                }
            }
            self.note_made(fcx, stmt, from, out);
        }
        self.unassume(fcx, start);
    }

    /// Checks one statement as its own scope (`else <stmt>`, `loop <stmt>`).
    pub(crate) fn check_stmt_block(&mut self, fcx: &mut FnCx, stmt: &Stmt) -> HirBlock {
        if let Stmt::Block(block) = stmt {
            return self.check_block(fcx, block);
        }
        fcx.open(stmt.span());
        let mut stmts = Vec::new();
        self.note_statement(stmt, &mut stmts);
        let from = stmts.len();
        self.check_stmt(fcx, stmt, &mut stmts);
        self.note_made(fcx, stmt, from, &mut stmts);
        fcx.close();
        HirBlock::new(stmts, stmt.span())
    }

    /// Records a use of `local` at `span` for the editor: its token and
    /// its link to the declaration.
    pub(crate) fn record_local_use(&mut self, fcx: &FnCx, local: LocalId, span: Span) {
        let kind = if fcx.params.contains(&local) {
            SemanticKind::Param
        } else {
            SemanticKind::Local
        };
        self.record_semantic(span, kind);
        self.record_local(fcx, local, span);
    }

    /// Declares `name` in the innermost scope (`E020` when already declared
    /// there).
    pub(crate) fn declare(
        &mut self,
        fcx: &mut FnCx,
        name: &str,
        ty: TypeRef,
        span: Span,
    ) -> LocalId {
        if ty.is_error() {
            self.diags.note_poison();
        }
        let id = fcx.hidden(ty, span);
        name.clone_into(&mut fcx.locals[id.0 as usize].name);
        self.record_semantic(leading(span, name), SemanticKind::Local);
        let scope = fcx.scopes.last_mut().expect("a scope is always open");
        let previous = scope.insert(name.to_owned(), id);
        self.record_local(fcx, id, leading(span, name));
        if let Some(previous) = previous {
            let previous = fcx.locals[previous.0 as usize].span;
            self.diags.emit(
                Diagnostic::error(codes::E020, format!("duplicate definition of `{name}`"))
                    .label(span, true, "redefined in the same block")
                    .label(previous, false, "first defined here")
                    .help("use a nested block to shadow it, or pick another name"),
            );
        }
        id
    }

    /// [`Checker::declare`] for a declaration's `binding`.
    pub(crate) fn declare_binding(
        &mut self,
        fcx: &mut FnCx,
        binding: &lilac_ast::LetBinding,
        ty: TypeRef,
    ) -> LocalId {
        let local = self.declare(fcx, &binding.name, ty, binding.span);
        if binding.fixed {
            fcx.fixed.insert(local);
        }
        local
    }

    #[allow(clippy::too_many_lines)]
    fn check_stmt(&mut self, fcx: &mut FnCx, stmt: &Stmt, out: &mut Vec<HirStmt>) {
        match stmt {
            Stmt::Let {
                name,
                ty,
                fixed,
                value,
                span,
            } => {
                if let Some((stated, value)) = self.check_function_local(fcx, ty, value) {
                    let local = self.declare(fcx, name, value.ty, *span);
                    // Not in `fixed`: calling it may change what it borrows,
                    // and nothing else has its type to set it to.
                    fcx.stated.insert(local, stated);
                    out.push(HirStmt::Let { local, value });
                    return;
                }
                let declared = match value {
                    Expr::Construct { function, .. } => self.construct_type(ty, function),
                    _ => self.resolve_slot_type(ty),
                };
                // A declared type that failed stays the expectation: an error
                // type, so a tag or literal does not ask for one.
                let expected = Some(declared.id);
                let value_hir = self.check_expr(fcx, value, expected);
                if !*fixed {
                    self.record_repeated_type(ty, value, &value_hir, declared);
                }
                let mut value_hir = self.hold(value_hir, declared, ty.span, Slot::Variable);
                self.extend_holes(fcx, &mut value_hir, out);
                let local = self.declare(fcx, name, declared, *span);
                if *fixed {
                    fcx.fixed.insert(local);
                }
                out.push(HirStmt::Let {
                    local,
                    value: value_hir,
                });
            }
            Stmt::MultiLet {
                bindings,
                value,
                span,
            } => self.check_multi_let(fcx, bindings, value, *span, out),
            Stmt::Assign {
                target,
                value,
                span,
            } => self.check_assign(fcx, target, value, *span, out),
            Stmt::CompoundAssign {
                target,
                op,
                op_span,
                value,
                span,
            } => self.check_compound_assign(fcx, target, *op, *op_span, value, *span, out),
            Stmt::ExprStmt(expr) => self.check_expr_stmt(fcx, expr, out),
            Stmt::Return { span } => out.push(HirStmt::Return(*span)),
            Stmt::Fail { span } => self.check_fail(fcx, *span, out),
            Stmt::Guard {
                bindings,
                target,
                value,
                captures,
                passes_on,
                els,
                span,
            } => {
                let guard = GuardElse {
                    captures,
                    passes_on: *passes_on,
                    body: els,
                };
                let target = target.as_ref();
                self.check_guard(fcx, bindings, target, value, guard, *span, out);
            }
            Stmt::Break { span } => {
                if fcx.loops == 0 {
                    self.diags.emit(
                        Diagnostic::error(codes::E022, "break outside `loop`").label(
                            *span,
                            true,
                            "break needs an enclosing loop",
                        ),
                    );
                }
                out.push(HirStmt::Break(*span));
            }
            Stmt::Continue { span } => {
                if fcx.loops == 0 {
                    self.diags.emit(
                        Diagnostic::error(codes::E022, "continue outside `loop`").label(
                            *span,
                            true,
                            "continue needs an enclosing loop",
                        ),
                    );
                }
                out.push(HirStmt::Continue(*span));
            }
            Stmt::If {
                cond,
                captures,
                then,
                else_captures,
                els,
                span,
            } => self.check_if(
                fcx,
                cond,
                captures,
                then,
                else_captures,
                els.as_deref(),
                *span,
                out,
            ),
            Stmt::Loop { body, .. } => {
                fcx.loops += 1;
                fcx.implicit_break = matches!(**body, Stmt::If { .. });
                let body = self.check_stmt_block(fcx, body);
                fcx.loops -= 1;
                out.push(HirStmt::Loop(body));
            }
            Stmt::Match {
                scrutinee,
                arms,
                els,
                span,
            } => {
                let scrutinee = self.check_scrutinee(fcx, scrutinee);
                let arms = arms
                    .iter()
                    .map(|arm| {
                        fcx.open(arm.span);
                        let (pattern, capture, by_ref) =
                            self.check_pattern(fcx, arm, arms, &scrutinee);
                        let body = match &arm.body {
                            MatchArmBody::Block(block) => self.check_block(fcx, block),
                            MatchArmBody::Inline(stmt) => self.check_stmt_block(fcx, stmt),
                        };
                        fcx.close();
                        HirArm {
                            pattern,
                            capture,
                            moves: false,
                            by_ref,
                            body,
                        }
                    })
                    .collect::<Vec<HirArm>>();
                let els = if let Some(els) = els {
                    self.check_block(fcx, els)
                } else {
                    let patterns = arms.iter().map(|arm| &arm.pattern);
                    let missing = self.missing_variants(scrutinee.ty.id, patterns);
                    if let Some(missing) = missing.filter(|missing| !missing.is_empty()) {
                        let span = *span;
                        self.out.matches.push(MatchSite { span, missing });
                    }
                    empty_block(*span)
                };
                out.push(HirStmt::Match {
                    scrutinee,
                    arms,
                    els,
                });
            }
            Stmt::Block(block) => {
                let block = self.check_block(fcx, block);
                out.push(HirStmt::Block(block));
            }
            Stmt::Error { .. } => {}
        }
    }

    /// `target = value`. A `ref T` target receiving a `T` value writes
    /// through the reference; receiving a `ref T` it is rebound.
    fn check_assign(
        &mut self,
        fcx: &mut FnCx,
        target: &Expr,
        value: &Expr,
        span: Span,
        out: &mut Vec<HirStmt>,
    ) {
        let Ok(place) = self.check_place(fcx, target) else {
            let _ = self.check_expr(fcx, value, Some(TypeId::ERROR));
            return;
        };
        if place.ty.is_error() {
            let _ = self.check_expr(fcx, value, Some(TypeId::ERROR));
            return;
        }
        let value_hir = self.check_expr(fcx, value, Some(place.ty.id));
        self.assign_checked(fcx, place, value_hir, target.span(), span, out);
    }

    /// `target op= value`: `target = target op value`, with the target
    /// checked once and read as the left operand. A place through a call
    /// (`list.get(i) += 1`) first binds the call's `ref` to a hidden
    /// local, so the call runs once; any other place has no side effects,
    /// so reading it twice is what the long form does.
    #[allow(clippy::too_many_arguments)]
    fn check_compound_assign(
        &mut self,
        fcx: &mut FnCx,
        target: &Expr,
        op: BinOp,
        op_span: Span,
        value: &Expr,
        span: Span,
        out: &mut Vec<HirStmt>,
    ) {
        let Ok(place) = self.check_place(fcx, target) else {
            let _ = self.check_expr(fcx, value, Some(TypeId::ERROR));
            return;
        };
        if place.ty.is_error() {
            let _ = self.check_expr(fcx, value, Some(TypeId::ERROR));
            return;
        }
        let mut stmts = Vec::new();
        let place = self.bind_call_refs(fcx, place, &mut stmts);
        let left = self.auto_deref(place.clone());
        let right = self.check_expr(fcx, value, Some(left.ty.id));
        if right.ty.is_error() {
            return;
        }
        let mut right = self.auto_deref(right);
        if is_literal(value) {
            right = self.fit_literal(fcx, hook_name(op), &left, value, right, 1);
        }
        let result = self.operator_call(op, left, right, span, Some(op_span));
        if result.ty.is_error() {
            return;
        }
        self.assign_checked(fcx, place, result, target.span(), span, &mut stmts);
        push_statement(stmts, span, out);
    }

    /// `place` with each `ref` it is read through that a call returned bound
    /// to a hidden local first (a `Let` in `out`), so the place can be read
    /// and written without running the call twice. A temporary the `ref`
    /// points into is kept in one too, so it outlives the use
    /// ([`push_statement`]).
    pub(crate) fn bind_call_refs(
        &mut self,
        fcx: &mut FnCx,
        place: HirExpr,
        out: &mut Vec<HirStmt>,
    ) -> HirExpr {
        let HirExpr {
            ty,
            span,
            kind,
            fixed,
            ..
        } = place;
        let kind = match kind {
            HirExprKind::Field { base, index } => HirExprKind::Field {
                base: Box::new(self.bind_call_refs(fcx, *base, out)),
                index,
            },
            HirExprKind::Assumed {
                base: Some(base),
                name,
            } => HirExprKind::Assumed {
                base: Some(Box::new(self.bind_call_refs(fcx, *base, out))),
                name,
            },
            HirExprKind::Deref(inner) => match inner.kind {
                HirExprKind::Local(_)
                | HirExprKind::Global(_)
                | HirExprKind::Field { .. }
                | HirExprKind::Deref(_) => {
                    HirExprKind::Deref(Box::new(self.bind_call_refs(fcx, *inner, out)))
                }
                _ => {
                    let mut value = *inner;
                    self.extend_borrowed(fcx, &mut value, out);
                    let local = fcx.hidden(value.ty, value.span);
                    let reference = local_expr(local, value.ty, value.span);
                    out.push(HirStmt::Let { local, value });
                    HirExprKind::Deref(Box::new(reference))
                }
            },
            kind => kind,
        };
        HirExpr {
            fixed,
            ..HirExpr::new(ty, span, kind)
        }
    }

    /// Stores a checked value into a checked place. A `ref` variable (a
    /// local, an out, a field) is named as what it points to, so `r =
    /// value` writes there and `r = ref place` rebinds `r` (the value is
    /// a reference). An opaque reference is the place itself. The value
    /// is converted to the place's type.
    ///
    /// A place reached through a readonly reference is `E082`; a `ref`
    /// local or out is never rebound to one (`readonly.rs`).
    pub(crate) fn assign_checked(
        &mut self,
        fcx: &FnCx,
        place: HirExpr,
        value_hir: HirExpr,
        target_span: Span,
        span: Span,
        out: &mut Vec<HirStmt>,
    ) {
        // Whether it writes or rebinds isn't known.
        if value_hir.ty.is_error() {
            return;
        }
        let place = match place.kind {
            HirExprKind::Deref(inner) if is_variable(&inner) && value_hir.ty.is_ref => *inner,
            kind => HirExpr { kind, ..place },
        };
        let through = !value_hir.ty.is_ref && !self.types.is_opaque_ref(place.ty);
        if !through && self.repoints_capture(fcx, &place, span).is_err() {
            return;
        }
        let (place, want) = if place.ty.is_ref && through {
            let ty = place.ty.deref();
            (
                HirExpr::new(ty, place.span, HirExprKind::Deref(Box::new(place))),
                ty,
            )
        } else {
            let ty = place.ty;
            (place, ty)
        };
        if is_readonly_place(&place) {
            self.readonly_assign(fcx, &place);
            return;
        }
        let slot = match &place.kind {
            HirExprKind::Local(id) if fcx.signature_only.contains(id) => Slot::Out,
            HirExprKind::Field { .. } => Slot::Field,
            _ => Slot::Variable,
        };
        let value_hir = self.hold(value_hir, want, target_span, slot);
        let through_ref = matches!(
            place.kind,
            HirExprKind::Deref(_) | HirExprKind::Assumed { .. }
        );
        if self.scoped_store(&value_hir, through_ref, span).is_err() {
            return;
        }
        out.push(HirStmt::Assign {
            place,
            value: value_hir,
            old: HirOld::Full,
        });
    }

    /// An expression statement. A call's outs are dropped at its end, and a
    /// value with no effect is recorded for the editor
    /// (`HirProgram::no_effect`).
    pub(crate) fn check_expr_stmt(&mut self, fcx: &mut FnCx, expr: &Expr, out: &mut Vec<HirStmt>) {
        let Expr::Call {
            callee,
            generic_args,
            args,
            span,
        } = expr
        else {
            let hir = self.check_expr(fcx, expr, None);
            self.note_no_effect(&hir);
            out.push(HirStmt::Expr(hir));
            return;
        };
        if let Expr::Ident(name, name_span) = callee.as_ref() {
            if name == "@fields" && generic_args.is_empty() {
                self.record_semantic(*name_span, lilac_hir::SemanticKind::BuiltinFunc);
                self.check_fields(fcx, args, *span, out);
                return;
            }
        }
        match self.check_call(fcx, callee, generic_args, args, *span, None) {
            Ok(Called::Call { callee, args, outs }) => {
                let (ty, rest) = match outs.split_first() {
                    Some((&first, rest)) => (first, rest.to_vec()),
                    None => (TypeRef::ERROR, Vec::new()),
                };
                let never = self.never_returns(&callee);
                let mut call = HirExpr::new(ty, *span, HirExprKind::Call { callee, args, rest });
                if never {
                    call = HirExpr::new(ty, *span, HirExprKind::Never(Box::new(call)));
                }
                out.push(HirStmt::Expr(call));
            }
            Ok(Called::Value(hir)) => {
                self.note_no_effect(&hir);
                out.push(HirStmt::Expr(hir));
            }
            Err(_) => {}
        }
    }

    /// Records an expression statement whose value has no effect.
    fn note_no_effect(&mut self, hir: &HirExpr) {
        if hir.has_no_effect() && !hir.ty.is_error() {
            self.out.no_effect.push(hir.span);
        }
    }

    /// Declares `bindings`, whose call failed: the code after it still knows them.
    fn declare_without_values(
        &mut self,
        fcx: &mut FnCx,
        bindings: &[lilac_ast::LetBinding],
        declared: &[TypeRef],
        out: &mut Vec<HirStmt>,
    ) {
        for (binding, ty) in bindings.iter().zip(declared) {
            let local = self.declare_binding(fcx, binding, *ty);
            let value = HirExpr::poison(binding.span);
            out.push(HirStmt::Let { local, value });
        }
    }

    /// `a: T, b: U = f()`.
    fn check_multi_let(
        &mut self,
        fcx: &mut FnCx,
        bindings: &[lilac_ast::LetBinding],
        value: &Expr,
        span: Span,
        out: &mut Vec<HirStmt>,
    ) {
        let declared: Vec<TypeRef> = bindings
            .iter()
            .map(|b| self.resolve_slot_type(&b.ty))
            .collect();
        let Expr::Call {
            callee,
            generic_args,
            args,
            span: call_span,
        } = value
        else {
            self.diags.emit(
                Diagnostic::error(
                    codes::E022,
                    format!(
                        "multi-`let` needs a function call with {} returns",
                        bindings.len()
                    ),
                )
                .label(span, true, "not a call"),
            );
            self.declare_without_values(fcx, bindings, &declared, out);
            return;
        };
        let Ok(Called::Call { callee, args, outs }) =
            self.check_call(fcx, callee, generic_args, args, *call_span, None)
        else {
            self.declare_without_values(fcx, bindings, &declared, out);
            return;
        };
        // The bindings take the outs left to right; outs past them drop.
        if let Some(extra) = bindings.get(outs.len()) {
            self.diags.emit(
                Diagnostic::error(
                    codes::E022,
                    format!(
                        "{} values are bound, but the call returns {}",
                        bindings.len(),
                        outs.len()
                    ),
                )
                .label(extra.span, true, "no value for this binding")
                .label(*call_span, false, "this call"),
            );
            self.declare_without_values(fcx, bindings, &declared, out);
            return;
        }
        let mut call = HirExpr::new(
            outs[0],
            *call_span,
            HirExprKind::Call {
                callee,
                args,
                rest: outs[1..].to_vec(),
            },
        );
        self.extend_call(fcx, &mut call, &outs, out);
        let exact = outs
            .iter()
            .zip(&declared)
            .all(|(got, want)| got == want || got.is_error() || want.is_error());
        if exact {
            let locals = bindings
                .iter()
                .zip(&declared)
                .map(|(binding, ty)| self.declare_binding(fcx, binding, *ty))
                .collect();
            out.push(HirStmt::MultiLet { locals, call });
            return;
        }
        let hidden: Vec<LocalId> = outs[..bindings.len()]
            .iter()
            .map(|ty| fcx.hidden(*ty, *call_span))
            .collect();
        out.push(HirStmt::MultiLet {
            locals: hidden.clone(),
            call,
        });
        for ((binding, want), (got, local)) in
            bindings.iter().zip(&declared).zip(outs.iter().zip(&hidden))
        {
            let value = self.hold(
                moved_local(*local, *got, binding.span),
                *want,
                binding.ty.span,
                Slot::Variable,
            );
            let local = self.declare_binding(fcx, binding, *want);
            out.push(HirStmt::Let { local, value });
        }
    }

    /// Checks a condition: exactly `@bit8`, or one `@conversion` to it.
    pub(crate) fn check_cond(&mut self, fcx: &mut FnCx, cond: &Expr, what: &str) -> HirExpr {
        let bit8 = Builtin::Bit8.id();
        let expected = matches!(cond, Expr::Number(..)).then_some(bit8);
        let hir = self.check_expr(fcx, cond, expected);
        self.cond_of(hir, what)
    }

    /// Turns a checked value into a `@bit8` condition.
    pub(crate) fn cond_of(&mut self, hir: HirExpr, what: &str) -> HirExpr {
        if hir.ty.is_error() {
            return hir;
        }
        let hir = self.auto_deref(hir);
        let bit8 = Builtin::Bit8.id();
        let hir = self.condition_bits(hir);
        if hir.ty.id == bit8 {
            return hir;
        }
        if let Some(converted) = self.try_convert(hir.clone(), bit8) {
            return converted;
        }
        let found = self.show_id(hir.ty.id);
        self.emit_involving(
            Diagnostic::error(
                codes::E010,
                format!("`{what}` condition must be `@bit8`, found {found}"),
            )
            .label(hir.span, true, "not `@bit8`")
            .help(format!(
                "define `@conversion: function (from: {found}) to: @bit8` or compare explicitly"
            )),
            &[hir.ty.id],
        );
        HirExpr::poison(hir.span)
    }

    /// A `match` scrutinee: references are matched through. A `tagless
    /// either` is `E088`: it has no tag to say which payload it holds.
    pub(crate) fn check_scrutinee(&mut self, fcx: &mut FnCx, scrutinee: &Expr) -> HirExpr {
        let bit8 = Builtin::Bit8.id();
        let expected = matches!(scrutinee, Expr::Number(..)).then_some(bit8);
        let hir = self.check_expr(fcx, scrutinee, expected);
        let hir = self.auto_deref(hir);
        if self.is_union(hir.ty.id) {
            let shown = self.show_id(hir.ty.id);
            self.diags.emit(
                Diagnostic::error(codes::E088, format!("`{shown}` has no tag to match on"))
                    .label(hir.span, true, "a `tagless either`")
                    .note("a tagless either does not record which payload it holds")
                    .help("read the payload you know it holds as a field (`value.name`), or keep a tag beside it in a structure"),
            );
            return HirExpr::poison(hir.span);
        }
        hir
    }

    /// Records the tag of `arm`, at `span`: the variants of `scrutinee`
    /// the other `arms` do not name.
    fn record_pattern_tag(
        &mut self,
        arm: &MatchArm,
        arms: &[MatchArm],
        span: Span,
        scrutinee: TypeId,
    ) {
        let taken: Vec<&str> = arms
            .iter()
            .filter(|other| !std::ptr::eq(*other, arm))
            .filter_map(|other| match &other.pattern {
                MatchPattern::Tag { name, .. } => Some(name.as_str()),
                MatchPattern::Literal { .. } => None,
            })
            .collect();
        self.record_tag(span, Some(scrutinee), Some(&taken));
    }

    /// Checks one arm pattern of `arms` against the checked `scrutinee`
    /// and declares its capture in the current scope: the pattern, the
    /// capture, and whether the capture is by reference
    /// ([`HirArm::by_ref`](lilac_hir::HirArm::by_ref)).
    pub(crate) fn check_pattern(
        &mut self,
        fcx: &mut FnCx,
        arm: &MatchArm,
        arms: &[MatchArm],
        scrutinee_expr: &HirExpr,
    ) -> (HirPattern, Option<LocalId>, bool) {
        let scrutinee = scrutinee_expr.ty.id;
        let poison = (HirPattern::Variant(u32::MAX), None, false);
        match &arm.pattern {
            MatchPattern::Tag {
                qualifier,
                name,
                span,
            } => {
                self.record_pattern_tag(arm, arms, *span, scrutinee);
                if name.is_empty() {
                    // The parser reported the `.` with no name.
                    self.empty_names += 1;
                    return poison;
                }
                if let Some(qualifier) = qualifier {
                    let named = self.resolve_type(qualifier);
                    if !named.is_error() && scrutinee != TypeId::ERROR && named.id != scrutinee {
                        self.diags.emit(
                            Diagnostic::error(
                                codes::E010,
                                format!(
                                    "pattern names `{}`, but the match inspects `{}`",
                                    self.show_id(named.id),
                                    self.show_id(scrutinee)
                                ),
                            )
                            .label(
                                qualifier.span,
                                true,
                                "wrong either",
                            ),
                        );
                        self.declare_unmatched(fcx, arm);
                        return poison;
                    }
                }
                let pattern = match fcx.assumption(scrutinee, name, Intrinsic::HasVariant) {
                    // A stand-in tag: the variant the test states.
                    Some(assumed) => Ok((HirPattern::Assumed(name.clone()), assumed.ty)),
                    None => self
                        .variant(scrutinee, name, tail_span(*span, name))
                        .map(|(index, payload)| (HirPattern::Variant(index), payload)),
                };
                let Ok((pattern, payload)) = pattern else {
                    self.declare_unmatched(fcx, arm);
                    return poison;
                };
                if matches!(pattern, HirPattern::Variant(_)) {
                    self.record_variant_use(scrutinee, name, tail_span(*span, name));
                }
                let Some(capture) = &arm.capture else {
                    return (pattern, None, false);
                };
                let (local, by_ref) =
                    self.check_capture(fcx, capture, payload, name, scrutinee_expr);
                (pattern, Some(local), by_ref)
            }
            MatchPattern::Literal { literal, span } => (
                self.literal_pattern(fcx, arm, literal, *span, scrutinee_expr),
                None,
                false,
            ),
        }
    }

    /// Declares the capture of an arm whose pattern has an error, as the type
    /// it states, so the arm's body is checked with no error that isn't its own.
    fn declare_unmatched(&mut self, fcx: &mut FnCx, arm: &MatchArm) {
        if let Some(capture) = &arm.capture {
            let declared = self.resolve_slot_type(&capture.ty);
            self.declare(fcx, &capture.name, declared, capture.span);
        }
    }

    /// A tag arm's `-> v: T` capture of `payload` (`None`: the variant
    /// `.name` has none): the local it declares, and whether it holds the
    /// payload's address (`-> v: ref P`).
    fn check_capture(
        &mut self,
        fcx: &mut FnCx,
        capture: &Param,
        payload: Option<TypeRef>,
        name: &str,
        scrutinee_expr: &HirExpr,
    ) -> (LocalId, bool) {
        let declared = self.resolve_slot_type(&capture.ty);
        let mut by_ref = false;
        // What the capture reaches is readonly when the scrutinee is: only
        // a `readonly` capture may hold a reference into it.
        let readonly = is_readonly_value(scrutinee_expr);
        match payload {
            Some(payload) if payload.is_error() || declared.is_error() => {}
            // `-> v: ref P` (or `readonly P`) on a `P` payload: the
            // payload's address.
            Some(payload) if declared.is_ref && !payload.is_ref && declared.id == payload.id => {
                by_ref = true;
                self.check_ref_capture(scrutinee_expr, payload, capture.span);
                if readonly && !declared.is_readonly {
                    self.readonly_capture(fcx, capture, scrutinee_expr, declared);
                }
            }
            // A `ref` payload: a `readonly` capture of it only reads.
            Some(payload)
                if payload.is_ref && declared.is_readonly && payload.id == declared.id => {}
            Some(payload) if payload == declared && payload.is_ref && readonly => {
                self.readonly_capture(fcx, capture, scrutinee_expr, declared);
            }
            Some(payload) => {
                if payload != declared {
                    let mut diagnostic = Diagnostic::error(
                        codes::E010,
                        format!(
                            "mismatched types: capture holds {}, declared {}",
                            self.show(payload),
                            self.show(declared)
                        ),
                    )
                    .label(capture.span, true, "capture type here");
                    if declared.is_ref && !payload.is_ref {
                        diagnostic = diagnostic.help(format!(
                            "a reference to this payload is `{}`",
                            self.show(TypeRef::reference(payload.id))
                        ));
                    }
                    self.diags.emit(diagnostic);
                }
            }
            None => {
                self.diags.emit(
                    Diagnostic::error(
                        codes::E022,
                        format!("variant `.{name}` carries no payload to capture"),
                    )
                    .label(capture.span, true, "payload-less variant"),
                );
            }
        }
        let local = self.declare(fcx, &capture.name, declared, capture.span);
        (local, by_ref)
    }

    /// A by-reference capture of a `payload` value needs the enum in
    /// memory: a place, or something behind a `ref`. A temporary is
    /// `E086`, held as dependent on the payload's type, so a template
    /// reports nothing and an instance folds it into `E042`.
    fn check_ref_capture(&mut self, scrutinee: &HirExpr, payload: TypeRef, capture: Span) {
        if scrutinee.is_place() || scrutinee.ty.is_error() {
            return;
        }
        let diagnostic = Diagnostic::error(
            codes::E086,
            format!(
                "cannot take a reference into a temporary `{}`",
                self.show_id(scrutinee.ty.id)
            ),
        )
        .label(
            capture,
            true,
            "this capture is a reference into the payload",
        )
        .label(
            scrutinee.span,
            false,
            "a temporary, dropped when the arm ends",
        )
        .help("bind the value to a local first, then match the local");
        self.emit_requirement(diagnostic, Requirement::Ownership, &[payload.id]);
    }

    /// Resolves variant `name` of enum type `ty`: its index and payload type.
    pub(crate) fn variant(
        &mut self,
        ty: TypeId,
        name: &str,
        span: Span,
    ) -> Result<(u32, Option<TypeRef>), lilac_error::ErrorGuaranteed> {
        if ty == TypeId::ERROR {
            // Whatever made the type an error reported it.
            return Err(self.diags.already_reported());
        }
        let Some(variants) = self.variants_of(ty) else {
            let mut diagnostic =
                Diagnostic::error(codes::E092, format!("tag `.{name}` needs an either type"))
                    .label(span, true, "expected a tag here");
            let def = self.type_parts(ty).map(|(def, _)| def);
            let member = def.and_then(|def| self.res.member(def, name));
            if member.is_some_and(|member| self.res.def(member).func().is_some()) {
                let owner = self.show_id(ty);
                diagnostic = diagnostic.help(format!(
                    "`{name}` is a function of `{owner}`: write `.{name}(...)` to call it"
                ));
            }
            return Err(self.diags.emit(diagnostic));
        };
        let Some(index) = variants.iter().position(|(variant, _)| variant == name) else {
            let owner = self.show_id(ty);
            let mut diagnostic = Diagnostic::error(
                codes::E021,
                format!("no variant `{name}` on `{owner}`"),
            )
            .label(span, true, "no such variant");
            // Only a span holding just the name can take the fix.
            if (span.hi.0 - span.lo.0) as usize == name.len() {
                let names = variants.iter().map(|(variant, _)| variant.as_str());
                let def = self.type_parts(ty).map(|(def, _)| def);
                let renamed = def.and_then(|def| self.renamed_member(&diagnostic, def, name, span));
                diagnostic = renamed
                    .unwrap_or_else(|| crate::suggest::suggest(diagnostic, name, span, names));
            }
            return Err(self.diags.emit(diagnostic));
        };
        Ok((u32::try_from(index).unwrap_or(u32::MAX), variants[index].1))
    }
}

pub(crate) fn empty_block(span: Span) -> HirBlock {
    HirBlock {
        stmts: Vec::new(),
        span,
    }
}
