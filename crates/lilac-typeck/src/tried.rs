//! What a compile leaves out when it only has to try one function ([`crate::Tried`]), or to check a few
//! ([`crate::Options::focus`]): every hook that drops or copies a type, and every global, that these
//! don't come to.

use lilac_hir::HirExpr;
use lilac_resolve::{DefId, DefKind, Origin};
use lilac_span::hash::HashSet;
use lilac_span::Span;
use lilac_ty::TypeId;

use crate::accesses::ACCESS_HOOKS;
use crate::hooks::RAII_HOOKS;
use crate::Checker;

impl Checker<'_> {
    /// Whether a type's `@on_drop`, `@on_copy` and `@on_override` are checked with it. Else
    /// they are parked until [`Self::use_glue`] finds a value of the type.
    pub(crate) fn checks_glue(&self) -> bool {
        !self.work.park_hooks && !self.options.is_partial()
    }

    /// Whether the code being checked is what says, in a try, what a value of the project's type
    /// `owner` is. It sees what is private there, and passes over references.
    pub(crate) fn reports_on(&self, owner: DefId) -> bool {
        self.options.tried.as_ref().is_some_and(|tried| {
            self.res.namespace_path(self.file_ns()) == tried.notes
                && self.res.origin(self.res.def(owner).ns) == Origin::Project
        })
    }

    /// Whether the hook `name` is one that the program's start, its end or a panic calls.
    pub(crate) fn is_entered(&self, name: &str) -> bool {
        // One that is tried is entered in one way.
        let is_other_entry = ["@test_entry", "@connect", "@disconnect"].contains(&name);
        lilac_hir::platform_hook_symbol(name).is_some()
            && !(is_other_entry && self.options.tried.is_some())
            && self.options.focus.is_none()
    }

    /// Whether `id` is one of the functions that are checked, of [`crate::Options::focus`].
    pub(crate) fn is_in_focus(&self, id: DefId) -> bool {
        let def = self.res.def(id);
        let name = def.name_span;
        let is_code = matches!(def.kind, DefKind::Func(_) | DefKind::Hook(_));
        let mut places = self.options.focus.iter().flatten();
        is_code
            && places
                .any(|place| place.file == name.file && place.lo <= name.lo && name.hi <= place.hi)
    }

    /// Checks what drops and copies the values in the bodies that were checked, and in
    /// turn what that comes to.
    pub(crate) fn use_glue(&mut self) {
        let mut seen: HashSet<TypeId> = HashSet::default();
        let mut constants = HashSet::default();
        let mut done = 0;
        loop {
            let mut found = Vec::new();
            for func in &self.out.funcs[done..] {
                found.extend(func.key.args.iter().map(|arg| arg.id));
                found.extend(func.locals.iter().map(|local| local.ty.id));
                if let Some(body) = &func.body {
                    body.walk_exprs(&mut |expr: &HirExpr| found.push(expr.ty.id));
                }
            }
            done = self.out.funcs.len();
            let globals = self.out.globals.iter();
            let globals = globals.filter_map(|(def, global)| Some((*def, global.value.as_ref()?)));
            let consts = self.out.consts.iter().map(|(def, value)| (*def, value));
            for (def, value) in globals.chain(consts) {
                if constants.insert(def) {
                    value.walk(&mut |expr: &HirExpr| found.push(expr.ty.id));
                }
            }

            let mut is_done = true;
            while let Some(ty) = found.pop() {
                if !seen.insert(ty) {
                    continue;
                }
                is_done = false;
                let parts = self.slot_types(lilac_ty::TypeRef::value(ty));
                found.extend(parts.iter().map(|part| part.id));
                for name in RAII_HOOKS.into_iter().chain(ACCESS_HOOKS) {
                    if let Some(hook) = self.raii_hook(name, ty) {
                        self.use_hook(&hook, Span::dummy());
                    }
                }
            }
            if is_done {
                return;
            }
            self.drain_queue();
        }
    }

    /// Whether `def` is a global that is only made once something names it.
    pub(crate) fn is_waiting_global(&self, def: DefId) -> bool {
        self.options.is_partial() && matches!(self.res.def(def).kind, DefKind::Global { .. })
    }
}
