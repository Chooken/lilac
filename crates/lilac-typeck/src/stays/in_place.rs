//! Which `x = x + y` (and so `x += y`) hand the operator the value of `x`
//! itself, in place of a copy that is dropped right after
//! ([`HirOld::Taken`]).
//!
//! The ownership pass moves a local at its last use. A field, a global or what
//! a `ref` points at has none, so its value is copied, and the old one dropped
//! once the new one is there. Moving it instead gives the same result as long
//! as nobody looks at `x` before that. Who could:
//!
//! - **The right side, while it is worked out.** It goes first then, which is
//!   the same unless it changes `x` ([`Search::may_change`]).
//! - **The operator, through its right operand.** One that overlaps `x`
//!   (`s += s`) is found when it runs, by its address. One that lies in memory
//!   `x` owns, or that owns `x`, is ruled out by the types
//!   ([`Search::is_apart`]).
//! - **The operator, through its left operand.** A type that may lead back to
//!   itself, such as a node with a `Shared` link, always copies.
//! - **The operator, by itself**, which only a global gets it to
//!   ([`Search::reaches`]).
//!
//! Whatever is not ruled out copies, as written. Like the rest of
//! [`super`], this follows no function whose type was cast away.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use lilac_hir::{
    ExprId, FuncKey, HirBlock, HirCallee, HirExpr, HirExprKind, HirFunc, HirOld, HirPath, HirStmt,
};
use lilac_resolve::DefId;
use lilac_ty::{Builtin, TypeId, TypeRef};

use super::{global_of, Change, Facts, Owned, Summary};

/// The values, by their numbers, whose left operand is taken, each with
/// whether the right one may overlap it.
pub(super) type Taken = HashMap<ExprId, bool>;

/// What the search asks about functions, remembered.
pub(super) struct Search<'f, 'c, 'a> {
    facts: &'f Facts<'c, 'a>,
    summaries: &'f [Summary],
    /// The functions whose address the program takes, by their type.
    by_type: HashMap<TypeId, Vec<usize>>,
    /// The types of the globals each function reaches.
    reached: RefCell<HashMap<usize, HashSet<TypeId>>>,
    /// The hooks that copying or dropping each type runs.
    hooks: RefCell<HashMap<TypeId, Vec<usize>>>,
}

impl<'f, 'c, 'a> Search<'f, 'c, 'a> {
    pub(super) fn new(
        facts: &'f Facts<'c, 'a>,
        summaries: &'f [Summary],
        taken: &HashSet<(FuncKey, TypeId)>,
    ) -> Self {
        let mut by_type: HashMap<TypeId, Vec<usize>> = HashMap::new();
        for (key, ty) in taken {
            if let Some(index) = facts.index.get(key) {
                by_type.entry(*ty).or_default().push(*index);
            }
        }
        Self {
            facts,
            summaries,
            by_type,
            reached: RefCell::default(),
            hooks: RefCell::default(),
        }
    }

    /// The assignments of `func` that take the old value.
    pub(super) fn find(&self, func: &HirFunc) -> Taken {
        let mut taken = Taken::new();
        if let Some(body) = &func.body {
            for_each_assign(body, &mut |place, value, old| {
                if matches!(old, HirOld::Full) {
                    if let Some(may_overlap) = self.takes(place, value) {
                        taken.insert(value.id, may_overlap);
                    }
                }
            });
        }
        taken
    }

    /// Whether `place = value` may hand over the old value, and then
    /// whether the right operand may overlap it.
    fn takes(&self, place: &HirExpr, value: &HirExpr) -> Option<bool> {
        let HirExprKind::Call { callee, args, .. } = &value.kind else {
            return None;
        };
        let [left, right] = args.as_slice() else {
            return None;
        };
        let ty = place.ty;
        let is_candidate = !ty.is_ref
            && left.ty == ty
            && value.ty == ty
            && is_same_place(place, left)
            && self.facts.has_copy_hook(ty.id)
            && !self.facts.c.is_scoped(ty.id)
            // One that leads back to its own type may lead to the place.
            && !self.facts.owned(ty.id).behind.contains(&ty.id)
            // It would have to see the old value and the new one.
            && self.facts.c.raii_hook("@on_override", ty.id).is_none();
        if !is_candidate {
            return None;
        }

        if moves_with_calls(place) && calls(right) {
            return None;
        }

        let operator = self.facts.func(callee)?;
        let is_apart = self.is_apart(ty.id, right)
            && !self.may_change(ty.id, right)
            && !self.reaches(operator, ty.id);
        is_apart.then(|| self.may_overlap(place, right))
    }

