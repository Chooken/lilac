//! The ownership pass: which owned places are full and which are empty at
//! each point of a checked body, and what follows from it.
//!
//! It runs on each instance body once the body checked without an error
//! ([`Checker::check_places`]), since whether a read moves depends on the
//! concrete types. Control flow is structured, so it is a tree walk:
//!
//! - The state maps each local to an [`Own`] tree: full, empty, maybe
//!   (full on some paths), or per field when fields moved out one by one.
//!   Branches merge; `return`, `fail`, `break`, `continue`, `@panic` and
//!   `@trap` end a path. A loop body is walked until the state at its head
//!   stops changing, then once more for real.
//! - Reading a place into a new owner copies it when its type copies
//!   ([`Checker::is_copyable`]) and moves it otherwise: the read is wrapped
//!   in [`HirExprKind::Move`] and the place becomes empty. Reading an empty
//!   place is `E063`, which says why an implicit move happened
//!   ([`Pass::moved_here`]); moving out through a `ref`, out of a global or a
//!   temporary, or out of a type with its own `@on_drop` is `E064`.
//! - Taking a `ref` to a local (or a field of it) borrows it until the
//!   last use of what holds the reference: an implicit move before that is
//!   `E079` (`borrows.rs`). A `ref` given to a call lasts for the call,
//!   when the call hands back nothing that may hold it.
//! - A scoped value (a view) tracks the owned locals it borrows
//!   ([`Flow::sources`]), and may not outlive them: returned, stored
//!   through a `ref`, set into a scoped local that outlives one, or used
//!   after one moved is `E080` (`docs/views-plan.md`, phase 2).
//! - An exclusive value (a running thread's handle) has what it borrows
//!   to itself while it lives: a use of it is `E101` (`loans.rs`).
//! - A copyable local's last by-value use moves it instead of copying
//!   ([`Pass::last_use`], over [`crate::liveness::last_uses`]) when no
//!   `ref` to it was taken.
//! - Every block ends with a [`HirStmt::Drop`] of its full locals, and each
//!   early exit drops the scopes it leaves. A place that may be empty where
//!   it drops gets a flag ([`HirFunc::flags`]), which lowering keeps.
//! - An assignment says what happens to the old value ([`HirOld`]).
//! - Outs start empty. Success outs must be full at every `return` and at
//!   the end of the body, failure outs at every `fail` (`E065`); an out of
//!   the other side that is full there drops.

mod borrows;
pub(crate) mod loans;

use lilac_error::{codes, Diagnostic};
use lilac_hir::{
    ExprId, HirBlock, HirCallee, HirDrop, HirExpr, HirExprKind, HirFunc, HirLocal, HirOld, HirPath,
    HirStmt, Intrinsic, LocalId,
};
use lilac_resolve::{DefId, DefKind};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::{BytePos, Span};
use lilac_ty::{Builtin, TypeId, TypeKind, TypeRef};

use crate::reflect::{Assumption, Facts};
use crate::{Checker, Requirement};
use loans::{Access, Loans};

/// Where a place's value moved out, and how.
#[derive(Clone, Copy, Debug)]
struct Moved {
    /// The move: the read, the capture or the `@move`.
    at: Span,
    /// The type moved, when the move was implicit (a by-value use or a
    /// capture of a type that does not copy): `E063` says why it happened.
    implicit: Option<TypeRef>,
}

/// What one place holds.
#[derive(Clone, Debug)]
enum Own {
    /// A live value.
    Full,
    /// Nothing: never set, or moved out (where).
    Empty(Option<Moved>),
    /// Full on some paths and empty on others (where it moved, if it did).
    Maybe(Option<Moved>),
    /// An object some of whose fields moved out: one entry per field.
    Parts(Vec<Own>),
    /// An object `@discard` ended (`at`): its `@on_drop` does not run and
    /// each field is a place of its own. `torn` when a path that reaches
    /// here did not discard it (`E066`, reported where it drops).
    Discarded {
        at: Span,
        parts: Vec<Own>,
        torn: bool,
    },
    /// An out of a call that can fail, bound to a hidden local: full when
    /// the call's flag (a local) is `full_when`.
    Cond { flag: LocalId, full_when: bool },
}

impl Own {
    /// Whether `self` and `other` say the same, spans aside.
    fn same(&self, other: &Own) -> bool {
        match (self, other) {
            (Own::Full, Own::Full)
            | (Own::Empty(_), Own::Empty(_))
            | (Own::Maybe(_), Own::Maybe(_)) => true,
            (Own::Parts(a), Own::Parts(b)) => same_parts(a, b),
            (
                Own::Discarded { parts, torn, .. },
                Own::Discarded {
                    parts: other,
                    torn: other_torn,
                    ..
                },
            ) => torn == other_torn && same_parts(parts, other),
            (
                Own::Cond { flag, full_when },
                Own::Cond {
                    flag: other_flag,
                    full_when: other_when,
                },
            ) => flag == other_flag && full_when == other_when,
            _ => false,
        }
    }

    /// The move that emptied it, if any.
    fn moved(&self) -> Option<Moved> {
        match self {
            Own::Empty(moved) | Own::Maybe(moved) => *moved,
            Own::Parts(parts) | Own::Discarded { parts, .. } => parts.iter().find_map(Own::moved),
            Own::Full | Own::Cond { .. } => None,
        }
    }

    /// How a whole read sees the place.
    fn summary(&self) -> Summary {
        match self {
            Own::Full => Summary::Full,
            Own::Empty(at) => Summary::Empty(*at),
            Own::Maybe(at) => Summary::Maybe(*at),
            Own::Cond { .. } => Summary::Maybe(None),
            Own::Parts(parts) => {
                let summaries: Vec<Summary> = parts.iter().map(Own::summary).collect();
                if summaries.iter().all(|s| matches!(s, Summary::Full)) {
                    Summary::Full
                } else if summaries.iter().all(|s| matches!(s, Summary::Empty(_))) {
                    Summary::Empty(self.moved())
                } else {
                    Summary::Partly(self.moved())
                }
            }
            Own::Discarded { at, parts, .. } => {
                if parts
                    .iter()
                    .all(|part| matches!(part.summary(), Summary::Empty(_)))
                {
                    Summary::Empty(self.moved())
                } else {
                    Summary::Discarded(*at)
                }
            }
        }
    }

    /// One entry per field: the parts, or `n` copies of a leaf.
    fn expand(&self, n: usize) -> Vec<Own> {
        match self {
            Own::Parts(parts) | Own::Discarded { parts, .. } => parts.clone(),
            leaf => vec![leaf.clone(); n],
        }
    }

    /// Parts that are all full are the whole full again. (Parts that are
    /// all empty stay parts: the whole's drop flag, if any, was not
    /// cleared by the field moves.)
    fn normalize(self) -> Own {
        match self {
            Own::Parts(parts) if parts.iter().all(|part| matches!(part, Own::Full)) => Own::Full,
            other => other,
        }
    }
}

/// Whether two field lists say the same, spans aside.
fn same_parts(a: &[Own], b: &[Own]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.same(b))
}

/// [`Own::summary`].
enum Summary {
    Full,
    Empty(Option<Moved>),
    Maybe(Option<Moved>),
    Partly(Option<Moved>),
    /// `@discard`ed (where) with fields left in it.
    Discarded(Span),
}

/// What the pass knows at one point that a path reaches.
#[derive(Clone, Debug, Default)]
struct Flow {
    /// Each tracked local's [`Own`].
    owns: HashMap<LocalId, Own>,
    /// The locals a `ref` that outlived its call was taken to (to them or a
    /// field), each with where the first was: a last use of one copies
    /// ([`Pass::last_use`]) until its scope ends.
    borrowed: HashMap<LocalId, Span>,
    /// The variables each local may point into (`borrows.rs`): wider than
    /// `sources`, for `E079`.
    held: HashMap<LocalId, Sources>,
    /// The locals pointing into one that moved implicitly: a use of one is
    /// `E079`.
    dangling: HashMap<LocalId, borrows::ImplicitMove>,
    /// The locals an address of which was stored where nothing follows it:
    /// they never move implicitly again.
    kept: Sources,
    /// What each scoped local may borrow ([`Pass::sources`]): the owned
    /// locals whose address it may hold, each with where it was taken.
    sources: HashMap<LocalId, Sources>,
    /// The scoped locals one of whose sources `@move` emptied: the source
    /// and where it moved. A use of one, or a drop that runs its `@on_drop`,
    /// is `E080`.
    stale: HashMap<LocalId, (LocalId, Span)>,
    /// What each local that may hold an address points into (`loans.rs`);
    /// empty in a function with no exclusive local.
    loans: HashMap<LocalId, Loans>,
    /// What the exclusive values behind each reference were given through
    /// it here: they live on past this body.
    behind: HashMap<LocalId, Loans>,
}

/// Where a place is ([`Pass::reach`]).
enum Reach<'e> {
    /// In an owned local.
    Owned(LocalId),
    /// Behind a reference a local is, or that a scoped local holds.
    Through(LocalId),
    /// In or behind this value, which is no place: a call's result.
    Value(&'e HirExpr),
    /// In a global, or behind an `unsafe ref`.
    Unknown,
}

/// The owned locals a value may hold the address of, each with where the
/// first `ref` to it was taken.
type Sources = HashMap<LocalId, Span>;

impl Flow {
    /// Forgets `local`, whose scope ended.
    fn forget(&mut self, local: LocalId) {
        self.owns.remove(&local);
        self.borrowed.remove(&local);
        self.held.remove(&local);
        self.dangling.remove(&local);
        self.kept.remove(&local);
        self.sources.remove(&local);
        self.stale.remove(&local);
        self.loans.remove(&local);
    }
}

/// The state at one point, or `None` where no path reaches.
type State = Option<Flow>;

/// One enclosing loop.
struct LoopFrame {
    /// How many scopes were open outside it.
    depth: usize,
    /// The states at its `break`s, merged.
    breaks: State,
    /// The states at its `continue`s, merged.
    continues: State,
}

/// Where a place that is not an owned path lives.
enum Origin {
    /// Behind a `ref`.
    Ref,
    /// A global.
    Global,
    /// A field of a temporary.
    Temporary,
}

