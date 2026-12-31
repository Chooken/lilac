//! The walk of one body along its paths, for its [`Summary`] or its errors
//! (`stays.rs` has the idea).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use lilac_error::{codes, Diagnostic};
use lilac_hir::{
    ChangeSite, Changed, ExprId, HirBlock, HirCallee, HirExpr, HirExprKind, HirFunc, HirOld,
    HirPath, HirStmt, HirValueArm, Intrinsic, LocalId,
};
use lilac_resolve::DefId;
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::Span;
use lilac_ty::{TypeId, TypeKind, TypeRef};

use super::{
    access_of, global_of, is_no_local, Change, Facts, From, OutPoint, Overlap, Owned, Point,
    Points, Shared, Summaries, Summary, What, ACCESS, ANYWHERE, ANY_FIELD, GLOBAL, MAX_FIELDS,
    UNKNOWN,
};
use crate::accesses::{address, Access, Accesses};
use crate::sigs::leading;

/// Two spans that name a mistake: the change, and the use after it.
type Site = (Span, Span);

/// Where something points, and the locals it is reached through.
type Reached = (Points, BTreeSet<u32>);

/// Why a reference is broken.
#[derive(Clone, Debug)]
struct Mark {
    what: What,
    /// The change.
    at: Span,
    /// What makes it, when a call does.
    by: Option<String>,
    /// What changes.
    place: String,
    /// Where the reference was taken.
    taken: Span,
    /// What it points at.
    target: Option<TypeId>,
}

/// What the walk knows at one point.
#[derive(Clone, Debug, Default)]
struct Flow {
    /// Where each local that may point somewhere does.
    held: BTreeMap<u32, Points>,
    /// The locals each was made through: `first` is over `second = ref
    /// first.next`. A change through `second` is beneath what they point
    /// at, so it breaks none of them.
    over: BTreeMap<u32, BTreeSet<u32>>,
    /// The broken ones.
    marks: BTreeMap<u32, Mark>,
    /// Conditional marks become requirements only on a later use.
    pending: BTreeMap<u32, BTreeSet<Overlap>>,
    /// Those that a change through another access breaks when both reach
    /// one value, which only the running program knows: the accesses they
    /// point into, each with that change if it is one that asks.
    risks: BTreeMap<u32, BTreeSet<(u32, Option<ExprId>)>>,
}

type State = Option<Flow>;

/// An argument (or a literal's field) walked before the rest of its call.
struct Waiting {
    points: Points,
    through: BTreeSet<u32>,
    span: Span,
    is_checked: bool,
}

/// A change about to be made.
struct Event {
    point: Point,
    what: What,
    ty: TypeId,
    at: Span,
    /// The expression that makes it.
    id: ExprId,
    /// The call that makes it.
    by: Option<String>,
    /// How to name what changes, when not by `point`: its fields may be
    /// private to what the call is of.
    name: Option<String>,
    /// Whether only callers hear of it: `@read`, `@write` and `@drop` are
    /// for code that keeps track of its memory itself.
    is_raw: bool,
}

impl Event {
    /// The `change` that `call` makes to a value behind an access hook.
    fn anywhere(call: &HirExpr, change: &Change) -> Self {
        Self {
            point: Point {
                root: ANYWHERE,
                fields: change.fields.clone(),
                inside: change.inside,
                ty: None,
                holder: Vec::new(),
            },
            what: change.what,
            ty: change.ty,
            at: call.span,
            id: call.id,
            by: None,
            name: None,
            is_raw: false,
        }
    }

    /// The change of `pair`, a callee's, at `point`.
    fn by_call(call: &HirExpr, name: &str, pair: &Overlap, point: Point) -> Self {
        Self {
            point,
            what: pair.what,
            ty: pair.ty,
            at: call.span,
            id: call.id,
            by: Some(name.to_owned()),
            name: None,
            is_raw: false,
        }
    }

    /// What a caller hears of it, as a change to parameter `param`.
    fn change(&self, param: usize) -> Change {
        Change {
            param,
            fields: self.point.fields.clone(),
            inside: self.point.inside,
            what: self.what,
            ty: self.ty,
        }
    }
}

struct Walk<'w, 'c, 'a> {
    /// The changes to locals and globals, by their roots, for who asks.
    changes: HashSet<(Span, u32)>,
    facts: &'w Facts<'c, 'a>,
    summaries: &'w dyn Summaries,
    func: &'w HirFunc,
    /// Each parameter's index, by local.
    params: HashMap<u32, usize>,
    summary: Summary,
    state: State,
    /// The states at each open loop's `break`s and `continue`s.
    loops: Vec<(State, State)>,
    waiting: Vec<Waiting>,
    /// How deep each local met so far was declared, and in what order.
    declared: HashMap<u32, (usize, usize)>,
    depth: usize,
    /// Whether errors are wanted: not for a summary, nor on a trial walk
    /// of a loop.
    reports: bool,
    /// Whether to name what changes and who does it: only errors say so, and a
    /// trial walk's marks may end up in one.
    names: bool,
    found: Vec<(Site, Diagnostic)>,
    /// The accesses met, by their index.
    accesses: RefCell<Accesses>,
    /// Whether to note who points into them where.
    notes: bool,
}

pub(super) fn summarize(facts: &Facts, summaries: &dyn Summaries, func: &HirFunc) -> Summary {
    let mut summary = Walk::run(facts, summaries, func, false, false).summary;
    let changes = std::mem::take(&mut summary.changes);
    let changes = settle(facts, changes.into_iter().map(|change| ((), change)));
    summary.changes = changes.into_iter().map(|((), change)| change).collect();
    summary.shared = settle(facts, std::mem::take(&mut summary.shared).into_iter());
    summary.globals = settle(facts, std::mem::take(&mut summary.globals).into_iter());
    summary
}

/// A value read out of a place that is filled again (`swap`) has been
/// replaced. The rest that is only written matters when it owns.
fn settle<K: Copy + Ord>(
    facts: &Facts,
    changes: impl Iterator<Item = (K, Change)>,
) -> BTreeSet<(K, Change)> {
    let changes: BTreeSet<(K, Change)> = changes.collect();
    let is_filled = |of: K, change: &Change| {
        let mut twin = change.clone();
        twin.what = What::Written;
        changes.contains(&(of, twin))
    };
    changes
        .iter()
        .filter(|(of, change)| change.what != What::Ended || !is_filled(*of, change))
        .cloned()
        .map(|(of, mut change)| {
            if change.what == What::Written {
                change.what = What::Replaced;
            }
            (of, change)
        })
        .filter(|(_, change)| {
            change.what == What::Ended || !facts.owned(change.ty).behind.is_empty()
        })
        .collect()
}

/// The errors of `func`, and its accesses with who points into them where
/// when it `accesses` anything.
pub(super) fn check(
    facts: &Facts,
    summaries: &dyn Summaries,
    func: &HirFunc,
    accesses: bool,
) -> (Vec<(Site, Diagnostic)>, Accesses, Vec<ChangeSite>) {
    let walk = Walk::run(facts, summaries, func, true, accesses);
    let named = |(at, root): (Span, u32)| {
        let of = if let Some(global) = super::global_of(root) {
            Changed::Global(global)
        } else {
            let local = func.locals.get(root as usize)?;
            Changed::Local(leading(local.span, &local.name))
        };
        Some(ChangeSite { at, of })
    };
    let changes = walk.changes.into_iter().filter_map(named).collect();
    (walk.found, walk.accesses.into_inner(), changes)
}

impl<'w, 'c, 'a> Walk<'w, 'c, 'a> {
    fn run(
        facts: &'w Facts<'c, 'a>,
        summaries: &'w dyn Summaries,
        func: &'w HirFunc,
        reports: bool,
        notes: bool,
    ) -> Self {
        let mut flow = Flow::default();
        for param in &func.params {
            let local = &func.locals[param.0 as usize];
            if facts.holds(local.ty) {
                // What it points at is known by its own number.
                let point = Point {
                    root: param.0,
                    fields: Vec::new(),
                    inside: false,
                    ty: local.ty.is_ref.then_some(local.ty.id),
                    holder: Vec::new(),
                };
                flow.held
                    .insert(param.0, Points::from([(point, local.span)]));
            }
        }
        let mut walk = Walk {
            changes: HashSet::default(),
            facts,
            summaries,
            func,
            params: func
                .params
                .iter()
                .enumerate()
                .map(|(index, param)| (param.0, index))
                .collect(),
            summary: Summary {
                outs: vec![BTreeSet::new(); func.returns.len()],
                ..Summary::default()
            },
            state: Some(flow),
            loops: Vec::new(),
            waiting: Vec::new(),
            declared: HashMap::default(),
            depth: 0,
            reports,
            names: reports,
            found: Vec::new(),
            accesses: RefCell::default(),
            notes,
        };
        for local in func.params.iter().chain(&func.returns) {
            walk.declare(*local);
        }
        if let Some(body) = &func.body {
            walk.block(body);
            walk.leave();
        }
        walk
    }

