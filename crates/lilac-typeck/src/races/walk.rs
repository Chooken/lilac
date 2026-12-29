//! One body, in order: what it uses, changes and calls, and whether a
//! thread may have started before each.

use std::collections::BTreeSet;

use lilac_hir::{
    HirBlock, HirCallee, HirExpr, HirExprKind, HirFunc, HirPath, HirPattern, HirStmt, Intrinsic,
    Known, LocalId,
};
use lilac_resolve::DefId;
use lilac_span::hash::HashMap;
use lilac_span::Span;
use lilac_ty::TypeRef;

use super::values::Lookup;
use super::{Of, Program, Root, Roots, Summary};

/// Something a body does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Event {
    pub what: What,
    pub span: Span,
    /// What may have started a thread before it, in this body.
    pub start: Option<Span>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum What {
    /// It names a global.
    Use(DefId),
    Change(Root),
    /// It calls a function, or gives it to code nobody sees.
    Call(usize),
    /// A thread runs one of these.
    Start(BTreeSet<usize>),
}

/// The functions `index` calls, those its locals' drops and copies run too.
pub(super) fn callees(program: &Program, index: usize) -> Vec<usize> {
    let func = &program.funcs[index];
    let mut found = BTreeSet::new();
    if let Some(body) = &func.body {
        for local in &func.locals {
            found.extend(program.glue(local.ty));
        }
        body.walk_exprs(&mut |expr| {
            if let HirExprKind::Call { callee, .. } = &expr.kind {
                found.extend(targets(program, index, callee));
            }
        });
    }
    found.into_iter().collect()
}

/// The functions the value `value`, in function `at`, may be.
fn functions(program: &Program, at: usize, value: &HirExpr) -> BTreeSet<usize> {
    let of = Lookup {
        c: program.c,
        funcs: program.funcs,
        index: &program.index,
    };
    let mut found = program.values.functions(of, at, value);
    found.retain(|index| program.funcs[*index].body.is_some());
    found
}

/// The functions `callee` may be, whose bodies are known.
fn targets(program: &Program, at: usize, callee: &HirCallee) -> BTreeSet<usize> {
    match callee {
        HirCallee::Func(key) => program.func(key).into_iter().collect(),
        HirCallee::Value(value) => functions(program, at, value),
        HirCallee::Intrinsic(_) | HirCallee::Assumed { .. } => BTreeSet::new(),
    }
}

/// The summary of function `index`, and its events, given what is known of the
/// others.
pub(super) fn walk<'w>(
    program: &'w Program,
    summary_of: &'w dyn Fn(usize) -> &'w Summary,
    index: usize,
) -> (Summary, Vec<Event>) {
    let func = &program.funcs[index];
    let Some(body) = &func.body else {
        return (Summary::default(), Vec::new());
    };
    let mut walk = Walk {
        program,
        summary_of,
        index,
        func,
        held: HashMap::default(),
        events: Vec::new(),
        start: None,
        alive: true,
        loops: Vec::new(),
        starts: false,
    };
    for (at, param) in func.params.iter().enumerate() {
        if program.carries(func.locals[param.0 as usize].ty) {
            walk.held
                .insert(*param, Roots::from([Root::new(Of::Param(at))]));
        }
    }
    // What a local can change, whatever the order: until none grows.
    while walk.hold_block(body) {}
    walk.block(body);
    let writes = walk.events.iter().filter_map(|event| match event.what {
        What::Change(root) if matches!(root.of, Of::Param(_)) => Some(root),
        _ => None,
    });
    let gives = func.returns.iter().map(|out| {
        let mut roots = walk.local(*out);
        let ty = func.locals[out.0 as usize].ty;
        if roots.is_empty() && program.carries(ty) {
            // One found through a `readonly`, or an address.
            roots.insert(Root::new(Of::Address));
        }
        roots
    });
    let summary = Summary {
        writes: writes.collect(),
        gives: gives.collect(),
        starts: walk.starts,
    };
    (summary, walk.events)
}