    /// Whether the right operand is in no memory a `ty` owns, and leads to
    /// none that holds one. A direct overlap is not its question.
    fn is_apart(&self, ty: TypeId, right: &HirExpr) -> bool {
        if matches!(right.kind, HirExprKind::Str(_)) {
            return true;
        }
        let operand = right.ty;
        if self.facts.c.types.is_opaque_ref(operand) || self.facts.holds(TypeRef::value(operand.id))
        {
            return false;
        }
        let other = self.facts.owned(operand.id);
        // Bytes that somebody else may own.
        !other.parts.contains(&Builtin::ByteBuffer.id())
            && !other.behind.contains(&ty)
            && (!operand.is_ref || !self.facts.owned(ty).behind.contains(&operand.id))
    }

    /// Whether the right operand, one [`Self::is_apart`], may overlap `place`.
    fn may_overlap(&self, place: &HirExpr, right: &HirExpr) -> bool {
        if !right.ty.is_ref {
            return false;
        }
        let (ty, other) = (place.ty.id, right.ty.id);
        let could = self.facts.owned(ty).parts.contains(&other)
            || self.facts.owned(other).parts.contains(&ty);
        if !could {
            return false;
        }
        let HirExprKind::RefOf(target) = &right.kind else {
            return true;
        };
        // A temporary, or a variable other than the one assigned to.
        match (HirPath::of(place), HirPath::of(target)) {
            (Some(place), Some(target)) => place.local == target.local,
            _ => target.is_place(),
        }
    }

    /// Whether working out `expr` may change a `ty` that is not its own.
    fn may_change(&self, ty: TypeId, expr: &HirExpr) -> bool {
        let mut found = false;
        expr.walk(&mut |expr| {
            found |= match &expr.kind {
                HirExprKind::Call { callee, args, .. } => self.call_changes(ty, callee, args),
                HirExprKind::Format(format) => {
                    let mut holes = format.holes.iter();
                    holes.any(|hole| self.call_changes(ty, &hole.format, &[]))
                }
                HirExprKind::Then { .. } | HirExprKind::PartsEq(..) => true,
                _ => false,
            };
        });
        found
    }

    fn call_changes(&self, ty: TypeId, callee: &HirCallee, args: &[HirExpr]) -> bool {
        if matches!(callee, HirCallee::Intrinsic(_)) {
            let changes = |arg: &HirExpr| arg.ty.is_ref && !arg.ty.is_readonly;
            return args.iter().any(changes);
        }
        let unseen;
        let summary = if let Some(index) = self.facts.func(callee) {
            &self.summaries[index]
        } else {
            unseen = self.facts.unseen(callee);
            &unseen
        };

        // A change to part of a `T` that lies in the place, or of one the
        // place lies in.
        let owned = self.facts.owned(ty);
        let hits = |whole: TypeId, change: &Change| {
            whole == ty
                || owned.parts.contains(&whole)
                || owned.behind.contains(&whole)
                || self.facts.has(change.ty, ty)
        };
        let params = self.facts.params(callee);
        let by_params = summary.changes.iter().any(|change| {
            params
                .get(change.param)
                .is_none_or(|param| hits(param.id, change))
        });
        let by_values = summary
            .values
            .iter()
            .filter_map(|called| self.facts.globals_by_values.get(called));
        let mut globals = summary.globals.iter().chain(by_values.flatten());
        let by_globals = globals.any(|(root, change)| {
            let global = global_of(*root).and_then(|def| self.global_type(def));
            global.is_none_or(|global| hits(global, change))
        });
        let shared = summary.shared.iter();
        let by_shared = shared
            .chain(self.facts.by_values.iter().filter(|_| summary.calls_values))
            .any(|(shared, change)| hits(shared.target, change));
        by_params || by_globals || by_shared
    }