    fn ty(&self, local: u32) -> TypeRef {
        self.func.locals[local as usize].ty
    }

    /// The type of the local or global `root`. A global's is the declared
    /// one: a check of another build's arms makes no table of globals.
    fn root_ty(&self, root: u32) -> TypeId {
        match global_of(root) {
            Some(def) => {
                let declared = self.facts.c.decls.const_types.get(&def);
                declared.map_or(TypeId::ERROR, |ty| ty.id)
            }
            None => self.ty(root).id,
        }
    }

    fn declare(&mut self, local: LocalId) {
        let order = self.declared.len();
        self.declared.entry(local.0).or_insert((self.depth, order));
    }

    /// The function returns here: its outs point where they do.
    fn leave(&mut self) {
        let Some(state) = &self.state else { return };
        for (index, out) in self.func.returns.iter().enumerate() {
            for point in state.held.get(&out.0).into_iter().flat_map(Points::keys) {
                let from = match self.params.get(&point.root) {
                    Some(param) => From::Param(*param),
                    None if global_of(point.root).is_some() => From::Global(point.root),
                    None if point.root == UNKNOWN.0 => From::Nobody,
                    // Its own local: `E080`, or a handle's promise.
                    None => continue,
                };
                self.summary.outs[index].insert(OutPoint {
                    from,
                    fields: point.fields.clone(),
                    inside: point.inside,
                    ty: point.ty,
                    holder: point.holder.clone(),
                });
            }
        }
        self.state = None;
    }

    // ---- statements ----------------------------------------------------

    fn block(&mut self, block: &HirBlock) {
        self.depth += 1;
        self.note(address(block));
        for stmt in &block.stmts {
            if self.state.is_none() {
                break;
            }
            if stmt.ends_path() {
                self.note(address(stmt));
            }
            self.stmt(stmt);
            self.note(address(stmt));
        }
        self.depth -= 1;
    }

    /// Notes which locals point into which accesses at `at`.
    fn note(&mut self, at: usize) {
        let Some(state) = self.state.as_ref().filter(|_| self.notes) else {
            return;
        };
        let accesses = self.accesses.get_mut();
        for (holder, points) in &state.held {
            let into = points.keys().filter_map(|point| access_of(point.root));
            for access in into {
                let holders = accesses.holders.entry(at).or_default();
                holders.entry(access).or_default().insert(LocalId(*holder));
            }
        }
    }

    fn stmt(&mut self, stmt: &HirStmt) {
        match stmt {
            HirStmt::Let { local, value } => {
                self.eval(value);
                self.bind(&[*local], value);
            }
            HirStmt::MultiLet { locals, call } => {
                self.eval(call);
                self.bind(locals, call);
            }
            HirStmt::Assign { place, value, old } => self.assign(place, value, old),
            HirStmt::Expr(value) | HirStmt::Note(value) => self.eval(value),
            HirStmt::Drop { drops, span } => {
                for drop in drops {
                    // An `@on_drop` of its own may read what it points at.
                    if drop.path.fields.is_empty() && self.facts.has_drop(drop.ty.id) {
                        self.used(drop.path.local.0, *span);
                    }
                }
            }
            HirStmt::Return(_) | HirStmt::Fail(_) => self.leave(),
            HirStmt::Break(_) => {
                let state = self.state.take();
                if let Some((breaks, _)) = self.loops.last_mut() {
                    *breaks = merge(breaks.take(), state);
                }
            }
            HirStmt::Continue(_) => {
                let state = self.state.take();
                if let Some((_, continues)) = self.loops.last_mut() {
                    *continues = merge(continues.take(), state);
                }
            }
            HirStmt::If { cond, then, els } => {
                self.eval(cond);
                let start = self.state.clone();
                self.block(then);
                let after = std::mem::replace(&mut self.state, start);
                self.block(els);
                self.state = merge(after, self.state.take());
            }
            HirStmt::Loop(body) => self.walk_loop(body),
            HirStmt::Match {
                scrutinee,
                arms,
                els,
            } => {
                self.eval(scrutinee);
                let start = self.state.clone();
                let mut end = None;
                for arm in arms {
                    self.state.clone_from(&start);
                    arm.pattern.parts(&mut |part| self.eval(part));
                    if let Some(capture) = arm.capture {
                        self.capture(scrutinee, capture, arm.by_ref);
                    }
                    self.block(&arm.body);
                    end = merge(end, self.state.take());
                }
                self.state = start;
                self.block(els);
                self.state = merge(end, self.state.take());
            }
            HirStmt::Block(block) => self.block(block),
        }
    }

    /// A loop: walked on trial until what is known at its head stops
    /// growing, then for real. The points of a body are finitely many, so
    /// it does.
    fn walk_loop(&mut self, body: &HirBlock) {
        let entry = self.state.take();
        let mut head = entry.clone();
        let reports = std::mem::replace(&mut self.reports, false);
        loop {
            self.state.clone_from(&head);
            let (end, _) = self.once_round(body);
            let next = merge(merge(entry.clone(), end), head.clone());
            if same(&next, &head) {
                break;
            }
            head = next;
        }
        self.reports = reports;
        self.state = head;
        let (_, breaks) = self.once_round(body);
        self.state = breaks;
    }

    /// The states at the loop's end (its `continue`s too) and its `break`s.
    fn once_round(&mut self, body: &HirBlock) -> (State, State) {
        self.loops.push((None, None));
        self.block(body);
        let (breaks, continues) = self.loops.pop().unwrap_or_default();
        (merge(self.state.take(), continues), breaks)
    }

    fn assign(&mut self, place: &HirExpr, value: &HirExpr, old: &HirOld) {
        self.eval(value);
        let owned = HirPath::of(place);
        if owned.is_none() {
            self.eval(place);
        }
        if self.state.is_none() {
            return;
        }
        let holds = self.facts.holds(place.ty);
        // What it points at now, found before the old value goes.
        let (points, through) = if holds {
            self.points(value)
        } else {
            Reached::default()
        };
        let (targets, by_way_of) = self.place(place);
        let is_empty = owned.is_some() && matches!(old, HirOld::Empty(_));
        if !place.ty.is_ref && !is_empty {
            for point in targets.keys() {
                let event = Event {
                    point: point.clone(),
                    what: What::Replaced,
                    ty: place.ty.id,
                    at: place.span,
                    id: place.id,
                    by: None,
                    name: None,
                    is_raw: false,
                };
                self.change(event, &by_way_of, None);
            }
        }
        if !holds {
            return;
        }
        match owned {
            Some(path) if path.fields.is_empty() => self.set(path.local.0, points, through),
            Some(path) => {
                let mut points = points;
                if self.is_scoped_value(self.ty(path.local.0)) {
                    points = held_in(&path.fields, points);
                }
                self.add(path.local.0, points);
            }
            None if self.is_stored(place, value.ty) => self.store(&targets, &points, value.span),
            None => {}
        }
    }

    /// Whether `place = value` stores a tracked reference: a scoped value,
    /// or a reference in a scoped one's field (any other is `unsafe`).
    fn is_stored(&self, place: &HirExpr, value: TypeRef) -> bool {
        if !value.is_ref {
            return self.facts.c.is_scoped(value.id);
        }
        matches!(&place.kind, HirExprKind::Field { base, .. } if self.facts.c.is_scoped(base.ty.id))
    }

    /// `locals` are declared, set from the outs of `value`.
    fn bind(&mut self, locals: &[LocalId], value: &HirExpr) {
        for (index, local) in locals.iter().enumerate() {
            self.declare(*local);
            if self.facts.holds(self.ty(local.0)) {
                let (points, through) = self.out(value, index);
                self.set(local.0, points, through);
            }
        }
    }

    fn capture(&mut self, scrutinee: &HirExpr, capture: LocalId, by_ref: bool) {
        self.declare(capture);
        let ty = self.ty(capture.0);
        if !self.facts.holds(ty) {
            return;
        }
        let (mut points, through) = if by_ref && scrutinee.is_place() {
            self.place(scrutinee)
        } else {
            self.points(scrutinee)
        };
        if by_ref {
            // Another variant in its place would end the payload.
            let inside = |(mut point, at): (Point, Span)| {
                point.inside = true;
                point.ty = Some(ty.id);
                (point, at)
            };
            points = points.into_iter().map(inside).collect();
        }
        self.set(capture.0, points, through);
    }

