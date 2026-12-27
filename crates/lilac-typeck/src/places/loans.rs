//! What an exclusive value has to itself (SPEC, "Threads and sharing";
//! `docs/threads-plan.md`, decision 6).
//!
//! A scoped structure with an `@exclusive` hook, such as a handle to a
//! running thread, keeps what it borrows: while one lives, the function
//! may not use a place it borrows by `ref`, and may only read one it
//! borrows by `readonly` (`E101`). It lives until it moves or drops.
//!
//! The pass keeps, for every local that may hold an address, the places it
//! may point into ([`Loans`]): finer than [`super::Flow::sources`], since
//! two values may borrow two fields of one structure, and through a `ref`
//! local or parameter, which `sources` leaves out. Each use of a place
//! says whether it may change it ([`Access`]) and is checked against the
//! loans of the exclusive locals that are alive ([`Pass::touch`]), as is
//! what the used local itself points into, so a second `ref` to a value
//! is no way round. It costs nothing in a function with no exclusive
//! local ([`Pass::lends`]).
//!
//! A global is a place like a local, whose number says so ([`GLOBAL`]). A
//! function called meanwhile may use one too: what each lent one may meet
//! is noted ([`Lent`]) and checked once every body is known (`races.rs`).

use lilac_error::{codes, Diagnostic};
use lilac_hir::{HirCallee, HirExpr, HirExprKind, HirPath, Intrinsic, LocalId};
use lilac_resolve::DefId;
use lilac_span::hash::HashMap;
use lilac_span::Span;
use lilac_ty::TypeRef;

use super::{FieldTypes, Own, Pass};

/// Set in the number of a path's local when it is a global: the rest is its
/// `DefId`.
const GLOBAL: u32 = 1 << 31;

/// The global `local` stands for in a path.
pub(super) fn global_of(local: LocalId) -> Option<DefId> {
    (local.0 & GLOBAL != 0).then_some(DefId(local.0 & !GLOBAL))
}

/// A global an exclusive value has while a function is called.
#[derive(Clone, Debug)]
pub(crate) struct Lent {
    pub global: DefId,
    /// The call.
    pub call: Span,
    /// Where it was borrowed.
    pub at: Span,
    /// Whether the value may change it.
    pub changes: bool,
    /// The value's type.
    pub ty: TypeRef,
    /// Its local's name, if it has one.
    pub holder: Option<String>,
}

/// What a use of a place may do to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Access {
    Read,
    Change,
    /// Nothing more: the place it is part of was checked already.
    Done,
}

/// The places a value may point into.
pub(super) type Loans = HashMap<HirPath, Loan>;

/// How a value points into a place.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Loan {
    /// Where the reference was taken.
    pub at: Span,
    /// Whether the place may be changed through it (it is no `readonly`).
    pub changes: bool,
}

/// An exclusive value no local holds yet: a call's argument, say.
#[derive(Clone, Debug)]
pub(super) struct Pending {
    ty: TypeRef,
    loans: Loans,
    /// Whether it outlives the call it is given to: a temporary passed by
    /// reference, which drops at the end of the statement.
    stays: bool,
}

/// What has a place to itself.
#[derive(Clone, Copy)]
struct Holder {
    /// Its local, if it has one.
    local: Option<LocalId>,
    ty: TypeRef,
}

/// Adds `more` to `loans`: a place borrowed both ways may change.
pub(super) fn add(loans: &mut Loans, more: impl IntoIterator<Item = (HirPath, Loan)>) {
    for (path, loan) in more {
        let mine = loans.entry(path).or_insert(loan);
        mine.changes |= loan.changes;
    }
}

/// Whether two holders' loans are the same, spans aside.
pub(super) fn same(a: &HashMap<LocalId, Loans>, b: &HashMap<LocalId, Loans>) -> bool {
    a.len() == b.len()
        && a.iter().all(|(holder, loans)| {
            b.get(holder).is_some_and(|other| {
                loans.len() == other.len()
                    && loans.iter().all(|(path, loan)| {
                        other
                            .get(path)
                            .is_some_and(|other| other.changes == loan.changes)
                    })
            })
        })
}