struct Walk<'w, 'c, 'a> {
    program: &'w Program<'c, 'a>,
    summary_of: &'w dyn Fn(usize) -> &'w Summary,
    index: usize,
    func: &'w HirFunc,
    /// What each local can be used to change.
    held: HashMap<LocalId, Roots>,
    events: Vec<Event>,
    /// What may have started a thread by now.
    start: Option<Span>,
    /// Whether the path goes on.
    alive: bool,
    /// What may have started one at the exits of each open loop.
    loops: Vec<Option<Span>>,
    starts: bool,
}

/// Which way a branch on `cond` goes, when that is known, and whether `cond`
/// still runs.
pub(super) fn branch(cond: &HirExpr) -> Option<(bool, bool)> {
    match cond.known {
        Some(Known::Goes { taken, runs }) => Some((taken, runs)),
        _ => None,
    }
}

/// Whether arm `index` (`None`: the `else`) of a `match` on `scrutinee` may
/// run.
fn may_take(scrutinee: &HirExpr, index: Option<usize>) -> bool {
    !matches!(scrutinee.known, Some(Known::Arm(taken)) if taken != index)
}

/// The global a place is in, reached through no reference.
fn global_of(place: &HirExpr) -> Option<DefId> {
    match &place.kind {
        HirExprKind::Global(def) => Some(*def),
        HirExprKind::Field { base, .. } if !base.ty.is_ref => global_of(base),
        _ => None,
    }
}

/// Whether `expr` is a `ref` of a global, or of a field of one.
fn borrows_global(expr: &HirExpr) -> bool {
    matches!(&expr.kind, HirExprKind::RefOf(place) if global_of(place).is_some())
}

