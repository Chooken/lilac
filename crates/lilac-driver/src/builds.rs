//! Checks the arms of top-level conditionals this build does not pick
//! ([`Config::check_arms`]), so a typo in Windows-only code is found on
//! every system.
//!
//! Each such arm is checked as part of a build that picks it: this
//! architecture on each other OS, then the other modes, then the C library
//! on or off. One build checks every arm it picks, and only what the arms
//! declare and use. An arm no build picks (it tests one of the program's own
//! constants) is checked in this build with its condition turned over.
//! Nothing is lowered. Only errors inside the arms being checked are
//! reported: the rest of the program may be written for this system alone.
//! The exception is a global used across threads, which is a mistake of the
//! whole program in that build, wherever its parts are.

use std::fmt::Write as _;

use lilac_ast::ItemKind;
use lilac_error::{codes, Diagnostic, Diags, Level};
use lilac_ir::Entry;
use lilac_module::{FileUnit, Origin};
use lilac_resolve::{ArmId, Resolved};
use lilac_span::hash::HashSet;
use lilac_span::{SourceMap, Span};
use lilac_target::{Features, Os, Target};

use crate::builtin::{self, Facts};
use crate::{OptimizeMode, Session};

impl Session {
    /// The program before its conditionals are decided, when one of the
    /// user's own has to be checked as other builds.
    pub(crate) fn undecided(&self, resolved: &Resolved) -> Option<Resolved> {
        let own = |condition: &lilac_resolve::Condition| self.is_own(condition);
        (self.config.check_arms && resolved.conditions.iter().any(own)).then(|| resolved.clone())
    }

    /// Whether `condition` is in the project, or in the library being
    /// compiled on its own.
    fn is_own(&self, condition: &lilac_resolve::Condition) -> bool {
        self.is_own_file(condition.file)
    }

    /// Whether `file` is the project's, or the library's being compiled on its own.
    pub(crate) fn is_own_file(&self, file: lilac_span::FileId) -> bool {
        self.output.own_files.contains(&file)
    }

    /// The files of `project` that are the user's own.
    pub(crate) fn own_files(&self, project: &lilac_module::Project) -> HashSet<lilac_span::FileId> {
        let is_own = |namespace: &lilac_module::Namespace| {
            namespace.origin == Origin::Project
                || self.output.own_namespace.as_deref().is_some_and(|own| {
                    let rest = namespace.path.strip_prefix(own);
                    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
                })
        };
        let own = project.files.iter();
        let own = own.filter(|unit| is_own(&project.namespaces[unit.ns]));
        own.map(|unit| unit.file).collect()
    }

    /// Checks the user's arms that are not live in `built`, this build's
    /// program, starting each build from `undecided`.
    pub(crate) fn check_other_builds(
        &mut self,
        undecided: &Resolved,
        built: &Resolved,
        facts: Facts,
    ) {
        let mut check = ArmCheck {
            undecided,
            left: built
                .arms()
                .filter(|(_, arm)| {
                    !arm.live
                        && arm.span.is_some()
                        && self.is_own(&built.conditions[arm.condition.0])
                })
                .map(|(id, _)| id)
                .collect(),
            builds: vec![(facts, built.clone())],
        };
        for other in other_systems(facts) {
            self.check_build(&mut check, other, facts);
        }
        for other in other_options(facts) {
            self.check_build(&mut check, other, facts);
        }
        // An arm inside another system's arm may test a mode too.
        for at in 1..check.builds.len() {
            for other in other_options(check.builds[at].0) {
                self.check_build(&mut check, other, facts);
            }
        }
        for arm in std::mem::take(&mut check.left) {
            self.check_turned_over(&check, arm);
        }
    }

    /// Checks the arms left that `facts` picks, when it picks any. `this` is
    /// the build being compiled.
    fn check_build(&mut self, check: &mut ArmCheck<'_>, facts: Facts, this: Facts) {
        if check.left.is_empty() || self.cancelled() {
            return;
        }
        let mut resolved = check.undecided.clone();
        state(&mut resolved, facts);
        let mut diags = Diags::new();
        let mut types = lilac_ty::Types::new();
        let options = self.options_for(facts);
        lilac_typeck::decide_conditions(&mut resolved, &mut types, &mut diags, &options);
        let (picked, left): (Vec<_>, Vec<_>) = check
            .left
            .iter()
            .partition(|arm| resolved.arm_is_live(Some(**arm)));
        if picked.is_empty() || self.cancelled() {
            return;
        }
        check.left = left;
        let built = &check.builds[0].1;
        let mut errors = self.errors_in(&resolved, built, (types, diags), options, &picked);
        if errors.is_empty() && !self.cancelled() {
            // The arms may use the program's globals from a thread, or change
            // one, which only the whole program shows.
            errors = lilac_typeck::check_globals(&resolved, self.options_for(facts));
        }
        check.builds.push((facts, resolved));
        for error in errors {
            self.report_once(error.note(described(facts, this)));
        }
    }