/// The place `expr` starts from, as far as fields say: a field path of a
/// local, or of what a `ref` local points at. A path ends where it goes
/// through any other reference. `None` for a temporary.
pub(super) fn root(expr: &HirExpr) -> Option<HirPath> {
    /// The path, and whether it ended.
    fn walk(expr: &HirExpr) -> Option<(HirPath, bool)> {
        let is_local = |expr: &HirExpr| matches!(expr.kind, HirExprKind::Local(_));
        match &expr.kind {
            HirExprKind::Local(local) => Some((HirPath::local(*local), false)),
            HirExprKind::Global(def) => Some((HirPath::local(LocalId(GLOBAL | def.0)), false)),
            HirExprKind::Field { base, index } => {
                let (mut path, ended) = walk(base)?;
                let ended = ended || (base.ty.is_ref && !is_local(base));
                if !ended {
                    path.fields.push(*index);
                }
                Some((path, ended))
            }
            HirExprKind::Deref(inner) => {
                let (path, ended) = walk(inner)?;
                Some((path, ended || !is_local(inner)))
            }
            HirExprKind::Retype(inner)
            | HirExprKind::Assumed {
                base: Some(inner), ..
            } => Some((walk(inner)?.0, true)),
            _ => None,
        }
    }
    walk(expr).map(|(path, _)| path)
}

impl Pass<'_, '_> {
    /// The access a value of type `ty` gives whoever takes it: what a
    /// `ref` or a scoped value points into may change.
    fn default_access(&self, ty: TypeRef, consume: bool) -> Access {
        let hands_on = if ty.is_ref {
            !ty.is_readonly && !self.c.types.is_func(ty.id)
        } else {
            consume && self.c.is_scoped(ty.id)
        };
        if hands_on {
            Access::Change
        } else {
            Access::Read
        }
    }

    /// A use of the place `expr`, whose context says `access` (`None`: its
    /// type does). Leaves in [`Pass::access`] what the walk of the
    /// references it goes through should check.
    pub(super) fn use_place(&mut self, expr: &HirExpr, access: Option<Access>, consume: bool) {
        if !self.lends || access == Some(Access::Done) {
            self.access = access;
            return;
        }
        let access = access.unwrap_or_else(|| self.default_access(expr.ty, consume));
        self.access = Some(access);
        if let Some(path) = root(expr) {
            self.touch(&path, access, expr.span);
            self.access = Some(Access::Done);
        }
    }

    /// `E101` when the use of `path` at `span` meets what a live exclusive
    /// local borrows.
    pub(super) fn touch(&mut self, path: &HirPath, access: Access, span: Span) {
        if !self.lends || self.state.is_none() {
            return;
        }
        let Some((holder, lent, loan)) = self.conflict(path, access) else {
            return;
        };
        let name = self.path_name(path);
        let lent_name = self.path_name(&lent);
        let ty = holder.ty;
        let shown = match holder.local {
            Some(local) => format!("`{}`", self.source_name(local)),
            None => format!("this `{}`", self.c.show(ty)),
        };
        let (message, label) = if loan.changes {
            (
                format!("`{name}` is used while {shown} has it"),
                "used here",
            )
        } else {
            (
                format!("`{name}` may change while {shown} reads it"),
                "may change here",
            )
        };
        let mut diagnostic = Diagnostic::error(codes::E101, message)
            .label(span, true, label)
            .label(
                loan.at,
                false,
                format!("{shown} borrows `{lent_name}` here"),
            )
            .note(format!(
                "a `{}` has what it borrows to itself until it moves or drops",
                self.c.show(ty)
            ));
        if let Some(advice) = self.c.exclusive_advice(ty) {
            diagnostic = diagnostic.help(advice);
        }
        if !loan.changes {
            diagnostic = diagnostic.help(format!(
                "to read `{name}` meanwhile, call only functions that take it as `readonly`"
            ));
        }
        if self.dry {
            // A trial walk of a loop keeps what it knows, so it settles.
            return;
        }
        self.report(diagnostic);
        // Reported once.
        if let (Some(local), Some(state)) = (holder.local, &mut self.state) {
            for held in [&mut state.loans, &mut state.behind] {
                if let Some(loans) = held.get_mut(&local) {
                    loans.remove(&lent);
                }
            }
        }
    }