impl Checker<'_> {
    /// Runs the ownership pass over `func`'s body (see the module docs).
    pub(crate) fn check_places(&mut self, func: &mut HirFunc) {
        let Some(mut body) = func.body.take() else {
            return;
        };
        let (successes, failures) = match func.failure {
            Some(failure) => {
                let outs = &func.returns[..func.returns.len() - 1];
                (
                    outs[..failure.success].to_vec(),
                    outs[failure.success..].to_vec(),
                )
            }
            None => (func.returns.clone(), Vec::new()),
        };
        let mut state = Flow::default();
        for id in &func.params {
            state.owns.insert(*id, Own::Full);
        }
        for id in &func.returns {
            state.owns.insert(*id, Own::Empty(None));
        }
        let expressions = body.number() as usize;
        let mut lends = false;
        if self.any_exclusive() {
            body.walk_exprs(&mut |expr| lends |= self.is_exclusive(expr.ty.deref()));
        }
        let last = crate::liveness::last_uses(&body, &func.returns);
        let decl = match &self.res.def(func.key.def).kind {
            DefKind::Func(decl) => Some(decl),
            _ => None,
        };
        let never = decl.is_some_and(|decl| decl.never);
        let hands_back_self = self.hands_back_self(func.key.def);
        let mut pass = Pass {
            c: self,
            never,
            locals: &mut func.locals,
            flags: &mut func.flags,
            successes,
            failures,
            state: Some(state),
            frames: vec![func.params.clone()],
            loops: Vec::new(),
            dry: false,
            torn: Vec::new(),
            heights: HashMap::default(),
            bound: None,
            last,
            lends,
            pending: Vec::new(),
            lent: Vec::new(),
            expressions,
            access: None,
            hands_back_self,
            waiting: Vec::new(),
            handles: std::cell::RefCell::default(),
        };
        pass.seed_params(&func.params);
        let mut stmts = Vec::new();
        for stmt in std::mem::take(&mut body.stmts) {
            pass.stmt(stmt, &mut stmts);
        }
        if pass.state.is_some() {
            let end = end_of(body.span);
            pass.returns_never(end, "the body ends here");
            let mut drops = pass.frame_drops(0, end);
            pass.check_outs(false, end, &mut drops);
            push_drops(&mut stmts, drops, end);
        }
        let lent = std::mem::take(&mut pass.lent);
        if !lent.is_empty() {
            self.lent.insert(func.key.clone(), lent);
        }
        body.stmts = stmts;
        func.body = Some(body);
    }

    /// Whether what the function `def` hands back may point into its
    /// receiver only: it is a method (`self`, however it takes it), and no
    /// out is of a type parameter of its own (`pick[T]: function (self,
    /// list: readonly List[T]) item: readonly T`), which its receiver's
    /// type knows nothing of.
    pub(crate) fn hands_back_self(&self, def: DefId) -> bool {
        let Some(decl) = self.res.def(def).func() else {
            return false;
        };
        let own = |ty: &lilac_ast::Type| {
            ty.is_ref
                && ty
                    .name()
                    .is_some_and(|name| decl.generic_params.iter().any(|own| own == name))
        };
        decl.params
            .first()
            .is_some_and(lilac_ast::Param::is_receiver)
            && !decl.returns.iter().any(|out| own(&out.ty))
            && !decl.failures.iter().flatten().any(|out| own(&out.ty))
    }

    /// Whether a value of `ty` is a handle: it holds an address in its own
    /// bytes (an `unsafe ref` or a `ref unknown`) that no hook of its own
    /// manages, so it may point at something another value owns (a
    /// writer over a file). A part with an `@on_drop` or `@on_copy` owns
    /// what it points at.
    pub(crate) fn is_handle(&self, ty: TypeId) -> bool {
        let mut seen = lilac_span::hash::HashSet::default();
        let mut stack = vec![ty];
        while let Some(ty) = stack.pop() {
            if !seen.insert(ty)
                || self.raii_hook("@on_drop", ty).is_some()
                || self.raii_hook("@on_copy", ty).is_some()
            {
                continue;
            }
            // An array's element holds no hook, but may hold an address.
            if let TypeKind::Array { elem, .. } = self.types.kind(ty) {
                stack.push(*elem);
                continue;
            }
            let slots: Vec<TypeRef> = match (self.fields_of(ty), self.variants_of(ty)) {
                (Some(fields), _) => fields.into_iter().map(|(_, slot)| slot).collect(),
                (None, Some(variants)) => {
                    variants.into_iter().filter_map(|(_, slot)| slot).collect()
                }
                (None, None) => Vec::new(),
            };
            for slot in slots {
                if !slot.is_ref {
                    stack.push(slot.id);
                } else if !self.types.is_func(slot.id) {
                    return true;
                }
            }
        }
        false
    }

    /// [`Checker::is_copyable`] once the program has checked, for a
    /// message: `false` when nobody asked before.
    pub(crate) fn copies(&self, ty: TypeRef) -> bool {
        match self.types.kind(ty.id) {
            TypeKind::Object(_) | TypeKind::Instance { .. } | TypeKind::Array { .. } => {
                self.layouts.copyable.get(&ty.id).copied().unwrap_or(false)
            }
            _ => true,
        }
    }

    /// Whether reading a place of type `ty` copies it (else it moves): its
    /// own `@on_copy` copies, its own `@on_drop` moves, and otherwise it
    /// copies when every field (or payload) does.
    pub(crate) fn is_copyable(&mut self, ty: TypeRef) -> bool {
        if ty.is_ref || self.assumed.copyable.contains(&ty.id) {
            return true;
        }
        // An assumption may change the answer, so none is cached under one.
        let assuming = !self.assumed.copyable.is_empty();
        if let Some(known) = self.layouts.copyable.get(&ty.id).filter(|_| !assuming) {
            return *known;
        }
        let result = match self.types.kind(ty.id).clone() {
            TypeKind::Array { elem, .. } => self.is_copyable(TypeRef::value(elem)),
            TypeKind::Object(_) | TypeKind::Instance { .. } => {
                if self.raii_hook("@on_copy", ty.id).is_some() {
                    true
                } else if self.raii_hook("@on_drop", ty.id).is_some() {
                    false
                } else {
                    self.slot_types(ty)
                        .into_iter()
                        .all(|slot| self.is_copyable(slot))
                }
            }
            _ => return true,
        };
        if !assuming && self.out.layouts.contains_key(&ty.id) {
            self.layouts.copyable.insert(ty.id, result);
        }
        result
    }

    /// Why a `ty` does not copy: the type in it (`ty` itself, or one of
    /// its slots, however deep) with an `@on_drop` and no `@on_copy`.
    /// `None` when it copies.
    fn copy_blocker(&mut self, ty: TypeRef) -> Option<TypeRef> {
        if self.is_copyable(ty) {
            return None;
        }
        if let TypeKind::Array { elem, .. } = self.types.kind(ty.id).clone() {
            return self.copy_blocker(TypeRef::value(elem));
        }
        if self.raii_hook("@on_drop", ty.id).is_some() {
            return Some(ty);
        }
        self.slot_types(ty)
            .into_iter()
            .find_map(|slot| self.copy_blocker(slot))
    }

    /// Whether dropping a `ty` does anything: its own `@on_drop`, or a slot
    /// that needs a drop (lowering's rule).
    pub(crate) fn needs_drop(&mut self, ty: TypeRef) -> bool {
        if ty.is_ref {
            return false;
        }
        if let Some(known) = self.layouts.droppable.get(&ty.id) {
            return *known;
        }
        let result = match self.types.kind(ty.id) {
            TypeKind::Object(_) | TypeKind::Instance { .. } => {
                self.raii_hook("@on_drop", ty.id).is_some()
                    || self
                        .slot_types(ty)
                        .into_iter()
                        .any(|slot| self.needs_drop(slot))
            }
            _ => return false,
        };
        if self.out.layouts.contains_key(&ty.id) {
            self.layouts.droppable.insert(ty.id, result);
        }
        result
    }

    /// Whether copying a `ty` runs an `@on_copy`: its own, or a slot's
    /// (lowering's rule).
    pub(crate) fn needs_copy(&mut self, ty: TypeRef) -> bool {
        if ty.is_ref {
            return false;
        }
        if let Some(known) = self.layouts.copy_hooked.get(&ty.id) {
            return *known;
        }
        let result = match self.types.kind(ty.id) {
            TypeKind::Object(_) | TypeKind::Instance { .. } => {
                self.raii_hook("@on_copy", ty.id).is_some()
                    || self
                        .slot_types(ty)
                        .into_iter()
                        .any(|slot| self.needs_copy(slot))
            }
            _ => return false,
        };
        if self.out.layouts.contains_key(&ty.id) {
            self.layouts.copy_hooked.insert(ty.id, result);
        }
        result
    }

    /// Whether `ty` has its own `@on_drop`.
    fn has_own_drop(&self, ty: TypeRef) -> bool {
        !ty.is_ref && self.raii_hook("@on_drop", ty.id).is_some()
    }

    /// The field types of an object, or the payload types of an enum.
    fn slot_types(&self, ty: TypeRef) -> Vec<TypeRef> {
        match self.out.layouts.get(&ty.id) {
            Some(
                lilac_hir::Layout::Object { fields }
                | lilac_hir::Layout::Union { variants: fields },
            ) => fields.iter().map(|(_, ty)| *ty).collect(),
            Some(lilac_hir::Layout::Enum { variants, .. }) => {
                variants.iter().filter_map(|(_, ty)| *ty).collect()
            }
            None => Vec::new(),
        }
    }
}

/// How the ownership state splits a place into fields: the checker's
/// layouts, or a fixed table in the unit tests.
trait FieldTypes {
    /// The field types of an object type (none for anything else, and none
    /// behind a `ref`: an owned path never goes through one).
    fn field_types(&self, ty: TypeRef) -> Vec<TypeRef>;
}

impl FieldTypes for Checker<'_> {
    fn field_types(&self, ty: TypeRef) -> Vec<TypeRef> {
        if ty.is_ref {
            return Vec::new();
        }
        self.fields_of(ty.id)
            .map(|fields| fields.into_iter().map(|(_, ty)| ty).collect())
            .unwrap_or_default()
    }
}

/// The ownership pass over one body.
// Independent facts about the body and the walk.
#[allow(clippy::struct_excessive_bools)]
struct Pass<'p, 'a> {
    c: &'p mut Checker<'a>,
    /// Whether the function's out is `never`.
    never: bool,
    locals: &'p mut Vec<HirLocal>,
    flags: &'p mut Vec<(HirPath, LocalId)>,
    /// The outs set on success.
    successes: Vec<LocalId>,
    /// The outs set on failure.
    failures: Vec<LocalId>,
    state: State,
    /// The locals each open scope declared, outermost first (the
    /// function's scope holds the parameters).
    frames: Vec<Vec<LocalId>>,
    loops: Vec<LoopFrame>,
    /// A trial walk of a loop body's copy: no diagnostics and no flags.
    dry: bool,
    /// The `@discard`s reported as torn (`E066`), so each is reported once.
    torn: Vec<Span>,
    /// [`height`] of each type met, so far.
    heights: HashMap<TypeId, usize>,
    /// [`Pass::round_bound`], once worked out.
    bound: Option<usize>,
    /// The reads of a whole local that are its last on every path from
    /// them ([`crate::liveness::last_uses`]): one that would copy moves
    /// instead ([`Pass::last_use`]).
    last: HashSet<ExprId>,
    /// Whether the body has an exclusive value, or a reference to one
    /// (`loans.rs`).
    lends: bool,
    /// The exclusive values with no local yet that the statement being
    /// walked has made.
    pending: Vec<loans::Pending>,
    /// What of theirs a call may meet, for `races.rs`.
    lent: Vec<loans::Lent>,
    /// How many expressions the body has: each borrows at most one place.
    expressions: usize,
    /// What the expression walked next may do to the place it names, when
    /// what takes it says so.
    access: Option<Access>,
    /// [`Checker::hands_back_self`] of the body's function.
    hands_back_self: bool,
    /// What the values walked for the calls and literals being walked
    /// point into (`borrows.rs`).
    waiting: Vec<Sources>,
    /// [`Pass::may_hold`] of each by-value type met, so far.
    handles: std::cell::RefCell<HashMap<TypeId, bool>>,
}

impl Pass<'_, '_> {
    /// Each parameter that is a reference, or a scoped value, points at
    /// something of the caller's.
    fn seed_params(&mut self, params: &[LocalId]) {
        for param in params {
            if !self.points(*param) {
                continue;
            }
            let given = self.given(*param);
            let at = self.locals[param.0 as usize].span;
            if let Some(state) = &mut self.state {
                state
                    .sources
                    .insert(*param, HashMap::from_iter([(given, at)]));
            }
        }
    }

    // ---- statements ----------------------------------------------------

    fn stmt(&mut self, stmt: HirStmt, out: &mut Vec<HirStmt>) {
        if self.state.is_none() {
            // No path reaches it: lowered as it is, never run.
            out.push(stmt);
            return;
        }
        let pending = self.pending.len();
        self.stmt_of(stmt, out);
        // Its temporaries drop here.
        self.pending.truncate(pending);
    }

    #[allow(clippy::too_many_lines)]
    fn stmt_of(&mut self, stmt: HirStmt, out: &mut Vec<HirStmt>) {
        match stmt {
            HirStmt::Let { local, mut value } => {
                if self.local_ty(local).is_readonly {
                    self.access = Some(Access::Read);
                }
                self.expr(&mut value, true);
                self.init(local, Own::Full);
                self.bind_sources(local, &value);
                self.bind_held(local, &value);
                self.bind_loans(local, &value, true);
                out.push(HirStmt::Let { local, value });
            }
            HirStmt::MultiLet { locals, mut call } => {
                self.bind(&locals, &mut call);
                out.push(HirStmt::MultiLet { locals, call });
            }
            HirStmt::Assign {
                mut place,
                mut value,
                ..
            } => {
                self.expr(&mut value, true);
                self.check_old_drop(&place);
                self.store_sources(&place, &value);
                self.store_held(&place, &value);
                self.assign_loans(&place, &value);
                let old = self.assign(&mut place);
                out.push(HirStmt::Assign { place, value, old });
            }
            HirStmt::Expr(mut expr) => {
                self.expr(&mut expr, false);
                out.push(HirStmt::Expr(expr));
            }
            HirStmt::Return(span) | HirStmt::Fail(span) => {
                let fails = matches!(stmt, HirStmt::Fail(_));
                self.returns_never(span, "it returns here");
                let mut drops = Vec::new();
                for index in (0..self.frames.len()).rev() {
                    drops.extend(self.frame_drops(index, span));
                }
                self.check_outs(fails, span, &mut drops);
                push_drops(out, drops, span);
                out.push(stmt);
                self.state = None;
            }
            HirStmt::Break(span) | HirStmt::Continue(span) => {
                let depth = self
                    .loops
                    .last()
                    .map_or(self.frames.len(), |frame| frame.depth);
                let mut drops = Vec::new();
                for index in (depth..self.frames.len()).rev() {
                    drops.extend(self.frame_drops(index, span));
                }
                push_drops(out, drops, span);
                let mut state = self.state.take();
                if let Some(state) = &mut state {
                    for frame in &self.frames[depth..] {
                        for local in frame {
                            state.forget(*local);
                        }
                    }
                }
                let breaks = matches!(stmt, HirStmt::Break(_));
                out.push(stmt);
                if let Some(frame) = self.loops.last_mut() {
                    let slot = if breaks {
                        &mut frame.breaks
                    } else {
                        &mut frame.continues
                    };
                    let merged = merge_states(self.c, self.locals, slot.take(), state);
                    *slot = merged;
                }
            }
            HirStmt::If {
                mut cond,
                mut then,
                mut els,
            } => {
                self.expr(&mut cond, false);
                let flag = flag_of(&cond);
                let facts = copy_facts(&cond);
                let start = self.state.clone();
                self.state = refine(start.clone(), flag, true);
                self.assuming(&facts.when_true, |pass| pass.block(&mut then, Vec::new()));
                let after_then = self.state.take();
                self.state = refine(start, flag, false);
                self.assuming(&facts.when_false, |pass| pass.block(&mut els, Vec::new()));
                self.state = merge_states(self.c, self.locals, after_then, self.state.take());
                out.push(HirStmt::If { cond, then, els });
            }
            HirStmt::Loop(mut body) => {
                self.lower_loop(&mut body);
                out.push(HirStmt::Loop(body));
            }
            HirStmt::Match {
                mut scrutinee,
                mut arms,
                mut els,
            } => {
                let path = self.scrutinee(&mut scrutinee);
                let start = self.state.clone();
                let mut end: State = None;
                for arm in &mut arms {
                    self.state = start.clone();
                    self.pattern(&mut arm.pattern);
                    if let Some(capture) = arm.capture {
                        arm.moves =
                            self.bind_capture(&scrutinee, path.as_ref(), arm.by_ref, capture);
                    }
                    self.block(&mut arm.body, arm.capture.into_iter().collect());
                    end = merge_states(self.c, self.locals, end, self.state.take());
                }
                self.state = start;
                if els.stmts.is_empty() && self.names_every_variant(&scrutinee, &arms) {
                    // Every variant has an arm, so the `else` is never taken.
                    self.state = None;
                }
                self.block(&mut els, Vec::new());
                self.state = merge_states(self.c, self.locals, end, self.state.take());
                out.push(HirStmt::Match {
                    scrutinee,
                    arms,
                    els,
                });
            }
            HirStmt::Block(mut block) => {
                self.block(&mut block, Vec::new());
                out.push(HirStmt::Block(block));
            }
            HirStmt::Drop { .. } => out.push(stmt),
        }
    }

