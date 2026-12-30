//! A reference keeps its place (`E099`; rule 3 of
//! `docs/memory-safety-plan.md`): while one is still going to be used,
//! nothing may move or replace what it points into, except through it.
//!
//! It runs once every body has checked ([`Checker::check_stays`]), in two
//! steps over the finished HIR:
//!
//! 1. **Summaries.** What each function instance may do to what its
//!    parameters point at ([`Change`]), what its outs point into, and which
//!    parameter it stores in which ([`Summary`]). They come from the bodies
//!    alone, starting from "nothing", until none changes.
//! 2. **The check.** Each body is walked along its paths (`walk.rs`). A
//!    change marks the references it breaks, and using a marked one is the
//!    error, so no liveness is needed.
//!
//! A reference is a set of [`Point`]s: a place, and whether it points *at*
//! a part of it or *inside* what it owns (a list's elements, an either's
//! payload). Replacing a place leaves a reference at it valid, and breaks
//! one inside it. What frees memory is known without naming a type: a value
//! that holds an address is changed, and the change counts for the
//! innermost value around it with an `@on_drop`, its owner
//! ([`Facts::owner`]).
//!
//! What a type can own ([`Facts::owned`]) keeps this gentle: replacing a
//! `String` in a list breaks no reference to a `Player`, since no `String`
//! holds one. Handles (`Checker::is_handle`) are followed, but never
//! reported: an `unsafe ref` is its programmer's promise.
//!
//! A global is a root like a local, the same one in every function, so
//! summaries also say which globals a function changes, hands references to
//! back or stores ([`Summary::globals`]). Templates are not checked: a type
//! parameter could own anything.

mod in_place;
pub(crate) mod walk;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use lilac_error::Diagnostic;
use lilac_hir::{
    ChangeSite, Changed, Effects, FuncKey, HirCallee, HirExprKind, HirFunc, Intrinsic, Layout,
    LocalId,
};
use lilac_resolve::DefId;
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::parallel;
use lilac_span::Span;
use lilac_ty::{TypeId, TypeKind, TypeRef};

use crate::accesses::Accesses;
use crate::fixpoint::{self, Known};
use crate::{Checker, State};

/// The most fields a [`Point`] names: past them it stands for the whole
/// part, so a recursive type has finitely many.
const MAX_FIELDS: usize = 5;

/// The root of a point nobody knows: a reference made from an address.
const UNKNOWN: LocalId = LocalId(u32::MAX);

/// In [`Point::holder`]: nobody knows which field holds the reference.
const ANY_FIELD: u32 = u32::MAX;

/// Set in the root of a point in the value of one access (`accesses.rs`):
/// the rest is the access's index in its function.
const ACCESS: u32 = 1 << 31;

/// Set in the root of a point in a global: the rest is its `DefId`. It is
/// the same in every function.
const GLOBAL: u32 = 1 << 30;

/// The root of a change to any value behind an access hook: a callee's.
const ANYWHERE: u32 = u32::MAX - 1;

/// Whether `root` is no local of the function.
fn is_no_local(root: u32) -> bool {
    root >= GLOBAL
}

/// The access whose value `root` is.
fn access_of(root: u32) -> Option<u32> {
    (root & ACCESS != 0 && root < ANYWHERE).then_some(root & !ACCESS)
}

/// The global whose value `root` is.
fn global_of(root: u32) -> Option<DefId> {
    (root & (ACCESS | GLOBAL) == GLOBAL).then_some(DefId(root & !GLOBAL))
}

/// Somewhere a reference may point: a part of a local, or of what a
/// parameter points at. (A `ref` local is resolved to where it points, so
/// a root is a `ref` only when it is a parameter.)
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Point {
    /// The local's number, or [`UNKNOWN`]'s.
    root: u32,
    /// The fields from it inward.
    fields: Vec<u32>,
    /// Whether it is inside what that place owns, not a part of it.
    inside: bool,
    /// The type of what is there, when it is known.
    ty: Option<TypeId>,
    /// In what a scoped value holds: the fields that lead to the reference
    /// (`[1]` for a closure's second capture), so that what a callee does
    /// through one field is not taken for what it does through another.
    holder: Vec<u32>,
}

/// Each with where the reference was taken.
type Points = BTreeMap<Point, Span>;

