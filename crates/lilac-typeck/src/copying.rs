//! What reading and dropping a value of a type does ([`CopyRules`]): whether it
//! copies, and whether a hook runs.

use lilac_span::hash::HashMap;
use lilac_ty::{TypeId, TypeKind, TypeRef};

use crate::Checker;

/// The answers for each laid-out type, so far. The ownership pass asks them of a
/// checked program on several threads, each with answers of its own.
#[derive(Clone, Default)]
pub(crate) struct CopyRules {
    copyable: HashMap<TypeId, bool>,
    droppable: HashMap<TypeId, bool>,
    copy_hooked: HashMap<TypeId, bool>,
}

impl CopyRules {
    /// Whether reading a place of type `ty` copies it (else it moves): its
    /// own `@on_copy` copies, its own `@on_drop` moves, and otherwise it
    /// copies when every field (or payload) does. Those in `assumed` do.
    pub(crate) fn is_copyable(&mut self, c: &Checker, ty: TypeRef, assumed: &[TypeId]) -> bool {
        if ty.is_ref || assumed.contains(&ty.id) {
            return true;
        }
        // An assumption may change the answer, so none is kept under one.
        let known = self.copyable.get(&ty.id);
        if let Some(known) = known.filter(|_| assumed.is_empty()) {
            return *known;
        }

        let result = match c.types.kind(ty.id) {
            TypeKind::Object(_) | TypeKind::Instance { .. } | TypeKind::Array { .. } => {
                if c.raii_hook("@on_copy", ty.id).is_some() {
                    true
                } else if c.raii_hook("@on_drop", ty.id).is_some() {
                    false
                } else {
                    let mut slots = c.slot_types(ty).into_iter();
                    slots.all(|slot| self.is_copyable(c, slot, assumed))
                }
            }
            _ => return true,
        };
        if assumed.is_empty() && c.out.layouts.contains_key(&ty.id) {
            self.copyable.insert(ty.id, result);
        }
        result
    }

    /// What keeps a `ty` from copying: the first type with an `@on_drop` and no
    /// `@on_copy`, itself or in it. `None` when it copies.
    pub(crate) fn copy_blocker(
        &mut self,
        c: &Checker,
        ty: TypeRef,
        assumed: &[TypeId],
    ) -> Option<TypeRef> {
        if self.is_copyable(c, ty, assumed) {
            return None;
        }
        let found = self.find_blocker(c, ty, assumed, &mut Vec::new());
        found.or(Some(ty))
    }

    /// [`CopyRules::copy_blocker`], past the types `seen` on the way, which
    /// something else keeps from copying.
    fn find_blocker(
        &mut self,
        c: &Checker,
        ty: TypeRef,
        assumed: &[TypeId],
        seen: &mut Vec<TypeId>,
    ) -> Option<TypeRef> {
        if self.is_copyable(c, ty, assumed) || seen.contains(&ty.id) {
            return None;
        }
        seen.push(ty.id);

        if c.raii_hook("@on_drop", ty.id).is_some() {
            // It would copy for other arguments: one of these is in the way.
            let Some(args) = c.copy_arguments(ty.id) else {
                return Some(ty);
            };
            let mut args = args.into_iter();
            return args.find_map(|arg| self.find_blocker(c, arg, assumed, seen));
        }
        let mut slots = c.slot_types(ty).into_iter();
        slots.find_map(|slot| self.find_blocker(c, slot, assumed, seen))
    }

    /// Whether dropping a `ty` does anything: its own `@on_drop`, or a slot
    /// that needs a drop (lowering's rule).
    pub(crate) fn needs_drop(&mut self, c: &Checker, ty: TypeRef) -> bool {
        let runs_hook = |rules: &mut Self| {
            c.raii_hook("@on_drop", ty.id).is_some()
                || (c.slot_types(ty).into_iter()).any(|slot| rules.needs_drop(c, slot))
        };
        self.answer(c, ty, |rules| &mut rules.droppable, runs_hook)
    }

    /// Whether copying a `ty` runs an `@on_copy`: its own, or a slot's
    /// (lowering's rule).
    pub(crate) fn needs_copy(&mut self, c: &Checker, ty: TypeRef) -> bool {
        let runs_hook = |rules: &mut Self| {
            c.raii_hook("@on_copy", ty.id).is_some()
                || (c.slot_types(ty).into_iter()).any(|slot| rules.needs_copy(c, slot))
        };
        self.answer(c, ty, |rules| &mut rules.copy_hooked, runs_hook)
    }

    /// The answer `known` has for `ty`, else what `work_out` says: `false` for
    /// anything but a declared type or an array, which alone may run one.
    fn answer(
        &mut self,
        c: &Checker,
        ty: TypeRef,
        known: impl Fn(&mut Self) -> &mut HashMap<TypeId, bool>,
        work_out: impl FnOnce(&mut Self) -> bool,
    ) -> bool {
        let may_run_one = matches!(
            c.types.kind(ty.id),
            TypeKind::Object(_) | TypeKind::Instance { .. } | TypeKind::Array { .. }
        );
        if ty.is_ref || !may_run_one {
            return false;
        }
        if let Some(known) = known(self).get(&ty.id) {
            return *known;
        }

        let result = work_out(self);
        if c.out.layouts.contains_key(&ty.id) {
            known(self).insert(ty.id, result);
        }
        result
    }
}

impl Checker<'_> {
    /// [`CopyRules::is_copyable`].
    pub(crate) fn is_copyable(&mut self, ty: TypeRef) -> bool {
        self.with_copy_rules(|rules, c| rules.is_copyable(c, ty, &[]))
    }

    /// [`CopyRules::needs_drop`].
    pub(crate) fn needs_drop(&mut self, ty: TypeRef) -> bool {
        self.with_copy_rules(|rules, c| rules.needs_drop(c, ty))
    }

    /// [`CopyRules::needs_copy`].
    pub(crate) fn needs_copy(&mut self, ty: TypeRef) -> bool {
        self.with_copy_rules(|rules, c| rules.needs_copy(c, ty))
    }

    /// Asks the checker's own rules, which keep the answers.
    pub(crate) fn with_copy_rules<T>(&mut self, ask: impl FnOnce(&mut CopyRules, &Self) -> T) -> T {
        let mut rules = std::mem::take(&mut self.layouts.copying);
        let answer = ask(&mut rules, self);
        self.layouts.copying = rules;
        answer
    }

    /// [`Checker::is_copyable`] once the program has checked, for a message.
    pub(crate) fn copies(&self, ty: TypeRef) -> bool {
        self.layouts.copying.clone().is_copyable(self, ty, &[])
    }
}