    /// Walks `block` as a scope that first declares `seed` (full), and
    /// drops what it still owns at its end.
    fn block(&mut self, block: &mut HirBlock, seed: Vec<LocalId>) {
        self.frames.push(Vec::new());
        for local in seed {
            self.init(local, Own::Full);
        }
        let mut stmts = Vec::new();
        let assumed = self.c.assumed.copyable.len();
        for stmt in std::mem::take(&mut block.stmts) {
            // An `if` whose one side leaves proves something of the rest.
            let proved = match &stmt {
                HirStmt::If { cond, then, els } => copy_facts(cond).after(then, els),
                _ => Vec::new(),
            };
            self.stmt(stmt, &mut stmts);
            self.assume_copyable(&proved);
        }
        self.c.assumed.copyable.truncate(assumed);
        if self.state.is_some() {
            let end = end_of(block.span);
            let drops = self.frame_drops(self.frames.len() - 1, end);
            push_drops(&mut stmts, drops, end);
        }
        block.stmts = stmts;
        self.close_frame();
    }

    /// Leaves the innermost scope: its locals are forgotten.
    fn close_frame(&mut self) {
        if let (Some(state), Some(frame)) = (&mut self.state, self.frames.pop()) {
            for local in frame {
                state.forget(local);
            }
        }
    }

    /// Binds `locals` to the outs of the call `value`, or one to `value`
    /// itself.
    fn bind(&mut self, locals: &[LocalId], value: &mut HirExpr) {
        self.expr(value, true);
        let conds = self.failing_outs(value, locals);
        for (index, local) in locals.iter().enumerate() {
            let own = match conds {
                Some((flag, success)) if index + 1 < locals.len() => Own::Cond {
                    flag,
                    full_when: index < success,
                },
                _ => Own::Full,
            };
            self.init(*local, own);
            self.bind_sources(*local, value);
            if self.may_hold(self.local_ty(*local)) {
                self.bind_held(*local, value);
            }
            self.bind_loans(*local, value, true);
        }
    }

    /// `E080` when `value`, what an arm of an `if` or `match` value hands
    /// on, borrows one of `scope`, the arm's own locals.
    fn check_escape(&mut self, value: &HirExpr, scope: &[LocalId]) {
        if !self.borrows(value.ty) {
            return;
        }
        let mut found = self.sources(value);
        found.retain(|source, _| scope.contains(source));
        if let Some((source, at)) = first_source(&found) {
            let name = self.source_name(source);
            self.report(
                borrow_labels(
                    Diagnostic::error(
                        codes::E080,
                        format!("this value borrows `{name}`, which drops with this arm"),
                    ),
                    value.span,
                    at,
                    &name,
                )
                .help(format!(
                    "use the value in an `if` or `match` statement, where `{name}` is still in scope"
                )),
            );
        }
    }

    /// A loop: its body is walked on copies until the state at its head
    /// (what enters, merged with what each `continue` and the body's end
    /// carry round) stops changing, then for real. After it, the state is
    /// the merge of its `break`s.
    ///
    /// The walk ends: each round's head is the merge of the entry with
    /// what the body makes of the last head, so the heads only climb
    /// ([`merge`] is a join and the body monotone), and a state climbs
    /// at most [`Pass::round_bound`] times. A loop still changing past
    /// that broke the argument, so it is an internal error, never a
    /// guess at the drops.
    /// The comparison a literal pattern makes. It reads the scrutinee
    /// through a hidden `ref` and a literal, so no local's state changes.
    fn pattern(&mut self, pattern: &mut lilac_hir::HirPattern) {
        if let lilac_hir::HirPattern::Eql { test, .. } = pattern {
            self.expr(test, false);
        }
    }

    /// Runs `walk` with the types `facts` name assumed to copy.
    fn assuming<R>(&mut self, facts: &[Assumption], walk: impl FnOnce(&mut Self) -> R) -> R {
        let mark = self.c.assumed.copyable.len();
        self.assume_copyable(facts);
        let result = walk(self);
        self.c.assumed.copyable.truncate(mark);
        result
    }

    /// Assumes that the types `facts` say copy do, over the code walked next.
    fn assume_copyable(&mut self, facts: &[Assumption]) {
        let types = facts
            .iter()
            .filter(|fact| fact.test == Intrinsic::IsCopyable);
        self.c.assumed.copyable.extend(types.map(|fact| fact.owner));
    }

    fn lower_loop(&mut self, body: &mut HirBlock) {
        let entry = self.state.clone();
        let mut head = entry.clone();
        let dry = self.dry;
        self.dry = true;
        let bound = self.round_bound();
        let mut rounds = 0;
        loop {
            rounds += 1;
            if rounds > bound {
                lilac_error::bug!(
                    body.span,
                    "the ownership state of a loop still changes after {bound} rounds"
                );
            }
            let mut copy = body.clone();
            self.state = head.clone();
            let (end, _, continues) = self.loop_body(&mut copy);
            let next = merge_states(self.c, self.locals, entry.clone(), end);
            let next = merge_states(self.c, self.locals, next, continues);
            if same_states(&next, &head) {
                break;
            }
            head = next;
        }
        self.dry = dry;
        self.state = head;
        let (_, breaks, _) = self.loop_body(body);
        self.state = breaks;
    }

    /// Walks a loop body once: the state at its end, its `break`s and its
    /// `continue`s.
    fn loop_body(&mut self, body: &mut HirBlock) -> (State, State, State) {
        self.loops.push(LoopFrame {
            depth: self.frames.len(),
            breaks: None,
            continues: None,
        });
        self.block(body, Vec::new());
        let frame = self.loops.pop().expect("pushed above");
        (self.state.take(), frame.breaks, frame.continues)
    }

    /// How many rounds a loop's head can take: one more than the times a
    /// state can climb. Each climb adds a tracked local, borrows one, or
    /// raises one's [`Own`], and a local of type `T` rises at most
    /// [`height`]`(T)` times, so the sum over this body's locals bounds it
    /// (locals added later are drop flags, never tracked).
    fn round_bound(&mut self) -> usize {
        if let Some(bound) = self.bound {
            return bound;
        }
        let mut bound = 1usize;
        for index in 0..self.locals.len() {
            let ty = self.locals[index].ty;
            let mut rises = height(self.c, &mut self.heights, ty).saturating_add(2);
            // It may point into one more local, dangle, or be kept.
            rises = rises.saturating_add(self.locals.len()).saturating_add(3);
            if self.points(LocalId(u32::try_from(index).unwrap_or(u32::MAX))) {
                // Its sources grow a local at a time, or what one was given
                // points at, and it turns stale.
                rises = rises
                    .saturating_add(self.locals.len() * 2)
                    .saturating_add(1);
            }
            if self.lends && self.borrows(ty) {
                // It points into one more place, or may change one.
                rises = rises.saturating_add(self.expressions.saturating_mul(4));
            }
            bound = bound.saturating_add(rises);
        }
        self.bound = Some(bound);
        bound
    }

    /// Whether `arms` name every variant of the enum `scrutinee` holds.
    fn names_every_variant(&self, scrutinee: &HirExpr, arms: &[lilac_hir::HirArm]) -> bool {
        let patterns = arms.iter().map(|arm| &arm.pattern);
        self.c
            .missing_variants(scrutinee.ty.id, patterns)
            .is_some_and(|missing| missing.is_empty())
    }

    /// The flag local and success count when `call` is a call that can
    /// fail binding every out (its flag last) to `locals`.
    fn failing_outs(&self, call: &HirExpr, locals: &[LocalId]) -> Option<(LocalId, usize)> {
        let HirExprKind::Call { callee, rest, .. } = &call.kind else {
            return None;
        };
        let success = self.c.success_outs(callee)?;
        let flag = *locals.last()?;
        (locals.len() == rest.len() + 1).then_some((flag, success))
    }

    /// Declares `local` in the innermost scope, holding `own`.
    fn init(&mut self, local: LocalId, own: Own) {
        if let Some(state) = &mut self.state {
            state.owns.insert(local, own);
        }
        if let Some(frame) = self.frames.last_mut() {
            frame.push(local);
        }
    }

    /// `place = …`, after the value: what happens to the old value, and the
    /// place is full after.
    fn assign(&mut self, place: &mut HirExpr) -> HirOld {
        self.use_place(place, Some(Access::Change), false);
        let Some(path) = HirPath::of(place) else {
            // Behind a `ref`, or a global: that memory is full.
            self.borrowed_place(place);
            return HirOld::Full;
        };
        self.access = None;
        if !self.parent_present(&path, place.span) {
            return HirOld::Empty(Vec::new());
        }
        let ty = place.ty;
        let own = self.own_at(&path).unwrap_or(Own::Empty(None));
        let old = match &own {
            Own::Full => HirOld::Full,
            Own::Empty(_) => HirOld::Empty(Vec::new()),
            Own::Maybe(_) | Own::Cond { .. } => {
                if self.c.needs_drop(ty) || self.c.raii_hook("@on_override", ty.id).is_some() {
                    HirOld::Maybe(self.flag(&path))
                } else {
                    HirOld::Empty(Vec::new())
                }
            }
            // What is left in it drops field by field (a discarded value's
            // `@on_drop` does not run).
            Own::Parts(_) | Own::Discarded { .. } => {
                let mut drops = Vec::new();
                self.drops_of(path.clone(), ty, &own, &mut drops);
                HirOld::Empty(drops)
            }
        };
        self.set(&path, Own::Full);
        old
    }

    /// Whether every place holding `path` (its local and the fields on the
    /// way) is there to write a field into; `E063` when one is empty.
    fn parent_present(&mut self, path: &HirPath, span: Span) -> bool {
        let Some(mut own) = self
            .state
            .as_ref()
            .and_then(|s| s.owns.get(&path.local))
            .cloned()
        else {
            return true;
        };
        let mut ty = self.local_ty(path.local);
        for (depth, field) in path.fields.iter().enumerate() {
            match own {
                Own::Parts(parts) | Own::Discarded { parts, .. } => {
                    own = parts[*field as usize].clone();
                    ty = self.c.field_types(ty)[*field as usize];
                }
                Own::Full => return true,
                empty => {
                    let parent = HirPath {
                        local: path.local,
                        fields: path.fields[..depth].to_vec(),
                    };
                    let name = self.path_name(&parent);
                    let mut diagnostic = Diagnostic::error(
                        codes::E063,
                        format!("`{name}` is empty, so its fields cannot be set"),
                    )
                    .label(span, true, format!("sets a field of `{name}`"));
                    if let Some(moved) = empty.moved() {
                        diagnostic = self.moved_here(diagnostic, moved, "moved here", &name);
                    }
                    let shown = self.c.show_id(ty.id);
                    self.report(diagnostic.help(format!(
                        "set the whole value first: `{name} = {shown} {{ … }}`"
                    )));
                    self.set(&parent, Own::Full);
                    return false;
                }
            }
        }
        true
    }

