//! When a value may move by itself (`E079`, `docs/moves-plan.md`; rule 2
//! of `docs/memory-safety-plan.md`): a borrow lasts until the last use of
//! what holds it.
//!
//! A value that cannot be copied moves when it is used by value. The pass
//! keeps, for every local, which of the function's variables it may point
//! into ([`super::Flow::held`]), and marks each holder of a variable that
//! moves implicitly ([`super::Flow::dangling`]). A later use of a marked
//! one is `E079`, at the move; with none, the move was fine. So no
//! liveness is needed: the walk itself meets the use.
//!
//! `held` is wider than [`super::Flow::sources`], which `E080` reads. It
//! follows what `E080` leaves to the programmer too: `ref unknown`s, and
//! handles ([`super::Checker::is_handle`]), such as a writer over a file.
//! It may be wrong only about code that `@move` settles.
//!
//! Two holders are no local. An argument waits for its call
//! ([`Pass::waiting`]), so `f(ref a, a)` is an error at once. And what is
//! stored where the pass cannot follow it (a global, or in C) is taken to
//! be used again ([`super::Flow::kept`]).

use lilac_error::{codes, Diagnostic};
use lilac_hir::{HirCallee, HirExpr, HirExprKind, HirPath, LocalId};
use lilac_span::Span;
use lilac_ty::{TypeKind, TypeRef};

use super::{Own, Pass, Sources};

/// An implicit move out of a variable something points into.
#[derive(Clone, Debug)]
pub(super) struct ImplicitMove {
    /// What moved.
    path: HirPath,
    /// Its type, which does not copy.
    ty: TypeRef,
    /// Where.
    span: Span,
    /// The matched value, when a capture moved a payload out of it.
    scrutinee: Option<Span>,
    /// Where the reference to it was taken.
    taken: Span,
}

impl Pass<'_, '_> {
    /// Whether a value of `ty` may hold the address of a variable: a
    /// reference (but to a function), a scoped value or a handle.
    pub(super) fn may_hold(&self, ty: TypeRef) -> bool {
        if ty.is_ref {
            return !self.c.types.is_func(ty.id);
        }
        if let Some(known) = self.handles.borrow().get(&ty.id) {
            return *known;
        }
        let holds = self.c.is_scoped(ty.id) || self.c.is_handle(ty.id);
        self.handles.borrow_mut().insert(ty.id, holds);
        holds
    }

    /// Adds the variables the value of `expr` may point into to `found`.
    fn collect_held(&self, expr: &HirExpr, found: &mut Sources) {
        if expr.is_place() {
            let whole = matches!(expr.kind, HirExprKind::Local(_));
            if whole || self.may_hold(expr.ty) {
                self.held_behind(expr, found);
            }
            return;
        }
        match &expr.kind {
            HirExprKind::RefOf(inner) => {
                if let Some(path) = HirPath::of(inner) {
                    found.entry(path.local).or_insert(expr.span);
                }
                self.held_behind(inner, found);
            }
            HirExprKind::Move(inner)
            | HirExprKind::Retype(inner)
            | HirExprKind::Never(inner)
            | HirExprKind::Bind { body: inner, .. } => self.collect_held(inner, found),
            HirExprKind::Struct(values) => {
                for value in values {
                    self.collect_held(value, found);
                }
            }
            HirExprKind::Variant {
                payload: Some(payload),
                ..
            } => self.collect_held(payload, found),
            HirExprKind::Format(format) => {
                for hole in &format.holes {
                    self.collect_held(&hole.value, found);
                }
            }
            HirExprKind::Call { callee, args, rest } => {
                let mut outs = std::iter::once(expr.ty).chain(rest.iter().copied());
                if !outs.clone().any(|out| self.may_hold(out)) {
                    return;
                }
                // What is tracked points where its function may point it;
                // a handle, into anything that was given.
                let given = if outs.all(|out| self.borrows(out) || !self.may_hold(out)) {
                    self.handed_back(callee, args)
                } else {
                    args.iter().collect()
                };
                for arg in given {
                    if self.may_hold(arg.ty) {
                        self.collect_held(arg, found);
                    }
                }
            }
            HirExprKind::If { then, els, .. } => {
                self.collect_held(then, found);
                self.collect_held(els, found);
            }
            HirExprKind::Match { arms, els, .. } => {
                for arm in arms {
                    self.collect_held(&arm.value, found);
                }
                self.collect_held(els, found);
            }
            _ => {}
        }
    }

