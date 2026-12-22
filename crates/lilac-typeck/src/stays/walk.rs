//! The walk of one body along its paths, for its [`Summary`] or its errors
//! (`stays.rs` has the idea).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use lilac_error::{codes, Diagnostic};
use lilac_hir::{
    HirBlock, HirCallee, HirExpr, HirExprKind, HirFunc, HirOld, HirPath, HirStmt, HirValueArm,
    Intrinsic, LocalId,
};
use lilac_span::Span;
use lilac_ty::{TypeId, TypeRef};

use super::{Change, Facts, OutPoint, Point, Points, Summary, What, MAX_FIELDS, UNKNOWN};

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
    /// The call that makes it.
    by: Option<String>,
    /// How to name what changes, when not by `point`: its fields may be
    /// private to what the call is of.
    name: Option<String>,
    /// Whether only callers hear of it: `@read`, `@write` and `@drop` are
    /// for code that keeps track of its memory itself.
    is_raw: bool,
}

struct Walk<'w, 'c, 'a> {
    facts: &'w Facts<'c, 'a>,
    summaries: &'w [Summary],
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
    found: Vec<(Site, Diagnostic)>,
}

pub(super) fn summarize(facts: &Facts, summaries: &[Summary], func: &HirFunc) -> Summary {
    let mut summary = Walk::run(facts, summaries, func, false).summary;
    // A value read out of a place that is filled again (`swap`) has been
    // replaced. The rest that is only written matters when it owns.
    let written: BTreeSet<Change> = summary
        .changes
        .iter()
        .filter(|change| change.what == What::Written)
        .cloned()
        .collect();
    summary.changes = summary
        .changes
        .into_iter()
        .filter(|change| {
            let mut twin = change.clone();
            twin.what = What::Written;
            change.what != What::Ended || !written.contains(&twin)
        })
        .map(|mut change| {
            if change.what == What::Written {
                change.what = What::Replaced;
            }
            change
        })
        .filter(|change| change.what == What::Ended || !facts.owned(change.ty).behind.is_empty())
        .collect();
    summary
}

pub(super) fn check(
    facts: &Facts,
    summaries: &[Summary],
    func: &HirFunc,
) -> Vec<(Site, Diagnostic)> {
    Walk::run(facts, summaries, func, true).found
}