    /// Checks the outs where the function leaves (`fails`: through `fail`)
    /// at `span`: the side it leaves by must be full (`E065`), and what the
    /// other side holds drops.
    fn check_outs(&mut self, fails: bool, span: Span, drops: &mut Vec<HirDrop>) {
        let (set, other) = if fails {
            (self.failures.clone(), self.successes.clone())
        } else {
            (self.successes.clone(), self.failures.clone())
        };
        for out in set {
            let Some(own) = self.own_at(&HirPath::local(out)) else {
                continue;
            };
            let (what, label) = match own.summary() {
                Summary::Full => {
                    // The caller gets what it points at.
                    self.check_dangling(out, span);
                    continue;
                }
                Summary::Empty(_) => ("is not set", "not set"),
                Summary::Maybe(_) | Summary::Partly(_) | Summary::Discarded(_) => {
                    ("may not be set", "not set on every path")
                }
            };
            let name = self.out_name(out);
            let how = if fails { "fails" } else { "returns" };
            let mut diagnostic = Diagnostic::error(
                codes::E065,
                format!("{name} {what} when the function {how}"),
            )
            .label(span, true, format!("{how} here with {name} {label}"));
            if let Some(moved) = own.moved() {
                diagnostic = diagnostic.label(moved.at, false, "moved out here");
            }
            let side = if fails { "failure" } else { "success" };
            if !self.dry {
                self.c.diags.emit(diagnostic.help(format!(
                    "set every {side} out before the function {how}: an out starts empty"
                )));
            }
            // Reported once: treat it as set from here.
            self.set(&HirPath::local(out), Own::Full);
        }
        for out in other {
            let path = HirPath::local(out);
            if let Some(own) = self.own_at(&path) {
                let ty = self.local_ty(out);
                self.drops_of(path, ty, &own, drops);
            }
        }
    }

    /// How a diagnostic names an out.
    fn out_name(&self, out: LocalId) -> String {
        let local = &self.locals[out.0 as usize];
        if local.name.is_empty() {
            format!("the `{}` out", self.c.show(local.ty))
        } else {
            format!("`{}`", local.name)
        }
    }

    // ---- expressions ---------------------------------------------------

    /// Walks `expr`; `consume` when its value moves into a new owner (else
    /// it is only read).
    #[allow(clippy::too_many_lines)]
    fn expr(&mut self, expr: &mut HirExpr, consume: bool) {
        let access = self.access.take();
        if let Some(path) = HirPath::of(expr) {
            let moves = consume && !self.c.is_copyable(expr.ty);
            let access = if moves { Some(Access::Change) } else { access };
            self.use_place(expr, access, consume);
            self.access = None;
            if consume && !self.c.is_copyable(expr.ty) {
                self.move_borrowed(&path, expr.span, expr.ty, None);
                self.move_path(&path, expr.span, Some(expr.ty));
                let inner = std::mem::replace(expr, HirExpr::poison(expr.span));
                *expr = HirExpr::new(inner.ty, inner.span, HirExprKind::Move(Box::new(inner)));
            } else if consume && self.last_use(&path, expr.id, expr.ty) {
                self.move_path(&path, expr.span, None);
                let inner = std::mem::replace(expr, HirExpr::poison(expr.span));
                *expr = HirExpr::new(inner.ty, inner.span, HirExprKind::Move(Box::new(inner)));
            } else {
                self.require_full(&path, expr.span);
            }
            return;
        }
        let span = expr.span;
        let ty = expr.ty;
        if expr.is_place() {
            // Behind a `ref`, a global, or a field of a temporary.
            self.use_place(expr, access, consume);
            self.borrowed_place(expr);
            if consume && !self.c.is_copyable(ty) {
                self.cannot_move(expr, span);
            }
            return;
        }
        match &mut expr.kind {
            HirExprKind::Move(inner) => {
                self.use_place(inner, Some(Access::Change), true);
                if let Some(path) = HirPath::of(inner) {
                    self.access = None;
                    self.move_path(&path, span, None);
                } else {
                    self.borrowed_place(inner);
                    self.cannot_move(inner, span);
                }
            }
            HirExprKind::Struct(values) => {
                let fields = self.c.field_types(ty);
                let waiting = self.waiting.len();
                let pending = self.pending.len();
                for index in 0..values.len() {
                    if fields.get(index).is_some_and(|field| field.is_readonly) {
                        self.access = Some(Access::Read);
                    }
                    self.expr(&mut values[index], true);
                    self.hold_pending(values, index);
                    self.wait(&values[index]);
                }
                self.waiting.truncate(waiting);
                self.release_pending(pending);
            }
            // A hole borrows its value: it is read, never moved. A hook
            // hands nothing back, so it keeps no borrow past the format,
            // which holds its holes' sources.
            HirExprKind::Format(format) => {
                let waiting = self.waiting.len();
                for hole in &mut format.holes {
                    let lends = self
                        .lent_params(&hole.format, false)
                        .first()
                        .copied()
                        .unwrap_or(false);
                    let reads = self.reads_only(&hole.format, 0);
                    self.access = reads.then_some(Access::Read);
                    match &mut hole.value.kind {
                        HirExprKind::RefOf(inner) if lends => {
                            self.access.get_or_insert(Access::Change);
                            self.expr(inner, false);
                        }
                        _ => self.expr(&mut hole.value, false),
                    }
                    self.note_lent(hole.value.span);
                    self.wait(&hole.value);
                }
                self.waiting.truncate(waiting);
            }
            HirExprKind::Variant { payload, .. } | HirExprKind::AssumedVariant { payload, .. } => {
                if let Some(payload) = payload {
                    self.expr(payload, true);
                }
            }
            HirExprKind::Call {
                callee: HirCallee::Intrinsic(Intrinsic::Discard),
                args,
                ..
            } => {
                if let [place] = args.as_slice() {
                    self.discard(place, span);
                }
            }
            HirExprKind::Call { callee, args, rest } => {
                // The callee is read first: a function reference copies.
                if let HirCallee::Value(callee) = callee {
                    self.expr(callee, true);
                }
                let hands_back = self.may_hold(ty) || rest.iter().any(|out| self.may_hold(*out));
                let lent = self.lent_params(callee, hands_back);
                // An element or a field of what is read is only read.
                let part = matches!(callee, HirCallee::Intrinsic(Intrinsic::ArrayAt));
                let waiting = self.waiting.len();
                let pending = self.pending.len();
                for index in 0..args.len() {
                    let arg = &mut args[index];
                    let reads = self.reads_only(callee, index) || arg.ty.is_readonly;
                    self.access = if reads {
                        Some(Access::Read)
                    } else if part && arg.ty.is_ref {
                        access
                    } else {
                        None
                    };
                    match &mut arg.kind {
                        // Borrowed for the call only: read in place.
                        HirExprKind::RefOf(inner) if lent.get(index) == Some(&true) => {
                            self.access.get_or_insert(Access::Change);
                            self.expr(inner, false);
                        }
                        _ => self.expr(arg, true),
                    }
                    self.hold_pending(args, index);
                    self.wait(&args[index]);
                }
                self.note_lent(span);
                self.waiting.truncate(waiting);
                self.release_pending(pending);
                self.call_keeps(callee, args);
                self.call_lends(callee, args);
            }
            HirExprKind::RefOf(inner) => {
                let reads = ty.is_readonly || access == Some(Access::Read);
                self.access = Some(if reads { Access::Read } else { Access::Change });
                self.expr(inner, false);
                if let Some(path) = HirPath::of(inner) {
                    self.borrow(path.local, span);
                }
            }
            HirExprKind::Retype(inner) => {
                self.access = access;
                self.expr(inner, false);
            }
            HirExprKind::Never(inner)
            | HirExprKind::Then { value: inner, .. }
            | HirExprKind::Not(inner)
            | HirExprKind::Tag(inner)
            | HirExprKind::FromTag(inner)
            | HirExprKind::IsTag { number: inner, .. } => {
                self.expr(inner, false);
            }
            HirExprKind::Eq(lhs, rhs) | HirExprKind::PartsEq(lhs, rhs) => {
                self.expr(lhs, false);
                self.expr(rhs, false);
            }
            HirExprKind::If { cond, then, els } => {
                self.expr(cond, false);
                let flag = flag_of(cond);
                let facts = copy_facts(cond);
                let start = self.state.clone();
                self.state = refine(start.clone(), flag, true);
                self.assuming(&facts.when_true, |pass| pass.expr(then, true));
                let after_then = self.state.take();
                self.state = refine(start, flag, false);
                self.assuming(&facts.when_false, |pass| pass.expr(els, true));
                self.state = merge_states(self.c, self.locals, after_then, self.state.take());
            }
            HirExprKind::Bind {
                locals,
                value,
                body,
                drops,
            } => {
                self.frames.push(Vec::new());
                self.bind(locals, value);
                self.expr(body, true);
                let scope = self.frames.last().cloned().unwrap_or_default();
                self.check_escape(body, &scope);
                if self.state.is_some() {
                    *drops = self.frame_drops(self.frames.len() - 1, body.span);
                }
                self.close_frame();
            }
            HirExprKind::Logic { and, lhs, rhs } => {
                self.expr(lhs, false);
                let facts = copy_facts(lhs);
                let held = if *and {
                    facts.when_true
                } else {
                    facts.when_false
                };
                let start = self.state.clone();
                self.assuming(&held, |pass| pass.expr(rhs, false));
                self.state = merge_states(self.c, self.locals, start, self.state.take());
            }
            HirExprKind::Match {
                scrutinee,
                arms,
                els,
            } => {
                let path = self.scrutinee(scrutinee);
                let start = self.state.clone();
                let mut end: State = None;
                for arm in arms {
                    self.state = start.clone();
                    self.pattern(&mut arm.pattern);
                    if let Some(capture) = arm.capture {
                        arm.moves =
                            self.bind_capture(scrutinee, path.as_ref(), arm.by_ref, capture);
                        self.init_free(capture);
                    }
                    self.expr(&mut arm.value, true);
                    if let Some(capture) = arm.capture {
                        self.check_escape(&arm.value, &[capture]);
                        let own = self.own_at(&HirPath::local(capture));
                        let mut drops = Vec::new();
                        if let Some(own) = own {
                            let ty = self.local_ty(capture);
                            self.drops_of(HirPath::local(capture), ty, &own, &mut drops);
                        }
                        arm.drops = drops;
                        if let Some(state) = &mut self.state {
                            state.forget(capture);
                        }
                    }
                    end = merge_states(self.c, self.locals, end, self.state.take());
                }
                self.state = start;
                self.expr(els, true);
                self.state = merge_states(self.c, self.locals, end, self.state.take());
            }
            HirExprKind::Local(_)
            | HirExprKind::Deref(_)
            | HirExprKind::Global(_)
            | HirExprKind::Field { .. }
            | HirExprKind::Int(_)
            | HirExprKind::Float(_)
            | HirExprKind::Str(_)
            | HirExprKind::FuncRef(_)
            | HirExprKind::Const(_)
            | HirExprKind::SizeOf(_)
            | HirExprKind::AlignOf(_)
            | HirExprKind::Unanswered
            | HirExprKind::Assumed { .. }
            | HirExprKind::CompileError { .. }
            | HirExprKind::Poison => {}
        }
        // As a statement, or as a value (`if c then @panic(m) else x`).
        if expr.ends_path() {
            self.state = None;
        }
    }

    /// `E094` when the function says it never returns and a path reaches
    /// `at`, where it does.
    fn returns_never(&mut self, at: Span, label: &str) {
        if !self.never || self.dry || self.state.is_none() {
            return;
        }
        self.c.diags.emit(
            Diagnostic::error(codes::E094, "a function whose out is `never` returns")
                .label(at, true, label)
                .help(
                    "end every path with `@panic`, `@trap` or a call that never returns, \
                     or write `nothing` for the out",
                ),
        );
    }

    /// Whether the by-value read of `path` (a `ty`, which copies) at
    /// `read` moves instead: it is a whole local, this read is its last on
    /// every path, no `ref` to it was taken, and copying would run a hook
    /// (a plain-data move and copy are the same bytes). A language rule,
    /// the same in every build: hooks run only where a copy is needed.
    fn last_use(&mut self, path: &HirPath, read: ExprId, ty: TypeRef) -> bool {
        path.fields.is_empty()
            && self.last.contains(&read)
            && !self
                .state
                .as_ref()
                .is_some_and(|state| state.borrowed.contains_key(&path.local))
            && self.waits_on(path.local).is_none()
            && (self.c.needs_copy(ty) || self.c.needs_drop(ty))
    }