/// What happens to a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum What {
    /// Another value takes its place, and what the old one owned goes.
    Replaced,
    /// `@write`: as replaced, and it fills a place a `@read` emptied.
    Written,
    /// The value there ends (`@read`, `@drop`): it is no longer one.
    Ended,
    /// A variable's value moves away.
    Moved,
}

/// A change to a part of what a parameter points at.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Change {
    /// The parameter's index.
    param: usize,
    fields: Vec<u32>,
    inside: bool,
    what: What,
    /// The type of the value replaced.
    ty: TypeId,
}

/// What an out may point into.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum From {
    /// What this parameter points at.
    Param(usize),
    /// A global, by its root.
    Global(u32),
    /// Nobody knows.
    Nobody,
}

/// Where an out may point.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct OutPoint {
    from: From,
    fields: Vec<u32>,
    inside: bool,
    ty: Option<TypeId>,
    /// As [`Point::holder`], in the out.
    holder: Vec<u32>,
}

/// A change made while another reference is in use, which breaks it when
/// the caller gave both the same place. Roots here are parameter indices or
/// globals, resolved together at each call. They may be one parameter: a
/// closure's captures are the fields of one value.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Overlap {
    held: Point,
    changed: Point,
    what: What,
    ty: TypeId,
    /// For a change to a value behind an access hook, whoever owns it:
    /// `changed` is [`ANYWHERE`] then, and only the running program knows.
    shared: Option<Shared>,
}

/// What a caller has to know about a function.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Summary {
    changes: BTreeSet<Change>,
    overlaps: BTreeSet<Overlap>,
    /// Per out.
    outs: Vec<BTreeSet<OutPoint>>,
    /// `(into, from)`: what parameter `from` points at is stored where
    /// parameter `into` points.
    keeps: BTreeSet<(usize, usize)>,
    /// The points in globals it stores where a parameter points.
    keeps_globals: BTreeSet<(usize, Point)>,
    /// What it does to globals, by their roots. The change's `param` is 0.
    globals: BTreeSet<(u32, Change)>,
    /// Everything of the caller's or everyone's that it writes to: parameters by their index,
    /// globals by their roots. Empty but for who asks ([`crate::Options::meaning`]).
    writes: BTreeSet<u32>,
    /// The types of the function values it calls.
    values: BTreeSet<TypeId>,
    /// What it does to values behind access hooks (`Shared`), whoever
    /// owns them. The change's `param` is 0.
    shared: BTreeSet<(Shared, Change)>,
    /// Whether it calls a function value, which could be any function
    /// whose address the program takes.
    calls_values: bool,
}

/// The values one kind of access reaches: those behind a type with access
/// hooks, by the type its method hands back a reference to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Shared {
    /// The type with the hooks.
    pub(crate) owner: TypeId,
    /// What the reference is to.
    pub(crate) target: TypeId,
}

/// The types reachable from a type.
#[derive(Debug, Default)]
struct Owned {
    /// In its own bytes, itself included.
    parts: HashSet<TypeId>,
    /// In memory it owns, or in a payload.
    behind: HashSet<TypeId>,
}

/// What the walks ask about types, remembered.
struct Facts<'c, 'a> {
    c: &'c Checker<'a>,
    funcs: &'c [HirFunc],
    index: Arc<HashMap<&'c FuncKey, usize>>,
    owned: RefCell<HashMap<TypeId, Rc<Owned>>>,
    holds: RefCell<HashMap<TypeId, bool>>,
    raw: RefCell<HashMap<TypeId, bool>>,
    drops: RefCell<HashMap<TypeId, bool>>,
    /// What the functions whose address the program takes do to values
    /// behind access hooks. Known once the summaries are.
    by_values: Arc<BTreeSet<(Shared, Change)>>,
    /// What those do to globals, by their type as a function value. A call
    /// through one whose type was cast away is not followed: it would be a
    /// change by anything, and every allocation is one.
    globals_by_values: Arc<ByValues<u32>>,
    /// The same for values behind access hooks.
    shared_by_values: Arc<ByValues<Shared>>,
}

/// What the functions that a value of each function type may be do, each
/// with whom it does it to.
type ByValues<K> = HashMap<TypeId, BTreeSet<(K, Change)>>;