    /// After the walk of `args[index]`: when it is an exclusive value, or a
    /// reference to a temporary one, the rest of the call may not use what
    /// it has, and no argument before it may reach that either.
    pub(super) fn hold_pending(&mut self, args: &[HirExpr], index: usize) {
        if !self.lends {
            return;
        }
        let arg = &args[index];
        let (value, stays) = match &arg.kind {
            HirExprKind::RefOf(inner) if !inner.is_place() => (&**inner, true),
            _ => (arg, false),
        };
        if !self.c.is_exclusive(value.ty) || self.state.is_none() {
            return;
        }
        let loans = self.loans(value, true);
        self.pending.push(Pending {
            ty: value.ty,
            loans,
            stays,
        });
        for before in &args[..index] {
            // An exclusive one was pending as this one was walked.
            if !self.borrows(before.ty) || self.c.is_exclusive(before.ty) {
                continue;
            }
            for (path, loan) in self.loans(before, true) {
                let access = if loan.changes {
                    Access::Change
                } else {
                    Access::Read
                };
                self.touch(&path, access, before.span);
            }
        }
    }

    /// The call or structure that began with `from` pending values took
    /// its own.
    pub(super) fn release_pending(&mut self, from: usize) {
        let mut index = 0;
        self.pending.retain(|pending| {
            index += 1;
            index <= from || pending.stays
        });
    }

    /// Notes the globals that live exclusive values have during the call at
    /// `call`.
    pub(super) fn note_lent(&mut self, call: Span) {
        if !self.lends || self.dry {
            return;
        }
        let Some(state) = &self.state else { return };
        let mut found = Vec::new();
        for (holder, loans) in self.holders(state) {
            for (path, loan) in loans {
                if let Some(global) = global_of(path.local) {
                    found.push(Lent {
                        global,
                        call,
                        at: loan.at,
                        changes: loan.changes,
                        ty: holder.ty,
                        holder: holder.local.map(|local| self.source_name(local)),
                    });
                }
            }
        }
        self.lent.extend(found);
    }