    /// For each parameter of `callee`, whether what it is given is
    /// borrowed for the call only: it is a reference, and the call hands
    /// back nothing that may hold it (`hands_back`), the one tracked way
    /// out of a call. C may keep what it is given as `ref`. Empty for an
    /// intrinsic, whose `ref` arguments borrow as any `ref` does.
    fn lent_params(&self, callee: &HirCallee, hands_back: bool) -> Vec<bool> {
        if hands_back {
            return Vec::new();
        }
        let is_c = self.is_c(callee);
        self.callee_params(callee)
            .map(|params| {
                params
                    .iter()
                    .map(|param| param.is_ref && (param.is_readonly || !is_c))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The declared parameters of `callee`; none for an intrinsic.
    fn callee_params(&self, callee: &HirCallee) -> Option<&Vec<TypeRef>> {
        match callee {
            HirCallee::Func(key) => self
                .c
                .work
                .instances
                .get(key)
                .map(|found| &found.sig.params),
            HirCallee::Value(value) => match self.c.types.kind(value.ty.id) {
                TypeKind::Func { params, .. } => Some(params),
                _ => None,
            },
            HirCallee::Assumed { ty, .. } => match self.c.types.kind(*ty) {
                TypeKind::Func { params, .. } => Some(params),
                _ => None,
            },
            HirCallee::Intrinsic(_) => None,
        }
    }

    // ---- scoped values -------------------------------------------------

    /// Whether `local` holds a scoped value by value, so its sources are
    /// tracked.
    fn tracks(&self, local: LocalId) -> bool {
        let ty = self.local_ty(local);
        !ty.is_ref && self.c.is_scoped(ty.id)
    }

    /// Whether `local` may hold the address of something, so its sources
    /// are tracked: a scoped value, or a reference (an opaque one is only
    /// an address).
    fn points(&self, local: LocalId) -> bool {
        let ty = self.local_ty(local);
        self.tracks(local) || (ty.is_ref && !self.c.types.is_opaque_ref(ty))
    }

    /// The source that stands for what the parameter `param` points at,
    /// which outlives the call; `param` itself is the local.
    fn given(&self, param: LocalId) -> LocalId {
        LocalId(param.0 + u32::try_from(self.locals.len()).unwrap_or(u32::MAX))
    }

    /// The parameter whose [`Pass::given`] `source` is, if it is one.
    fn given_by(&self, source: LocalId) -> Option<LocalId> {
        let count = u32::try_from(self.locals.len()).unwrap_or(u32::MAX);
        source.0.checked_sub(count).map(LocalId)
    }

    /// Leaves only the function's own locals in `found`.
    fn keep_owned(&self, found: &mut Sources) {
        found.retain(|source, _| self.given_by(*source).is_none());
    }

    /// The owned locals `expr`'s value may hold the address of: a `ref x`
    /// of an owned local takes `x`, a scoped local or a `ref` one gives its
    /// own sources, a format those of its holes, and a call returning a
    /// scoped value or a `ref` gives those of the arguments it may point
    /// into ([`Pass::handed_back`]). A `ref` parameter gives what stands for
    /// its referent ([`Pass::given`]), and what an ordinary structure's
    /// `unsafe ref` field points at gives nothing.
    fn sources(&self, expr: &HirExpr) -> Sources {
        let mut found = Sources::default();
        self.collect_sources(expr, &mut found);
        found
    }

    fn collect_sources(&self, expr: &HirExpr, found: &mut Sources) {
        if expr.is_place() {
            if self.borrows(expr.ty) {
                if let Reach::Owned(local) | Reach::Through(local) = self.reach(expr) {
                    self.held_sources(local, found);
                }
            }
            return;
        }
        match &expr.kind {
            HirExprKind::RefOf(inner) => match self.reach(inner) {
                Reach::Owned(local) => {
                    found.entry(local).or_insert(expr.span);
                    self.held_sources(local, found);
                }
                Reach::Through(local) => self.held_sources(local, found),
                Reach::Value(value) => self.collect_sources(value, found),
                Reach::Unknown => {}
            },
            // A reference made from an address is the programmer's promise.
            HirExprKind::Retype(inner)
                if self.c.types.is_opaque_ref(inner.ty) || self.c.types.is_opaque_ref(expr.ty) => {}
            HirExprKind::Move(inner) | HirExprKind::Retype(inner) => {
                self.collect_sources(inner, found);
            }
            HirExprKind::Struct(values) => {
                for value in values {
                    self.collect_sources(value, found);
                }
            }
            HirExprKind::Format(format) => {
                for hole in &format.holes {
                    self.collect_sources(&hole.value, found);
                }
            }
            HirExprKind::Call { callee, args, rest }
                if self.borrows(expr.ty) || rest.iter().any(|out| self.borrows(*out)) =>
            {
                for arg in self.handed_back(callee, args) {
                    self.collect_sources(arg, found);
                }
            }
            HirExprKind::Bind { body, .. } => self.collect_sources(body, found),
            HirExprKind::If { then, els, .. } => {
                self.collect_sources(then, found);
                self.collect_sources(els, found);
            }
            HirExprKind::Match { arms, els, .. } => {
                for arm in arms {
                    self.collect_sources(&arm.value, found);
                }
                self.collect_sources(els, found);
            }
            _ => {}
        }
    }

    /// The arguments what `callee` hands back may point into: a method's
    /// receiver, when it is a reference or a scoped value (but
    /// [`Checker::hands_back_self`]), and otherwise every such argument. [`Pass::check_out`] holds a method to it.
    fn handed_back<'e>(&self, callee: &HirCallee, args: &'e [HirExpr]) -> Vec<&'e HirExpr> {
        if let (HirCallee::Func(key), [receiver, ..]) = (callee, args) {
            if self.c.hands_back_self(key.def) && self.borrows(receiver.ty) {
                return vec![receiver];
            }
        }
        args.iter().filter(|arg| self.borrows(arg.ty)).collect()
    }

    /// Where the place `place` is.
    fn reach<'e>(&self, place: &'e HirExpr) -> Reach<'e> {
        // What the reference `held` points at.
        let through = |held: &'e HirExpr| match &held.kind {
            HirExprKind::Local(local) => Reach::Through(*local),
            // A scoped structure's reference points into what it borrows;
            // an ordinary one's is `unsafe`.
            HirExprKind::Field { base, .. } => match self.reach(held) {
                Reach::Owned(local) | Reach::Through(local) if self.c.is_scoped(base.ty.id) => {
                    Reach::Through(local)
                }
                _ => Reach::Unknown,
            },
            _ if held.is_place() => Reach::Unknown,
            _ => Reach::Value(held),
        };
        match &place.kind {
            HirExprKind::Local(local) => Reach::Owned(*local),
            HirExprKind::Deref(inner) => through(inner),
            HirExprKind::Field { base, .. }
            | HirExprKind::Assumed {
                base: Some(base), ..
            } => {
                if base.ty.is_ref {
                    through(base)
                } else {
                    self.reach(base)
                }
            }
            HirExprKind::Global(_) => Reach::Unknown,
            _ => Reach::Value(place),
        }
    }

    /// Whether a value of `ty` may hold an address: a `ref`, or a scoped
    /// value.
    fn borrows(&self, ty: TypeRef) -> bool {
        ty.is_ref || self.c.is_scoped(ty.id)
    }

    /// Adds the sources the scoped local `local` holds to `found`.
    fn held_sources(&self, local: LocalId, found: &mut Sources) {
        let held = self
            .state
            .as_ref()
            .and_then(|state| state.sources.get(&local));
        for (source, at) in held.into_iter().flatten() {
            found.entry(*source).or_insert(*at);
        }
    }

    /// A new local `local`, set from `value`: a scoped one holds its
    /// sources.
    fn bind_sources(&mut self, local: LocalId, value: &HirExpr) {
        if !self.points(local) {
            return;
        }
        let found = self.sources(value);
        if let Some(state) = &mut self.state {
            if found.is_empty() {
                state.sources.remove(&local);
            } else {
                state.sources.insert(local, found);
            }
        }
    }

    /// The by-reference capture `capture` points into the matched place.
    fn capture_sources(&mut self, scrutinee: &HirExpr, capture: LocalId) {
        let mut found = Sources::default();
        match self.reach(scrutinee) {
            Reach::Owned(local) => {
                found.insert(local, scrutinee.span);
                self.held_sources(local, &mut found);
            }
            Reach::Through(local) => self.held_sources(local, &mut found),
            Reach::Value(value) => self.collect_sources(value, &mut found),
            Reach::Unknown => {}
        }
        if let Some(state) = &mut self.state {
            state.sources.insert(capture, found);
        }
    }

    /// `place = value`, for a value that may borrow (a scoped value, or a
    /// `ref` into a scoped holder): `E080` when what it borrows dies
    /// first, else the place's local takes its sources.
    fn store_sources(&mut self, place: &HirExpr, value: &HirExpr) {
        let holds = matches!(&place.kind, HirExprKind::Local(local) if self.points(*local));
        let borrows = if value.ty.is_ref {
            place.ty.is_ref && (holds || self.scoped_holder(place))
        } else {
            self.c.is_scoped(value.ty.id)
        };
        if !borrows {
            return;
        }
        let mut found = self.sources(value);
        let is_out =
            |local: LocalId| self.successes.contains(&local) || self.failures.contains(&local);
        match HirPath::of(place) {
            Some(path) if is_out(path.local) => {
                self.check_out(path.local, value, &found);
                self.keep_owned(&mut found);
            }
            None => self.keep_owned(&mut found),
            Some(_) => {}
        }
        let Some(path) = HirPath::of(place) else {
            if let Some((source, at)) = first_source(&found) {
                let name = self.source_name(source);
                self.report(
                    borrow_labels(
                        Diagnostic::error(
                            codes::E080,
                            format!(
                                "a value that borrows `{name}` cannot be stored through a reference"
                            ),
                        ),
                        value.span,
                        at,
                        &name,
                    )
                    .label(place.span, false, "stored through a `ref` here")
                    .note(format!(
                        "what the `ref` points at may outlive `{name}`, which drops when its scope ends"
                    )),
                );
            }
            return;
        };
        if self.successes.contains(&path.local) || self.failures.contains(&path.local) {
            if let Some((source, at)) = first_source(&found) {
                let name = self.source_name(source);
                let out = self.out_name(path.local);
                self.report(
                    borrow_labels(
                        Diagnostic::error(
                            codes::E080,
                            format!(
                                "{out} cannot borrow `{name}`, which drops when the function returns"
                            ),
                        ),
                        value.span,
                        at,
                        &name,
                    )
                    .help(
                        "borrow from a `ref` or `readonly` parameter instead: what it points at outlives the call",
                    ),
                );
            }
            return;
        }
        if self.points(path.local) {
            self.hold(path.local, found, value.span, path.fields.is_empty());
        }
    }

    /// `E080` when a method sets `out` to `value`, which points into
    /// another parameter than its receiver: callers count on that
    /// ([`Pass::handed_back`]).
    fn check_out(&mut self, out: LocalId, value: &HirExpr, found: &Sources) {
        let receiver = LocalId(0);
        if !self.hands_back_self || !self.borrows(self.local_ty(receiver)) {
            return;
        }
        let other = found
            .keys()
            .filter_map(|source| self.given_by(*source))
            .filter(|param| *param != receiver)
            .min_by_key(|param| param.0);
        let Some(param) = other else {
            return;
        };
        let name = self.source_name(param);
        let out = self.out_name(out);
        self.report(
            Diagnostic::error(
                codes::E080,
                format!("{out} points into `{name}`, but a method's may point into `self` only"),
            )
            .label(value.span, true, format!("may point into `{name}`"))
            .note("whoever calls it counts on that, so it borrows nothing but the receiver")
            .help("make it a function of the type (no `self`), which may point into any of its parameters"),
        );
    }

    /// The scoped local `holder` takes `found` from a value at `span`
    /// (all its sources when `whole`, else beside its own): `E080` when
    /// one drops before it.
    fn hold(&mut self, holder: LocalId, found: Sources, span: Span, whole: bool) {
        let mut sorted: Vec<(LocalId, Span)> =
            found.iter().map(|(source, at)| (*source, *at)).collect();
        sorted.sort_by_key(|(source, at)| (at.lo, source.0));
        if let Some((source, at)) = sorted
            .iter()
            .copied()
            .find(|(source, _)| self.drops_before(*source, holder))
        {
            let name = self.source_name(source);
            let shown = self.source_name(holder);
            let declared = self.locals[holder.0 as usize].span;
            self.report(
                borrow_labels(
                    Diagnostic::error(
                        codes::E080,
                        format!("`{shown}` would outlive `{name}`, which it borrows"),
                    ),
                    span,
                    at,
                    &name,
                )
                .label(declared, false, format!("`{shown}` is declared here"))
                .note(format!("`{name}` drops before `{shown}`"))
                .help(format!(
                    "declare `{shown}` after `{name}`, in the same block or an inner one"
                )),
            );
        }
        if let Some(state) = &mut self.state {
            if whole {
                state.stale.remove(&holder);
                if found.is_empty() {
                    state.sources.remove(&holder);
                } else {
                    state.sources.insert(holder, found);
                }
            } else if !found.is_empty() {
                let mine = state.sources.entry(holder).or_default();
                for (source, at) in found {
                    mine.entry(source).or_insert(at);
                }
            }
        }
    }

    /// Whether `place` is a field of a scoped value.
    fn scoped_holder(&self, place: &HirExpr) -> bool {
        matches!(&place.kind, HirExprKind::Field { base, .. } if self.c.is_scoped(base.ty.id))
    }

    /// Whether the owned local `source` drops before `holder`: it is
    /// declared in an inner scope, or later in the same one.
    fn drops_before(&self, source: LocalId, holder: LocalId) -> bool {
        let position = |local: LocalId| {
            self.frames.iter().enumerate().find_map(|(depth, frame)| {
                frame
                    .iter()
                    .position(|declared| *declared == local)
                    .map(|index| (depth, index))
            })
        };
        match (position(source), position(holder)) {
            // Nothing runs when a reference goes, so only one that lives on
            // after its source's block dangles.
            (Some(source), Some(at)) if self.local_ty(holder).is_ref => source.0 > at.0,
            (Some(source), Some(holder)) => source > holder,
            _ => false,
        }
    }

    /// `local` moved out at `span`: each scoped local borrowing it turns
    /// stale.
    fn invalidate(&mut self, local: LocalId, span: Span) {
        let Some(state) = &mut self.state else {
            return;
        };
        let holders: Vec<LocalId> = state
            .sources
            .iter()
            .filter(|(_, sources)| sources.contains_key(&local))
            .map(|(holder, _)| *holder)
            // One that itself moved out holds nothing any more.
            .filter(|holder| !matches!(state.owns.get(holder), Some(Own::Empty(_))))
            // A plain reference may point into what moved with it (a
            // `Box`'s value): `@move` is the programmer's word for that.
            .filter(|holder| !self.locals[holder.0 as usize].ty.is_ref)
            // Moving what an exclusive one borrows was `E101` already.
            .filter(|holder| !self.c.is_exclusive(self.locals[holder.0 as usize].ty))
            .collect();
        for holder in holders {
            state.stale.entry(holder).or_insert((local, span));
        }
    }

    /// `E080` when the scoped local `local`, used at `span`, borrows a
    /// local that moved out. Reported once.
    fn check_stale(&mut self, local: LocalId, span: Span) {
        let Some((source, moved)) = self
            .state
            .as_mut()
            .and_then(|state| state.stale.remove(&local))
        else {
            return;
        };
        let name = self.source_name(source);
        let holder = self.source_name(local);
        self.report(
            Diagnostic::error(
                codes::E080,
                format!("`{holder}` is used after `{name}`, which it borrows, was moved"),
            )
            .label(span, true, format!("`{holder}` is used here"))
            .label(moved, false, format!("`{name}` is moved here"))
            .help(format!("finish with `{holder}` before moving `{name}`")),
        );
    }

    /// Whether dropping a `ty` runs an `@on_drop` that may read what it
    /// borrows: a scoped structure's own, or one of a scoped field.
    fn drop_reads(&self, ty: TypeRef) -> bool {
        !ty.is_ref
            && self.c.is_scoped(ty.id)
            && (self.c.has_own_drop(ty)
                || self
                    .c
                    .field_types(ty)
                    .into_iter()
                    .any(|field| self.drop_reads(field)))
    }

    /// `E080` when the scoped local `local`, whose `@on_drop` runs at
    /// `span`, borrows a local that moved out. Reported once.
    fn check_stale_drop(&mut self, local: LocalId, span: Span) {
        let Some((source, moved)) = self
            .state
            .as_mut()
            .and_then(|state| state.stale.remove(&local))
        else {
            return;
        };
        let name = self.source_name(source);
        let holder = self.source_name(local);
        self.report(
            Diagnostic::error(
                codes::E080,
                format!("`{name}` is moved before `{holder}`, which borrows it, drops"),
            )
            .label(moved, true, format!("`{name}` is moved here"))
            .label(
                span,
                false,
                format!("`{holder}` drops here, and its `@on_drop` may read `{name}`"),
            )
            .help(format!(
                "let `{holder}` drop first: declare it in an inner block that ends before the move"
            )),
        );
    }

    /// `place = …`, after the value: the old value drops here, so it must
    /// not borrow a local that moved out.
    fn check_old_drop(&mut self, place: &HirExpr) {
        let Some(path) = HirPath::of(place) else {
            return;
        };
        let full = self
            .own_at(&path)
            .is_some_and(|own| !matches!(own, Own::Empty(_)));
        if full && self.drop_reads(place.ty) {
            self.check_stale_drop(path.local, place.span);
        }
    }

    /// How a diagnostic names a whole local.
    fn source_name(&self, local: LocalId) -> String {
        self.path_name(&HirPath::local(local))
    }

    /// A value-match capture: full in its arm, owned by no scope.
    fn init_free(&mut self, local: LocalId) {
        if let Some(state) = &mut self.state {
            state.owns.insert(local, Own::Full);
        }
    }

    /// Walks what a place that is not an owned path reads on its way: the
    /// `ref` it goes through, or the temporary it is a field of.
    fn borrowed_place(&mut self, place: &mut HirExpr) {
        match &mut place.kind {
            // A stand-in field reads its object as a `ref` would.
            HirExprKind::Deref(inner)
            | HirExprKind::Assumed {
                base: Some(inner), ..
            } => self.expr(inner, false),
            HirExprKind::Field { base, .. } => {
                if base.is_place() && HirPath::of(base).is_none() {
                    self.borrowed_place(base);
                } else {
                    self.expr(base, false);
                }
            }
            HirExprKind::Global(_) => {}
            _ => self.expr(place, false),
        }
        self.access = None;
    }

    /// A `match`'s scrutinee: an owned place is read in place (it must be
    /// full); anything else is walked. Returns the owned place, if it is one.
    fn scrutinee(&mut self, scrutinee: &mut HirExpr) -> Option<HirPath> {
        if scrutinee.is_place() {
            self.use_place(scrutinee, Some(Access::Read), false);
        }
        match HirPath::of(scrutinee) {
            Some(path) => {
                self.access = None;
                self.require_full(&path, scrutinee.span);
                Some(path)
            }
            None if scrutinee.is_place() => {
                self.borrowed_place(scrutinee);
                None
            }
            None => {
                self.expr(scrutinee, false);
                None
            }
        }
    }

    /// Binds an arm's `capture`: whether it moves the payload out. A
    /// by-reference capture moves nothing and borrows the matched place.
    fn bind_capture(
        &mut self,
        scrutinee: &HirExpr,
        path: Option<&HirPath>,
        by_ref: bool,
        capture: LocalId,
    ) -> bool {
        if by_ref {
            if let Some(path) = path {
                let span = self.locals[capture.0 as usize].span;
                self.borrow(path.local, span);
            }
            self.capture_loans(scrutinee, capture);
            self.capture_sources(scrutinee, capture);
            self.capture_held(scrutinee, capture, true);
            return false;
        }
        self.capture_held(scrutinee, capture, false);
        let moves = self.capture(scrutinee, path, capture);
        if let (true, Some(path)) = (moves, path) {
            self.touch(path, Access::Change, scrutinee.span);
        }
        moves
    }

    /// Marks `local` borrowed: a `ref` to it (or a field) is taken at `at`.
    fn borrow(&mut self, local: LocalId, at: Span) {
        if let Some(state) = &mut self.state {
            state.borrowed.entry(local).or_insert(at);
        }
    }

    /// Binds `capture` from the payload of `scrutinee` (the owned place
    /// `path`, when it is one): whether it moves the payload out, which
    /// uses the matched value up. A payload that copies is copied. A
    /// by-reference capture (`HirArm::by_ref`) never comes here: it moves
    /// nothing.
    fn capture(&mut self, scrutinee: &HirExpr, path: Option<&HirPath>, capture: LocalId) -> bool {
        let ty = self.local_ty(capture);
        if self.c.is_copyable(ty) {
            return false;
        }
        let span = self.locals[capture.0 as usize].span;
        let owner = scrutinee.ty.deref();
        if self.c.has_own_drop(owner) {
            let shown = self.c.show_id(owner.id);
            self.report(
                Diagnostic::error(
                    codes::E064,
                    format!("cannot move a payload out of `{shown}`, which has its own `@on_drop`"),
                )
                .label(span, true, "this capture would move the payload out")
                .label(scrutinee.span, false, format!("a `{shown}`"))
                .help(format!(
                    "`{}` cannot be copied; match through a method of `{shown}` instead",
                    self.c.show(ty)
                )),
            );
            return false;
        }
        match path {
            Some(path) => {
                self.move_borrowed(path, span, ty, Some(scrutinee.span));
                let moved = Moved {
                    at: span,
                    implicit: Some(ty),
                };
                self.set(path, Own::Empty(Some(moved)));
                true
            }
            None if !scrutinee.is_place() => true,
            None => {
                let shown = self.c.show(ty);
                let (message, label) = match origin(scrutinee) {
                    Origin::Ref => (
                        "cannot move a payload out of a reference",
                        "a `ref` does not own what it points at",
                    ),
                    Origin::Global => (
                        "cannot move a payload out of a global",
                        "a global is never moved out",
                    ),
                    Origin::Temporary => (
                        "cannot move a payload out of a field of a temporary",
                        "the rest of the temporary drops",
                    ),
                };
                self.report(
                    Diagnostic::error(codes::E064, message)
                        .label(
                            span,
                            true,
                            format!("`{shown}` cannot be copied, so this would move it"),
                        )
                        .label(scrutinee.span, false, label)
                        .help("match on a value this function owns"),
                );
                false
            }
        }
    }

    /// Moves the owned place `path` out at `span`; `implicit` is
    /// [`Moved::implicit`].
    fn move_path(&mut self, path: &HirPath, span: Span, implicit: Option<TypeRef>) {
        self.require_full(path, span);
        let mut ty = self.local_ty(path.local);
        let mut own = self
            .state
            .as_ref()
            .and_then(|state| state.owns.get(&path.local))
            .cloned();
        for (depth, field) in path.fields.iter().enumerate() {
            // A discarded value's `@on_drop` no longer runs.
            let discarded = matches!(own, Some(Own::Discarded { .. }));
            if let Some(Own::Parts(parts) | Own::Discarded { parts, .. }) = own {
                own = Some(parts[*field as usize].clone());
            }
            if !discarded && self.c.has_own_drop(ty) {
                let shown = self.c.show_id(ty.id);
                let parent = HirPath {
                    local: path.local,
                    fields: path.fields[..depth].to_vec(),
                };
                let name = self.path_name(&parent);
                self.report(
                    Diagnostic::error(
                        codes::E064,
                        format!(
                            "cannot move a field out of `{shown}`, which has its own `@on_drop`"
                        ),
                    )
                    .label(span, true, format!("moves `{}` out", self.path_name(path)))
                    .help(format!(
                        "its `@on_drop` needs every field; move the whole `{name}` instead"
                    )),
                );
                return;
            }
            ty = self.c.field_types(ty)[*field as usize];
        }
        self.set(path, Own::Empty(Some(Moved { at: span, implicit })));
        self.invalidate(path.local, span);
    }

    /// `E064` for moving out of `place`, which is not an owned path.
    fn cannot_move(&mut self, place: &HirExpr, span: Span) {
        let shown = self.c.show(place.ty);
        let (message, label, help) = match origin(place) {
            Origin::Ref => (
                format!("cannot move `{shown}` out of a reference"),
                "a `ref` does not own what it points at",
                "take a `ref` to it instead, or move the value its owner holds",
            ),
            Origin::Global => (
                format!("cannot move `{shown}` out of a global"),
                "a global is never moved out",
                "take a `ref` to it instead",
            ),
            Origin::Temporary => (
                format!("cannot move `{shown}` out of a field of a temporary"),
                "the rest of the temporary drops at the end of the statement",
                "bind the value to a variable first, then move the field out of it",
            ),
        };
        let what = if self.c.is_copyable(place.ty) {
            "moved here".to_owned()
        } else {
            format!("`{shown}` cannot be copied, so this moves it")
        };
        self.report(
            Diagnostic::error(codes::E064, message)
                .label(span, true, what)
                .note(label)
                .help(help),
        );
    }

    /// Labels the move that emptied `name` (`label`), and, when it
    /// was implicit, says why it moved and how to keep the value.
    fn moved_here(
        &mut self,
        diagnostic: Diagnostic,
        moved: Moved,
        label: &str,
        name: &str,
    ) -> Diagnostic {
        let at = moved.at;
        let Some(ty) = moved.implicit else {
            return diagnostic.label(at, false, label);
        };
        let shown = self.c.show(ty);
        let diagnostic =
            diagnostic.label(at, false, format!("{label}: `{shown}` cannot be copied"));
        let Some(blocker) = self.c.copy_blocker(ty) else {
            return diagnostic;
        };
        let cause = self.c.show(blocker);
        let why = if blocker == ty {
            format!("`{shown}` has an `@on_drop` and no `@on_copy`, so a use by value moves it")
        } else {
            format!(
                "`{shown}` holds a `{cause}`, which has an `@on_drop` and no `@on_copy`, so a use by value moves it"
            )
        };
        diagnostic.note(why).help(format!(
            "to keep using `{name}`, pass a `ref` to it where it moved, or give `{cause}` an `@on_copy` so it copies"
        ))
    }

    /// Requires the owned place `path` to be full at a read (`E063`).
    fn require_full(&mut self, path: &HirPath, span: Span) {
        self.check_stale(path.local, span);
        self.check_dangling(path.local, span);
        let Some(own) = self.own_at(path) else {
            return;
        };
        let name = self.path_name(path);
        let (message, used, moved) = match own.summary() {
            Summary::Full => return,
            Summary::Empty(None) => (
                format!("`{name}` is read before it is set"),
                "read here while empty",
                None,
            ),
            Summary::Empty(Some(at)) => (
                format!("`{name}` is used after it was moved"),
                "used here while empty",
                Some((at, "moved here")),
            ),
            Summary::Maybe(None) => (
                format!("`{name}` may not be set"),
                "read here, where it may be empty",
                None,
            ),
            Summary::Maybe(Some(at)) => (
                format!("`{name}` may have been moved"),
                "used here, where it may be empty",
                Some((at, "moved here, on some path or in an earlier iteration")),
            ),
            Summary::Partly(at) => (
                format!("part of `{name}` was moved"),
                "used here as a whole",
                at.map(|at| (at, "moved here")),
            ),
            Summary::Discarded(at) => (
                format!("`{name}` was discarded"),
                "used here as a whole",
                Some((Moved { at, implicit: None }, "discarded here")),
            ),
        };
        let discarded = matches!(own.summary(), Summary::Discarded(_));
        let mut diagnostic = Diagnostic::error(codes::E063, message).label(span, true, used);
        diagnostic = match moved {
            Some((at, label)) => self.moved_here(diagnostic, at, label, &name),
            None => diagnostic.help("an out starts empty: set it before reading it"),
        };
        if discarded {
            diagnostic = diagnostic.help("after `@discard`, use its fields one by one");
        }
        self.report(diagnostic);
        // Reported once: treat it as full from here.
        self.set(path, Own::Full);
    }

    // ---- state ---------------------------------------------------------

    /// What the owned place `path` holds (a leaf above it covers it), or
    /// `None` when its local is not tracked here.
    fn own_at(&self, path: &HirPath) -> Option<Own> {
        let mut own = self.state.as_ref()?.owns.get(&path.local)?;
        for field in &path.fields {
            match own {
                Own::Parts(parts) | Own::Discarded { parts, .. } => own = &parts[*field as usize],
                leaf => return Some(leaf.clone()),
            }
        }
        Some(own.clone())
    }

    /// Makes the owned place `path` hold `value`.
    fn set(&mut self, path: &HirPath, value: Own) {
        let ty = self.local_ty(path.local);
        let Some(state) = &mut self.state else {
            return;
        };
        let root = state.owns.entry(path.local).or_insert(Own::Full);
        set_in(self.c, root, ty, &path.fields, value);
    }

    /// The drops of what scope `index` still owns, newest local first, which
    /// run at `span`.
    fn frame_drops(&mut self, index: usize, span: Span) -> Vec<HirDrop> {
        let mut drops = Vec::new();
        for local in self.frames[index].clone().into_iter().rev() {
            let path = HirPath::local(local);
            if let Some(own) = self.own_at(&path) {
                let ty = self.local_ty(local);
                let first = drops.len();
                self.drops_of(path, ty, &own, &mut drops);
                if drops[first..].iter().any(|drop| self.drop_reads(drop.ty)) {
                    self.check_stale_drop(local, span);
                }
                if drops.len() > first {
                    self.check_dangling_drop(local, span);
                }
            }
        }
        drops
    }

    /// The drops of what `path` (of type `ty`) holds: a full place drops, a
    /// maybe-full one drops when its flag is set, and a partly moved or
    /// discarded object drops the fields still in it, in declaration order.
    fn drops_of(&mut self, path: HirPath, ty: TypeRef, own: &Own, out: &mut Vec<HirDrop>) {
        if !self.c.needs_drop(ty) {
            return;
        }
        match own {
            Own::Full => out.push(HirDrop {
                path,
                ty,
                flag: None,
            }),
            // A call's out bound to a hidden local is always moved out on
            // both sides of the flag's test, so none is left to drop.
            Own::Empty(_) | Own::Cond { .. } => {}
            Own::Maybe(_) => {
                let flag = self.flag(&path);
                out.push(HirDrop {
                    path,
                    ty,
                    flag: Some(flag),
                });
            }
            Own::Parts(parts) | Own::Discarded { parts, .. } => {
                if let Own::Discarded { at, torn: true, .. } = own {
                    self.torn(&path, *at);
                }
                let tys = self.c.field_types(ty);
                for (index, (part, ty)) in parts.iter().zip(tys).enumerate() {
                    let mut field = path.clone();
                    field.fields.push(u32::try_from(index).unwrap_or(u32::MAX));
                    self.drops_of(field, ty, part, out);
                }
            }
        }
    }

    /// `E066` (once) for `path`, discarded at `at` on some paths only.
    fn torn(&mut self, path: &HirPath, at: Span) {
        if self.dry || self.torn.contains(&at) {
            return;
        }
        self.torn.push(at);
        let name = self.path_name(path);
        self.report(
            Diagnostic::error(
                codes::E066,
                format!("`{name}` is discarded on some paths only"),
            )
            .label(at, true, "discarded here")
            .note(format!(
                "where the paths join, `{name}`'s `@on_drop` would run on some and not on others"
            ))
            .help("discard it on every path that keeps it, or on none"),
        );
    }

    /// `@discard(place)`: the place's `@on_drop` will not run, and its
    /// fields become places of their own. (Typeck checked it is an owned
    /// object of this function's type.)
    fn discard(&mut self, place: &HirExpr, span: Span) {
        let Some(path) = HirPath::of(place) else {
            return;
        };
        self.require_full(&path, place.span);
        if !self.c.has_own_drop(place.ty) {
            // Nothing to skip: its fields already drop one by one.
            return;
        }
        let count = self.c.field_types(place.ty).len();
        self.set(
            &path,
            Own::Discarded {
                at: span,
                parts: vec![Own::Full; count],
                torn: false,
            },
        );
    }

    /// The drop flag of `path`, added the first time it is needed.
    fn flag(&mut self, path: &HirPath) -> LocalId {
        if self.dry {
            return LocalId(u32::MAX);
        }
        if let Some((_, flag)) = self.flags.iter().find(|(flagged, _)| flagged == path) {
            return *flag;
        }
        let id = LocalId(u32::try_from(self.locals.len()).unwrap_or(u32::MAX));
        let span = self.locals[path.local.0 as usize].span;
        self.locals.push(HirLocal {
            name: String::new(),
            ty: Builtin::Bit8.value(),
            span,
        });
        self.flags.push((path.clone(), id));
        id
    }

    fn local_ty(&self, local: LocalId) -> TypeRef {
        if let Some(def) = loans::global_of(local) {
            let ty = self.c.decls.const_types.get(&def);
            return ty.copied().unwrap_or(TypeRef::ERROR);
        }
        self.locals[local.0 as usize].ty
    }

    /// How a diagnostic names `path`: `a.b.c`.
    fn path_name(&self, path: &HirPath) -> String {
        let named = match loans::global_of(path.local) {
            Some(def) => &self.c.res.def(def).name,
            None => &self.locals[path.local.0 as usize].name,
        };
        let mut name = if named.is_empty() {
            "this value".to_owned()
        } else {
            named.clone()
        };
        let mut ty = self.local_ty(path.local);
        for field in &path.fields {
            let Some(fields) = self.c.fields_of(ty.id) else {
                break;
            };
            let (field_name, field_ty) = &fields[*field as usize];
            name.push('.');
            name.push_str(field_name);
            ty = *field_ty;
        }
        name
    }

    /// Reports an ownership error (none on a trial walk). It records a
    /// requirement, so a failing generic instance folds it into `E042`.
    fn report(&mut self, diagnostic: Diagnostic) {
        if !self.dry {
            self.c
                .emit_requirement(diagnostic, Requirement::Ownership, &[]);
        }
    }
}

