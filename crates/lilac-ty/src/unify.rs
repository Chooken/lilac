//! Finding a generic call's arguments: matching a declared type with the
//! type an argument has.

use lilac_span::hash::HashSet;

use crate::{Length, TypeId, TypeKind, TypeRef, Types};

impl Types {
    /// Matches `template`, a type a generic declaration writes, with
    /// `found`, the type it was given: wherever one has a parameter and the
    /// other a type at the same place, `known` (by parameter index) takes
    /// that type, unless it holds one already. No conversion is tried, and
    /// parts that do not match are passed over, as are references: what a
    /// slot is given is checked against its type once the arguments are
    /// known.
    ///
    /// Returns the first parameter `found` gives another type than `known`
    /// holds, with that type.
    pub fn unify(
        &self,
        template: TypeId,
        found: TypeId,
        known: &mut [Option<TypeRef>],
    ) -> Option<(usize, TypeRef)> {
        self.unify_in(template, found, known, &mut HashSet::default())
    }

    /// [`Types::unify`], with `done` the pairs already matched, so a type
    /// named many times is walked once.
    fn unify_in(
        &self,
        template: TypeId,
        found: TypeId,
        known: &mut [Option<TypeRef>],
        done: &mut HashSet<(TypeId, TypeId)>,
    ) -> Option<(usize, TypeRef)> {
        if !self.contains_param(template) || !done.insert((template, found)) {
            return None;
        }
        match (self.kind(template), self.kind(found)) {
            // Never a generic argument by value.
            (
                TypeKind::Param { .. },
                TypeKind::Unknown | TypeKind::Func { .. } | TypeKind::Error,
            ) => None,
            (TypeKind::Param { index, .. }, _) => {
                let index = *index as usize;
                let slot = known.get_mut(index)?;
                let answer = *slot.get_or_insert(TypeRef::value(found));
                (answer.id != found).then_some((index, TypeRef::value(found)))
            }
            (
                TypeKind::Instance { base, args },
                TypeKind::Instance {
                    base: found_base,
                    args: found_args,
                },
            ) if base == found_base => self.unify_slots(args, found_args, known, done),
            (TypeKind::Array { elem, .. }, TypeKind::Array { elem: found, .. })
            | (TypeKind::Vector { elem, .. }, TypeKind::Vector { elem: found, .. })
            | (TypeKind::FormatArgs { writer: elem }, TypeKind::FormatArgs { writer: found }) => {
                self.unify_in(*elem, *found, known, done)
            }
            (
                TypeKind::Func {
                    params, returns, ..
                },
                TypeKind::Func {
                    params: found_params,
                    returns: found_returns,
                    ..
                },
            ) => self
                .unify_slots(params, found_params, known, done)
                .or_else(|| self.unify_slots(returns, found_returns, known, done)),
            _ => None,
        }
    }

    /// [`Types::unify`] of each slot with the one at its place.
    fn unify_slots(
        &self,
        templates: &[TypeRef],
        found: &[TypeRef],
        known: &mut [Option<TypeRef>],
        done: &mut HashSet<(TypeId, TypeId)>,
    ) -> Option<(usize, TypeRef)> {
        let slots = templates.iter().zip(found);
        // Every slot is matched, so one that disagrees hides no answer.
        slots.fold(None, |first, (template, found)| {
            let conflict = self.unify_in(template.id, found.id, known, done);
            first.or(conflict)
        })
    }

    /// The generic parameters `template` mentions, by index.
    #[must_use]
    pub fn params_of(&self, template: TypeId) -> HashSet<usize> {
        let mut params = HashSet::default();
        let mut seen = HashSet::default();
        let mut waiting = vec![template];
        while let Some(id) = waiting.pop() {
            if !self.contains_param(id) || !seen.insert(id) {
                continue;
            }
            match self.kind(id) {
                TypeKind::Param { index, .. } => {
                    params.insert(*index as usize);
                }
                TypeKind::Instance { args, .. } => waiting.extend(args.iter().map(|arg| arg.id)),
                TypeKind::Array { elem, len } => {
                    waiting.push(*elem);
                    if let Length::Param(param) = len {
                        waiting.push(*param);
                    }
                }
                TypeKind::Vector { elem, .. } => waiting.push(*elem),
                TypeKind::FormatArgs { writer } => waiting.push(*writer),
                TypeKind::Func {
                    params,
                    returns,
                    failures,
                    ..
                } => {
                    let slots = params.iter().chain(returns);
                    waiting.extend(slots.chain(failures.iter().flatten()).map(|slot| slot.id));
                }
                _ => {}
            }
        }
        params
    }
}

#[cfg(test)]
mod tests {
    use lilac_resolve::DefId;

    use super::*;
    use crate::Builtin;

    #[test]
    fn parameters_take_the_types_at_their_places() {
        let mut types = Types::new();
        let (bit8, bit32) = (Builtin::Bit8.value(), Builtin::Bit32.value());
        let first = TypeRef::value(types.intern_param(DefId(0), 0, "K"));
        let second = TypeRef::value(types.intern_param(DefId(0), 1, "V"));
        let inner = TypeRef::value(types.intern_instance(DefId(1), vec![second]));
        let template = types.intern_instance(DefId(2), vec![first, inner, first]);
        let given = TypeRef::value(types.intern_instance(DefId(1), vec![bit32]));
        let found = types.intern_instance(DefId(2), vec![bit8, given, bit8]);

        let mut known = vec![None, None];
        assert_eq!(types.unify(template, found, &mut known), None);
        assert_eq!(known, [Some(bit8), Some(bit32)]);
        assert_eq!(types.params_of(template).len(), 2);

        // The last place gives `K` another type; `V` is still found.
        let found = types.intern_instance(DefId(2), vec![bit8, given, bit32]);
        let mut known = vec![None, None];
        assert_eq!(types.unify(template, found, &mut known), Some((0, bit32)));
        assert_eq!(known, [Some(bit8), Some(bit32)]);

        // Another type's instance, and what no argument can be, say nothing.
        let mut known = vec![None, None];
        let other = types.intern_instance(DefId(3), vec![bit8]);
        assert_eq!(types.unify(template, other, &mut known), None);
        let unknown = Builtin::Unknown.id();
        assert_eq!(types.unify(first.id, unknown, &mut known), None);
        assert_eq!(known, [None, None]);
    }

    #[test]
    fn a_function_types_slots_are_matched() {
        let mut types = Types::new();
        let (bit8, bit32) = (Builtin::Bit8.value(), Builtin::Bit32.value());
        let input = TypeRef::value(types.intern_param(DefId(0), 0, "T"));
        let output = TypeRef::value(types.intern_param(DefId(0), 1, "U"));
        let template = types.intern_func(vec![input], vec![output]);
        let found = types.intern_func(vec![bit8], vec![bit32]);
        let mut known = vec![None, None];
        assert_eq!(types.unify(template, found, &mut known), None);
        assert_eq!(known, [Some(bit8), Some(bit32)]);
    }
}