    fn global_type(&self, def: DefId) -> Option<TypeId> {
        self.facts
            .c
            .out
            .globals
            .get(&def)
            .map(|global| global.ty.id)
    }

    /// Whether the function `index` names, or calls one that names, a global
    /// that has a `ty` in it.
    fn reaches(&self, index: usize, ty: TypeId) -> bool {
        if let Some(globals) = self.reached.borrow().get(&index) {
            return globals.iter().any(|global| self.facts.has(*global, ty));
        }
        let globals = self.globals_reached(index);
        let found = globals.iter().any(|global| self.facts.has(*global, ty));
        self.reached.borrow_mut().insert(index, globals);
        found
    }

    /// The types of the globals the function `start`, and all it may call,
    /// name. Any of them may panic, which runs the hooks a panic runs.
    fn globals_reached(&self, start: usize) -> HashSet<TypeId> {
        let mut found = Reached::default();
        found.called.push(start);
        for hook in ["@panic_head", "@compiler_print", "@exit"] {
            let hooks = self.facts.c.decls.hooks.get(hook);
            let hook = hooks.and_then(|hooks| hooks.first());
            found
                .called
                .extend(hook.and_then(|hook| self.facts.index.get(&hook.key)));
        }

        let mut seen = HashSet::new();
        while let Some(index) = found.called.pop() {
            if !seen.insert(index) {
                continue;
            }
            let func = &self.facts.funcs[index];
            for local in &func.locals {
                self.hooks_of(local.ty, &mut found);
            }
            if let Some(body) = &func.body {
                body.walk_exprs(&mut |expr| self.note(expr, &mut found));
            }
        }
        found.globals
    }

    /// Adds what `expr` itself names or calls.
    fn note(&self, expr: &HirExpr, found: &mut Reached) {
        self.hooks_of(expr.ty, found);
        match &expr.kind {
            HirExprKind::Global(_) => {
                found.globals.insert(expr.ty.id);
            }
            HirExprKind::FuncRef(key) => found.called.extend(self.facts.index.get(key)),
            HirExprKind::Const(def) if found.consts.insert(*def) => {
                if let Some(value) = self.facts.c.out.consts.get(def) {
                    value.walk(&mut |expr| self.note(expr, found));
                }
            }
            HirExprKind::Call { callee, .. } => self.note_callee(callee, found),
            HirExprKind::Format(format) => {
                for hole in &format.holes {
                    self.note_callee(&hole.format, found);
                }
            }
            HirExprKind::PartsEq(left, _) => {
                for part in self.facts.owned(left.ty.id).all() {
                    if let Some(hook) = self.facts.c.out.equality.get(part) {
                        let keys = std::iter::once(&hook.key).chain(&hook.condition);
                        let called = keys.filter_map(|key| self.facts.index.get(key));
                        found.called.extend(called);
                    }
                }
            }
            _ => {}
        }
    }

    fn note_callee(&self, callee: &HirCallee, found: &mut Reached) {
        if let HirCallee::Value(value) = callee {
            let targets = self.by_type.get(&value.ty.id);
            found.called.extend(targets.into_iter().flatten());
        } else {
            found.called.extend(self.facts.func(callee));
        }
    }

    /// Adds the hooks that copying or dropping a `ty` runs.
    fn hooks_of(&self, ty: TypeRef, found: &mut Reached) {
        if ty.is_ref || !found.types.insert(ty.id) {
            return;
        }
        let mut known = self.hooks.borrow_mut();
        let hooks = known.entry(ty.id).or_insert_with(|| {
            let names = ["@on_copy", "@on_drop", "@on_override"];
            let owned = self.facts.owned(ty.id);
            let keys = owned
                .all()
                .flat_map(|part| names.map(|name| self.facts.c.raii_hook(name, *part)));
            let hooks: HashSet<usize> = keys
                .flatten()
                .filter_map(|key| self.facts.index.get(&key).copied())
                .collect();
            hooks.into_iter().collect()
        });
        found.called.extend(hooks.iter());
    }
}

