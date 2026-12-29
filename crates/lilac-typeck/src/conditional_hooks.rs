//! Hooks in an `if` in a type (SPEC, "Hooks with a condition"): a type has one
//! only for the generic arguments its condition holds of, so a list copies
//! exactly when its elements do.
//!
//! A condition may ask about the very type it belongs to (`Tree { children:
//! List[Tree] }`: whether the list copies depends on whether a `Tree` does,
//! which depends on the list). So each is taken to hold at first, and once
//! everything laid out together is known, those that don't are taken out, again
//! and again until none is ([`Checker::decide_hooks`]). What is left holds
//! unless another part says no.

use lilac_const::{Evaluator, Value};
use lilac_error::{codes, Diagnostic};
use lilac_hir::FuncKey;
use lilac_resolve::DefId;
use lilac_span::Span;
use lilac_ty::{TypeId, TypeRef};

use crate::body::FnCx;
use crate::copying::CopyRules;
use crate::hooks::is_raii_hook;
use crate::reflect::Mark;
use crate::Checker;

impl Checker<'_> {
    /// Registers the hook `key`, of a type just laid out at `span`, whose
    /// condition is decided later. A type parameter decides nothing, so a
    /// template has every hook.
    pub(crate) fn register_conditional(&mut self, key: FuncKey, span: Span) {
        let Ok(sig) = self.park(key.clone(), span) else {
            return;
        };
        self.add_hook(&key, sig);
        self.layouts.undecided_hooks.push((key, span));
    }

    /// Decides the conditions of the types laid out, once none is half laid out
    /// and every hook is known.
    pub(crate) fn decide_hooks(&mut self) {
        let is_ready = self.layouts.decides_hooks && self.layouts.type_stack.is_empty();
        if !is_ready || self.layouts.undecided_hooks.is_empty() {
            return;
        }
        // What a condition names may be laid out only now, and joins these.
        self.layouts.decides_hooks = false;
        let mut there = Vec::new();

        loop {
            there.append(&mut self.layouts.undecided_hooks);
            let before = there.len();
            there.retain(|(key, _)| {
                let holds = self.condition_holds_for(key);
                if !holds {
                    self.remove_hook(key);
                }
                holds
            });
            if there.len() == before && self.layouts.undecided_hooks.is_empty() {
                break;
            }
        }

        self.layouts.decides_hooks = true;
        for (key, span) in there {
            if is_raii_hook(&self.res.def(key.def).name) && !self.work.park_hooks {
                let _ = self.request(key, span);
            }
        }
    }

    fn remove_hook(&mut self, key: &FuncKey) {
        let name = &self.res.def(key.def).name;
        self.decls.hooks.remove(name, key);
        // What was worked out with it there may no longer be so.
        self.layouts.copying = CopyRules::default();
    }

    /// Whether the condition of the hook `key` holds of its type's arguments.
    /// One that is wrong was reported where it is written, and counts as true.
    fn condition_holds_for(&mut self, key: &FuncKey) -> bool {
        let Some(condition) = self.res.def(key.def).condition.clone() else {
            return true;
        };
        if self.is_abstract(&key.args) {
            return true;
        }

        let outer = self.diags.hold();
        let env = self.env_of(key.def, key.args.clone(), None);
        let holds = self.with_env(env, |c| {
            let mut fcx = FnCx::new(condition.span());
            let (value, _) = c.check_condition(&mut fcx, &condition, "if");
            c.check_used(&value);
            Evaluator::new(&*c).constant(&value)
        });
        self.diags.release_outside(outer, condition.span());
        !matches!(holds, Some(Value::Int(0, _)))
    }

    /// Checks the condition of the hook `def` where it is written, over its
    /// type's parameters: `E039` unless it asks about one.
    pub(crate) fn check_hook_condition(&mut self, def: DefId) {
        let Some(condition) = self.res.def(def).condition.clone() else {
            return;
        };
        let errors = self.diags.error_count();
        let args = self.template_args(def);
        let env = self.env_of(def, args, None);
        let is_open = self.with_env(env, |c| {
            let mut fcx = FnCx::new(condition.span());
            let (value, _) = c.check_condition(&mut fcx, &condition, "if");
            c.hangs_on_argument(&value)
        });
        if is_open || self.diags.error_count() > errors {
            return;
        }

        self.diags.emit(
            Diagnostic::error(
                codes::E039,
                "a hook's condition asks about its type's generic parameters",
            )
            .label(
                condition.span(),
                true,
                "the same for every type it could be",
            )
            .help(
                "test one, as in `if @is_copyable(T) { ... }`, or declare the hook without an `if`",
            ),
        );
    }

    /// Assumes the condition of the hook `key` over its body, when that is
    /// checked for any type.
    pub(crate) fn assume_condition(&mut self, fcx: &mut FnCx, key: &FuncKey) -> Mark {
        let condition = self.res.def(key.def).condition.clone();
        let Some(condition) = condition.filter(|_| self.is_abstract(&key.args)) else {
            return self.assume(fcx, &[]);
        };
        let outer = self.diags.hold();
        let mut scratch = FnCx::new(condition.span());
        let (_, facts) = self.check_condition(&mut scratch, &condition, "if");
        self.diags.release_outside(outer, condition.span());
        self.assume(fcx, &facts.when_true)
    }

    /// The arguments of the type `id`, when an `@on_copy` it declares is not
    /// there for them.
    pub(crate) fn copy_arguments(&self, id: TypeId) -> Option<Vec<TypeRef>> {
        let (def, args) = self.type_parts(id)?;
        let mut hooks = self.res.def(def).hooks().iter();
        let copies = hooks.any(|hook| self.res.def(*hook).name == "@on_copy");
        copies.then_some(args)
    }

    fn is_abstract(&self, args: &[TypeRef]) -> bool {
        args.iter().any(|arg| self.types.contains_param(arg.id))
    }
}