impl<'c, 'a> Facts<'c, 'a> {
    fn new(
        c: &'c Checker<'a>,
        funcs: &'c [HirFunc],
        index: &Arc<HashMap<&'c FuncKey, usize>>,
    ) -> Self {
        Self {
            c,
            funcs,
            index: Arc::clone(index),
            owned: RefCell::default(),
            holds: RefCell::default(),
            raw: RefCell::default(),
            drops: RefCell::default(),
            by_values: Arc::default(),
            globals_by_values: Arc::default(),
            shared_by_values: Arc::default(),
        }
    }
}

impl Facts<'_, '_> {
    /// The parts of a value of `ty`, and what lies behind it: payloads,
    /// what its `unsafe ref`s point at, and its type's arguments (an owner
    /// of erased memory, `Memory[T]`, says what it holds only there).
    fn owned(&self, ty: TypeId) -> Rc<Owned> {
        if let Some(known) = self.owned.borrow().get(&ty) {
            return known.clone();
        }
        let mut owned = Owned::default();
        let mut stack = vec![(ty, false)];
        while let Some((ty, behind)) = stack.pop() {
            let set = if behind {
                &mut owned.behind
            } else {
                &mut owned.parts
            };
            if !set.insert(ty) {
                continue;
            }
            match self.c.types.kind(ty) {
                TypeKind::Array { elem, .. } => {
                    stack.push((*elem, behind));
                    continue;
                }
                TypeKind::Instance { args, .. } => {
                    stack.extend(args.iter().map(|arg| (arg.id, true)));
                }
                _ => {}
            }
            let mut slot = |slot: &TypeRef, behind: bool| {
                if !slot.is_ref {
                    stack.push((slot.id, behind));
                } else if !self.c.types.is_opaque_ref(*slot) {
                    stack.push((slot.id, true));
                }
            };
            match self.c.out.layouts.get(&ty) {
                Some(Layout::Object { fields }) => {
                    for (_, ty) in fields {
                        slot(ty, behind);
                    }
                }
                Some(Layout::Union { variants }) => {
                    for (_, ty) in variants {
                        slot(ty, true);
                    }
                }
                Some(Layout::Enum { variants, .. }) => {
                    for ty in variants.iter().filter_map(|(_, ty)| ty.as_ref()) {
                        slot(ty, true);
                    }
                }
                None => {}
            }
        }
        let owned = Rc::new(owned);
        self.owned.borrow_mut().insert(ty, owned.clone());
        owned
    }

    /// Whether a value of `ty` may point somewhere: a reference, a scoped
    /// value or a handle.
    fn holds(&self, ty: TypeRef) -> bool {
        if ty.is_ref {
            return !self.c.types.is_func(ty.id);
        }
        if let Some(known) = self.holds.borrow().get(&ty.id) {
            return *known;
        }
        let holds = self.c.is_scoped(ty.id) || self.c.is_handle(ty.id);
        self.holds.borrow_mut().insert(ty.id, holds);
        holds
    }

    /// Whether a holder of type `ty` is checked: a typed reference or a
    /// scoped value.
    fn is_checked(&self, ty: TypeRef) -> bool {
        if ty.is_ref {
            !self.c.types.is_opaque_ref(ty)
        } else {
            self.c.is_scoped(ty.id)
        }
    }

    /// Whether `ty` holds an address that no `@on_drop` of its own manages.
    fn is_raw(&self, ty: TypeId) -> bool {
        if let Some(known) = self.raw.borrow().get(&ty) {
            return *known;
        }
        let raw = !self.has_drop(ty) && self.c.is_handle(ty);
        self.raw.borrow_mut().insert(ty, raw);
        raw
    }

    fn has_drop(&self, ty: TypeId) -> bool {
        if let Some(known) = self.drops.borrow().get(&ty) {
            return *known;
        }
        let drops = self.c.raii_hook("@on_drop", ty).is_some();
        self.drops.borrow_mut().insert(ty, drops);
        drops
    }

    /// The type of field `index` of `ty`.
    fn field(&self, ty: TypeId, index: u32) -> Option<TypeRef> {
        match self.c.out.layouts.get(&ty)? {
            Layout::Object { fields } | Layout::Union { variants: fields } => {
                fields.get(index as usize).map(|(_, ty)| *ty)
            }
            Layout::Enum { .. } => None,
        }
    }