impl<'w, 'c, 'a> Walk<'w, 'c, 'a> {
    fn run(
        facts: &'w Facts<'c, 'a>,
        summaries: &'w [Summary],
        func: &'w HirFunc,
        reports: bool,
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
                };
                flow.held
                    .insert(param.0, Points::from([(point, local.span)]));
            }
        }
        let mut walk = Walk {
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
            declared: HashMap::new(),
            depth: 0,
            reports,
            found: Vec::new(),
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

    fn declare(&mut self, local: LocalId) {
        let order = self.declared.len();
        self.declared.entry(local.0).or_insert((self.depth, order));
    }

    /// The function returns here: its outs point where they do.
    fn leave(&mut self) {
        let Some(state) = &self.state else { return };
        for (index, out) in self.func.returns.iter().enumerate() {
            for point in state.held.get(&out.0).into_iter().flat_map(Points::keys) {
                let param = self.params.get(&point.root).copied();
                if param.is_none() && point.root != UNKNOWN.0 {
                    // Its own local: `E080`, or a handle's promise.
                    continue;
                }
                self.summary.outs[index].insert(OutPoint {
                    param,
                    fields: point.fields.clone(),
                    inside: point.inside,
                    ty: point.ty,
                });
            }
        }
        self.state = None;
    }

    // ---- statements ----------------------------------------------------

    fn block(&mut self, block: &HirBlock) {
        self.depth += 1;
        for stmt in &block.stmts {
            if self.state.is_none() {
                break;
            }
            self.stmt(stmt);
        }
        self.depth -= 1;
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
            HirStmt::Expr(value) => self.eval(value),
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
            Some(path) => self.add(path.local.0, points),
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
            if holder == UNKNOWN.0 {
                continue;
            }
            let given = self.is_given(holder);
            for (point, at) in points {
                let source = point.root;
                if source == UNKNOWN.0 || source == holder {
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
                let others = others.map(|(point, at)| (point.clone(), *at)).collect();
                self.add(holder, others);
            }
        }
    }

    /// The parameter `local` is, when what it stands for is the caller's.
    fn is_given(&self, local: u32) -> Option<usize> {
        let param = self.params.get(&local).copied()?;
        self.facts.holds(self.ty(local)).then_some(param)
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
            &self.summaries[index]
        } else {
            unseen = self.facts.unseen(callee);
            &unseen
        };
        if summary.changes.is_empty() && summary.keeps.is_empty() {
            return;
        }
        let name = self.facts.callee_name(callee);
        let given: Vec<Reached> = self.waiting[first..]
            .iter()
            .map(|arg| (arg.points.clone(), arg.through.clone()))
            .collect();
        for change in &summary.changes {
            let Some((points, through)) = given.get(change.param) else {
                continue;
            };
            let mut targets: Vec<(String, Point)> = Vec::new();
            for at in points.keys().filter(|at| at.root != UNKNOWN.0) {
                for point in self.within(at, &change.fields, change.inside) {
                    // What was given, when the change is in that.
                    let is_given = point.root == at.root;
                    let shown = self.name(if is_given { at } else { &point });
                    targets.push((shown, point));
                }
            }
            for (shown, point) in targets {
                let event = Event {
                    point,
                    what: change.what,
                    ty: change.ty,
                    at: expr.span,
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
                for value in values {
                    if self.facts.holds(value.ty) {
                        self.collect(value, 0, found);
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
        if at.root == UNKNOWN.0 || at.inside {
            return vec![point];
        }
        // Behind a local that points elsewhere (a slice, a view) is what
        // it points at.
        if inside && !self.params.contains_key(&at.root) {
            if let Some(held) = self.held(at.root) {
                let mut held: Vec<Point> = held.keys().cloned().collect();
                for point in &mut held {
                    point.inside |= point.root != UNKNOWN.0;
                }
                return held;
            }
        }
        extend(&mut point, fields);
        point.inside = inside;
        vec![point]
    }

    fn held(&self, local: u32) -> Option<&Points> {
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
                    read.extend(held.iter().map(|(point, at)| (point.clone(), *at)));
                }
                _ => {
                    // Where a scoped one's reference points, only the
                    // caller knows.
                    point.inside |= held.is_none() || self.ty(point.root).is_ref;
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
            .and_then(|func| self.summaries[func].outs.get(index));
        let mut is_unknown = outs.is_none();
        for out in outs.into_iter().flatten() {
            let Some(arg) = out.param.and_then(|param| args.get(param)) else {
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
                found.0.insert(point, span);
            }
        }
        if !is_known {
            found.0.insert(unknown(), span);
        }
    }

    // ---- changes and uses ----------------------------------------------

    /// `event` happens, reached through the locals `through`; `from` is
    /// the waiting argument it comes through.
    fn change(&mut self, mut event: Event, through: &BTreeSet<u32>, from: Option<usize>) {
        if event.point.root == UNKNOWN.0 || self.state.is_none() {
            return;
        }
        if event.what != What::Moved {
            if !event.point.inside {
                let root = self.ty(event.point.root).id;
                let fields = &event.point.fields;
                let (depth, ty) = self.facts.owner(root, fields, event.ty);
                event.point.fields.truncate(depth);
                event.ty = ty;
            }
            let given = self.is_given(event.point.root);
            // What a `readonly` one points at is not replaced, only used
            // through a cast (a lock's words).
            let given = given.filter(|_| !self.ty(event.point.root).is_readonly);
            if let Some(param) = given {
                self.summary.changes.insert(Change {
                    param,
                    fields: event.point.fields.clone(),
                    inside: event.point.inside,
                    what: event.what,
                    ty: event.ty,
                });
            }
        }
        if event.is_raw {
            return;
        }
        let owned = self.facts.owned(event.ty);
        if owned.behind.is_empty() && matches!(event.what, What::Replaced | What::Written) {
            return;
        }
        let breaks = |point: &Point| -> bool {
            let (mine, its) = (&point.fields, &event.point.fields);
            let below = mine.starts_with(its);
            if point.root != event.point.root || !(below || its.starts_with(mine)) {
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
        };
        let place = event.name.take().unwrap_or_else(|| self.name(&event.point));
        let mark = |point: &Point, taken: Span| Mark {
            what: event.what,
            at: event.at,
            by: event.by.clone(),
            place: place.clone(),
            taken,
            target: point.ty,
        };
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
        let mut safe = through.clone();
        for via in through {
            safe.extend(state.over.get(via).into_iter().flatten());
        }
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
            },
            what: What::Moved,
            ty: ty.id,
            at: span,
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
        if let Some(mark) = state.marks.remove(&local) {
            self.report(&mark, Some(local), span);
        }
    }

    // ---- messages ------------------------------------------------------

    /// How a message names `point`.
    fn name(&self, point: &Point) -> String {
        let local = &self.func.locals[point.root as usize];
        if local.name.is_empty() {
            return "this value".to_owned();
        }
        let mut name = local.name.clone();
        let mut ty = local.ty;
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

/// `point` goes `fields` further in.
fn extend(point: &mut Point, fields: &[u32]) {
    let room = MAX_FIELDS.saturating_sub(point.fields.len());
    point.fields.extend(fields.iter().take(room));
}

fn unknown() -> Point {
    Point {
        root: UNKNOWN.0,
        fields: Vec::new(),
        inside: false,
        ty: None,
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
    Some(a)
}

/// Whether two states say the same, spans aside.
fn same(a: &State, b: &State) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.over == b.over
                && a.marks.keys().eq(b.marks.keys())
                && a.held.len() == b.held.len()
                && a.held
                    .iter()
                    .zip(&b.held)
                    .all(|(a, b)| a.0 == b.0 && a.1.keys().eq(b.1.keys()))
        }
        _ => false,
    }
}