    /// `local` points at `points` from here on, and nowhere else.
    fn set(&mut self, local: u32, points: Points, mut through: BTreeSet<u32>) {
        let Some(state) = &mut self.state else { return };
        let above: Vec<u32> = through
            .iter()
            .filter_map(|via| state.over.get(via))
            .flatten()
            .copied()
            .collect();
        through.extend(above);
        through.remove(&local);
        for over in state.over.values_mut() {
            over.remove(&local);
        }
        state.over.insert(local, through);
        state.marks.remove(&local);
        state.pending.remove(&local);
        state.risks.remove(&local);
        state.held.insert(local, points);
    }

    /// `local` may point at `points` too.
    fn add(&mut self, local: u32, points: Points) {
        if let Some(state) = &mut self.state {
            let held = state.held.entry(local).or_default();
            for (point, at) in points {
                held.entry(point).or_insert(at);
            }
        }
    }

    /// References to `points` are stored in what `targets` name, at `span`:
    /// `E080` when that outlives one of them.
    fn store(&mut self, targets: &Points, points: &Points, span: Span) {
        let holders: BTreeSet<u32> = targets.keys().map(|target| target.root).collect();
        for holder in holders {
            if is_no_local(holder) {
                continue;
            }
            let given = self.is_given(holder);
            for (point, at) in points {
                let source = point.root;
                if let Some(global) = global_of(source) {
                    if let Some(into) = given {
                        if self.facts.c.is_thread_local(global) {
                            self.report_thread_kept(holder, global, span, *at);
                            continue;
                        }
                        let kept = (into, point.clone());
                        self.summary.keeps_globals.insert(kept);
                    }
                }
                if is_no_local(source) || source == holder {
                    continue;
                }
                if let Some(from) = self.is_given(source) {
                    if let Some(into) = given {
                        self.summary.keeps.insert((into, from));
                    }
                } else if given.is_some() || self.ends_before(source, holder) {
                    self.report_kept(holder, source, span, *at);
                }
            }
            if given.is_none() {
                let others = points.iter().filter(|(point, _)| point.root != holder);
                let mut others = others.map(|(point, at)| (point.clone(), *at)).collect();
                if self.is_scoped_value(self.ty(holder)) {
                    others = held_in(&[ANY_FIELD], others);
                }
                self.add(holder, others);
            }
        }
    }

    /// The parameter `local` is, when what it stands for is the caller's.
    fn is_given(&self, local: u32) -> Option<usize> {
        let param = self.params.get(&local).copied()?;
        self.facts.holds(self.ty(local)).then_some(param)
    }

    /// Whether a value of `ty` is scoped and here, not behind a reference.
    fn is_scoped_value(&self, ty: TypeRef) -> bool {
        !ty.is_ref && self.facts.c.is_scoped(ty.id)
    }

    /// Whether `source` drops before `holder`.
    fn ends_before(&self, source: u32, holder: u32) -> bool {
        match (self.declared.get(&source), self.declared.get(&holder)) {
            (Some(source), Some(holder)) => source > holder,
            _ => false,
        }
    }

    // ---- expressions ---------------------------------------------------

    /// Walks `expr`: each local it reads is a use, each call may change
    /// something.
    fn eval(&mut self, expr: &HirExpr) {
        if self.state.is_none() {
            return;
        }
        match &expr.kind {
            HirExprKind::Local(local) => self.used(local.0, expr.span),
            HirExprKind::Move(inner) => {
                self.eval(inner);
                if let Some(path) = HirPath::of(inner) {
                    self.moved(&path, inner.ty, expr.span);
                }
            }
            HirExprKind::Call { callee, args, .. } => {
                if let HirCallee::Value(callee) = callee {
                    self.eval(callee);
                }
                let first = self.waiting.len();
                self.eval_waiting(args.iter());
                self.call(expr, callee, args, first);
                self.waiting.truncate(first);
            }
            HirExprKind::Struct(values) => {
                let first = self.waiting.len();
                self.eval_waiting(values.iter());
                self.waiting.truncate(first);
            }
            HirExprKind::Format(format) => {
                let first = self.waiting.len();
                self.eval_waiting(format.holes.iter().map(|hole| &hole.value));
                self.waiting.truncate(first);
            }
            HirExprKind::Logic { lhs, rhs, .. } => {
                self.eval(lhs);
                let skipped = self.state.clone();
                self.eval(rhs);
                self.state = merge(skipped, self.state.take());
            }
            HirExprKind::If { cond, then, els } => {
                self.eval(cond);
                let start = self.state.clone();
                self.eval(then);
                let after = std::mem::replace(&mut self.state, start);
                self.eval(els);
                self.state = merge(after, self.state.take());
            }
            HirExprKind::Bind {
                locals,
                value,
                body,
                ..
            } => {
                self.eval(value);
                self.bind(locals, value);
                self.eval(body);
            }
            HirExprKind::Match {
                scrutinee,
                arms,
                els,
            } => self.eval_match(scrutinee, arms, els),
            _ => expr.parts(&mut |part| self.eval(part)),
        }
        if expr.ends_path() {
            self.state = None;
        }
    }

    fn eval_match(&mut self, scrutinee: &HirExpr, arms: &[HirValueArm], els: &HirExpr) {
        self.eval(scrutinee);
        let start = self.state.clone();
        let mut end = None;
        for arm in arms {
            self.state.clone_from(&start);
            arm.pattern.parts(&mut |part| self.eval(part));
            if let Some(capture) = arm.capture {
                self.capture(scrutinee, capture, arm.by_ref);
            }
            self.eval(&arm.value);
            end = merge(end, self.state.take());
        }
        self.state = start;
        self.eval(els);
        self.state = merge(end, self.state.take());
    }

