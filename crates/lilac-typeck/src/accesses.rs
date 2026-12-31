//! Access hooks: what tells that a value with several owners (`Shared`)
//! changes under a reference into it, which only the running program knows
//! (`docs/memory-safety-plan.md`, "What the compiler cannot see").
//!
//! A type that hands out references to a value others own too has three
//! hooks, each taking only `self`:
//!
//! - `@on_borrow` and `@on_borrow_end`, around the time a reference from
//!   one of its methods is in use;
//! - `@on_change`, before a change that would break such a reference.
//!
//! They are called only where it matters. The walk of `stays.rs` knows
//! which references a change through *another* access could break, if both
//! reach one value ([`Accesses::risky`]), and which accesses changes go
//! through ([`Accesses::changes`]). This is the last step over a body: it
//! writes the calls there ([`Checker::insert_accesses`]).
//!
//! An access is one call, such as `node.value()`. It has a copy of the
//! handle's bits (no hook runs, and it never drops) and a flag that says
//! whether it is there, both [`lilac_hir::HirFunc::slots`]. A risky one
//! ends after the last use of everything made from it, by the liveness of
//! the locals that point into it, on every path; one that a loop makes
//! again while the last is in use (`node = ref node.next.value()`) sets the
//! old one aside until the statement is over.
//!
//! A reference a function hands back is the caller's, and its access ends
//! with the function.

use std::collections::{BTreeMap, BTreeSet};

use lilac_hir::{
    ExprId, FuncKey, HirBlock, HirCallee, HirExpr, HirExprKind, HirFunc, HirLocal, HirOld, HirStmt,
    LocalId,
};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::{parallel, Span};
use lilac_ty::{Builtin, TypeId, TypeRef};

use crate::liveness::{self, Live};
use crate::stays::Shared;
use crate::Checker;

/// The hooks, which a type has all of or none.
pub(crate) const ACCESS_HOOKS: [&str; 3] = ["@on_borrow", "@on_borrow_end", "@on_change"];

/// A statement's or block's name while a body stays as it is.
pub(crate) fn address<T>(node: &T) -> usize {
    std::ptr::from_ref(node).addr()
}

/// One call that hands out a reference to a value with other owners.
#[derive(Debug)]
pub(crate) struct Access {
    pub(crate) call: ExprId,
    pub(crate) shared: Shared,
    pub(crate) span: Span,
}

/// The accesses of one function. The rest names them by their index.
#[derive(Debug, Default)]
pub(crate) struct Accesses {
    pub(crate) all: Vec<Access>,
    /// Those a change through another could break the references of.
    pub(crate) risky: BTreeSet<u32>,
    /// By the expression that changes something through an access.
    pub(crate) changes: HashMap<ExprId, Asked>,
    /// By the [`address`] of a statement (after it, or before one that
    /// leaves) or a block (at its start): the locals that point into each.
    pub(crate) holders: HashMap<usize, BTreeMap<u32, HashSet<LocalId>>>,
}

/// A change that asks first.
#[derive(Debug, Default)]
pub(crate) struct Asked {
    /// The accesses it goes through.
    pub(crate) through: BTreeSet<u32>,
    /// Those of the same function it could break a reference of that is used
    /// afterwards. Any other one does not count when it asks.
    pub(crate) breaks: BTreeSet<u32>,
}

impl Accesses {
    /// Whether any hook is to be called.
    pub(crate) fn needs_calls(&self) -> bool {
        !self.risky.is_empty() || !self.changes.is_empty()
    }
}

type Set = BTreeSet<u32>;

/// What to insert at one point.
#[derive(Default)]
struct Calls {
    /// Accesses to set aside, since the statement makes them again.
    set_aside: Set,
    /// Those that were, and end here.
    end_old: Set,
    end: Set,
}

/// Where the risky accesses end.
struct Plan<'p> {
    accesses: &'p Accesses,
    by_call: &'p HashMap<ExprId, u32>,
    live: HashMap<usize, Live>,
    before: HashMap<usize, Calls>,
    after: HashMap<usize, Calls>,
    start: HashMap<usize, Calls>,
    /// What is in use at each open loop's `break`s and `continue`s.
    loops: Vec<(Set, Set)>,
}

