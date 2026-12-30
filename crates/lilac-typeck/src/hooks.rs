//! The concrete hook table: each hook's overloads, found by the type of one of
//! their parameters. `Standard` alone gives `==` or `@format` hundreds, and
//! every operator, conversion, hole and drop asks for one, so none of
//! them walks the whole list.

use lilac_hir::FuncKey;
use lilac_span::hash::HashMap;

use lilac_ty::TypeId;

use crate::accesses::ACCESS_HOOKS;
use crate::Hook;

/// Every hook of the program, by name.
#[derive(Clone, Default)]
pub(crate) struct Hooks {
    by_name: HashMap<String, Overloads>,
}

/// The hooks that run where a value drops, is copied or is replaced.
pub(crate) const RAII_HOOKS: [&str; 3] = ["@on_drop", "@on_copy", "@on_override"];

/// Whether the hook `name` runs with no call to see: where a value drops, is
/// copied or replaced, or is reached through an access.
pub(crate) fn is_raii_hook(name: &str) -> bool {
    RAII_HOOKS.contains(&name) || ACCESS_HOOKS.contains(&name)
}

/// The overloads of one hook, in the order they were added.
#[derive(Clone, Default)]
struct Overloads {
    all: Vec<Hook>,
    /// Those whose parameter at a position has a type, taken by value or by
    /// reference.
    taking: HashMap<(usize, TypeId), Vec<usize>>,
}

impl Hooks {
    /// The overloads of hook `name` (empty when none exist).
    pub(crate) fn all(&self, name: &str) -> &[Hook] {
        self.by_name
            .get(name)
            .map_or(&[], |overloads| &overloads.all)
    }

    /// The overloads of hook `name` whose parameter `at` is a `ty`, by value or
    /// by reference.
    pub(crate) fn taking(&self, name: &str, at: usize, ty: TypeId) -> impl Iterator<Item = &Hook> {
        self.by_name.get(name).into_iter().flat_map(move |hooks| {
            let found = hooks.taking.get(&(at, ty));
            found.into_iter().flatten().map(|index| &hooks.all[*index])
        })
    }

    /// Every hook with its name, in no order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Hook)> {
        self.by_name
            .iter()
            .flat_map(|(name, hooks)| hooks.all.iter().map(move |hook| (name.as_str(), hook)))
    }

    pub(crate) fn add(&mut self, name: String, hook: Hook) {
        let overloads = self.by_name.entry(name).or_default();
        let index = overloads.all.len();
        for (at, param) in hook.sig.params.iter().enumerate() {
            overloads
                .taking
                .entry((at, param.id))
                .or_default()
                .push(index);
        }
        overloads.all.push(hook);
    }

    /// Takes the overload `key` of hook `name` out again.
    pub(crate) fn remove(&mut self, name: &str, key: &FuncKey) {
        let Some(overloads) = self.by_name.remove(name) else {
            return;
        };
        for hook in overloads.all.into_iter().filter(|hook| hook.key != *key) {
            self.add(name.to_owned(), hook);
        }
    }
}