    /// Walks each of `values`, which waits for the rest of its call or
    /// literal.
    fn eval_waiting<'e>(&mut self, values: impl Iterator<Item = &'e HirExpr>) {
        for value in values {
            self.eval(value);
            let (points, through) = if self.facts.holds(value.ty) {
                self.points(value)
            } else {
                Reached::default()
            };
            self.waiting.push(Waiting {
                points,
                through,
                span: value.span,
                is_checked: self.facts.is_checked(value.ty),
            });
        }
    }

    /// The call `expr` runs, its arguments the waiting values from `first`.
    fn call(&mut self, expr: &HirExpr, callee: &HirCallee, args: &[HirExpr], first: usize) {
        if self.state.is_none() {
            return;
        }
        let what = match callee {
            HirCallee::Intrinsic(Intrinsic::Write) => Some(What::Written),
            HirCallee::Intrinsic(Intrinsic::Read | Intrinsic::Drop) => Some(What::Ended),
            HirCallee::Intrinsic(_) => return,
            _ => None,
        };
        let unseen;
        let summaries: &'w dyn Summaries = self.summaries;
        let summary = if let Some(what) = what {
            let Some(place) = args
                .first()
                .filter(|arg| !self.facts.c.types.is_opaque_ref(arg.ty))
            else {
                return;
            };
            unseen = Summary {
                changes: BTreeSet::from([Change {
                    param: 0,
                    fields: Vec::new(),
                    inside: false,
                    what,
                    ty: place.ty.id,
                }]),
                ..Summary::default()
            };
            &unseen
        } else if let Some(index) = self.facts.func(callee) {
            summaries.of(index)
        } else {
            unseen = self.facts.unseen(callee);
            &unseen
        };
        let is_value = matches!(callee, HirCallee::Value(_)) || summary.calls_values;
        self.call_shared(expr, &summary.shared, is_value);
        self.note_values(expr, callee, summary);
        let name = if self.names {
            self.facts.callee_name(callee)
        } else {
            String::new()
        };
        self.call_globals(expr, callee, summary, &name);
        self.call_writes(expr, summary, first);
        let keeps_none = summary.keeps.is_empty() && summary.keeps_globals.is_empty();
        if summary.changes.is_empty() && keeps_none && summary.overlaps.is_empty() {
            return;
        }
        let given: Vec<Reached> = self.waiting[first..]
            .iter()
            .map(|arg| (arg.points.clone(), arg.through.clone()))
            .collect();
        for pair in &summary.overlaps {
            self.check_overlap(expr, &name, pair, &given);
        }
        for change in &summary.changes {
            let Some((points, through)) = given.get(change.param) else {
                continue;
            };
            let mut targets: Vec<(String, Point)> = Vec::new();
            for at in points.keys().filter(|at| at.root != UNKNOWN.0) {
                for point in self.within(at, &change.fields, change.inside) {
                    // What was given, when the change is in that.
                    let is_given = point.root == at.root;
                    let shown = if self.names {
                        self.name(if is_given { at } else { &point })
                    } else {
                        String::new()
                    };
                    targets.push((shown, point));
                }
            }
            for (shown, point) in targets {
                let event = Event {
                    point,
                    what: change.what,
                    ty: change.ty,
                    at: expr.span,
                    id: expr.id,
                    by: Some(name.clone()),
                    name: Some(shown),
                    is_raw: what.is_some(),
                };
                self.change(event, through, Some(first + change.param));
            }
        }
        for (into, from) in &summary.keeps {
            if let (Some((targets, _)), Some((points, _))) = (given.get(*into), given.get(*from)) {
                self.store(targets, points, args[*from].span);
            }
        }
        for (into, point) in &summary.keeps_globals {
            if let Some((targets, _)) = given.get(*into) {
                let points = Points::from([(point.clone(), expr.span)]);
                self.store(targets, &points, expr.span);
            }
        }
    }

    /// Substitute both sides of a callee's requirement. If this body
    /// still cannot tell whether they meet, its caller gets the pair.
    fn check_overlap(&mut self, expr: &HirExpr, name: &str, pair: &Overlap, given: &[Reached]) {
        let held = self.resolve(expr, &pair.held, given);
        if let Some(of) = pair.shared {
            let event = Event::by_call(expr, name, pair, pair.changed.clone());
            self.check_shared(&event, of, &held);
            return;
        }

        for (point, _) in self.resolve(expr, &pair.changed, given) {
            let event = Event::by_call(expr, name, pair, point);
            for (reference, taken) in &held {
                if let Some(next) = self.overlap(reference, &event) {
                    self.summary.overlaps.insert(next);
                    continue;
                }
                let root = reference.root;
                let is_known = !is_no_local(root) || global_of(root).is_some();
                if event.point.root == root
                    && is_known
                    && (breaks(&event, reference, &self.facts.owned(event.ty))
                        || self.replaces_element(reference, &event))
                {
                    let mark = Mark {
                        what: event.what,
                        at: expr.span,
                        by: Some(name.to_owned()),
                        place: self.name(reference),
                        taken: *taken,
                        target: reference.ty,
                    };
                    self.report(&mark, None, expr.span);
                }
            }
        }
    }

    /// What a callee's `part` is here, by what the call gives it.
    fn resolve(&self, expr: &HirExpr, part: &Point, given: &[Reached]) -> Vec<(Point, Span)> {
        if global_of(part.root).is_some() {
            return vec![(part.clone(), expr.span)];
        }
        let mut result = Vec::new();
        if let Some((points, _)) = given.get(part.root as usize) {
            for (base, span) in points {
                for mut point in self.within(base, &part.fields, part.inside) {
                    point.ty = part.ty.or(point.ty);
                    result.push((point, *span));
                }
            }
        }
        result
    }

    /// A callee changes any value `of` covers while it uses `held`: those
    /// behind such an access are counted during the call.
    fn check_shared(&mut self, event: &Event, of: Shared, held: &[(Point, Span)]) {
        let owned = self.facts.owned(event.ty);
        for (point, _) in held {
            if let Some(pair) = self.shared_overlap(point, event, of) {
                self.summary.overlaps.insert(pair);
            }
            let Some(access) = access_of(point.root) else {
                continue;
            };
            let accesses = self.accesses.get_mut();
            if accesses.all[access as usize].shared == of && breaks(event, point, &owned) {
                accesses.risky.insert(access);
            }
        }
    }

    /// Array points have no index. A callback replacing an owning
    /// element through another input may replace the one on loan.
    fn replaces_element(&self, held: &Point, event: &Event) -> bool {
        if held.ty != Some(event.ty) || event.what != What::Replaced {
            return false;
        }
        let mut ty = self.root_ty(held.root);
        for field in &held.fields {
            let Some(slot) = self.facts.field(ty, *field) else {
                return false;
            };
            ty = slot.id;
        }
        matches!(self.facts.c.types.kind(ty), TypeKind::Array { .. })
    }

    /// Notes with whom `event` may clash, which only the caller can tell:
    /// `pair` says it of a reference. An argument is in use already, a
    /// local once it is used again.
    fn note_overlaps(
        &mut self,
        through: &BTreeSet<u32>,
        from: Option<usize>,
        pair: impl Fn(&Self, &Point) -> Option<Overlap>,
    ) {
        // Only a summary tells its callers.
        if self.names {
            return;
        }

        let mut now = Vec::new();
        for (index, arg) in self.waiting.iter().enumerate() {
            if Some(index) != from && arg.is_checked {
                now.extend(arg.points.keys().filter_map(|point| pair(self, point)));
            }
        }

        let mut later = Vec::new();
        if let Some(state) = &self.state {
            let safe = beneath(state, through);
            for (local, points) in &state.held {
                if !safe.contains(local) && self.facts.is_checked(self.ty(*local)) {
                    let pairs = points.keys().filter_map(|point| pair(self, point));
                    later.extend(pairs.map(|pair| (*local, pair)));
                }
            }
        }

        self.summary.overlaps.extend(now);
        if let Some(state) = &mut self.state {
            for (local, pair) in later {
                state.pending.entry(local).or_default().insert(pair);
            }
        }
    }

    fn overlap(&self, held: &Point, event: &Event) -> Option<Overlap> {
        if !self.could_break(event, held) || self.is_lent_whole(held) {
            return None;
        }
        if held.root == event.point.root && !self.may_meet(held, &event.point) {
            return None;
        }
        Some(Overlap {
            held: self.input(held)?,
            changed: self.input(&event.point)?,
            what: event.what,
            ty: event.ty,
            shared: None,
        })
    }

    /// As [`Walk::overlap`], for a change to any value `of` covers.
    fn shared_overlap(&self, held: &Point, event: &Event, of: Shared) -> Option<Overlap> {
        let is_global = global_of(held.root).is_some();
        if is_global || !self.could_break(event, held) || self.is_lent_whole(held) {
            return None;
        }

        let mut changed = event.point.clone();
        changed.root = ANYWHERE;
        Some(Overlap {
            held: self.input(held)?,
            changed,
            what: event.what,
            ty: event.ty,
            shared: Some(of),
        })
    }

    /// Whether `event` could break a reference like `held`, by the types
    /// alone. Most cannot, and a pair that never clashes is not kept.
    fn could_break(&self, event: &Event, held: &Point) -> bool {
        let Some(ty) = held.ty else { return false };
        let owned = self.facts.owned(event.ty);
        match event.what {
            What::Moved => false,
            What::Ended => owned.parts.contains(&ty) || owned.behind.contains(&ty),
            // An array's element is replaced where it is.
            What::Replaced | What::Written => owned.behind.contains(&ty) || ty == event.ty,
        }
    }

    /// Whether `held` is just what a reference parameter points at. That is
    /// in use as an argument throughout the call, so the caller checks it
    /// against every change.
    fn is_lent_whole(&self, held: &Point) -> bool {
        !held.inside
            && held.fields.is_empty()
            && self.params.contains_key(&held.root)
            && self.ty(held.root).is_ref
            && held.ty == Some(self.ty(held.root).id)
    }

    /// Whether two parts of one parameter may be one place: only where
    /// two references of a scoped value lead to them.
    fn may_meet(&self, first: &Point, second: &Point) -> bool {
        if !self.params.contains_key(&first.root) {
            return false;
        }
        let mut ty = self.ty(first.root).id;
        for (mine, its) in first.fields.iter().zip(&second.fields) {
            if mine != its {
                let is_reference = |field| {
                    let slot = self.facts.field(ty, field);
                    slot.is_some_and(|slot| self.facts.holds(slot))
                };
                return self.facts.c.is_scoped(ty) && is_reference(*mine) && is_reference(*its);
            }
            let Some(slot) = self.facts.field(ty, *mine) else {
                return false;
            };
            ty = slot.id;
        }
        false
    }

    /// `point` as the caller knows it, when it is in what a parameter
    /// stands for or in a global.
    fn input(&self, point: &Point) -> Option<Point> {
        let mut part = point.clone();
        if global_of(part.root).is_none() {
            let param = self.is_given(part.root)?;
            // An opaque reference forgets its provenance. A handle's
            // access hooks check shared storage at run time.
            let ty = self.ty(part.root);
            if self.facts.c.types.is_opaque_ref(ty)
                || self.facts.c.raii_hook("@on_borrow", ty.id).is_some()
            {
                return None;
            }
            part.root = u32::try_from(param).ok()?;
        }
        part.holder.clear();
        Some(part)
    }

    /// What the call `expr` of `callee` (`name` in messages) does to globals.
    fn call_globals(&mut self, expr: &HirExpr, callee: &HirCallee, summary: &Summary, name: &str) {
        let mut changes = summary.globals.clone();
        let mut values = summary.values.clone();
        if let HirCallee::Value(value) = callee {
            values.insert(value.ty.id);
        }
        for ty in &values {
            let by_value = self.facts.globals_by_values.get(ty);
            changes.extend(by_value.into_iter().flatten().cloned());
        }
        self.summary.values.extend(values);
        for (root, change) in changes {
            let event = Event {
                point: Point {
                    root,
                    fields: change.fields,
                    inside: change.inside,
                    ty: None,
                    holder: Vec::new(),
                },
                what: change.what,
                ty: change.ty,
                at: expr.span,
                id: expr.id,
                by: Some(name.to_owned()),
                // Its fields may be private to who changes it.
                name: global_of(root).map(|def| self.facts.c.res.def(def).name.clone()),
                is_raw: false,
            };
            self.change(event, &BTreeSet::new(), None);
        }
    }

    /// The function values that the call `expr` calls may change values
    /// behind access hooks while a reference from the caller is in use. As
    /// for a global, one whose type was cast away is not followed: every
    /// allocation is one, and would count each access.
    fn note_values(&mut self, expr: &HirExpr, callee: &HirCallee, summary: &Summary) {
        let facts: &'w Facts<'c, 'a> = self.facts;
        if self.names || facts.shared_by_values.is_empty() {
            return;
        }
        let itself = match callee {
            HirCallee::Value(value) => Some(&value.ty.id),
            _ => None,
        };
        let types = summary.values.iter().chain(itself);
        for (of, change) in types
            .filter_map(|ty| facts.shared_by_values.get(ty))
            .flatten()
        {
            let event = Event::anywhere(expr, change);
            self.note_overlaps(&BTreeSet::new(), None, |walk, held| {
                walk.shared_overlap(held, &event, *of)
            });
        }
    }

    /// What the call `expr` does to values behind access hooks that it was
    /// not given; `is_value` when it may call any function value.
    fn call_shared(&mut self, expr: &HirExpr, shared: &BTreeSet<(Shared, Change)>, is_value: bool) {
        for change in shared {
            if !self.summary.shared.contains(change) {
                self.summary.shared.insert(change.clone());
            }
        }
        self.summary.calls_values |= is_value;

        let facts: &'w Facts<'c, 'a> = self.facts;
        let by_values = is_value.then_some(&*facts.by_values);
        let by_values = by_values.into_iter().flatten();
        for (of, change) in shared.iter().chain(by_values) {
            let event = Event::anywhere(expr, change);
            self.change_shared(&event, *of, &BTreeSet::new(), None);
        }
    }

    // ---- where things point --------------------------------------------

    /// Where the place `expr` is.
    fn place(&self, expr: &HirExpr) -> Reached {
        let mut found = Reached::default();
        self.collect_place(expr, &mut found);
        found
    }

    /// Where the value of `expr` points.
    fn points(&self, expr: &HirExpr) -> Reached {
        self.out(expr, 0)
    }

    /// [`Walk::points`] of out `index` of the call `expr` (any other
    /// expression has one value).
    fn out(&self, expr: &HirExpr, index: usize) -> Reached {
        let mut found = Reached::default();
        self.collect(expr, index, &mut found);
        found
    }

    fn collect_place(&self, expr: &HirExpr, found: &mut Reached) {
        match &expr.kind {
            HirExprKind::Local(local) => {
                let point = Point {
                    root: local.0,
                    fields: Vec::new(),
                    inside: false,
                    ty: Some(expr.ty.id),
                    holder: Vec::new(),
                };
                found.0.insert(point, expr.span);
            }
            HirExprKind::Global(def) => {
                let point = Point {
                    root: GLOBAL | def.0,
                    fields: Vec::new(),
                    inside: false,
                    ty: Some(expr.ty.id),
                    holder: Vec::new(),
                };
                found.0.insert(point, expr.span);
            }
            HirExprKind::Deref(inner) => {
                let mut at = self.points(inner);
                retype(&mut at.0, Some(expr.ty.id));
                join(found, at);
            }
            HirExprKind::Field { base, index } => {
                let (points, through) = if base.ty.is_ref || !base.is_place() {
                    self.points(base)
                } else {
                    self.place(base)
                };
                let mut at = Points::new();
                for (mut point, span) in points {
                    if !point.holder.is_empty() {
                        let parts = self.held_part(&point, &[*index], false);
                        at.extend(parts.into_iter().map(|part| (part, span)));
                        continue;
                    }
                    if !point.inside {
                        extend(&mut point, &[*index]);
                    }
                    if point.root != UNKNOWN.0 {
                        point.ty = Some(expr.ty.id);
                    }
                    at.insert(point, span);
                }
                join(found, (at, through));
            }
            _ => {}
        }
    }

    fn collect(&self, expr: &HirExpr, index: usize, found: &mut Reached) {
        match &expr.kind {
            HirExprKind::Local(local) => self.collect_held(local.0, found),
            _ if expr.is_place() => self.collect_read(expr, found),
            HirExprKind::RefOf(inner) if !inner.is_place() => {
                // A temporary (`slice().get(i)`): what it points at is all
                // that lasts.
                if self.facts.holds(inner.ty) {
                    let (points, through) = self.points(inner);
                    let inside = |(mut point, at): (Point, Span)| {
                        point.inside |= point.root != UNKNOWN.0;
                        (point, at)
                    };
                    join(found, (points.into_iter().map(inside).collect(), through));
                }
            }
            HirExprKind::RefOf(inner) => {
                let mut at = self.place(inner);
                for taken in at.0.values_mut() {
                    *taken = expr.span;
                }
                join(found, at);
            }
            HirExprKind::Move(inner) | HirExprKind::Never(inner) => {
                self.collect(inner, index, found);
            }
            HirExprKind::Retype(inner) => {
                let mut at = self.points(inner);
                if !self.facts.c.types.is_opaque_ref(expr.ty) {
                    retype(&mut at.0, Some(expr.ty.id));
                }
                join(found, at);
            }
            HirExprKind::Struct(values) => {
                let is_scoped = self.is_scoped_value(expr.ty);
                for (field, value) in (0..).zip(values) {
                    if self.facts.holds(value.ty) {
                        let mut at = self.points(value);
                        if is_scoped {
                            at.0 = held_in(&[field], at.0);
                        }
                        join(found, at);
                    }
                }
            }
            HirExprKind::Variant {
                payload: Some(payload),
                ..
            } => {
                if self.facts.holds(payload.ty) {
                    self.collect(payload, 0, found);
                }
            }
            HirExprKind::Format(format) => {
                for hole in &format.holes {
                    self.collect(&hole.value, 0, found);
                }
            }
            HirExprKind::Call { callee, args, rest } => {
                let ty = if index == 0 { expr.ty } else { rest[index - 1] };
                if self.facts.holds(ty) {
                    self.collect_out(expr.span, callee, args, (index, ty), found);
                    self.collect_access(expr, callee, found);
                }
            }
            HirExprKind::Bind { body, .. } => self.collect(body, index, found),
            HirExprKind::If { then, els, .. } => {
                self.collect(then, index, found);
                self.collect(els, index, found);
            }
            HirExprKind::Match { arms, els, .. } => {
                for arm in arms {
                    self.collect(&arm.value, index, found);
                }
                self.collect(els, index, found);
            }
            _ => {}
        }
    }

    /// What a callee calls the place `fields` (`inside` it, or a part) of
    /// what an argument that points at `at` gives it.
    fn within(&self, at: &Point, fields: &[u32], inside: bool) -> Vec<Point> {
        let mut point = at.clone();
        if at.root == UNKNOWN.0 {
            return vec![point];
        }
        if !at.holder.is_empty() {
            return self.held_part(at, fields, inside);
        }
        if at.inside {
            return vec![point];
        }

        // Behind a local that points elsewhere (a slice, a view) is what
        // it points at.
        if !self.params.contains_key(&at.root) {
            if let Some(held) = self.held(at.root) {
                let ty = self.ty(at.root);
                let path = [&at.fields[..], fields].concat();
                if self.is_scoped_value(ty) && self.crosses_reference(ty.id, &path) {
                    let parts = held.keys();
                    return parts
                        .flat_map(|part| self.held_part(part, &path, inside))
                        .collect();
                }
                if inside {
                    let mut held: Vec<Point> = held.keys().cloned().collect();
                    for point in &mut held {
                        point.inside |= point.root != UNKNOWN.0;
                        point.holder.clear();
                    }
                    return held;
                }
            }
        }
        extend(&mut point, fields);
        point.inside = inside;
        vec![point]
    }

    /// Where the part `path` of a scoped value points, of all that `held`,
    /// one of its references, points at: nowhere when another part holds it.
    fn held_part(&self, held: &Point, path: &[u32], inside: bool) -> Vec<Point> {
        let mut point = held.clone();
        if point.root == UNKNOWN.0 || path.is_empty() {
            point.inside |= inside && point.root != UNKNOWN.0;
            return vec![point];
        }
        if point.holder.is_empty() && self.is_given_whole(&point) {
            extend(&mut point, path);
            point.inside = inside;
            return vec![point];
        }

        let mut depth = 0;
        while depth < point.holder.len().min(path.len()) {
            if point.holder[depth] == ANY_FIELD {
                break;
            }
            if point.holder[depth] != path[depth] {
                return Vec::new();
            }
            depth += 1;
        }
        let is_known = !point.holder.is_empty() && point.holder.get(depth) != Some(&ANY_FIELD);
        if !is_known {
            point.holder.clear();
            point.inside |= inside || path.len() > depth + 1;
            return vec![point];
        }
        if depth < point.holder.len() {
            point.holder.drain(..depth);
            point.inside |= inside;
            return vec![point];
        }
        point.holder.clear();
        let rest = &path[depth..];
        if rest.is_empty() && !inside {
            return vec![point];
        }
        self.within(&point, rest, inside)
    }

    /// Whether `point` is a scoped value of the caller's, whose own fields
    /// say where it points.
    fn is_given_whole(&self, point: &Point) -> bool {
        point.ty.is_none() && !point.inside && self.is_given(point.root).is_some()
    }

    /// Whether `path`, of a `ty`, goes through a reference that a scoped
    /// value holds.
    fn crosses_reference(&self, mut ty: TypeId, path: &[u32]) -> bool {
        for field in path {
            let Some(slot) = self.facts.field(ty, *field) else {
                return false;
            };
            if slot.is_ref {
                return true;
            }
            ty = slot.id;
        }
        false
    }

    fn held(&self, local: u32) -> Option<&Points> {
        if is_no_local(local) {
            return None;
        }
        let state = self.state.as_ref()?;
        state.held.get(&local).filter(|held| !held.is_empty())
    }

    fn collect_held(&self, local: u32, found: &mut Reached) {
        found.1.insert(local);
        for (point, at) in self.held(local).into_iter().flatten() {
            found.0.entry(point.clone()).or_insert(*at);
        }
    }

    /// Where the reference (or the value holding one) read out of the place
    /// `expr` points: where the local it is in does, else into what that
    /// place owns.
    fn collect_read(&self, expr: &HirExpr, found: &mut Reached) {
        let target = expr.ty.is_ref.then_some(expr.ty.id);
        let (places, through) = self.place(expr);
        found.1.extend(through);
        let mut read = Points::new();
        for (mut point, at) in places {
            if point.root == UNKNOWN.0 {
                read.insert(point, at);
                continue;
            }
            let held = self.held(point.root).filter(|_| !point.inside);
            // A parameter stands for what it points at.
            let is_own = held.is_some_and(|held| {
                held.keys()
                    .all(|to| to.root == point.root && to.fields.is_empty())
            });
            match held {
                Some(held) if !is_own => {
                    found.1.insert(point.root);
                    if self.is_scoped_value(self.ty(point.root)) {
                        for (part, at) in held {
                            let parts = self.held_part(part, &point.fields, false);
                            read.extend(parts.into_iter().map(|part| (part, *at)));
                        }
                    } else {
                        read.extend(held.iter().map(|(point, at)| (point.clone(), *at)));
                    }
                }
                _ => {
                    // Where a scoped one's reference points, only the
                    // caller knows: it is named by the field that holds it.
                    let is_named = matches!(&expr.kind, HirExprKind::Field { base, .. }
                        if held.is_some() && self.facts.c.is_scoped(base.ty.id));
                    point.inside |= !is_named && (held.is_none() || self.ty(point.root).is_ref);
                    point.ty = target;
                    read.insert(point, at);
                }
            }
        }
        // One of several references: the ones of its type.
        if target.is_some() && read.keys().any(|point| point.ty == target) {
            read.retain(|point, _| point.ty == target);
        }
        join(found, (read, BTreeSet::new()));
    }

    /// The value behind an access hook that the call `expr` reaches, whoever
    /// else owns it.
    fn collect_access(&self, expr: &HirExpr, callee: &HirCallee, found: &mut Reached) {
        let Some(shared) = self.facts.c.access(&self.func.key, callee, expr) else {
            return;
        };
        let mut accesses = self.accesses.borrow_mut();
        let known = accesses
            .all
            .iter()
            .position(|access| access.call == expr.id);
        let index = known.unwrap_or_else(|| {
            accesses.all.push(Access {
                call: expr.id,
                shared,
                span: expr.span,
            });
            accesses.all.len() - 1
        });
        let Ok(index) = u32::try_from(index) else {
            return;
        };
        let point = Point {
            root: ACCESS | index,
            fields: Vec::new(),
            inside: false,
            ty: Some(shared.target),
            holder: Vec::new(),
        };
        found.0.insert(point, expr.span);
    }

    /// Where out `out` (its index and type) of a call points.
    fn collect_out(
        &self,
        span: Span,
        callee: &HirCallee,
        args: &[HirExpr],
        out: (usize, TypeRef),
        found: &mut Reached,
    ) {
        let (index, ty) = out;
        let target = (ty.is_ref && !self.facts.c.types.is_opaque_ref(ty)).then_some(ty.id);
        if let HirCallee::Intrinsic(intrinsic) = callee {
            let mut at = Reached::default();
            match (intrinsic, args.first()) {
                (Intrinsic::ArrayAt | Intrinsic::PtrAdd, Some(from)) => {
                    at = self.points(from);
                    if target.is_some() {
                        retype(&mut at.0, target);
                    }
                }
                (Intrinsic::Read, Some(from)) => {
                    if let HirExprKind::RefOf(place) = &from.kind {
                        at = self.points(place);
                    }
                }
                (Intrinsic::ByteBufferPtr, _) => {}
                _ => {
                    at.0.insert(unknown(), span);
                }
            }
            join(found, at);
            return;
        }
        let outs = self
            .facts
            .func(callee)
            .and_then(|func| self.summaries.of(func).outs.get(index));
        let mut is_unknown = outs.is_none();
        for out in outs.into_iter().flatten() {
            let arg = match out.from {
                From::Param(param) => args.get(param),
                From::Global(root) => {
                    let point = Point {
                        root,
                        fields: out.fields.clone(),
                        inside: out.inside,
                        ty: out.ty,
                        holder: out.holder.clone(),
                    };
                    found.0.insert(point, span);
                    continue;
                }
                From::Nobody => None,
            };
            let Some(arg) = arg else {
                is_unknown = true;
                continue;
            };
            let (points, through) = self.points(arg);
            found.1.extend(through);
            for point in points.into_keys() {
                for mut point in self.within(&point, &out.fields, out.inside) {
                    if point.root != UNKNOWN.0 {
                        point.ty = out.ty.or(point.ty);
                    }
                    let holder = std::mem::take(&mut point.holder);
                    if self.is_scoped_value(ty) {
                        point.holder = holder;
                        hold(&mut point, &out.holder);
                    }
                    found.0.insert(point, span);
                }
            }
        }
        if !is_unknown {
            return;
        }
        // Into what it was given, as `E080` has it; into what that owns,
        // unless it is scoped, which checks for itself.
        let only_self =
            matches!(callee, HirCallee::Func(key) if self.facts.c.hands_back_self(key.def));
        let given = if only_self { &args[..1] } else { args };
        let mut is_known = false;
        for arg in given.iter().filter(|arg| self.facts.holds(arg.ty)) {
            let (points, through) = self.points(arg);
            found.1.extend(through);
            for mut point in points.into_keys() {
                is_known = true;
                if point.root != UNKNOWN.0 && !self.facts.c.is_scoped(ty.id) {
                    point.inside = true;
                    point.ty = target;
                }
                point.holder.clear();
                if self.is_scoped_value(ty) {
                    point.holder.push(ANY_FIELD);
                }
                found.0.insert(point, span);
            }
        }
        if !is_known {
            found.0.insert(unknown(), span);
        }
    }

    // ---- changes and uses ----------------------------------------------

    /// A change through an access, or by a callee to any value `of` covers.
    /// It may break a reference made through another access, when both
    /// reach one value: that one is counted while it is in use, and this
    /// change asks first (`accesses.rs`).
    fn change_shared(
        &mut self,
        event: &Event,
        of: Shared,
        through: &BTreeSet<u32>,
        from: Option<usize>,
    ) {
        let owned = self.facts.owned(event.ty);
        if owned.behind.is_empty() && matches!(event.what, What::Replaced | What::Written) {
            return;
        }
        self.note_overlaps(through, from, |walk, held| {
            walk.shared_overlap(held, event, of)
        });
        let accesses = self.accesses.get_mut();
        let through_access = access_of(event.point.root);
        let asks = through_access.map(|_| event.id);
        let mut broken_now = BTreeSet::new();
        let Some(state) = &mut self.state else { return };
        let broken = |points: &Points, accesses: &Accesses| -> BTreeSet<u32> {
            let of_access = |point: &Point| {
                let access = access_of(point.root)?;
                let is_same = accesses.all[access as usize].shared == of;
                (is_same && breaks(event, point, &owned)).then_some(access)
            };
            points.keys().filter_map(of_access).collect()
        };
        for (index, waiting) in self.waiting.iter().enumerate() {
            if Some(index) != from && waiting.is_checked {
                let risky = broken(&waiting.points, accesses);
                broken_now.extend(risky.iter().copied());
                accesses.risky.extend(risky);
            }
        }
        let safe = beneath(state, through);
        for (holder, points) in &state.held {
            if !safe.contains(holder) {
                let risky = broken(points, accesses);
                if !risky.is_empty() {
                    // It matters once the holder is used again (`used`).
                    let noted = state.risks.entry(*holder).or_default();
                    noted.extend(risky.into_iter().map(|access| (access, asks)));
                }
            }
        }
        if let Some(access) = through_access {
            let asked = accesses.changes.entry(event.id).or_default();
            asked.through.insert(access);
            asked.breaks.extend(broken_now);
        }
    }

    /// What `root` stands for is something else after `at`, whatever it is: also a number,
    /// which breaks no reference. Only for who asks.
    fn note_write(&mut self, root: u32, at: Span) {
        if !self.facts.c.options.meaning || root == UNKNOWN.0 {
            return;
        }
        if self.reports {
            self.changes.insert((at, root));
        }
        if global_of(root).is_some() {
            self.summary.writes.insert(root);
        } else if let Some(param) = self.is_given(root) {
            if !self.ty(root).is_readonly {
                self.summary
                    .writes
                    .insert(u32::try_from(param).unwrap_or(0));
            }
        }
    }

    /// What the callee `summary` tells of writes to what this call gives it.
    fn call_writes(&mut self, expr: &HirExpr, summary: &Summary, first: usize) {
        for write in &summary.writes {
            if global_of(*write).is_some() {
                // Who calls this is no place where the global changes.
                self.summary.writes.insert(*write);
                continue;
            }
            let given = self.waiting.get(first + *write as usize);
            let roots = given.into_iter().flat_map(|given| given.points.keys());
            let roots: BTreeSet<u32> = roots.map(|point| point.root).collect();
            for root in roots.into_iter().filter(|root| access_of(*root).is_none()) {
                self.note_write(root, expr.span);
            }
        }
    }

    /// `event` happens, reached through the locals `through`; `from` is
    /// the waiting argument it comes through.
    fn change(&mut self, mut event: Event, through: &BTreeSet<u32>, from: Option<usize>) {
        if event.point.root == UNKNOWN.0 || self.state.is_none() {
            return;
        }
        if let Some(access) = access_of(event.point.root) {
            let of = self.accesses.get_mut().all[access as usize].shared;
            if !event.point.inside {
                let fields = &event.point.fields;
                let (depth, ty) = self.facts.owner(of.target, fields, event.ty);
                event.point.fields.truncate(depth);
                event.ty = ty;
            }
            self.summary.shared.insert((of, event.change(0)));
            if !event.is_raw {
                self.change_shared(&event, of, through, from);
            }
            return;
        }
        if event.what != What::Moved {
            self.note_write(event.point.root, event.at);
            if !event.point.inside {
                let root = self.root_ty(event.point.root);
                let fields = &event.point.fields;
                let (depth, ty) = self.facts.owner(root, fields, event.ty);
                event.point.fields.truncate(depth);
                event.ty = ty;
            }
            if global_of(event.point.root).is_some() {
                let change = event.change(0);
                self.summary.globals.insert((event.point.root, change));
            }
            let given = self.is_given(event.point.root);
            // What a `readonly` one points at is not replaced, only used
            // through a cast (a lock's words).
            let given = given.filter(|_| !self.ty(event.point.root).is_readonly);
            if let Some(param) = given {
                self.summary.changes.insert(event.change(param));
            }
        }
        if event.is_raw {
            return;
        }
        let owned = self.facts.owned(event.ty);
        if owned.behind.is_empty() && matches!(event.what, What::Replaced | What::Written) {
            return;
        }
        let breaks =
            |point: &Point| point.root == event.point.root && breaks(&event, point, &owned);
        let place = event
            .name
            .clone()
            .unwrap_or_else(|| self.name(&event.point));
        let mark = |point: &Point, taken: Span| Mark {
            what: event.what,
            at: event.at,
            by: event.by.clone(),
            place: place.clone(),
            taken,
            target: point.ty,
        };
        let root = event.point.root;
        if global_of(root).is_some() || self.is_given(root).is_some() {
            self.note_overlaps(through, from, |walk, held| walk.overlap(held, &event));
        }
        let now = self
            .waiting
            .iter()
            .enumerate()
            .filter(|(index, waiting)| Some(*index) != from && waiting.is_checked)
            .find_map(|(_, waiting)| {
                let (point, taken) = waiting.points.iter().find(|(point, _)| breaks(point))?;
                Some((mark(point, *taken), waiting.span))
            });
        let Some(state) = &mut self.state else { return };
        let safe = beneath(state, through);
        let mut marks = Vec::new();
        for (holder, points) in &state.held {
            // Through itself, a reference breaks nothing of its own.
            if safe.contains(holder)
                || state.marks.contains_key(holder)
                || !self.facts.is_checked(self.func.locals[*holder as usize].ty)
            {
                continue;
            }
            if let Some((point, taken)) = points.iter().find(|(point, _)| breaks(point)) {
                marks.push((*holder, mark(point, *taken)));
            }
        }
        state.marks.extend(marks);
        if let Some((mark, used)) = now {
            self.report(&mark, None, used);
        }
    }

    /// The owned place `path` moves away at `span`.
    fn moved(&mut self, path: &HirPath, ty: TypeRef, span: Span) {
        // A hidden local is the compiler's.
        if self.func.locals[path.local.0 as usize].name.is_empty() {
            return;
        }
        let event = Event {
            point: Point {
                root: path.local.0,
                fields: path.fields.clone(),
                inside: false,
                ty: None,
                holder: Vec::new(),
            },
            what: What::Moved,
            ty: ty.id,
            at: span,
            id: ExprId::NONE,
            by: None,
            name: None,
            is_raw: false,
        };
        self.change(event, &BTreeSet::new(), None);
    }

    /// `local` is read at `span`: an error when it is broken. Reported
    /// once.
    fn used(&mut self, local: u32, span: Span) {
        let Some(state) = &mut self.state else { return };
        if let Some(risks) = state.risks.get(&local) {
            let accesses = self.accesses.get_mut();
            for (access, change) in risks {
                accesses.risky.insert(*access);
                let asked = change.and_then(|id| accesses.changes.get_mut(&id));
                if let Some(asked) = asked {
                    asked.breaks.insert(*access);
                }
            }
        }
        if let Some(pairs) = state.pending.get(&local) {
            self.summary.overlaps.extend(pairs.iter().cloned());
        }
        if let Some(mark) = state.marks.remove(&local) {
            self.report(&mark, Some(local), span);
        }
    }

    // ---- messages ------------------------------------------------------

    /// How a message names `point`.
    fn name(&self, point: &Point) -> String {
        let (mut name, mut ty) = if let Some(def) = global_of(point.root) {
            let ty = TypeRef::value(self.root_ty(point.root));
            (self.facts.c.res.def(def).name.clone(), ty)
        } else if is_no_local(point.root) {
            return "this value".to_owned();
        } else {
            let local = &self.func.locals[point.root as usize];
            if local.name.is_empty() {
                return "this value".to_owned();
            }
            (local.name.clone(), local.ty)
        };
        for field in &point.fields {
            let fields = self.facts.c.fields_of(ty.id).unwrap_or_default();
            let Some((field, next)) = fields.get(*field as usize) else {
                break;
            };
            name.push('.');
            name.push_str(field);
            ty = *next;
        }
        name
    }

    fn local_name(&self, local: u32) -> Option<String> {
        let name = &self.func.locals[local as usize].name;
        (!name.is_empty()).then(|| format!("`{name}`"))
    }

    /// `E099`: `holder` (or an argument) is used at `used` after `mark`.
    fn report(&mut self, mark: &Mark, holder: Option<u32>, used: Span) {
        if !self.reports {
            return;
        }
        let name = holder.and_then(|holder| self.local_name(holder));
        let who = name.clone().unwrap_or_else(|| "a reference".to_owned());
        let place = &mark.place;
        let (done, label) = match (mark.what, &mark.by) {
            (What::Moved, _) => ("moved", format!("`{place}` moves here")),
            (What::Ended, Some(by)) => {
                ("changed", format!("{by} may take values out of `{place}`"))
            }
            (_, Some(by)) => ("changed", format!("{by} may replace what `{place}` holds")),
            (_, None) => ("changed", format!("this replaces `{place}`")),
        };
        let mut diagnostic = Diagnostic::error(
            codes::E099,
            format!("`{place}` is {done} while {who} still points into it"),
        )
        .label(mark.at, true, label);
        if mark.taken != mark.at {
            let text = format!("points into `{place}` from here");
            diagnostic = diagnostic.label(mark.taken, false, text);
        }
        if used != mark.taken && used != mark.at {
            let again = match &name {
                Some(name) => format!("{name} is used here"),
                None => "it is used here".to_owned(),
            };
            diagnostic = diagnostic.label(used, false, again);
        }
        let value = mark.target.map(TypeRef::value);
        if let (Some(name), Some(value), Some(holder)) = (&name, value, holder) {
            if self.ty(holder).is_ref && self.facts.c.copies(value) {
                let plain = name.trim_matches('`');
                diagnostic = diagnostic.help(format!(
                    "to keep the value rather than the place, copy it: declare `{plain}` without `ref`"
                ));
            }
        }
        diagnostic = diagnostic.help(match mark.what {
            What::Moved => format!("finish with {who} before moving `{place}`"),
            _ => format!("finish with {who} first, or take it again after the change"),
        });
        if !self.func.key.args.is_empty() {
            let shown = self.facts.c.instance_display(&self.func.key);
            diagnostic = diagnostic.note(format!("in `{shown}`"));
        }
        self.found.push(((mark.at, used), diagnostic));
    }

    /// `E080` for a reference into the `thread_local` `global` stored in what
    /// the parameter `holder` stands for: that is its caller's, which a
    /// thread's job hands on when its thread, and so `global`, has ended.
    fn report_thread_kept(&mut self, holder: u32, global: DefId, span: Span, taken: Span) {
        if !self.reports {
            return;
        }
        let holder = self
            .local_name(holder)
            .unwrap_or_else(|| "a temporary".to_owned());
        let name = &self.facts.c.res.def(global).name;
        let mut diagnostic = Diagnostic::error(
            codes::E080,
            format!("{holder} would keep a reference to `{name}`, which ends with its thread"),
        )
        .label(span, true, format!("may be kept in {holder}"))
        .note("a `thread_local` ends when its thread does, and what a job was given does not");
        if taken != span {
            diagnostic = diagnostic.label(taken, false, format!("`{name}` is borrowed here"));
        }
        self.found.push(((span, taken), diagnostic));
    }

    /// `E080`: `holder` is given a reference to the function's own
    /// `source`, which ends first.
    fn report_kept(&mut self, holder: u32, source: u32, span: Span, taken: Span) {
        if !self.reports {
            return;
        }
        let shown = |local| {
            let name = self.local_name(local);
            name.unwrap_or_else(|| "a temporary".to_owned())
        };
        let (holder, name) = (shown(holder), shown(source));
        let mut diagnostic = Diagnostic::error(
            codes::E080,
            format!("{holder} would keep a reference to {name}, which ends before it"),
        )
        .label(span, true, format!("may be kept in {holder}"));
        if taken != span {
            diagnostic = diagnostic.label(taken, false, format!("{name} is borrowed here"));
        }
        diagnostic = diagnostic.help(format!(
            "declare {name} before {holder}, or take it as a `ref` or `readonly` parameter"
        ));
        self.found.push(((span, taken), diagnostic));
    }
}