    /// The live exclusive values, with what each has.
    fn holders<'s>(&'s self, state: &'s super::Flow) -> Vec<(Holder, &'s Loans)> {
        let alive = state.loans.iter().filter_map(|(local, loans)| {
            let ty = self.local_ty(*local);
            let full = !matches!(state.owns.get(local), None | Some(Own::Empty(_)));
            let holder = Holder {
                local: Some(*local),
                ty,
            };
            (full && self.c.is_exclusive(ty)).then_some((holder, loans))
        });
        let pending = self.pending.iter().map(|pending| {
            let holder = Holder {
                local: None,
                ty: pending.ty,
            };
            (holder, &pending.loans)
        });
        let behind = state.behind.iter().map(|(local, loans)| {
            let holder = Holder {
                local: Some(*local),
                ty: self.local_ty(*local),
            };
            (holder, loans)
        });
        alive.chain(pending).chain(behind).collect()
    }

    /// The live exclusive local that has what a use of `path` reaches, the
    /// place it borrows, and how.
    fn conflict(&self, path: &HirPath, access: Access) -> Option<(Holder, HirPath, Loan)> {
        let state = self.state.as_ref()?;
        // The place itself, and what it points into.
        let mut reached = vec![(path, access)];
        for (target, loan) in state.loans.get(&path.local).into_iter().flatten() {
            let access = if loan.changes { access } else { Access::Read };
            reached.push((target, access));
        }
        let mut found: Vec<(Holder, HirPath, Loan)> = Vec::new();
        for (holder, loans) in self.holders(state) {
            if holder.local == Some(path.local) && self.c.is_exclusive(holder.ty) {
                continue;
            }
            for (lent, loan) in loans {
                let meets = reached.iter().any(|(target, access)| {
                    (loan.changes || *access == Access::Change)
                        && (target.within(lent) || lent.within(target))
                });
                if meets {
                    found.push((holder, lent.clone(), *loan));
                }
            }
        }
        // The same one whatever the maps' order.
        found.into_iter().min_by_key(|(_, _, loan)| loan.at.lo)
    }

    /// The places `expr`'s value may point into. `changes`: whether what
    /// takes it may change them.
    pub(super) fn loans(&self, expr: &HirExpr, changes: bool) -> Loans {
        let mut found = Loans::default();
        self.collect_loans(expr, changes, &mut found);
        found
    }

    fn collect_loans(&self, expr: &HirExpr, changes: bool, found: &mut Loans) {
        let changes = changes && !expr.ty.is_readonly;
        if expr.is_place() {
            if !self.borrows(expr.ty) {
                return;
            }
            if let Some(path) = root(expr) {
                self.held_loans(path.local, changes, found);
                if self.local_ty(path.local).is_ref {
                    let at = expr.span;
                    add(found, [(path, Loan { at, changes })]);
                }
            }
            return;
        }
        match &expr.kind {
            HirExprKind::RefOf(inner) => {
                if let Some(path) = root(inner) {
                    // What an exclusive value has is reached only through it.
                    if !self.c.is_exclusive(self.local_ty(path.local)) {
                        self.held_loans(path.local, changes, found);
                    }
                    let at = expr.span;
                    add(found, [(path, Loan { at, changes })]);
                } else if let Some(source) = temporary(inner) {
                    self.collect_loans(source, changes, found);
                }
            }
            HirExprKind::Move(inner) | HirExprKind::Retype(inner) => {
                self.collect_loans(inner, changes, found);
            }
            HirExprKind::Struct(values) => {
                let fields = self.c.field_types(expr.ty);
                for (index, value) in values.iter().enumerate() {
                    let reads = fields.get(index).is_some_and(|field| field.is_readonly);
                    self.collect_loans(value, changes && !reads, found);
                }
            }
            HirExprKind::Format(format) => {
                for hole in &format.holes {
                    self.collect_loans(&hole.value, false, found);
                }
            }
            HirExprKind::Call { callee, args, rest }
                if self.borrows(expr.ty) || rest.iter().any(|out| self.borrows(*out)) =>
            {
                for (index, arg) in args.iter().enumerate() {
                    if self.borrows(arg.ty) {
                        let reads = self.reads_only(callee, index);
                        self.collect_loans(arg, changes && !reads, found);
                    }
                }
            }
            HirExprKind::Bind { body, .. } => self.collect_loans(body, changes, found),
            HirExprKind::If { then, els, .. } => {
                self.collect_loans(then, changes, found);
                self.collect_loans(els, changes, found);
            }
            HirExprKind::Match { arms, els, .. } => {
                for arm in arms {
                    self.collect_loans(&arm.value, changes, found);
                }
                self.collect_loans(els, changes, found);
            }
            _ => {}
        }
    }

    /// Whether parameter `index` of `callee` is a `readonly`.
    pub(super) fn reads_only(&self, callee: &HirCallee, index: usize) -> bool {
        match callee {
            HirCallee::Intrinsic(Intrinsic::Atomic(op, ..)) => {
                *op == lilac_hir::intrinsics::AtomicOp::Load
            }
            _ => self
                .callee_params(callee)
                .and_then(|params| params.get(index))
                .is_some_and(|param| param.is_readonly),
        }
    }

    /// Adds what the local `local` points into to `found`.
    fn held_loans(&self, local: LocalId, changes: bool, found: &mut Loans) {
        let held = self
            .state
            .as_ref()
            .and_then(|state| state.loans.get(&local));
        for (path, loan) in held.into_iter().flatten() {
            let loan = Loan {
                at: loan.at,
                changes: loan.changes && changes,
            };
            add(found, [(path.clone(), loan)]);
        }
    }

    /// `local` is set from `value`: it points into what that does, beside
    /// what it did when only a part of it is set (`whole` is false).
    pub(super) fn bind_loans(&mut self, local: LocalId, value: &HirExpr, whole: bool) {
        let ty = self.local_ty(local);
        if !self.lends || !self.borrows(ty) {
            return;
        }
        let found = self.loans(value, !ty.is_readonly);
        self.lend(local, found, whole);
    }

    /// `local` points into `found`.
    fn lend(&mut self, local: LocalId, found: Loans, whole: bool) {
        let Some(state) = &mut self.state else {
            return;
        };
        if whole {
            state.loans.remove(&local);
        }
        if !found.is_empty() {
            add(state.loans.entry(local).or_default(), found);
        }
    }

    /// The by-reference capture `capture` points into the matched place.
    pub(super) fn capture_loans(&mut self, scrutinee: &HirExpr, capture: LocalId) {
        let changes = !self.local_ty(capture).is_readonly;
        if !self.lends {
            return;
        }
        let mut found = Loans::default();
        if let Some(path) = root(scrutinee) {
            let access = if changes {
                Access::Change
            } else {
                Access::Read
            };
            self.touch(&path, access, scrutinee.span);
            if !self.c.is_exclusive(self.local_ty(path.local)) {
                self.held_loans(path.local, changes, &mut found);
            }
            let at = scrutinee.span;
            add(&mut found, [(path, Loan { at, changes })]);
        } else if let Some(source) = temporary(scrutinee) {
            self.collect_loans(source, changes, &mut found);
        }
        self.lend(capture, found, true);
    }

    /// `place = value`: the place's local points into what the value does,
    /// or an exclusive value behind a reference has it.
    pub(super) fn assign_loans(&mut self, place: &HirExpr, value: &HirExpr) {
        if !self.lends {
            return;
        }
        let holds = self.c.is_exclusive(value.ty);
        let found = if holds {
            self.loans(value, true)
        } else {
            Loans::default()
        };
        if let Some(path) = HirPath::of(place) {
            if !path.fields.is_empty() {
                self.borrows_itself(path.local, &found, value.span);
            }
            self.bind_loans(path.local, value, path.fields.is_empty());
        } else if let (true, Some(path)) = (holds, root(place)) {
            self.lend_behind(path.local, found, value.span);
        }
    }

    /// A call may keep what its arguments borrow in a scoped local it gets
    /// a `ref` to, and in an exclusive value
    /// it reaches through any reference.
    pub(super) fn call_lends(&mut self, callee: &HirCallee, args: &[HirExpr]) {
        if !self.lends {
            return;
        }
        for (index, arg) in args.iter().enumerate() {
            if self.reads_only(callee, index) || !self.borrows(arg.ty) {
                continue;
            }
            let keepers = self.keepers(arg);
            if keepers.is_empty() {
                continue;
            }
            let mut found = Loans::default();
            let mut owned = super::Sources::default();
            for (other, value) in args.iter().enumerate() {
                if other != index && self.borrows(value.ty) {
                    let changes = !self.reads_only(callee, other);
                    self.collect_loans(value, changes, &mut found);
                    self.collect_sources(value, &mut owned);
                }
            }
            if found.is_empty() {
                continue;
            }
            self.keep_owned(&mut owned);
            for (local, behind) in keepers {
                if behind {
                    self.owned_behind(local, &owned, arg.span);
                    self.lend_behind(local, found.clone(), arg.span);
                    continue;
                }
                if self.c.is_exclusive(self.local_ty(local)) {
                    self.borrows_itself(local, &found, arg.span);
                    let direct = matches!(&arg.kind, HirExprKind::RefOf(inner) if HirPath::of(inner).is_some());
                    if !direct {
                        let mut owned = owned.clone();
                        owned.remove(&local);
                        self.hold(local, owned, arg.span, false);
                    }
                }
                let mut found = found.clone();
                found.retain(|lent, _| lent.local != local);
                self.lend(local, found, false);
            }
        }
    }

    /// The locals that may keep what a call that gets `arg` is given, each
    /// with whether that is an exclusive value behind a reference the local
    /// holds rather than the local itself: a scoped local `arg` is a `ref`
    /// of, and those holding, or leading to, an exclusive value `arg`
    /// points into.
    fn keepers(&self, arg: &HirExpr) -> Vec<(LocalId, bool)> {
        let mut found: Vec<(LocalId, bool)> = Vec::new();
        if let HirExprKind::RefOf(inner) = &arg.kind {
            if let Some(path) = HirPath::of(inner) {
                if self.tracks(path.local) {
                    found.push((path.local, false));
                }
            }
        }
        // One passed by value is the call's own.
        if self.c.is_exclusive(arg.ty) || !self.leads_to_exclusive(arg.ty, 0) {
            return found;
        }
        let mut leads: Vec<LocalId> = self
            .loans(arg, true)
            .into_iter()
            .filter(|(path, loan)| loan.changes && self.leads_to_exclusive(self.place_ty(path), 0))
            .map(|(path, _)| path.local)
            .collect();
        leads.extend(root(arg).map(|path| path.local));
        leads.sort_by_key(|local| local.0);
        leads.dedup();
        for local in leads {
            if self.c.is_exclusive(self.local_ty(local)) {
                if !found.contains(&(local, false)) {
                    found.push((local, false));
                }
            } else if !self.points_to_exclusive(local) {
                found.push((local, true));
            }
        }
        found
    }

    /// Whether the exclusive value the reference in `local` leads to is
    /// known: another local here, which is a keeper itself.
    fn points_to_exclusive(&self, local: LocalId) -> bool {
        let held = self
            .state
            .as_ref()
            .and_then(|state| state.loans.get(&local));
        held.is_some_and(|loans| {
            loans
                .keys()
                .any(|path| self.leads_to_exclusive(self.place_ty(path), 0))
        })
    }

    /// The type of the place `path`.
    fn place_ty(&self, path: &HirPath) -> TypeRef {
        let mut ty = self.local_ty(path.local);
        for field in &path.fields {
            match self.c.field_types(ty.deref()).get(*field as usize) {
                Some(field) => ty = *field,
                None => break,
            }
        }
        ty
    }

    /// Whether an exclusive value is a `ty`, behind it, or behind a scoped
    /// value's fields; `depth` fields deep so far, and yes when too deep to
    /// tell.
    fn leads_to_exclusive(&self, ty: TypeRef, depth: usize) -> bool {
        let ty = ty.deref();
        if self.c.is_exclusive(ty) || depth > 16 {
            return true;
        }
        self.c.is_scoped(ty.id)
            && self
                .c
                .field_types(ty)
                .into_iter()
                .any(|field| self.leads_to_exclusive(field, depth + 1))
    }

    /// An exclusive value behind the reference `local` has `found` from
    /// here on.
    fn lend_behind(&mut self, local: LocalId, found: Loans, span: Span) {
        self.borrows_itself(local, &found, span);
        if let Some(state) = &mut self.state {
            if !found.is_empty() {
                add(state.behind.entry(local).or_default(), found);
            }
        }
    }

    /// `E080` when an exclusive value behind the reference `local` is given
    /// what this function owns: it lives on when that drops.
    fn owned_behind(&mut self, local: LocalId, owned: &super::Sources, span: Span) {
        let Some((source, at)) = super::first_source(owned) else {
            return;
        };
        let name = self.source_name(source);
        let shown = self.source_name(local);
        self.report(
            Diagnostic::error(
                codes::E080,
                format!("`{shown}` may keep `{name}`, which drops when its scope ends"),
            )
            .label(
                span,
                true,
                format!("reached through a reference, so it may outlive `{name}`"),
            )
            .label(at, false, format!("`{name}` is borrowed here"))
            .help(format!(
                "take `{name}` as a `ref` or `readonly` parameter instead, so the caller keeps it"
            )),
        );
    }

    /// `E080` when an exclusive value inside `local` is given a part of
    /// `local`: moving or dropping the whole would pull it away.
    fn borrows_itself(&mut self, local: LocalId, found: &Loans, span: Span) {
        let Some((path, loan)) = found
            .iter()
            .filter(|(path, _)| path.local == local)
            .min_by_key(|(_, loan)| loan.at.lo)
        else {
            return;
        };
        let at = loan.at;
        let name = self.path_name(path);
        let shown = self.source_name(local);
        self.report(
            Diagnostic::error(
                codes::E080,
                format!("a part of `{shown}` cannot keep `{name}`, another part of it"),
            )
            .label(at, true, format!("`{name}` is borrowed here"))
            .label(span, false, "and kept here")
            .note(format!(
                "`{shown}` could move or drop while `{name}` is still in use"
            ))
            .help("keep the two in separate variables"),
        );
    }
}

/// The value a place that starts from no local is part of: a call's `ref`.
fn temporary(place: &HirExpr) -> Option<&HirExpr> {
    match &place.kind {
        HirExprKind::Deref(inner)
        | HirExprKind::Field { base: inner, .. }
        | HirExprKind::Assumed {
            base: Some(inner), ..
        } => temporary(inner),
        HirExprKind::Global(_) | HirExprKind::Local(_) => None,
        _ => Some(place),
    }
}
