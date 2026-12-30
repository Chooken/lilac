//! `E031` and `E078` in the project's functions that nothing calls yet, for the
//! commands that check code rather than build a program
//! ([`Config::check_arms`](crate::Config::check_arms)).
//!
//! Each function of the project that nothing names is taken as called. One that
//! something names is not: its caller is, or that is code this build leaves out,
//! such as an arm for another system, and then the function may be for that system.

use lilac_error::ErrorGuaranteed;
use lilac_hir::FuncKey;
use lilac_ir::{LirModule, Uncalled};
use lilac_resolve::{DefId, Resolved};
use lilac_span::hash::{HashMap, HashSet};

use crate::Session;

impl Session {
    /// What in `lir`, not pruned yet, only functions of the project that nothing
    /// calls reach. None for a library alone, whose users decide what it is built
    /// for, nor when nobody said the target: a file alone is checked for a machine
    /// with no system.
    pub(crate) fn uncalled_failures(
        &self,
        lir: &LirModule,
        lowered: &lilac_lower::Lowered,
        checked: &lilac_typeck::Checked,
        resolved: &Resolved,
    ) -> Vec<Uncalled> {
        let has_root = self.config.require_entry || !lowered.roots.is_empty();
        // Tests always run on some system.
        let has_target = self.config.has_chosen_target || self.config.testing;
        if !self.config.check_arms || !has_root || !has_target {
            return Vec::new();
        }

        let tests: HashSet<DefId> = resolved.tests.iter().map(|test| test.def).collect();
        let is_uncalled = |key: &FuncKey| {
            key.args.is_empty()
                && self.is_own_file(resolved.def(key.def).file)
                && (tests.contains(&key.def)
                    || !checked.is_named(resolved, key.def)
                        && !self.is_in_dead_arm(resolved, &resolved.def(key.def).name))
        };
        let keys: HashMap<&str, &FuncKey> = lowered
            .symbols
            .iter()
            .map(|(key, symbol)| (symbol.as_str(), key))
            .collect();
        let is_start = |symbol: &str| keys.get(symbol).is_some_and(|key| is_uncalled(key));
        let mut found =
            lilac_ir::uncalled_failures(lir, &lowered.names, &lowered.field_calls, is_start);

        let is_test = |symbol: &String| {
            let key = keys.get(symbol.as_str());
            key.is_some_and(|key| tests.contains(&key.def))
        };
        for failure in &mut found {
            // One is enough: the calls above list the others.
            let plain = failure.starts.iter().find(|start| !is_test(start));
            let Some(start) = plain.or(failure.starts.first()) else {
                continue;
            };
            let name = lowered.names.get(start).unwrap_or(start);
            let place = keys.get(start.as_str()).and_then(|key| {
                let declared = resolved.def(key.def).name_span;
                self.source_map.location(declared)
            });
            let place = place.map_or_else(String::new, |place| format!(" ({place})"));
            let note = if plain.is_none() {
                format!("only tests reach this, such as `{name}`{place}: `lilac test` builds them")
            } else {
                format!(
                    "nothing calls `{name}`{place} yet, but every call of it would be this error"
                )
            };
            failure.diagnostic.notes.push(note);
        }
        found
    }

    /// Reports what cannot be compiled: in the pruned `lir`, and what `uncalled`
    /// has beside that.
    pub(crate) fn check_failures(
        &mut self,
        lir: &LirModule,
        lowered: &lilac_lower::Lowered,
        uncalled: Vec<Uncalled>,
    ) -> Result<(), ErrorGuaranteed> {
        let live = lilac_ir::check_live_compile_errors(
            lir,
            &lowered.names,
            &lowered.field_calls,
            &mut self.diags,
        )
        .and_then(|()| lilac_ir::check_live_wide_floats(lir, &lowered.names, &mut self.diags));

        let mut result = live;
        if !uncalled.is_empty() {
            let reported: HashSet<&str> = lir.funcs.iter().map(|func| func.name.as_str()).collect();
            for failure in uncalled {
                if !reported.contains(failure.func.as_str()) {
                    result = Err(self.diags.emit(failure.diagnostic));
                }
            }
        }
        result
    }

    /// Whether an arm of the project that this build does not pick has the word
    /// `name`: what it names is only known in a build that does.
    fn is_in_dead_arm(&self, resolved: &Resolved, name: &str) -> bool {
        let is_part = |letter: char| letter.is_alphanumeric() || letter == '_';
        let dead = resolved.arms().filter(|(_, arm)| !arm.live);
        dead.filter_map(|(_, arm)| arm.span)
            .filter(|span| self.is_own_file(span.file))
            .filter_map(|span| self.source_map.span_text(span))
            .any(|text| {
                text.split(|letter| !is_part(letter))
                    .any(|word| word == name)
            })
    }
}