/// The locals `through` and those they were made through: a change through
/// them breaks none of these.
fn beneath(state: &Flow, through: &BTreeSet<u32>) -> BTreeSet<u32> {
    let mut safe = through.clone();
    for via in through {
        safe.extend(state.over.get(via).into_iter().flatten());
    }
    safe
}

/// Whether `event` breaks a reference to `point`, in the same thing.
/// `owned` is what the type that changes can own.
fn breaks(event: &Event, point: &Point, owned: &Owned) -> bool {
    let (mine, its) = (&point.fields, &event.point.fields);
    let below = mine.starts_with(its);
    if !(below || its.starts_with(mine)) {
        return false;
    }
    let Some(ty) = point.ty else {
        return event.what == What::Moved;
    };
    match event.what {
        What::Moved => true,
        What::Ended => {
            let is_there = if event.point.inside {
                point.inside
            } else {
                below
            };
            is_there && (owned.parts.contains(&ty) || owned.behind.contains(&ty))
        }
        What::Replaced | What::Written => point.inside && owned.behind.contains(&ty),
    }
}

/// `point` goes `fields` further in.
fn extend(point: &mut Point, fields: &[u32]) {
    let room = MAX_FIELDS.saturating_sub(point.fields.len());
    point.fields.extend(fields.iter().take(room));
}