    /// Checks `arm`, which no build picks, with its condition turned over in
    /// a build that has the code around it.
    fn check_turned_over(&mut self, check: &ArmCheck<'_>, arm: ArmId) {
        if self.cancelled() {
            return;
        }
        let parent = check.undecided.conditions[check.undecided.arm(arm).condition.0].parent;
        let (facts, _) = check
            .builds
            .iter()
            .find(|(_, resolved)| resolved.arm_is_live(parent))
            .unwrap_or(&check.builds[0]);
        let mut resolved = check.undecided.clone();
        state(&mut resolved, *facts);
        let mut diags = Diags::new();
        let mut types = lilac_ty::Types::new();
        let options = self.options_for(*facts);
        resolved.force(arm, &mut diags);
        lilac_typeck::decide_conditions(&mut resolved, &mut types, &mut diags, &options);
        let built = &check.builds[0].1;
        for error in self.errors_in(&resolved, built, (types, diags), options, &[arm]) {
            // Its condition may go with another one, whose arm declares the
            // name this one uses.
            let unresolved = [codes::E021, codes::E023].map(lilac_error::Code::id);
            let missing = unresolved.contains(&error.code)
                && primary(&error)
                    .and_then(|span| self.source_map.span_text(span))
                    .is_some_and(|name| resolved.declared_in_dead_arm(name));
            if !missing {
                self.report_once(error.note("found with this arm's condition turned over"));
            }
        }
    }

    fn options_for(&self, facts: Facts) -> lilac_typeck::Options {
        lilac_typeck::Options {
            target: facts.target,
            require_entry: false,
            check_unused: true,
            notes: lilac_span::hash::HashMap::default(),
            retain: false,
            tried: None,
            focus: None,
            meaning: false,
            cancel: self.config.cancel.clone(),
        }
    }

    /// Checks `arms` of `resolved` and returns the errors, those from deciding
    /// its conditionals (with their types) included, in the arms that are
    /// live in it and not in `built`: two arms may clash.
    fn errors_in(
        &self,
        resolved: &Resolved,
        built: &Resolved,
        (mut types, mut diags): (lilac_ty::Types, Diags),
        options: lilac_typeck::Options,
        arms: &[ArmId],
    ) -> Vec<Diagnostic> {
        lilac_typeck::check_arms(resolved, &mut types, &mut diags, options, arms);
        if self.cancelled() {
            return Vec::new();
        }
        let spans: Vec<Span> = resolved
            .arms()
            .filter(|(id, arm)| arm.live && !built.arm_is_live(Some(*id)))
            .filter_map(|(_, arm)| arm.span)
            .collect();
        let inside = |span: Span| {
            spans
                .iter()
                .any(|arm| arm.file == span.file && arm.lo.0 <= span.lo.0 && span.hi.0 <= arm.hi.0)
        };
        diags
            .diagnostics()
            .iter()
            .filter(|error| error.level == Level::Error && primary(error).is_some_and(inside))
            .cloned()
            .collect()
    }

    /// Reports `error` unless one like it was: what is wrong in every build
    /// is found by each.
    fn report_once(&mut self, error: Diagnostic) {
        let known = self
            .diags
            .diagnostics()
            .iter()
            .any(|other| other.code == error.code && primary(other) == primary(&error));
        if !known {
            self.diags.emit(error);
        }
    }
}

/// What [`Session::check_other_builds`] has left to do.
struct ArmCheck<'a> {
    undecided: &'a Resolved,
    /// The arms not checked yet, an outer one before those inside it.
    left: Vec<ArmId>,
    /// The builds used so far, this one first, with their conditionals
    /// decided.
    builds: Vec<(Facts, Resolved)>,
}