    /// Adds what the local that `place` is reached from points into, or
    /// what the call it is reached from hands back does.
    fn held_behind(&self, place: &HirExpr, found: &mut Sources) {
        match &place.kind {
            HirExprKind::Local(local) => {
                let held = self.state.as_ref().and_then(|state| state.held.get(local));
                for (source, at) in held.into_iter().flatten() {
                    found.entry(*source).or_insert(*at);
                }
            }
            HirExprKind::Field { base: inner, .. }
            | HirExprKind::Deref(inner)
            | HirExprKind::Assumed {
                base: Some(inner), ..
            } => self.held_behind(inner, found),
            HirExprKind::Global(_) => {}
            _ => self.collect_held(place, found),
        }
    }

    /// `local` takes what `value` points into (a declaration, or a whole
    /// assignment).
    pub(super) fn bind_held(&mut self, local: LocalId, value: &HirExpr) {
        let mut found = Sources::default();
        self.collect_held(value, &mut found);
        self.set_held(local, found);
    }

    /// The capture `capture` of a payload of `scrutinee` takes what it
    /// points into, and the matched place itself when it is `by_ref`.
    pub(super) fn capture_held(&mut self, scrutinee: &HirExpr, capture: LocalId, by_ref: bool) {
        let mut found = Sources::default();
        if by_ref {
            if let Some(path) = HirPath::of(scrutinee) {
                found.insert(path.local, self.locals[capture.0 as usize].span);
            }
        }
        if by_ref || self.may_hold(self.local_ty(capture)) {
            self.held_behind(scrutinee, &mut found);
        }
        self.set_held(capture, found);
    }

    fn set_held(&mut self, local: LocalId, mut found: Sources) {
        found.remove(&local);
        if let Some(state) = &mut self.state {
            state.dangling.remove(&local);
            if found.is_empty() {
                state.held.remove(&local);
            } else {
                state.held.insert(local, found);
            }
        }
    }

    /// `place = value`: the local `place` is in, or is reached through,
    /// takes what `value` points into. A global keeps it for good.
    pub(super) fn store_held(&mut self, place: &HirExpr, value: &HirExpr) {
        if let HirExprKind::Local(local) = &place.kind {
            self.bind_held(*local, value);
            return;
        }
        let mut found = Sources::default();
        self.collect_held(value, &mut found);
        if found.is_empty() {
            return;
        }
        // Written through a reference, it is in what that points into.
        let mut holders = Sources::default();
        if HirPath::of(place).is_none() {
            self.held_behind(place, &mut holders);
        }
        let mut holders: Vec<LocalId> = holders.into_keys().collect();
        holders.extend(root_local(place));
        let Some(state) = &mut self.state else {
            return;
        };
        if holders.is_empty() {
            for (source, at) in found {
                state.kept.entry(source).or_insert(at);
            }
            return;
        }
        for holder in holders {
            let mine = state.held.entry(holder).or_default();
            for (source, at) in &found {
                if *source != holder {
                    mine.entry(*source).or_insert(*at);
                }
            }
        }
    }