/// `points`, held by the part `path` of a scoped value.
fn held_in(path: &[u32], points: Points) -> Points {
    let mut held = Points::new();
    for (mut point, at) in points {
        hold(&mut point, path);
        held.entry(point).or_insert(at);
    }
    held
}

/// `point` is held by the part `path` of a scoped value. Past
/// [`MAX_FIELDS`], nobody knows by which field in it.
fn hold(point: &mut Point, path: &[u32]) {
    point.holder.splice(..0, path.iter().copied());
    if point.holder.len() > MAX_FIELDS {
        point.holder.truncate(MAX_FIELDS);
        point.holder[MAX_FIELDS - 1] = ANY_FIELD;
    }
}

fn unknown() -> Point {
    Point {
        root: UNKNOWN.0,
        fields: Vec::new(),
        inside: false,
        ty: None,
        holder: Vec::new(),
    }
}

/// `points` are to a `ty`.
fn retype(points: &mut Points, ty: Option<TypeId>) {
    let old = std::mem::take(points);
    for (mut point, at) in old {
        if point.root != UNKNOWN.0 {
            point.ty = ty;
        }
        points.entry(point).or_insert(at);
    }
}

fn join(into: &mut Reached, from: Reached) {
    for (point, at) in from.0 {
        into.0.entry(point).or_insert(at);
    }
    into.1.extend(from.1);
}