impl Plan<'_> {
    /// Those of `on` with no use left at `at`.
    fn over(&self, on: &Set, at: usize) -> Set {
        let holders = self.accesses.holders.get(&at);
        let live = self.live.get(&at);
        let is_used = |access: &&u32| {
            let (Some(holders), Some(live)) = (holders.and_then(|all| all.get(access)), live)
            else {
                return false;
            };
            holders.iter().any(|holder| live.contains(holder))
        };
        on.iter()
            .filter(|access| !is_used(access))
            .copied()
            .collect()
    }

    /// The risky accesses `expr` makes.
    fn made(&self, exprs: &[&HirExpr]) -> Set {
        let mut made = Set::new();
        for expr in exprs {
            expr.walk(&mut |part| {
                made.extend(
                    self.by_call
                        .get(&part.id)
                        .filter(|access| self.accesses.risky.contains(access)),
                );
            });
        }
        made
    }

    /// Walks `block` with `on` in use at its start: what is at its end, or
    /// `None` when it has none.
    fn block(&mut self, block: &HirBlock, mut on: Set) -> Option<Set> {
        let at = address(block);
        let over = self.over(&on, at);
        on.retain(|access| !over.contains(access));
        self.start.entry(at).or_default().end.extend(over);
        for stmt in &block.stmts {
            on = self.stmt(stmt, on)?;
        }
        Some(on)
    }

    fn stmt(&mut self, stmt: &HirStmt, mut on: Set) -> Option<Set> {
        let at = address(stmt);
        let made = match stmt {
            HirStmt::Let { value, .. } | HirStmt::Expr(value) | HirStmt::Note(value) => {
                self.made(&[value])
            }
            HirStmt::MultiLet { call, .. } => self.made(&[call]),
            HirStmt::Assign { place, value, .. } => self.made(&[place, value]),
            HirStmt::If { cond, .. } => self.made(&[cond]),
            HirStmt::Match {
                scrutinee, arms, ..
            } => {
                let mut made = self.made(&[scrutinee]);
                for arm in arms {
                    arm.pattern
                        .parts(&mut |part| made.extend(self.made(&[part])));
                }
                made
            }
            _ => Set::new(),
        };
        let again: Set = made.intersection(&on).copied().collect();
        self.before.entry(at).or_default().set_aside.extend(&again);
        on.extend(made);
        let end_old = |plan: &mut Self, block: &HirBlock| {
            let start = plan.start.entry(address(block)).or_default();
            start.end_old.extend(&again);
        };
        let on = match stmt {
            HirStmt::Return(_) | HirStmt::Fail(_) => {
                self.before.entry(at).or_default().end.extend(on);
                return None;
            }
            HirStmt::Break(_) | HirStmt::Continue(_) => {
                let over = self.over(&on, at);
                on.retain(|access| !over.contains(access));
                self.before.entry(at).or_default().end.extend(over);
                if let Some((breaks, continues)) = self.loops.last_mut() {
                    let is_break = matches!(stmt, HirStmt::Break(_));
                    (if is_break { breaks } else { continues }).extend(on);
                }
                return None;
            }
            HirStmt::Drop { .. } => {
                let over = self.over(&on, at);
                on.retain(|access| !over.contains(access));
                self.before.entry(at).or_default().end.extend(over);
                return Some(on);
            }
            _ if stmt.ends_path() => return None,
            HirStmt::Let { .. }
            | HirStmt::MultiLet { .. }
            | HirStmt::Assign { .. }
            | HirStmt::Expr(_)
            | HirStmt::Note(_) => {
                self.after.entry(at).or_default().end_old.extend(&again);
                Some(on)
            }
            HirStmt::If { then, els, .. } => {
                end_old(self, then);
                end_old(self, els);
                let taken = self.block(then, on.clone());
                join(taken, self.block(els, on))
            }
            HirStmt::Match { arms, els, .. } => {
                end_old(self, els);
                let mut end = self.block(els, on.clone());
                for arm in arms {
                    end_old(self, &arm.body);
                    end = join(end, self.block(&arm.body, on.clone()));
                }
                end
            }
            HirStmt::Loop(body) => {
                let mut head = on;
                loop {
                    self.loops.push((Set::new(), Set::new()));
                    let end = self.block(body, head.clone());
                    let (breaks, continues) = self.loops.pop().unwrap_or_default();
                    let mut next = head.clone();
                    next.extend(end.into_iter().flatten());
                    next.extend(continues);
                    if next == head {
                        break Some(breaks);
                    }
                    head = next;
                }
            }
            HirStmt::Block(block) => self.block(block, on),
        };
        let mut on = on?;
        let over = self.over(&on, at);
        on.retain(|access| !over.contains(access));
        self.after.entry(at).or_default().end.extend(over);
        Some(on)
    }
}