/// What [`Search::globals_reached`] has met.
#[derive(Default)]
struct Reached {
    globals: HashSet<TypeId>,
    /// The functions still to walk.
    called: Vec<usize>,
    /// The constants and the types already looked at.
    consts: HashSet<DefId>,
    types: HashSet<TypeId>,
}

impl Owned {
    /// Every type a value has in it or owns.
    fn all(&self) -> impl Iterator<Item = &TypeId> {
        self.parts.iter().chain(&self.behind)
    }
}

impl Facts<'_, '_> {
    /// Whether a `whole` is a `ty`, or has one in it or in what it owns.
    fn has(&self, whole: TypeId, ty: TypeId) -> bool {
        let owned = self.owned(whole);
        owned.parts.contains(&ty) || owned.behind.contains(&ty)
    }

    /// Whether copying a `ty` runs a hook.
    fn has_copy_hook(&self, ty: TypeId) -> bool {
        let owned = self.owned(ty);
        let found = owned
            .all()
            .any(|part| self.c.raii_hook("@on_copy", *part).is_some());
        found
    }
}

/// Marks what [`Search::find`] found.
pub(super) fn take(func: &mut HirFunc, taken: &Taken) {
    if let Some(body) = &mut func.body {
        for_each_assign_mut(body, &mut |_, value, old| {
            if let Some(may_overlap) = taken.get(&value.id) {
                *old = HirOld::Taken {
                    may_overlap: *may_overlap,
                };
            }
        });
    }
}

/// Whether a call may make `place` name another one: it goes through a
/// reference that is no variable of this function.
fn moves_with_calls(place: &HirExpr) -> bool {
    match &place.kind {
        HirExprKind::Field { base, .. } => moves_with_calls(base),
        HirExprKind::Deref(inner) => !matches!(inner.kind, HirExprKind::Local(_)),
        _ => false,
    }
}

fn calls(expr: &HirExpr) -> bool {
    let mut found = false;
    expr.walk(&mut |expr| found |= matches!(expr.kind, HirExprKind::Call { .. }));
    found
}

/// Whether two expressions name one place, whatever else happens: the same
/// variable, then the same fields and references.
fn is_same_place(a: &HirExpr, b: &HirExpr) -> bool {
    match (&a.kind, &b.kind) {
        (HirExprKind::Local(a), HirExprKind::Local(b)) => a == b,
        (HirExprKind::Global(a), HirExprKind::Global(b)) => a == b,
        (HirExprKind::Deref(a), HirExprKind::Deref(b)) => is_same_place(a, b),
        (HirExprKind::Field { base: a, index: i }, HirExprKind::Field { base: b, index: j }) => {
            i == j && is_same_place(a, b)
        }
        _ => false,
    }
}

macro_rules! assigns {
    ($name:ident $(, $mut:tt)?) => {
        /// Calls `f` on every assignment of `block` and the blocks in it: the
        /// place, the value and what happens to the old one.
        fn $name(
            block: & $($mut)? HirBlock,
            f: &mut dyn FnMut(& $($mut)? HirExpr, & $($mut)? HirExpr, & $($mut)? HirOld),
        ) {
            for stmt in & $($mut)? block.stmts {
                match stmt {
                    HirStmt::Assign { place, value, old } => f(place, value, old),
                    HirStmt::If { then, els, .. } => {
                        $name(then, f);
                        $name(els, f);
                    }
                    HirStmt::Loop(body) | HirStmt::Block(body) => $name(body, f),
                    HirStmt::Match { arms, els, .. } => {
                        for arm in arms {
                            $name(& $($mut)? arm.body, f);
                        }
                        $name(els, f);
                    }
                    _ => {}
                }
            }
        }
    };
}

assigns!(for_each_assign);
assigns!(for_each_assign_mut, mut);