    /// After a call: C may keep what it is given as `ref`, and so may a
    /// scoped value the call may change (whether it does is known once
    /// every body has checked, `stays.rs`), so a last use of that copies.
    pub(super) fn call_keeps(&mut self, callee: &HirCallee, args: &[HirExpr]) {
        let params = self.callee_params(callee).cloned().unwrap_or_default();
        let reads = |index: usize| params.get(index).is_some_and(|param| param.is_readonly);
        let is_c = self.is_c(callee);
        let stores: Vec<usize> = args
            .iter()
            .enumerate()
            .filter(|(index, arg)| arg.ty.is_ref && !reads(*index) && self.c.is_scoped(arg.ty.id))
            .map(|(index, _)| index)
            .collect();
        for (index, arg) in args.iter().enumerate() {
            let HirExprKind::RefOf(inner) = &arg.kind else {
                continue;
            };
            let Some(path) = HirPath::of(inner) else {
                continue;
            };
            if stores.iter().any(|store| *store != index) {
                self.borrow(path.local, arg.span);
            }
            if let (true, false, Some(state)) = (is_c, reads(index), &mut self.state) {
                state.kept.entry(path.local).or_insert(arg.span);
            }
        }
    }

    /// Whether `callee` is a C function, which may keep what it is given.
    pub(super) fn is_c(&self, callee: &HirCallee) -> bool {
        match callee {
            HirCallee::Func(key) => {
                let decl = self.c.res.def(key.def).func();
                decl.is_some_and(|decl| decl.is_extern)
            }
            HirCallee::Value(value) => matches!(
                self.c.types.kind(value.ty.id),
                TypeKind::Func { c_abi: true, .. }
            ),
            HirCallee::Assumed { .. } | HirCallee::Intrinsic(_) => false,
        }
    }

    /// `value`, just walked, waits for the rest of its call or literal.
    pub(super) fn wait(&mut self, value: &HirExpr) {
        let mut found = Sources::default();
        if self.may_hold(value.ty) {
            self.collect_held(value, &mut found);
        }
        self.waiting.push(found);
    }

    /// Whether a value waiting for its call points into `local`, and where
    /// the reference was taken.
    pub(super) fn waits_on(&self, local: LocalId) -> Option<Span> {
        self.waiting
            .iter()
            .find_map(|found| found.get(&local).copied())
    }

    /// The owned place `path` (a `ty` that does not copy) is about to move
    /// implicitly at `span`: `E079` when what points into it is certain to
    /// be used, else its holders are marked. `scrutinee` is the matched
    /// value's span when a capture moves a payload out of it.
    pub(super) fn move_borrowed(
        &mut self,
        path: &HirPath,
        span: Span,
        ty: TypeRef,
        scrutinee: Option<Span>,
    ) {
        // A hidden local is the compiler's: it never moves while borrowed.
        if self.locals[path.local.0 as usize].name.is_empty() {
            return;
        }
        let moved = |taken| ImplicitMove {
            path: path.clone(),
            ty,
            span,
            scrutinee,
            taken,
        };
        if let Some(taken) = self.waits_on(path.local) {
            self.report_borrowed(&moved(taken), None, false);
            return;
        }
        let Some(state) = &self.state else {
            return;
        };
        if let Some(taken) = state.kept.get(&path.local).copied() {
            self.report_borrowed(&moved(taken), None, true);
            return;
        }
        let holders: Vec<(LocalId, Span)> = state
            .held
            .iter()
            .filter_map(|(holder, held)| held.get(&path.local).map(|at| (*holder, *at)))
            // One that itself moved out holds nothing any more.
            .filter(|(holder, _)| !matches!(state.owns.get(holder), Some(Own::Empty(_))))
            // A scoped one tracked for `E080` turns stale, and moving what
            // an exclusive one borrows was `E101` already.
            .filter(|(holder, _)| {
                let tracked = state.sources.get(holder);
                !self.tracks(*holder)
                    || !tracked.is_some_and(|sources| sources.contains_key(&path.local))
            })
            .filter(|(holder, _)| !self.c.is_exclusive(self.local_ty(*holder)))
            .collect();
        if let Some(state) = &mut self.state {
            for (holder, taken) in holders {
                state.dangling.entry(holder).or_insert_with(|| moved(taken));
            }
        }
    }