    /// Changing the place `fields` of a `root`, a `ty`: how many of the
    /// fields lead to what changes, and its type. A raw address is its
    /// owner's: the innermost value around it with an `@on_drop`.
    fn owner(&self, root: TypeId, fields: &[u32], ty: TypeId) -> (usize, TypeId) {
        if !self.is_raw(ty) {
            return (fields.len(), ty);
        }
        let mut at = root;
        let mut found = None;
        for (depth, field) in fields.iter().enumerate() {
            if self.has_drop(at) {
                found = Some((depth, at));
            }
            match self.field(at, *field) {
                // A scoped value's reference is what it stands for.
                Some(next) if !next.is_ref || self.c.is_scoped(at) => at = next.id,
                _ => break,
            }
        }
        found.unwrap_or((fields.len(), ty))
    }

    /// The functions `func` calls by name, whose bodies are known.
    fn callees(&self, func: &HirFunc) -> Vec<usize> {
        let mut callees = BTreeSet::new();
        if let Some(body) = &func.body {
            body.walk_exprs(&mut |expr| {
                if let HirExprKind::Call { callee, .. } = &expr.kind {
                    callees.extend(self.func(callee));
                }
            });
        }
        callees.into_iter().collect()
    }

    /// The function `callee` names, when its body is known.
    fn func(&self, callee: &HirCallee) -> Option<usize> {
        match callee {
            HirCallee::Func(key) => self
                .index
                .get(key)
                .copied()
                .filter(|index| self.funcs[*index].body.is_some()),
            _ => None,
        }
    }

    /// The parameter types of `callee`, an intrinsic aside.
    fn params(&self, callee: &HirCallee) -> Vec<TypeRef> {
        match callee {
            HirCallee::Func(key) => self
                .c
                .work
                .instances
                .get(key)
                .map(|found| found.sig.params.clone())
                .unwrap_or_default(),
            HirCallee::Value(value) => self.func_params(value.ty.id),
            HirCallee::Assumed { ty, .. } => self.func_params(*ty),
            HirCallee::Intrinsic(_) => Vec::new(),
        }
    }

    fn func_params(&self, ty: TypeId) -> Vec<TypeRef> {
        match self.c.types.kind(ty) {
            TypeKind::Func { params, .. } => params.clone(),
            _ => Vec::new(),
        }
    }

    /// The summary of a callee whose body nobody sees (C, a function
    /// value): it may replace whatever it is given by `ref`.
    /// One that is only called where a test rules its types out never runs.
    fn unseen(&self, callee: &HirCallee) -> Summary {
        if let HirCallee::Func(key) = callee {
            let instance = self.c.work.instances.get(key);
            if instance.is_some_and(|instance| instance.state == State::Parked) {
                return Summary::default();
            }
        }

        let changes = self
            .params(callee)
            .into_iter()
            .enumerate()
            .filter(|(_, ty)| ty.is_ref && !ty.is_readonly && !self.c.types.is_opaque_ref(*ty))
            .map(|(param, ty)| Change {
                param,
                fields: Vec::new(),
                inside: false,
                what: What::Replaced,
                ty: ty.id,
            })
            .collect();
        Summary {
            changes,
            ..Summary::default()
        }
    }

    /// How a message names `callee`.
    fn callee_name(&self, callee: &HirCallee) -> String {
        match callee {
            HirCallee::Func(key) => format!("`{}`", self.c.res.def(key.def).name),
            HirCallee::Assumed { name, .. } => format!("`{name}`"),
            HirCallee::Intrinsic(Intrinsic::Write) => "`@write`".to_owned(),
            HirCallee::Intrinsic(Intrinsic::Read) => "`@read`".to_owned(),
            HirCallee::Intrinsic(Intrinsic::Drop) => "`@drop`".to_owned(),
            HirCallee::Value(_) | HirCallee::Intrinsic(_) => "this call".to_owned(),
        }
    }
}

/// The errors, what each function does, and by function, the accesses to
/// insert calls for and the values that assignments take.
type Found = (
    Vec<Diagnostic>,
    HashMap<DefId, Effects>,
    Vec<(usize, Accesses)>,
    Vec<(usize, in_place::Taken)>,
    Vec<ChangeSite>,
);