fn merge(a: State, b: State) -> State {
    let (mut a, b) = match (a, b) {
        (Some(a), Some(b)) => (a, b),
        (a, b) => return a.or(b),
    };
    for (local, over) in b.over {
        // Made through it on every path that made it.
        a.over
            .entry(local)
            .and_modify(|mine| mine.retain(|via| over.contains(via)))
            .or_insert(over);
    }
    for (local, points) in b.held {
        let held = a.held.entry(local).or_default();
        for (point, at) in points {
            held.entry(point).or_insert(at);
        }
    }
    for (local, mark) in b.marks {
        a.marks.entry(local).or_insert(mark);
    }
    for (local, pairs) in b.pending {
        a.pending.entry(local).or_default().extend(pairs);
    }
    for (local, risks) in b.risks {
        a.risks.entry(local).or_default().extend(risks);
    }
    Some(a)
}

/// Whether two states say the same, spans aside.
fn same(a: &State, b: &State) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.over == b.over
                && a.marks.keys().eq(b.marks.keys())
                && a.pending == b.pending
                && a.risks == b.risks
                && a.held.len() == b.held.len()
                && a.held
                    .iter()
                    .zip(&b.held)
                    .all(|(a, b)| a.0 == b.0 && a.1.keys().eq(b.1.keys()))
        }
        _ => false,
    }
}