/// Sets the place `fields` inside `node` (of type `ty`) to `value`,
/// splitting leaves into fields on the way.
fn set_in(c: &impl FieldTypes, node: &mut Own, ty: TypeRef, fields: &[u32], value: Own) {
    let Some((first, rest)) = fields.split_first() else {
        *node = value;
        return;
    };
    if !matches!(node, Own::Parts(_) | Own::Discarded { .. }) {
        if rest.is_empty() && node.same(&value) {
            return;
        }
        let tys = c.field_types(ty);
        *node = Own::Parts(node.expand(tys.len()));
    }
    let tys = c.field_types(ty);
    if let (Own::Parts(parts) | Own::Discarded { parts, .. }, Some(field_ty)) =
        (&mut *node, tys.get(*first as usize))
    {
        set_in(c, &mut parts[*first as usize], *field_ty, rest, value);
    }
    *node = std::mem::replace(node, Own::Full).normalize();
}

/// How many times the [`Own`] of a place of type `ty` can rise under
/// [`merge`] before it can rise no more: once per leaf (full, empty or a
/// call's out, to maybe), and three times per object node (a whole value,
/// to parts, to discarded, to torn). `heights` keeps each type's answer.
fn height(c: &impl FieldTypes, heights: &mut HashMap<TypeId, usize>, ty: TypeRef) -> usize {
    let fields = c.field_types(ty);
    if fields.is_empty() {
        return 1;
    }
    if let Some(known) = heights.get(&ty.id) {
        return *known;
    }
    // A type is never inside itself by value (`E053`); the entry only
    // stops the walk if that broke.
    heights.insert(ty.id, 1);
    let mut total = 3usize;
    for field in fields {
        total = total.saturating_add(height(c, heights, field));
    }
    heights.insert(ty.id, total);
    total
}