impl Walk<'_, '_, '_> {
    // ---- what a value can change ---------------------------------------

    fn local(&self, local: LocalId) -> Roots {
        self.held.get(&local).cloned().unwrap_or_default()
    }

    /// `ref name as ref unknown`: from here on it is not followed.
    fn is_way_out(&self, expr: &HirExpr) -> bool {
        matches!(&expr.kind, HirExprKind::Retype(inner) if borrows_global(inner))
            && self.program.c.types.is_opaque_ref(expr.ty)
    }

    /// What a write to the place `place` changes: nothing a caller sees for
    /// one of the function's own locals.
    fn place(&self, place: &HirExpr) -> Roots {
        match &place.kind {
            HirExprKind::Global(def) => Roots::from([Root::new(Of::Global(*def))]),
            HirExprKind::Deref(inner) => self.value(inner, 0),
            HirExprKind::Field { base, .. } => {
                let of = if base.is_place() && !base.ty.is_ref {
                    self.place(base)
                } else {
                    self.value(base, 0)
                };
                of.into_iter().map(Root::part).collect()
            }
            _ => Roots::new(),
        }
    }

    /// What the reference (or the value holding one) read from the place
    /// `place` can change. One a plain structure holds points at something
    /// else's: an allocator's handle in a global is not what it allocates.
    fn read(&self, place: &HirExpr) -> Roots {
        if let Some(path) = HirPath::of(place) {
            return self.local(path.local);
        }
        let mut at = place;
        loop {
            let next = match &at.kind {
                HirExprKind::Field { base, .. } => Some(&**base),
                _ => None,
            };
            if self.program.c.is_scoped(at.ty.id) {
                // What it holds is just what it was given.
                return self.place(at);
            }
            if self.program.owns(at.ty.id) {
                return self.place(place).into_iter().map(Root::part).collect();
            }
            let Some(next) = next else {
                return Roots::new();
            };
            at = next;
        }
    }

    /// What out `out` of `expr` can be used to change.
    fn value(&self, expr: &HirExpr, out: usize) -> Roots {
        if out == 0 && !self.program.carries(expr.ty) {
            return Roots::new();
        }
        if expr.is_place() {
            return self.read(expr);
        }
        match &expr.kind {
            HirExprKind::RefOf(inner) if inner.is_place() => {
                let mut found = self.place(inner);
                if self.program.carries(inner.ty) {
                    found.extend(self.read(inner));
                }
                found
            }
            HirExprKind::Retype(_) if self.is_way_out(expr) => Roots::new(),
            HirExprKind::Retype(inner) => {
                let found = self.value(inner, out);
                self.read_as(found, inner.ty, expr.ty)
            }
            HirExprKind::RefOf(inner)
            | HirExprKind::Move(inner)
            | HirExprKind::Then { value: inner, .. } => self.value(inner, out),
            HirExprKind::Struct(values) => self.all(values.iter()),
            HirExprKind::Variant {
                payload: Some(payload),
                ..
            } => self.value(payload, 0),
            HirExprKind::Format(format) => self.all(format.holes.iter().map(|hole| &hole.value)),
            HirExprKind::Call { callee, args, .. } => self.call_gives(callee, args, out),
            HirExprKind::Bind { body, .. } => self.value(body, out),
            HirExprKind::If { then, els, .. } => {
                let mut found = self.value(then, out);
                found.extend(self.value(els, out));
                found
            }
            HirExprKind::Match { arms, els, .. } => {
                let mut found = self.value(els, out);
                for arm in arms {
                    found.extend(self.value(&arm.value, out));
                }
                found
            }
            _ => Roots::new(),
        }
    }

    /// `roots`, held by a `from`, once taken as a `to`.
    fn read_as(&self, roots: Roots, from: TypeRef, to: TypeRef) -> Roots {
        let types = &self.program.c.types;
        if !types.is_opaque_ref(from) || !to.is_ref || types.is_opaque_ref(to) {
            return roots;
        }
        let roots = roots.into_iter().map(|root| root.read_as(to.id));
        roots
            .filter(|root| self.program.is_possible(*root))
            .collect()
    }

    /// What `inner`, which function `target` says of one of its parameters,
    /// is of a call with `args`.
    fn given(&self, target: usize, args: &[HirExpr], inner: Root) -> Roots {
        let Of::Param(param) = inner.of else {
            return Roots::from([inner]);
        };
        let Some(arg) = args.get(param) else {
            return Roots::new();
        };
        let func = &self.program.funcs[target];
        let ty = func.locals[func.params[param].0 as usize].ty;
        let roots = self.read_as(self.value(arg, 0), arg.ty, ty);
        let roots = roots.into_iter().map(|root| root.then(inner));
        roots
            .filter(|root| self.program.is_possible(*root))
            .collect()
    }

    fn all<'e>(&self, values: impl Iterator<Item = &'e HirExpr>) -> Roots {
        values.flat_map(|value| self.value(value, 0)).collect()
    }

    /// What out `out` of a call can be used to change.
    fn call_gives(&self, callee: &HirCallee, args: &[HirExpr], out: usize) -> Roots {
        if let HirCallee::Intrinsic(intrinsic) = callee {
            return match (intrinsic, args.first()) {
                (Intrinsic::ArrayAt | Intrinsic::PtrAdd | Intrinsic::Read, Some(from)) => {
                    self.value(from, 0)
                }
                (Intrinsic::AddressToPtr, _) => Roots::from([Root::new(Of::Address)]),
                _ => Roots::new(),
            };
        }
        let targets = targets(self.program, self.index, callee);
        if targets.is_empty() {
            // Nobody sees its body: any of what it was given.
            return self.all(args.iter());
        }
        let mut found = Roots::new();
        for target in targets {
            for root in (self.summary_of)(target)
                .gives
                .get(out)
                .into_iter()
                .flatten()
            {
                if root.of == Of::Address {
                    found.extend(self.owner_of(target, args));
                } else {
                    found.extend(self.given(target, args, *root));
                }
            }
        }
        found
    }

    /// Whose memory the address function `target` hands back is in: that of
    /// each owner it was given (a list's element), else still nobody's. One
    /// given as a `readonly` arranges its own turns (a lock), or an owner
    /// further out answers for it.
    fn owner_of(&self, target: usize, args: &[HirExpr]) -> Roots {
        let func = &self.program.funcs[target];
        let only_self = self.program.c.hands_back_self(func.key.def);
        let args = if only_self { &args[..1] } else { args };
        let owners = func.params.iter().zip(args).filter(|(param, arg)| {
            let ty = func.locals[param.0 as usize].ty;
            !ty.is_readonly && self.program.owns(arg.ty.id)
        });
        let owners = self.all(owners.map(|(_, arg)| arg));
        let mut found: Roots = owners.into_iter().map(Root::part).collect();
        if found.is_empty() {
            found.insert(Root::new(Of::Address));
        }
        found
    }

    // ---- what locals hold ----------------------------------------------

    /// Adds what `local` can change; whether it grew.
    fn hold(&mut self, local: LocalId, roots: Roots) -> bool {
        if roots.is_empty() || !self.program.carries(self.func.locals[local.0 as usize].ty) {
            return false;
        }
        let held = self.held.entry(local).or_default();
        let before = held.len();
        held.extend(roots);
        held.len() != before
    }

    fn hold_outs(&mut self, locals: &[LocalId], value: &HirExpr) -> bool {
        let mut grew = self.hold_expr(value);
        for (out, local) in locals.iter().enumerate() {
            let roots = self.value(value, out);
            grew |= self.hold(*local, roots);
        }
        grew
    }

    fn hold_capture(
        &mut self,
        scrutinee: &HirExpr,
        capture: Option<LocalId>,
        by_ref: bool,
    ) -> bool {
        let Some(capture) = capture else {
            return false;
        };
        let roots = if by_ref && scrutinee.is_place() {
            self.place(scrutinee)
        } else if scrutinee.is_place() {
            self.read(scrutinee)
        } else {
            self.value(scrutinee, 0)
        };
        self.hold(capture, roots)
    }

    fn hold_block(&mut self, block: &HirBlock) -> bool {
        let mut grew = false;
        for stmt in &block.stmts {
            grew |= match stmt {
                HirStmt::Let { local, value } => self.hold_outs(&[*local], value),
                HirStmt::MultiLet { locals, call } => self.hold_outs(locals, call),
                HirStmt::Assign { place, value, .. } => match HirPath::of(place) {
                    Some(path) => self.hold_outs(&[path.local], value),
                    None => self.hold_expr(value),
                },
                HirStmt::Expr(value) => self.hold_expr(value),
                HirStmt::If { cond, then, els } => {
                    self.hold_expr(cond) | self.hold_block(then) | self.hold_block(els)
                }
                HirStmt::Loop(body) | HirStmt::Block(body) => self.hold_block(body),
                HirStmt::Match {
                    scrutinee,
                    arms,
                    els,
                } => {
                    let mut grew = self.hold_expr(scrutinee) | self.hold_block(els);
                    for arm in arms {
                        grew |= self.hold_capture(scrutinee, arm.capture, arm.by_ref);
                        grew |= self.hold_block(&arm.body);
                    }
                    grew
                }
                _ => false,
            };
        }
        grew
    }

    /// What the locals an expression binds inside it hold.
    fn hold_expr(&mut self, expr: &HirExpr) -> bool {
        let mut grew = false;
        expr.walk(&mut |expr| match &expr.kind {
            HirExprKind::Bind { locals, value, .. } => {
                for (out, local) in locals.iter().enumerate() {
                    let roots = self.value(value, out);
                    grew |= self.hold(*local, roots);
                }
            }
            HirExprKind::Match {
                scrutinee, arms, ..
            } => {
                for arm in arms {
                    grew |= self.hold_capture(scrutinee, arm.capture, arm.by_ref);
                }
            }
            _ => {}
        });
        grew
    }

    // ---- events --------------------------------------------------------

    fn event(&mut self, what: What, span: Span) {
        self.events.push(Event {
            what,
            span,
            start: self.start,
        });
    }

    fn change(&mut self, roots: Roots, span: Span) {
        for root in roots {
            self.event(What::Change(root), span);
        }
    }

    fn started(&mut self, at: Span) {
        self.starts = true;
        self.start.get_or_insert(at);
    }

    /// A value of `ty` may drop, or be copied, here.
    fn glue(&mut self, ty: TypeRef, span: Span) {
        let mut starts = false;
        for hook in self.program.glue(ty) {
            self.event(What::Call(hook), span);
            starts |= (self.summary_of)(hook).starts;
        }
        if starts {
            self.started(span);
        }
    }

    /// Runs each of `branches` from here, and goes on from those that do.
    fn fork(&mut self, branches: &mut [&mut dyn FnMut(&mut Self)]) {
        let start = self.start;
        let mut goes_on = false;
        let mut end = None;
        for branch in branches {
            self.start = start;
            self.alive = true;
            branch(self);
            if self.alive {
                goes_on = true;
                end = end.or(self.start);
            }
        }
        self.alive = goes_on;
        self.start = end;
    }

    /// The arms of a `match` on `scrutinee` that may run, the `else` last.
    fn arms<'e, B: ?Sized>(
        &mut self,
        scrutinee: &HirExpr,
        arms: impl Iterator<Item = (&'e HirPattern, &'e B)>,
        els: &'e B,
        run: fn(&mut Self, &B),
    ) {
        self.expr(scrutinee);
        let arms = arms
            .enumerate()
            .map(|(index, (pattern, body))| (Some(index), Some(pattern), body))
            .chain([(None, None, els)])
            .filter(|(index, ..)| may_take(scrutinee, *index));
        let start = self.start;
        let mut goes_on = false;
        let mut end = None;
        for (_, pattern, body) in arms {
            self.start = start;
            self.alive = true;
            if let Some(pattern) = pattern {
                pattern.parts(&mut |part| self.expr(part));
            }
            run(self, body);
            if self.alive {
                goes_on = true;
                end = end.or(self.start);
            }
        }
        self.alive = goes_on;
        self.start = end;
    }

    fn block(&mut self, block: &HirBlock) {
        for stmt in &block.stmts {
            if !self.alive {
                return;
            }
            self.stmt(stmt);
        }
    }

    fn stmt(&mut self, stmt: &HirStmt) {
        match stmt {
            HirStmt::Let { value, .. }
            | HirStmt::MultiLet { call: value, .. }
            | HirStmt::Expr(value)
            | HirStmt::Note(value) => self.expr(value),
            HirStmt::Assign { place, value, .. } => {
                self.expr(value);
                if HirPath::of(place).is_none() {
                    self.expr(place);
                    let roots = self.place(place);
                    self.change(roots, place.span);
                }
                self.glue(place.ty, place.span);
            }
            HirStmt::Drop { drops, span } => {
                for drop in drops {
                    self.glue(drop.ty, *span);
                }
            }
            HirStmt::Return(_) | HirStmt::Fail(_) => self.alive = false,
            HirStmt::Break(_) | HirStmt::Continue(_) => {
                if let Some(exit) = self.loops.last_mut() {
                    *exit = exit.or(self.start);
                }
                self.alive = false;
            }
            HirStmt::If { cond, then, els } => {
                if let Some((taken, runs)) = branch(cond) {
                    if runs {
                        self.expr(cond);
                    }
                    self.block(if taken { then } else { els });
                } else {
                    self.expr(cond);
                    self.fork(&mut [&mut |walk| walk.block(then), &mut |walk| walk.block(els)]);
                }
            }
            HirStmt::Loop(body) => self.walk_loop(body),
            HirStmt::Match {
                scrutinee,
                arms,
                els,
            } => {
                let arms = arms.iter().map(|arm| (&arm.pattern, &arm.body));
                self.arms(scrutinee, arms, els, Self::block);
            }
            HirStmt::Block(block) => self.block(block),
        }
    }

    /// A start in one round is before all of the next.
    fn walk_loop(&mut self, body: &HirBlock) {
        let events = self.events.len();
        let before = self.start;
        let after = self.once_round(body);
        if before.is_none() && after.is_some() {
            self.events.truncate(events);
            self.start = after;
            self.once_round(body);
        }
        self.start = before.or(after);
        self.alive = true;
    }

    /// What may have started a thread at the loop's end or an exit.
    fn once_round(&mut self, body: &HirBlock) -> Option<Span> {
        self.loops.push(None);
        self.alive = true;
        self.block(body);
        let exits = self.loops.pop().flatten();
        exits.or(self.start.filter(|_| self.alive))
    }

    fn expr(&mut self, expr: &HirExpr) {
        if !self.alive || self.is_way_out(expr) {
            return;
        }
        match &expr.kind {
            HirExprKind::Global(def) => self.event(What::Use(*def), expr.span),
            HirExprKind::Const(def) => {
                let consts = &self.program.c.out.consts;
                if let Some(value) = consts.get(def) {
                    self.expr(value);
                }
            }
            HirExprKind::Call { callee, args, .. } => self.call(expr, callee, args),
            HirExprKind::Format(format) => {
                for hole in &format.holes {
                    self.expr(&hole.value);
                    for target in targets(self.program, self.index, &hole.format) {
                        self.event(What::Call(target), hole.value.span);
                    }
                }
            }
            HirExprKind::Logic { and, lhs, rhs } => {
                if let Some((taken, runs)) = branch(lhs) {
                    if runs {
                        self.expr(lhs);
                    }
                    if taken == *and {
                        self.expr(rhs);
                    }
                } else {
                    self.expr(lhs);
                    self.fork(&mut [&mut |walk| walk.expr(rhs), &mut |_| {}]);
                }
            }
            HirExprKind::If { cond, then, els } => {
                if let Some((taken, runs)) = branch(cond) {
                    if runs {
                        self.expr(cond);
                    }
                    self.expr(if taken { then } else { els });
                } else {
                    self.expr(cond);
                    self.fork(&mut [&mut |walk| walk.expr(then), &mut |walk| walk.expr(els)]);
                }
            }
            HirExprKind::Match {
                scrutinee,
                arms,
                els,
            } => {
                let arms = arms.iter().map(|arm| (&arm.pattern, &arm.value));
                self.arms(scrutinee, arms, &**els, Self::expr);
            }
            HirExprKind::Bind {
                value, body, drops, ..
            } => {
                self.expr(value);
                self.expr(body);
                for drop in drops {
                    self.glue(drop.ty, body.span);
                }
            }
            _ => expr.parts(&mut |part| self.expr(part)),
        }
        if expr.ends_path() {
            self.alive = false;
        }
    }

    fn call(&mut self, expr: &HirExpr, callee: &HirCallee, args: &[HirExpr]) {
        if let HirCallee::Value(value) = callee {
            self.expr(value);
        }
        let is_atomic = matches!(callee, HirCallee::Intrinsic(Intrinsic::Atomic(..)));
        for (index, arg) in args.iter().enumerate() {
            if !(is_atomic && index == 0 && borrows_global(arg)) {
                self.expr(arg);
            }
        }
        if !self.alive {
            return;
        }
        if let HirCallee::Intrinsic(intrinsic) = callee {
            self.intrinsic(expr, *intrinsic, args);
            return;
        }
        let summary_of = self.summary_of;
        let targets = targets(self.program, self.index, callee);
        let mut starts = false;
        for target in &targets {
            self.event(What::Call(*target), expr.span);
            let summary = summary_of(*target);
            // `lilac test` runs each test by itself.
            starts |= summary.starts && !self.program.is_test(*target);
            for root in &summary.writes {
                let roots = self.given(*target, args, *root);
                self.change(roots, expr.span);
            }
        }
        if targets.is_empty() {
            // C, or a value from nowhere seen: it may change what it is
            // given by a typed `ref`, and call what it is given.
            for arg in args.iter().filter(|arg| arg.ty.is_ref) {
                if self.program.c.types.is_func(arg.ty.id) {
                    for target in functions(self.program, self.index, arg) {
                        self.event(What::Call(target), arg.span);
                    }
                } else if !self.program.c.types.is_opaque_ref(arg.ty) {
                    let roots = self.value(arg, 0);
                    self.change(roots, expr.span);
                }
            }
        }
        if starts {
            self.started(expr.span);
        }
        self.glue(expr.ty, expr.span);
    }

    fn intrinsic(&mut self, expr: &HirExpr, intrinsic: Intrinsic, args: &[HirExpr]) {
        match intrinsic {
            Intrinsic::Write
            | Intrinsic::Read
            | Intrinsic::Drop
            | Intrinsic::Memcpy
            | Intrinsic::Memmove
            | Intrinsic::Memset
            | Intrinsic::VectorStore => {
                if let Some(target) = args.first() {
                    let roots = self.value(target, 0);
                    self.change(roots, expr.span);
                    if intrinsic == Intrinsic::Drop {
                        self.glue(target.ty.deref(), expr.span);
                    }
                }
            }
            Intrinsic::StartsThread => {
                if let Some(entry) = args.first() {
                    let entries = functions(self.program, self.index, entry);
                    self.event(What::Start(entries), expr.span);
                }
                self.started(expr.span);
            }
            _ => {}
        }
    }
}