    /// `E079` when `local`, used at `span`, points into what moved
    /// implicitly. Reported once.
    pub(super) fn check_dangling(&mut self, local: LocalId, span: Span) {
        let state = self.state.as_mut();
        if let Some(moved) = state.and_then(|state| state.dangling.remove(&local)) {
            // `stays.rs` checks `@move` under anything tracked (`E099`).
            let ty = self.local_ty(local);
            let is_tracked = self.tracks(local) || (ty.is_ref && !self.c.types.is_opaque_ref(ty));
            self.report_borrowed(&moved, Some((local, span)), !is_tracked);
        }
    }

    /// `local`, whose own `@on_drop` may read what it points at, drops at
    /// `span`.
    pub(super) fn check_dangling_drop(&mut self, local: LocalId, span: Span) {
        if self.c.has_own_drop(self.local_ty(local)) {
            self.check_dangling(local, span);
        }
    }

    /// `E079` at `moved`; `used` is the holder used after it, and where.
    /// `may_promise`: whether `@move` is allowed there all the same, since
    /// nothing tracks the holder.
    fn report_borrowed(
        &mut self,
        moved: &ImplicitMove,
        used: Option<(LocalId, Span)>,
        may_promise: bool,
    ) {
        let name = self.path_name(&moved.path);
        let local = self.source_name(moved.path.local);
        let shown = self.c.show(moved.ty);
        let holder = used
            .map(|(holder, _)| holder)
            .filter(|holder| !self.locals[holder.0 as usize].name.is_empty())
            .map(|holder| self.source_name(holder));
        let message = match (&holder, used) {
            (Some(holder), _) => format!(
                "cannot move `{name}` implicitly: `{holder}` points into it and is used after"
            ),
            (None, Some(_)) => {
                format!("cannot move `{name}` implicitly: a reference to `{local}` is used after")
            }
            (None, None) => {
                format!("cannot move `{name}` implicitly: a reference to `{local}` is still held")
            }
        };
        let mut diagnostic = Diagnostic::error(codes::E079, message);
        // One place may be all of them, in a loop.
        if moved.taken != moved.span {
            let taken = format!("a reference to `{local}` is taken here");
            diagnostic = diagnostic.label(moved.taken, false, taken);
        }
        if let Some((_, at)) = used {
            let at_use = match &holder {
                Some(holder) => format!("`{holder}` is used here"),
                None => "it is used here".to_owned(),
            };
            diagnostic = diagnostic.label(at, false, at_use);
        }
        let first = match &holder {
            Some(holder) => format!("finish with `{holder}` first"),
            None => "finish with the reference first".to_owned(),
        };
        diagnostic = match moved.scrutinee {
            None => diagnostic.label(
                moved.span,
                true,
                format!("`{shown}` cannot be copied, so this would move `{name}`"),
            ),
            Some(matched) => diagnostic
                .label(
                    moved.span,
                    true,
                    format!("`{shown}` cannot be copied, so this capture would move it out"),
                )
                .label(matched, false, format!("out of `{name}`")),
        };
        diagnostic = match moved.scrutinee {
            Some(_) => diagnostic.help(format!(
                "{first}, or capture it by reference (`ref {shown}`)"
            )),
            None if may_promise => diagnostic.offer(
                moved.span,
                format!("@move({name})"),
                format!("{first}, or write `@move({name})` if what it points at stays where it is"),
            ),
            None => diagnostic.help(first),
        };
        self.report(diagnostic);
    }
}

/// The local `place` is in, or is reached through.
fn root_local(place: &HirExpr) -> Option<LocalId> {
    match &place.kind {
        HirExprKind::Local(local) => Some(*local),
        HirExprKind::Field { base: inner, .. }
        | HirExprKind::Deref(inner)
        | HirExprKind::RefOf(inner)
        | HirExprKind::Assumed {
            base: Some(inner), ..
        } => root_local(inner),
        // `list.get(i)`: the first argument is what it is reached from.
        HirExprKind::Call { args, .. } => args.first().and_then(root_local),
        _ => None,
    }
}