/// What `cond` proves of copyability: the `@is_copyable(T)` tests in
/// it ([`HirExpr::copy_test`]) through `not`, `and` and `or`.
fn copy_facts(cond: &HirExpr) -> Facts {
    match &cond.kind {
        HirExprKind::Int(_) | HirExprKind::Unanswered => Facts {
            when_true: cond
                .copy_test
                .map(Assumption::copyable)
                .into_iter()
                .collect(),
            when_false: Vec::new(),
        },
        HirExprKind::Not(inner) => copy_facts(inner).flipped(),
        HirExprKind::Retype(inner) => copy_facts(inner),
        HirExprKind::Logic { and, lhs, rhs } => {
            let (lhs, rhs) = (copy_facts(lhs), copy_facts(rhs));
            if *and {
                lhs.both(rhs)
            } else {
                lhs.either(rhs)
            }
        }
        _ => Facts::default(),
    }
}

/// Where two paths join: per local, per field.
///
/// This is the join of a lattice of finite height (a loop's walk relies
/// on it, [`Pass::lower_loop`]): commutative, associative and idempotent
/// (spans aside), so `a` is below `b` when `merge(a, b)` is `b`. Full,
/// empty and a call's out are at the bottom and rise to maybe; a whole
/// object rises to parts, parts to discarded, and `torn` only turns on.
fn merge(c: &impl FieldTypes, ty: TypeRef, a: &Own, b: &Own) -> Own {
    match (a, b) {
        (Own::Full, Own::Full) => Own::Full,
        (Own::Empty(at), Own::Empty(other)) => Own::Empty(at.or(*other)),
        (Own::Cond { .. }, Own::Cond { .. }) if a.same(b) => a.clone(),
        // A path that neither discarded it nor moved it out still runs its
        // `@on_drop`: torn.
        (Own::Discarded { at, parts, torn }, other)
        | (other, Own::Discarded { at, parts, torn }) => {
            let tys = c.field_types(ty);
            let other_torn = match other {
                Own::Discarded { torn, .. } => *torn,
                Own::Empty(_) => false,
                _ => true,
            };
            let parts = parts
                .iter()
                .zip(other.expand(tys.len()).iter())
                .zip(&tys)
                .map(|((one, other), ty)| merge(c, *ty, one, other))
                .collect();
            Own::Discarded {
                at: *at,
                parts,
                torn: *torn || other_torn,
            }
        }
        (Own::Parts(_), _) | (_, Own::Parts(_)) => {
            let tys = c.field_types(ty);
            let parts = a
                .expand(tys.len())
                .iter()
                .zip(b.expand(tys.len()).iter())
                .zip(&tys)
                .map(|((one, other), ty)| merge(c, *ty, one, other))
                .collect();
            Own::Parts(parts).normalize()
        }
        _ => Own::Maybe(a.moved().or(b.moved())),
    }
}