fn join(a: Option<Set>, b: Option<Set>) -> Option<Set> {
    match (a, b) {
        (Some(mut a), Some(b)) => {
            a.extend(b);
            Some(a)
        }
        (a, b) => a.or(b),
    }
}

/// The hidden locals of one access.
struct Slots {
    /// Where the handle is: the call's receiver.
    handle: LocalId,
    /// The handle's bits, once the call has run.
    bits: LocalId,
    /// Whether they are there.
    on: LocalId,
    /// The two again, for one set aside.
    old: Option<(LocalId, LocalId)>,
    /// What the call hands back, while the hook runs.
    out: LocalId,
    hooks: [FuncKey; 3],
    span: Span,
}

/// Writes the calls into one body.
struct Writer<'w> {
    accesses: &'w Accesses,
    by_call: &'w HashMap<ExprId, u32>,
    slots: Vec<Option<Slots>>,
    locals: &'w mut Vec<HirLocal>,
    hidden: &'w mut Vec<LocalId>,
}

impl Checker<'_> {
    /// The access the call `expr` of `callee` in `func` is: of a method of
    /// a type with access hooks that hands back a reference, and is no
    /// method of `func`'s own type, which looks after itself. A method that
    /// can fail, or has more outs, is none.
    pub(crate) fn access(
        &self,
        func: &FuncKey,
        callee: &HirCallee,
        expr: &HirExpr,
    ) -> Option<Shared> {
        let HirCallee::Func(key) = callee else {
            return None;
        };
        let parent = self.res.def(key.def).parent?;
        let hooks = self.decls.hooks.all(ACCESS_HOOKS[0]);
        let has_hook = |hook: &crate::Hook| self.res.def(hook.key.def).parent == Some(parent);
        if !hooks.iter().any(has_hook) || self.res.def(func.def).parent == Some(parent) {
            return None;
        }
        let is_tracked = expr.ty.is_ref && !self.types.is_opaque_ref(expr.ty);
        let sig = &self.work.instances.get(key)?.sig;
        if !is_tracked || sig.returns.len() != 1 {
            return None;
        }
        let owner = sig.params.first().filter(|param| param.is_ref)?.id;
        self.raii_hook(ACCESS_HOOKS[0], owner)?;
        Some(Shared {
            owner,
            target: expr.ty.id,
        })
    }

    /// The indexes of the functions that access such a value, whose bodies
    /// this numbers.
    pub(crate) fn number_accessing(&self, funcs: &mut [HirFunc]) -> HashSet<usize> {
        let mut accessing = HashSet::default();
        if self.decls.hooks.all(ACCESS_HOOKS[0]).is_empty() {
            return accessing;
        }
        let runs = parallel::change(funcs, |_, run| {
            let mut found = Vec::new();
            for (at, func) in run.iter_mut().enumerate() {
                if self.number_if_accessing(func) {
                    found.push(at);
                }
            }
            (run.len(), found)
        });
        let mut first = 0;
        for (count, found) in runs {
            accessing.extend(found.into_iter().map(|at| first + at));
            first += count;
        }
        accessing
    }

    /// Whether `func` accesses such a value; its body is numbered then.
    fn number_if_accessing(&self, func: &mut HirFunc) -> bool {
        let Some(body) = &mut func.body else {
            return false;
        };
        let mut found = false;
        body.walk_exprs(&mut |expr| {
            if let HirExprKind::Call { callee, .. } = &expr.kind {
                found |= self.access(&func.key, callee, expr).is_some();
            }
        });
        if found {
            body.number();
        }
        found
    }

    /// Every function whose address `funcs`, a constant or a global takes,
    /// with the function type it is taken as.
    pub(crate) fn functions_taken(&self, funcs: &[HirFunc]) -> HashSet<(FuncKey, TypeId)> {
        let note = |taken: &mut HashSet<(FuncKey, TypeId)>, expr: &HirExpr| {
            if let HirExprKind::FuncRef(key) = &expr.kind {
                taken.insert((key.clone(), expr.ty.id));
            }
        };
        let in_bodies = parallel::batches(
            funcs.len(),
            || (),
            |(), batch| {
                let mut taken = HashSet::default();
                for body in funcs[batch].iter().filter_map(|func| func.body.as_ref()) {
                    body.walk_exprs(&mut |expr| note(&mut taken, expr));
                }
                taken
            },
        );
        let mut taken: HashSet<(FuncKey, TypeId)> = in_bodies.into_iter().flatten().collect();
        let globals = self.out.globals.values();
        let globals = globals.filter_map(|global| global.value.as_ref());
        for value in self.out.consts.values().chain(globals) {
            value.walk(&mut |expr| note(&mut taken, expr));
        }
        taken
    }

    /// Writes the hooks' calls for `accesses` into `func`.
    pub(crate) fn insert_accesses(&self, func: &mut HirFunc, accesses: &Accesses) {
        let HirFunc {
            body: Some(body),
            returns,
            locals,
            slots: hidden,
            ..
        } = func
        else {
            return;
        };
        let by_call: HashMap<ExprId, u32> = accesses
            .all
            .iter()
            .zip(0..)
            .map(|(access, index)| (access.call, index))
            .collect();
        let mut plan = Plan {
            accesses,
            by_call: &by_call,
            live: liveness::live_at(body, returns),
            before: HashMap::default(),
            after: HashMap::default(),
            start: HashMap::default(),
            loops: Vec::new(),
        };
        let left = plan.block(body, Set::new()).unwrap_or_default();
        let Plan {
            before,
            after,
            start,
            ..
        } = plan;
        // A change to what a local points at, through an access made
        // earlier, asks where it happens.
        let through: Set = accesses
            .changes
            .values()
            .flat_map(|asked| asked.through.iter().copied())
            .collect();
        let again: Set = before
            .values()
            .flat_map(|calls| calls.set_aside.iter().copied())
            .collect();
        let mut writer = Writer {
            accesses,
            by_call: &by_call,
            slots: Vec::new(),
            locals,
            hidden,
        };
        for (access, index) in accesses.all.iter().zip(0..) {
            let hooks = ACCESS_HOOKS.map(|name| self.raii_hook(name, access.shared.owner));
            let [Some(borrow), Some(end), Some(change)] = hooks else {
                writer.slots.push(None);
                continue;
            };
            let needed = accesses.risky.contains(&index) || through.contains(&index);
            let slots = needed.then(|| {
                let owner = TypeRef::value(access.shared.owner);
                let flag = Builtin::Bit8.value();
                let span = access.span;
                Slots {
                    handle: writer.slot(TypeRef::reference(access.shared.owner), span),
                    bits: writer.slot(owner, span),
                    on: writer.slot(flag, span),
                    old: again
                        .contains(&index)
                        .then(|| (writer.slot(owner, span), writer.slot(flag, span))),
                    out: writer.slot(TypeRef::reference(access.shared.target), span),
                    hooks: [borrow, end, change],
                    span,
                }
            });
            writer.slots.push(slots);
        }
        body.walk_exprs_mut(&mut |expr| writer.expr(expr));
        writer.block(body, &before, &after, &start);
        let left = writer.calls(&Calls {
            end: left,
            ..Calls::default()
        });
        body.stmts.extend(left);
        // The constant walk names expressions by number, and the rewrite took them.
        body.number();
    }
}

