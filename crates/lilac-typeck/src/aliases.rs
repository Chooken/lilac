//! Type aliases: `Name: alias Type` is another name for `Type`, the same
//! `TypeId`. An alias is resolved once, in its own file's scope, and
//! memoized; every use is then the type itself, so hooks, layouts and
//! symbols never see the alias. Only [`Types::display`] does
//! ([`Types::add_alias`]).
//!
//! [`Types::display`]: lilac_ty::Types::display
//! [`Types::add_alias`]: lilac_ty::Types::add_alias

use lilac_ast::TypeShape;
use lilac_error::{codes, Diagnostic};
use lilac_resolve::{DefId, DefKind, Origin, Visibility};
use lilac_span::hash::HashSet;
use lilac_span::Span;
use lilac_ty::TypeRef;

use crate::Checker;

/// Where an alias's resolution stands.
#[derive(Clone, Copy, Debug)]
pub(crate) enum AliasState {
    /// Being resolved: meeting it again is a cycle (`E074`).
    Active,
    /// Resolved; [`TypeRef::ERROR`] when it failed (already reported).
    Done(TypeRef),
}

impl Checker<'_> {
    /// Resolves every alias up front, outside any instance, so an error in
    /// one is reported plainly at the alias (never folded into the `E042`
    /// of the generic that first named it) and every alias is known to
    /// [`lilac_ty::Types::display`] before the first diagnostic. `@builtin`
    /// declares none.
    /// One over a type in `late` waits for the hooks its array length needs
    /// ([`Checker::computed_length_types`]).
    pub(crate) fn resolve_aliases(&mut self, late: &HashSet<String>) {
        for id in self.res.ids() {
            let def = self.res.def(id);
            if matches!(def.kind, DefKind::Alias(_)) && !late.contains(&def.name) {
                let span = self.res.def(id).name_span;
                let _ = self.alias_type(id, span);
            }
        }
    }

    /// The type that the alias `def` stands for where no arguments are given, as in
    /// `Name.function()`. `E044` for a generic one.
    pub(crate) fn plain_alias_type(&mut self, def: DefId, name: &str, span: Span) -> TypeRef {
        if !self.res.def(def).generic_params.is_empty() {
            self.arity_error(span, name, Some(def), 0);
            return TypeRef::ERROR;
        }
        self.alias_type(def, span)
    }

    /// `E093`: what the declaration `what` says is worked out once, for all arguments.
    pub(crate) fn worked_out_value(&mut self, span: Span, what: &str) {
        self.diags.emit(
            Diagnostic::error(
                codes::E093,
                format!("{what} cannot work out a value from a generic parameter"),
            )
            .label(span, true, "only a parameter's name can stand here")
            .help("take the result as a generic parameter of its own"),
        );
    }

    /// The type the alias `def` names, with its own generic parameters in it, named at `span`. A cycle is `E074`
    /// at the use that closes it.
    pub(crate) fn alias_type(&mut self, def: DefId, span: Span) -> TypeRef {
        match self.decls.aliases.get(&def) {
            Some(AliasState::Done(ty)) => return *ty,
            Some(AliasState::Active) => {
                self.alias_cycle(def, span);
                return TypeRef::ERROR;
            }
            None => {}
        }
        let DefKind::Alias(syntax) = &self.res.def(def).kind else {
            lilac_error::bug!(span, "`{}` is not an alias", self.res.def(def).name);
        };
        let syntax = syntax.clone();
        self.decls.aliases.insert(def, AliasState::Active);
        self.decls.alias_stack.push(def);
        // A generic one is resolved once too, and each use puts its arguments in.
        let env = self.env_of(def, Vec::new(), None);
        let open = self.lengths.open.take();
        // An alias's target is the one place a bare function type may be
        // written: each use then writes `ref Name`.
        let resolved = self.with_env(env, |c| match &syntax.shape {
            TypeShape::Function(func) if !syntax.is_ref => TypeRef::value(c.resolve_function(func)),
            TypeShape::Named { name, args } => c.resolve_named(&syntax, name, args, true),
            _ => c.resolve_syntax(&syntax),
        });
        self.decls.alias_stack.pop();
        let open = std::mem::replace(&mut self.lengths.open, open);
        let resolved = if let Some(span) = open {
            self.worked_out_value(span, "an alias");
            TypeRef::ERROR
        } else {
            resolved
        };
        // A cycle through this alias already failed it.
        let ty = match self.decls.aliases.get(&def) {
            Some(AliasState::Done(failed)) => *failed,
            _ => resolved,
        };
        self.decls.aliases.insert(def, AliasState::Done(ty));
        // What a generic one names has no other name that is always right.
        let is_generic = !self.res.def(def).generic_params.is_empty();
        if !ty.is_error() && !is_generic && !self.is_inside_a_library(def) {
            let name = self.res.qualified_name(def);
            self.types.add_alias(def, &name, ty.id);
        }
        ty
    }

    /// Whether `def` is `private` in a mounted library: the program cannot
    /// name it, so its types are not shown by it.
    fn is_inside_a_library(&self, def: DefId) -> bool {
        let def = self.res.def(def);
        def.vis == Visibility::Private && self.res.origin(def.ns) == Origin::Library
    }

    /// `E074`: resolving `def` needs `def`. Every alias on the loop fails
    /// with it, so it is reported once.
    fn alias_cycle(&mut self, def: DefId, span: Span) {
        let start = self
            .decls
            .alias_stack
            .iter()
            .position(|alias| *alias == def)
            .unwrap_or(0);
        let chain: Vec<DefId> = self.decls.alias_stack[start..].to_vec();
        for alias in &chain {
            self.decls
                .aliases
                .insert(*alias, AliasState::Done(TypeRef::ERROR));
        }
        let name = self.res.def(def).name.clone();
        let mut diagnostic =
            Diagnostic::error(codes::E074, format!("alias `{name}` refers to itself")).label(
                span,
                true,
                format!("`{name}` is needed to know what `{name}` names"),
            );
        if chain.len() > 1 {
            let mut names: Vec<String> = chain
                .iter()
                .map(|alias| format!("`{}`", self.res.def(*alias).name))
                .collect();
            names.push(format!("`{name}`"));
            diagnostic = diagnostic
                .label(self.res.def(def).name_span, false, "declared here")
                .note(format!(
                    "the aliases name each other: {}",
                    names.join(" → ")
                ));
        }
        self.diags.emit(diagnostic);
    }
}