impl Checker<'_> {
    /// Checks every body for `E099` (see the module docs), and keeps what
    /// each function does for the editor. For a program with no other
    /// error, since what failed to check could be anything.
    pub(crate) fn check_stays(&mut self) {
        let mut funcs = std::mem::take(&mut self.out.funcs);
        let accessing = self.number_accessing(&mut funcs);
        let (found, effects, accesses, taken, sites) = self.find_stays(&funcs, &accessing);
        if found.is_empty() {
            if self.options.retain {
                let changed = taken.iter().map(|(index, _)| *index);
                let changed = changed.chain(accesses.iter().map(|(index, _)| *index));
                let changed: BTreeSet<usize> = changed.collect();
                let originals = changed
                    .into_iter()
                    .map(|index| (index, funcs[index].clone()));
                self.originals = originals.collect();
            }
            // First, by the numbers that inserting calls uses up.
            for (index, taken) in taken {
                in_place::take(&mut funcs[index], &taken);
            }
            for (index, accesses) in accesses {
                self.insert_accesses(&mut funcs[index], &accesses);
            }
        }
        self.out.funcs = funcs;
        self.out.effects = effects;
        self.out.meaning.changes = sites;
        for diagnostic in found {
            self.diags.emit(diagnostic);
        }
    }

    fn find_stays(&self, funcs: &[HirFunc], accessing: &HashSet<usize>) -> Found {
        let keys = funcs.iter().enumerate();
        let index = Arc::new(keys.map(|(index, func)| (&func.key, index)).collect());
        let mut facts = Facts::new(self, funcs, &index);
        let start = || Facts::new(self, funcs, &index);
        let callees = parallel::each(funcs.len(), start, |facts, at| facts.callees(&funcs[at]));
        let summaries = fixpoint::solve(&callees, start, |facts, known, at| {
            if self.cancelled() {
                return Summary::default();
            }
            walk::summarize(facts, known, &funcs[at])
        });
        if self.cancelled() {
            return Found::default();
        }
        let values = self.values_taken(funcs);
        if !accessing.is_empty() {
            let taken = values.iter().filter_map(|(key, _)| index.get(key));
            let shared = taken.flat_map(|index| summaries[*index].shared.iter().cloned());
            facts.by_values = Arc::new(shared.collect());
        }
        let globals = Self::by_values(&facts, &summaries, &values, |summary| &summary.globals);
        facts.globals_by_values = Arc::new(globals);
        let mut found = Vec::new();
        let mut accesses = Vec::new();
        let mut seen = HashSet::default();
        let (by_values, globals) = (&facts.by_values, &facts.globals_by_values);

        // What a function value changes may break a reference that its caller
        // was given, so those calling one are looked at again, knowing that.
        let shared = Self::by_values(&facts, &summaries, &values, |summary| &summary.shared);
        let shared = Arc::new(shared);
        let is_changed = |summary: &Summary| {
            let changes = |ty| globals.contains_key(ty) || shared.contains_key(ty);
            summary.values.iter().any(changes)
        };
        let informed = || Facts {
            globals_by_values: Arc::clone(globals),
            shared_by_values: Arc::clone(&shared),
            ..Facts::new(self, funcs, &index)
        };
        let known = summaries.iter().any(is_changed).then(|| {
            fixpoint::solve(&callees, informed, |facts, known, at| {
                if self.cancelled() || !is_changed(&summaries[at]) {
                    return summaries[at].clone();
                }
                walk::summarize(facts, known, &funcs[at])
            })
        });
        let known = known.as_ref().unwrap_or(&summaries);
        let start = || Facts {
            by_values: Arc::clone(by_values),
            ..informed()
        };
        let checked = parallel::each(funcs.len(), start, |facts, at| {
            if self.cancelled() {
                return Default::default();
            }
            walk::check(facts, known, &funcs[at], accessing.contains(&at))
        });
        if self.cancelled() {
            return Found::default();
        }
        let mut changes = Vec::new();
        for (index, (errors, made, changed)) in checked.into_iter().enumerate() {
            changes.extend(changed);
            if made.needs_calls() {
                accesses.push((index, made));
            }
            for (site, diagnostic) in errors {
                // Every instance of a generic body has the same mistake.
                if seen.insert(site) {
                    found.push(diagnostic);
                }
            }
        }
        let search = in_place::Search::new(&facts, &summaries, &values);
        let taken = funcs.iter().enumerate();
        let taken = taken.map(|(index, func)| (index, search.find(func)));
        let taken = taken.filter(|(_, taken)| !taken.is_empty()).collect();
        let place = |span: Span| (span.file.0, span.lo.0, span.hi.0);
        changes.sort_by_key(|change| {
            let of = match change.of {
                Changed::Local(span) => (place(span), 0),
                Changed::Global(def) => ((0, 0, 0), def.0),
            };
            (place(change.at), of)
        });
        changes.dedup();
        let effects = effects(&facts, &summaries);
        (found, effects, accesses, taken, changes)
    }
}