impl Writer<'_> {
    fn slot(&mut self, ty: TypeRef, span: Span) -> LocalId {
        let id = LocalId(u32::try_from(self.locals.len()).unwrap_or(u32::MAX));
        self.locals.push(HirLocal {
            name: String::new(),
            ty,
            span,
        });
        self.hidden.push(id);
        id
    }

    fn local(&self, local: LocalId, span: Span) -> HirExpr {
        let ty = self.locals[local.0 as usize].ty;
        HirExpr::new(ty, span, HirExprKind::Local(local))
    }

    /// `to = value`, over nothing.
    fn assign(&self, to: LocalId, value: HirExpr) -> HirStmt {
        HirStmt::Assign {
            place: self.local(to, value.span),
            value,
            old: HirOld::Empty(Vec::new()),
        }
    }

    fn flag(&self, flag: LocalId, on: bool, span: Span) -> HirStmt {
        let value = HirExprKind::Int(u64::from(on));
        self.assign(flag, HirExpr::new(Builtin::Bit8.value(), span, value))
    }

    /// The bits of `place`; no hook runs.
    fn bits(place: HirExpr) -> HirExpr {
        HirExpr::new(place.ty, place.span, HirExprKind::Move(Box::new(place)))
    }

    /// Calls hook `which` with the handle in `bits`.
    fn call(&self, slots: &Slots, which: usize, bits: LocalId, span: Span) -> HirStmt {
        let handle = self.local(bits, span);
        let ty = TypeRef::reference(handle.ty.id);
        HirStmt::Expr(HirExpr::new(
            TypeRef::ERROR,
            span,
            HirExprKind::Call {
                callee: HirCallee::Func(slots.hooks[which].clone()),
                args: vec![HirExpr::new(ty, span, HirExprKind::RefOf(Box::new(handle)))],
                rest: Vec::new(),
            },
        ))
    }

    fn when(&self, flag: LocalId, then: Vec<HirStmt>, span: Span) -> HirStmt {
        let block = |stmts| HirBlock { stmts, span };
        HirStmt::If {
            cond: self.local(flag, span),
            then: block(then),
            els: block(Vec::new()),
        }
    }

    fn of(&self, access: u32) -> Option<&Slots> {
        self.slots.get(access as usize)?.as_ref()
    }

    /// Asks before the change `asked` at `span`. The references of this
    /// function that it cannot break, its own among them, do not count.
    fn asks(&self, asked: &Asked, span: Span) -> Vec<HirStmt> {
        let mut out = Vec::new();
        for access in &asked.through {
            let Some(slots) = self.of(*access) else {
                continue;
            };
            let shared = self.accesses.all[*access as usize].shared;
            let others: Vec<&Slots> = self
                .accesses
                .risky
                .difference(&asked.breaks)
                .filter(|other| self.accesses.all[**other as usize].shared == shared)
                .filter_map(|other| self.of(*other))
                .collect();
            let each = |which: usize| {
                let call = |other: &&Slots| {
                    let call = self.call(other, which, other.bits, span);
                    self.when(other.on, vec![call], span)
                };
                others.iter().map(call).collect::<Vec<_>>()
            };
            let mut asks = each(1);
            asks.push(self.call(slots, 2, slots.bits, span));
            asks.extend(each(0));
            out.push(self.when(slots.on, asks, span));
        }
        out
    }

    /// The statements for `calls`, as one that the walks over a body's
    /// expressions see nothing in.
    fn calls(&mut self, calls: &Calls) -> Option<HirStmt> {
        let mut out = Vec::new();
        for access in &calls.set_aside {
            let Some(slots) = self.of(*access) else {
                continue;
            };
            let Some((bits, on)) = slots.old else {
                continue;
            };
            let span = slots.span;
            let kept = Self::bits(self.local(slots.bits, span));
            let then = vec![
                self.assign(bits, kept),
                self.flag(on, true, span),
                self.flag(slots.on, false, span),
            ];
            out.push(self.when(slots.on, then, span));
        }
        let old = calls.end_old.iter().map(|access| (access, true));
        for (access, is_old) in old.chain(calls.end.iter().map(|access| (access, false))) {
            let Some(slots) = self.of(*access) else {
                continue;
            };
            let (bits, on) = match slots.old.filter(|_| is_old) {
                Some(old) => old,
                None if is_old => continue,
                None => (slots.bits, slots.on),
            };
            let span = slots.span;
            let then = vec![self.call(slots, 1, bits, span), self.flag(on, false, span)];
            out.push(self.when(on, then, span));
        }
        if out.is_empty() {
            return None;
        }
        let flag = Builtin::Bit8.value();
        let nothing = HirExpr::new(flag, Span::dummy(), HirExprKind::Int(0));
        let slot = self.slot(flag, Span::dummy());
        Some(HirStmt::Expr(HirExpr::new(
            flag,
            Span::dummy(),
            HirExprKind::Then {
                slot,
                value: Box::new(nothing),
                effects: out,
            },
        )))
    }

    /// Rewrites `expr`, visited before its parts: a call that is an access,
    /// and one that changes something.
    fn expr(&mut self, expr: &mut HirExpr) {
        let id = std::mem::replace(&mut expr.id, ExprId::NONE);
        if id == ExprId::NONE {
            return;
        }
        let (span, accesses) = (expr.span, self.accesses);
        if let HirExprKind::Call { args, .. } = &mut expr.kind {
            if let Some(asked) = accesses.changes.get(&id) {
                // Once every argument is there.
                let asks = self.asks(asked, span);
                if let Some(last) = args.last_mut() {
                    let slot = self.slot(last.ty, last.span);
                    then(last, slot, asks);
                }
            }
        } else if let Some(asked) = accesses.changes.get(&id) {
            // An assignment's place: the reference it goes through.
            let asks = self.asks(asked, span);
            if let Some(reference) = reference_in(expr) {
                let slot = self.slot(reference.ty, reference.span);
                then(reference, slot, asks);
            }
        }
        let Some(index) = self.by_call.get(&id).copied() else {
            return;
        };
        let Some(slots) = self.of(index) else { return };
        let (handle, out) = (slots.handle, slots.out);
        let owner = self.locals[slots.bits.0 as usize].ty;
        let at = HirExprKind::Deref(Box::new(self.local(handle, span)));
        let bits = Self::bits(HirExpr::new(owner, span, at));
        let mut effects = vec![
            self.assign(slots.bits, bits),
            self.flag(slots.on, true, span),
        ];
        if self.accesses.risky.contains(&index) {
            effects.push(self.call(slots, 0, slots.bits, span));
        }
        self.locals[out.0 as usize].ty = expr.ty;
        if let HirExprKind::Call { args, .. } = &mut expr.kind {
            if let Some(receiver) = args.first_mut() {
                self.locals[handle.0 as usize].ty = receiver.ty;
                then(receiver, handle, Vec::new());
            }
        }
        then(expr, out, effects);
    }

    /// Inserts what goes before, after and at the start of things.
    fn block(
        &mut self,
        block: &mut HirBlock,
        before: &HashMap<usize, Calls>,
        after: &HashMap<usize, Calls>,
        start: &HashMap<usize, Calls>,
    ) {
        let mut out = Vec::with_capacity(block.stmts.len());
        let at = address(&*block);
        out.extend(start.get(&at).and_then(|calls| self.calls(calls)));
        let mut places = Vec::with_capacity(block.stmts.len());
        for stmt in &mut block.stmts {
            places.push(address(&*stmt));
            match stmt {
                HirStmt::If { then, els, .. } => {
                    self.block(then, before, after, start);
                    self.block(els, before, after, start);
                }
                HirStmt::Loop(body) | HirStmt::Block(body) => {
                    self.block(body, before, after, start);
                }
                HirStmt::Match { arms, els, .. } => {
                    for arm in arms {
                        self.block(&mut arm.body, before, after, start);
                    }
                    self.block(els, before, after, start);
                }
                _ => {}
            }
        }
        for (stmt, at) in std::mem::take(&mut block.stmts).into_iter().zip(places) {
            out.extend(before.get(&at).and_then(|calls| self.calls(calls)));
            out.push(stmt);
            out.extend(after.get(&at).and_then(|calls| self.calls(calls)));
        }
        out.shrink_to_fit();
        block.stmts = out;
    }
}

/// The reference the place `place` is reached through.
fn reference_in(place: &mut HirExpr) -> Option<&mut HirExpr> {
    match &mut place.kind {
        HirExprKind::Deref(reference) => Some(reference),
        HirExprKind::Field { base, .. } => reference_in(base),
        _ => None,
    }
}

/// `expr`, then `effects`.
fn then(expr: &mut HirExpr, slot: LocalId, effects: Vec<HirStmt>) {
    let value = std::mem::replace(expr, HirExpr::poison(expr.span));
    let lasts = value.lasts;
    *expr = HirExpr::new(
        value.ty,
        value.span,
        HirExprKind::Then {
            slot,
            value: Box::new(value),
            effects,
        },
    );
    expr.lasts = lasts;
}