/// `facts` on every other OS: on its architecture where that runs there,
/// else on one that does.
fn other_systems(facts: Facts) -> Vec<Facts> {
    let supported = Target::supported();
    let mut builds = Vec::new();
    for os in [Os::Linux, Os::Macos, Os::Windows, Os::Ios, Os::None] {
        if os == facts.target.os {
            continue;
        }
        let on = |arch| {
            supported
                .iter()
                .find(|target| target.os == os && target.arch == arch)
        };
        let target =
            on(facts.target.arch).or_else(|| supported.iter().rfind(|target| target.os == os));
        if let Some(target) = target {
            let target = *target;
            let features = if target.arch == facts.target.arch {
                facts.features
            } else {
                Features::baseline(target.arch)
            };
            builds.push(Facts {
                target,
                features,
                ..facts
            });
        }
    }
    builds
}

/// `facts` with the checks of overflow and of NaNs the other way, then in every other mode,
/// then with the C library the other way, then
/// for a processor that can do everything and one that can do nothing more
/// than the target's baseline.
fn other_options(facts: Facts) -> Vec<Facts> {
    let modes = [
        OptimizeMode::Debug,
        OptimizeMode::Release,
        OptimizeMode::ReleaseSmall,
        OptimizeMode::ReleaseUnsafe,
    ];
    let mut builds = vec![Facts {
        overflow_checks: !facts.overflow_checks,
        ..facts
    }];
    builds.push(Facts {
        nan_checks: !facts.nan_checks,
        ..facts
    });
    builds.push(Facts {
        frame_pointers: !facts.frame_pointers,
        ..facts
    });
    builds.push(Facts {
        is_profiled: !facts.is_profiled,
        ..facts
    });
    for mode in modes {
        if mode != facts.mode {
            builds.push(Facts {
                mode,
                overflow_checks: mode.checks_overflow(),
                nan_checks: mode.checks_nan(),
                ..facts
            });
        }
    }
    let entry = match facts.entry {
        Entry::CMain => Entry::Native,
        Entry::Native => Entry::CMain,
    };
    builds.push(Facts { entry, ..facts });
    let baseline = Features::baseline(facts.target.arch);
    for features in [Features::EVERY, baseline] {
        if features != facts.features {
            builds.push(Facts { features, ..facts });
        }
    }
    builds
}

/// Gives the `@builtin` constants of `resolved` the values `facts` states.
fn state(resolved: &mut Resolved, facts: Facts) {
    for (path, source) in builtin::sources(facts) {
        // Its text is the compiler's own, so nothing is reported in it.
        let mut scratch = SourceMap::new();
        let name = builtin::BUILTIN_FILE;
        let file = FileUnit::parse(name, name, name.as_ref(), 0, path, &source, &mut scratch);
        for item in &file.program.items {
            if let ItemKind::Const { value, .. } = &item.kind {
                let name = format!("{path}.{}", item.name);
                resolved.set_constant(&name, value.clone());
            }
        }
    }
}

/// The note naming the build `facts`, by how it differs from `this` one.
fn described(facts: Facts, this: Facts) -> String {
    let mut text = String::from("when built");
    if facts.target != this.target {
        let _ = write!(text, " for `{}`", facts.target.to_triple());
    }
    if facts.mode != this.mode {
        let _ = write!(text, " in {} mode", facts.mode.title());
    }
    if facts.mode == this.mode && facts.overflow_checks != this.overflow_checks {
        text.push_str(if facts.overflow_checks {
            " with `--overflow-checks=on`"
        } else {
            " with `--overflow-checks=off`"
        });
    }
    if facts.mode == this.mode && facts.nan_checks != this.nan_checks {
        text.push_str(if facts.nan_checks {
            " with `--nan-checks=on`"
        } else {
            " with `--nan-checks=off`"
        });
    }
    if facts.frame_pointers != this.frame_pointers {
        text.push_str(if facts.frame_pointers {
            " with `--frame-pointers=on`"
        } else {
            " with `--frame-pointers=off`"
        });
    }
    if facts.is_profiled && !this.is_profiled {
        text.push_str(" by `lilac profile`");
    }
    if facts.entry != this.entry {
        text.push_str(match facts.entry {
            Entry::CMain => " with `--libc`",
            Entry::Native => " without `--libc`",
        });
    }
    text
}

fn primary(diagnostic: &Diagnostic) -> Option<Span> {
    let label = diagnostic.labels.iter().find(|label| label.primary);
    label.map(|label| label.span)
}