impl Checker<'_> {
    /// The functions a call of a function value may reach. A test is none:
    /// only the test entry has a way to call one.
    fn values_taken(&self, funcs: &[HirFunc]) -> HashSet<(FuncKey, TypeId)> {
        let tests: HashSet<DefId> = self.res.tests.iter().map(|test| test.def).collect();
        let mut taken = self.functions_taken(funcs);
        taken.retain(|(key, _)| !tests.contains(&key.def));
        taken
    }

    /// [`Facts::globals_by_values`] and [`Facts::shared_by_values`], by what
    /// `own` picks of a summary. A function value may call others. A type
    /// whose functions change nothing is left out.
    fn by_values<K: Clone + Ord>(
        facts: &Facts,
        summaries: &[Summary],
        taken: &HashSet<(FuncKey, TypeId)>,
        own: impl Fn(&Summary) -> &BTreeSet<(K, Change)>,
    ) -> ByValues<K> {
        let mut known: ByValues<K> = HashMap::default();
        if summaries.iter().all(|summary| own(summary).is_empty()) {
            return known;
        }
        let taken: Vec<(TypeId, &Summary)> = taken
            .iter()
            .filter_map(|(key, ty)| Some((*ty, &summaries[*facts.index.get(key)?])))
            .collect();
        loop {
            let mut grew = false;
            for (ty, summary) in &taken {
                let mut all = own(summary).clone();
                for called in &summary.values {
                    all.extend(known.get(called).into_iter().flatten().cloned());
                }
                let mine = known.entry(*ty).or_default();
                let before = mine.len();
                mine.extend(all);
                grew |= mine.len() != before;
            }
            if !grew {
                known.retain(|_, changes| !changes.is_empty());
                return known;
            }
        }
    }
}

/// Every function, each after what it calls but for recursion: a
/// depth-first walk's order of leaving.
pub(crate) fn callees_first(callees: &[Vec<usize>]) -> Vec<usize> {
    let mut order = Vec::with_capacity(callees.len());
    let mut seen = vec![false; callees.len()];
    for root in 0..callees.len() {
        // Each function being visited, and how many callees it has done.
        let mut stack = vec![(root, 0)];
        while let Some((index, done)) = stack.pop() {
            if done == 0 && std::mem::replace(&mut seen[index], true) {
                continue;
            }
            match callees[index].get(done) {
                Some(callee) => {
                    stack.push((index, done + 1));
                    stack.push((*callee, 0));
                }
                None => order.push(index),
            }
        }
    }
    order
}

/// What the editor shows of each function, over all its instances.
fn effects(facts: &Facts, summaries: &[Summary]) -> HashMap<DefId, Effects> {
    let mut all: HashMap<DefId, Effects> = HashMap::default();
    for (func, summary) in facts.funcs.iter().zip(summaries) {
        let name = |param: usize| {
            let local = func.params[param];
            func.locals[local.0 as usize].name.clone()
        };
        let effects = all.entry(func.key.def).or_default();
        let global = |root: u32| global_of(root).map(|def| facts.c.res.def(def).name.clone());
        for change in &summary.changes {
            effects.replaces.insert(name(change.param));
        }
        let globals = summary.globals.iter();
        effects
            .replaces
            .extend(globals.filter_map(|(root, _)| global(*root)));
        for write in &summary.writes {
            let written = global(*write).unwrap_or_else(|| name(*write as usize));
            effects.writes.insert(written);
        }
        for (out, local) in summary.outs.iter().zip(&func.returns) {
            if !facts.is_checked(func.locals[local.0 as usize].ty) {
                continue;
            }
            let names = out.iter().filter_map(|point| match point.from {
                From::Param(param) => Some(name(param)),
                From::Global(root) => global(root),
                From::Nobody => None,
            });
            effects.hands_back.extend(names);
        }
    }
    all
}

/// The summaries a walk asks for: those of all functions, or of those looked at
/// so far.
trait Summaries {
    fn of(&self, index: usize) -> &Summary;
}

impl Summaries for Vec<Summary> {
    fn of(&self, index: usize) -> &Summary {
        &self[index]
    }
}

impl Summaries for Known<'_, Summary> {
    fn of(&self, index: usize) -> &Summary {
        Known::of(self, index)
    }
}
