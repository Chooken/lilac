//! Which temporaries of an arm last until its statement ends
//! ([`HirExpr::lasts`]).
//!
//! What an arm of a value `if` or `match` makes drops when the arm ends. When its value
//! may point into some of that (`print_line(if ok then name else make_name())`, where a
//! format borrows the `String`), those temporaries go on to the scope around the arm,
//! and so on through every arm whose value still points there.
//!
//! What points where is [`Pass::handed_back`]'s to say, as it is for the errors: a
//! temporary that lasts and borrows a local of the arm itself is so `E080`
//! ([`Pass::check_escape`]), and never drops after that local. Past what the errors
//! follow (a handle, a `ref unknown`) only owned temporaries last, since a scoped one
//! could.

use lilac_hir::{HirCallee, HirExpr, HirExprKind, LocalId};
use lilac_span::hash::HashSet;

use super::Pass;

/// What one arm's value points into, on the way through it.
struct Held {
    /// The locals met. One that the arm itself binds leads on to what it is bound to.
    locals: HashSet<LocalId>,
    /// Whether the errors follow it to here.
    is_tracked: bool,
}

impl Pass<'_, '_> {
    /// Has the temporaries that `arm`, an arm of a value `if` or `match` or what one
    /// binds with its body, points into last for one more level.
    pub(super) fn keep_borrowed(&self, arm: &mut HirExpr) {
        if self.dry || !self.may_hold(arm.ty) {
            return;
        }
        let mut held = Held {
            locals: HashSet::default(),
            is_tracked: self.borrows(arm.ty),
        };
        self.keep_in_value(arm, &mut held);
    }

    /// `keep` for what the value `expr` points into.
    fn keep_in_value(&self, expr: &mut HirExpr, held: &mut Held) {
        if expr.is_place() {
            if self.may_hold(expr.ty) {
                self.keep_in_place(expr, held);
            }
            return;
        }
        let ty = expr.ty;
        match &mut expr.kind {
            HirExprKind::RefOf(place) => self.keep_in_place(place, held),
            HirExprKind::Retype(inner) => {
                let types = &self.c.types;
                let is_opaque = types.is_opaque_ref(inner.ty) || types.is_opaque_ref(ty);
                self.untracked_if(is_opaque, held, |pass, held| {
                    pass.keep_in_value(inner, held);
                });
            }
            HirExprKind::Move(inner)
            | HirExprKind::Never(inner)
            | HirExprKind::Then { value: inner, .. } => self.keep_in_value(inner, held),
            HirExprKind::Struct(values) => {
                for value in values {
                    self.keep_in_value(value, held);
                }
            }
            HirExprKind::Variant {
                payload: Some(payload),
                ..
            } => self.keep_in_value(payload, held),
            HirExprKind::Format(format) => {
                for hole in &mut format.holes {
                    self.keep_in_value(&mut hole.value, held);
                }
            }
            HirExprKind::Call { callee, args, rest } => {
                let outs = || std::iter::once(ty).chain(rest.iter().copied());
                if !outs().any(|out| self.may_hold(out)) {
                    return;
                }
                let is_tracked = outs().all(|out| self.borrows(out) || !self.may_hold(out));
                let from = if is_tracked {
                    self.count_handed_back(callee, args)
                } else {
                    args.len()
                };
                self.untracked_if(!is_tracked, held, |pass, held| {
                    for arg in args.iter_mut().take(from) {
                        if pass.may_hold(arg.ty) {
                            pass.keep_in_value(arg, held);
                        }
                    }
                });
            }
            HirExprKind::If { then, els, .. } => {
                self.keep_in_value(then, held);
                self.keep_in_value(els, held);
            }
            HirExprKind::Bind {
                locals,
                value,
                body,
                ..
            } => {
                self.keep_in_value(body, held);
                if locals.iter().any(|local| held.locals.contains(local)) {
                    self.keep_in_value(value, held);
                }
            }
            HirExprKind::Match {
                scrutinee,
                arms,
                els,
            } => {
                let mut takes_part = false;
                for arm in arms {
                    self.keep_in_value(&mut arm.value, held);
                    let capture = arm.capture.as_ref();
                    takes_part |= capture.is_some_and(|local| held.locals.contains(local));
                }
                self.keep_in_value(els, held);
                if takes_part {
                    self.keep_in_place(scrutinee, held);
                }
            }
            _ => {}
        }
    }

    /// The temporary that `place` is, or lies in, lasts, and so does what that
    /// points into.
    fn keep_in_place(&self, place: &mut HirExpr, held: &mut Held) {
        match &mut place.kind {
            HirExprKind::Local(local) => {
                held.locals.insert(*local);
            }
            HirExprKind::Global(_) => {}
            HirExprKind::Deref(reference) => self.keep_in_value(reference, held),
            HirExprKind::Field { base, .. }
            | HirExprKind::Assumed {
                base: Some(base), ..
            } => {
                if base.ty.is_ref {
                    self.keep_in_value(base, held);
                } else {
                    self.keep_in_place(base, held);
                }
            }
            _ => {
                if held.is_tracked || !self.c.is_scoped(place.ty.id) {
                    place.lasts = place.lasts.saturating_add(1);
                }
                if self.may_hold(place.ty) {
                    self.keep_in_value(place, held);
                }
            }
        }
    }

    /// How many of `args`, from the first, are what [`Pass::handed_back`] picks
    /// from: the receiver alone, or all.
    fn count_handed_back(&self, callee: &HirCallee, args: &[HirExpr]) -> usize {
        match (callee, args) {
            (HirCallee::Func(key), [receiver, ..])
                if self.c.hands_back_self(key.def) && self.borrows(receiver.ty) =>
            {
                1
            }
            _ => args.len(),
        }
    }

    /// Runs `walk`, past what the errors follow when `is_lost`.
    fn untracked_if(&self, is_lost: bool, held: &mut Held, walk: impl FnOnce(&Self, &mut Held)) {
        let before = held.is_tracked;
        held.is_tracked = before && !is_lost;
        walk(self, held);
        held.is_tracked = before;
    }
}