/// Merges the states of two paths that join.
fn merge_states(c: &impl FieldTypes, locals: &[HirLocal], a: State, b: State) -> State {
    match (a, b) {
        (None, other) | (other, None) => other,
        (Some(mut a), Some(b)) => {
            for (id, own) in b.owns {
                let merged = match a.owns.get(&id) {
                    Some(mine) => merge(c, locals[id.0 as usize].ty, mine, &own),
                    None => own,
                };
                a.owns.insert(id, merged);
            }
            // Borrowed on either path is borrowed.
            for (id, at) in b.borrowed {
                a.borrowed.entry(id).or_insert(at);
            }
            for (id, held) in b.held {
                let mine = a.held.entry(id).or_default();
                for (source, at) in held {
                    mine.entry(source).or_insert(at);
                }
            }
            for (id, moved) in b.dangling {
                a.dangling.entry(id).or_insert(moved);
            }
            for (id, at) in b.kept {
                a.kept.entry(id).or_insert(at);
            }
            // A source on either path is a source.
            for (id, sources) in b.sources {
                let mine = a.sources.entry(id).or_default();
                for (source, at) in sources {
                    mine.entry(source).or_insert(at);
                }
            }
            for (id, moved) in b.stale {
                a.stale.entry(id).or_insert(moved);
            }
            for (id, held) in b.loans {
                loans::add(a.loans.entry(id).or_default(), held);
            }
            for (id, held) in b.behind {
                loans::add(a.behind.entry(id).or_default(), held);
            }
            Some(a)
        }
    }
}

/// Whether two maps of sources say the same, spans aside.
fn same_sources(a: &HashMap<LocalId, Sources>, b: &HashMap<LocalId, Sources>) -> bool {
    a.len() == b.len()
        && a.iter().all(|(id, sources)| {
            b.get(id).is_some_and(|other| {
                sources.len() == other.len()
                    && sources.keys().all(|source| other.contains_key(source))
            })
        })
}

/// Whether two states say the same, spans aside.
fn same_states(a: &State, b: &State) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.owns.len() == b.owns.len()
                && a.owns
                    .iter()
                    .all(|(id, own)| b.owns.get(id).is_some_and(|other| own.same(other)))
                && a.borrowed.len() == b.borrowed.len()
                && a.borrowed.keys().all(|id| b.borrowed.contains_key(id))
                && same_sources(&a.sources, &b.sources)
                && same_sources(&a.held, &b.held)
                && a.dangling.len() == b.dangling.len()
                && a.dangling.keys().all(|id| b.dangling.contains_key(id))
                && a.kept.len() == b.kept.len()
                && a.kept.keys().all(|id| b.kept.contains_key(id))
                && a.stale.len() == b.stale.len()
                && a.stale.keys().all(|id| b.stale.contains_key(id))
                && loans::same(&a.loans, &b.loans)
                && loans::same(&a.behind, &b.behind)
        }
        _ => false,
    }
}

/// The state on the side of `if flag` that is `taken`: the outs bound
/// under that call's flag are full or empty there.
fn refine(state: State, flag: Option<LocalId>, taken: bool) -> State {
    let (Some(mut state), Some(flag)) = (state.clone(), flag) else {
        return state;
    };
    for own in state.owns.values_mut() {
        if let Own::Cond {
            flag: of,
            full_when,
        } = own
        {
            if *of == flag {
                *own = if *full_when == taken {
                    Own::Full
                } else {
                    Own::Empty(None)
                };
            }
        }
    }
    Some(state)
}

/// Where a place that is not an owned path lives.
fn origin(place: &HirExpr) -> Origin {
    match &place.kind {
        HirExprKind::Global(_) => Origin::Global,
        HirExprKind::Field { base, .. } if !base.ty.is_ref && base.is_place() => origin(base),
        HirExprKind::Field { base, .. } if !base.ty.is_ref => Origin::Temporary,
        _ => Origin::Ref,
    }
}

/// An `E080`'s labels: the value at `span` borrows `name`, borrowed at
/// `at`, shown apart only when that is not the value itself.
fn borrow_labels(diagnostic: Diagnostic, span: Span, at: Span, name: &str) -> Diagnostic {
    let diagnostic = diagnostic.label(span, true, format!("borrows `{name}`"));
    if at == span {
        return diagnostic;
    }
    diagnostic.label(at, false, format!("`{name}` is borrowed here"))
}

/// The flag a condition tests, when it is one.
fn flag_of(cond: &HirExpr) -> Option<LocalId> {
    match cond.kind {
        HirExprKind::Local(id) => Some(id),
        _ => None,
    }
}

/// The source borrowed first (by where), so a report names the same one
/// every time.
fn first_source(sources: &Sources) -> Option<(LocalId, Span)> {
    sources
        .iter()
        .map(|(source, at)| (*source, *at))
        .min_by_key(|(source, at)| (at.lo, source.0))
}

/// Appends a `Drop` of `drops` at `span`, when there are any.
fn push_drops(out: &mut Vec<HirStmt>, drops: Vec<HirDrop>, span: Span) {
    if !drops.is_empty() {
        out.push(HirStmt::Drop { drops, span });
    }
}

/// The last byte of `span`: a block's closing `}`.
fn end_of(span: Span) -> Span {
    if span.is_dummy() || span.is_empty() {
        return span;
    }
    Span {
        lo: BytePos(span.hi.0 - 1),
        ..span
    }
}

#[cfg(test)]
mod tests {
    //! The loop walk ends because [`merge`] is the join of a lattice of
    //! finite height. These tests check that over representative states:
    //! the join laws, monotonicity, and a rank that every strict rise
    //! raises and that never passes [`height`].

    use super::*;

    const LEAF: TypeRef = TypeRef {
        id: TypeId(100),
        is_ref: false,
        is_readonly: false,
    };
    /// `structure { a: Leaf  b: Leaf }`.
    const PAIR: TypeRef = TypeRef {
        id: TypeId(101),
        is_ref: false,
        is_readonly: false,
    };
    /// `structure { a: Leaf  b: Pair }`.
    const OUTER: TypeRef = TypeRef {
        id: TypeId(102),
        is_ref: false,
        is_readonly: false,
    };

    struct Table;

    impl FieldTypes for Table {
        fn field_types(&self, ty: TypeRef) -> Vec<TypeRef> {
            match ty.id {
                TypeId(101) => vec![LEAF, LEAF],
                TypeId(102) => vec![LEAF, PAIR],
                _ => Vec::new(),
            }
        }
    }

    fn le(ty: TypeRef, a: &Own, b: &Own) -> bool {
        merge(&Table, ty, a, b).same(b)
    }

    /// Each strict rise raises it by at least one ([`height`]'s count).
    fn rank(ty: TypeRef, own: &Own) -> usize {
        let fields = Table.field_types(ty);
        match own {
            Own::Parts(parts) => {
                1 + fields
                    .iter()
                    .zip(parts)
                    .map(|(ty, part)| rank(*ty, part))
                    .sum::<usize>()
            }
            Own::Discarded { parts, torn, .. } => {
                2 + usize::from(*torn)
                    + fields
                        .iter()
                        .zip(parts)
                        .map(|(ty, part)| rank(*ty, part))
                        .sum::<usize>()
            }
            leaf if fields.is_empty() => usize::from(matches!(leaf, Own::Maybe(_))),
            leaf => fields.iter().map(|ty| rank(*ty, leaf)).sum(),
        }
    }

    fn leaves(spans: bool) -> Vec<Own> {
        let mut leaves = vec![
            Own::Full,
            Own::Empty(None),
            Own::Maybe(None),
            Own::Cond {
                flag: LocalId(0),
                full_when: true,
            },
            Own::Cond {
                flag: LocalId(0),
                full_when: false,
            },
            Own::Cond {
                flag: LocalId(1),
                full_when: true,
            },
        ];
        if spans {
            let moved = Some(Moved {
                at: Span::dummy(),
                implicit: None,
            });
            leaves.push(Own::Empty(moved));
            leaves.push(Own::Maybe(moved));
        }
        leaves
    }

    /// Every state of an object whose fields take `fields` (one list per
    /// field): the leaves, each split into parts (normalized), and each
    /// discarded, torn or not.
    fn objects(fields: &[Vec<Own>]) -> Vec<Own> {
        let mut splits: Vec<Vec<Own>> = vec![Vec::new()];
        for options in fields {
            splits = splits
                .into_iter()
                .flat_map(|prefix| {
                    options.iter().map(move |option| {
                        let mut next = prefix.clone();
                        next.push(option.clone());
                        next
                    })
                })
                .collect();
        }
        let mut all = leaves(false);
        for parts in splits {
            for torn in [false, true] {
                all.push(Own::Discarded {
                    at: Span::dummy(),
                    parts: parts.clone(),
                    torn,
                });
            }
            if !parts.iter().all(|part| matches!(part, Own::Full)) {
                all.push(Own::Parts(parts));
            }
        }
        all
    }

    fn pair_states(spans: bool) -> Vec<Own> {
        objects(&[leaves(spans), leaves(spans)])
    }

    fn outer_states() -> Vec<Own> {
        let few = vec![
            Own::Full,
            Own::Empty(None),
            Own::Maybe(None),
            Own::Cond {
                flag: LocalId(0),
                full_when: true,
            },
        ];
        let pairs = vec![
            Own::Full,
            Own::Empty(None),
            Own::Maybe(None),
            Own::Parts(vec![Own::Empty(None), Own::Full]),
            Own::Parts(vec![Own::Maybe(None), Own::Empty(None)]),
            Own::Discarded {
                at: Span::dummy(),
                parts: vec![Own::Full, Own::Full],
                torn: false,
            },
            Own::Discarded {
                at: Span::dummy(),
                parts: vec![Own::Empty(None), Own::Full],
                torn: true,
            },
        ];
        objects(&[few, pairs])
    }

    fn check_laws(ty: TypeRef, states: &[Own]) {
        for a in states {
            assert!(merge(&Table, ty, a, a).same(a), "idempotent: {a:?}");
            for b in states {
                let ab = merge(&Table, ty, a, b);
                assert!(
                    ab.same(&merge(&Table, ty, b, a)),
                    "commutative: {a:?} {b:?}"
                );
                assert!(le(ty, a, &ab), "an upper bound: {a:?} {b:?}");
                if le(ty, a, b) && !a.same(b) {
                    assert!(rank(ty, a) < rank(ty, b), "a rise: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn merge_is_a_join() {
        check_laws(LEAF, &leaves(true));
        check_laws(PAIR, &pair_states(true));
        check_laws(OUTER, &outer_states());
    }

    #[test]
    fn merge_is_associative() {
        for (ty, states) in [(PAIR, pair_states(false)), (OUTER, outer_states())] {
            for a in &states {
                for b in &states {
                    let ab = merge(&Table, ty, a, b);
                    for c in &states {
                        let left = merge(&Table, ty, &ab, c);
                        let right = merge(&Table, ty, a, &merge(&Table, ty, b, c));
                        assert!(left.same(&right), "associative: {a:?} {b:?} {c:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn merge_is_monotone() {
        for (ty, states) in [
            (LEAF, leaves(true)),
            (PAIR, pair_states(true)),
            (OUTER, outer_states()),
        ] {
            for a in &states {
                for higher in states.iter().filter(|higher| le(ty, a, higher)) {
                    for b in &states {
                        let low = merge(&Table, ty, a, b);
                        let high = merge(&Table, ty, higher, b);
                        assert!(le(ty, &low, &high), "monotone: {a:?} {higher:?} {b:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn rank_never_passes_the_height() {
        let mut heights = HashMap::default();
        for (ty, states) in [
            (LEAF, leaves(true)),
            (PAIR, pair_states(true)),
            (OUTER, outer_states()),
        ] {
            let height = height(&Table, &mut heights, ty);
            for state in &states {
                assert!(rank(ty, state) <= height, "{state:?} under {height}");
            }
        }
        assert_eq!(height(&Table, &mut heights, LEAF), 1);
        assert_eq!(height(&Table, &mut heights, PAIR), 5);
        assert_eq!(height(&Table, &mut heights, OUTER), 9);
        // The top of a pair: torn, both fields maybe.
        let top = Own::Discarded {
            at: Span::dummy(),
            parts: vec![Own::Maybe(None), Own::Maybe(None)],
            torn: true,
        };
        assert_eq!(rank(PAIR, &top), 5);
    }
}
