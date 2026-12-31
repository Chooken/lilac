//! Compiling again from what the last compile knew (`docs/roadmap.md` 22.5),
//! when an edit left every declaration as it was: only the functions of the
//! edited files are checked. When that does not work out, whatever the
//! reason, the program is compiled as a whole.

use std::sync::Arc;

use lilac_error::{Diags, ErrorGuaranteed};
use lilac_hir::HirProgram;
use lilac_ir::LirModule;
use lilac_module::outline::{declares_the_same, embeds_the_same, function_blocks};
use lilac_module::{FileUnit, Origin, Project, Using};
use lilac_resolve::{Decisions, DefId, Resolved};
use lilac_span::hash::HashSet;
use lilac_span::{FileId, SourceFile, SourceMap};
use lilac_ty::Types;
use lilac_typeck::{is_used_in_blocks, Checked, Options, Retained};

use crate::builtin::{self, Facts};
use crate::{LirStage, Session, Stage, StageEvent};

/// The constant that says which libraries the program was built with, by their
/// text: it is another one after any edit in a library.
const FINGERPRINT: &str = "@builtin.Build.fingerprint";

/// What a compile that found nothing to report knew.
pub struct LastCompile {
    asked: String,
    declared: Declared,
    decisions: Decisions,
    types: Types,
    hir: HirProgram,
    retained: Retained,
    /// Whether another fingerprint changes nothing but the functions that
    /// read it.
    fingerprint_is_plain: bool,
}

impl std::fmt::Debug for LastCompile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LastCompile").finish_non_exhaustive()
    }
}

/// The files of a program.
pub(crate) struct Declared {
    /// Each namespace's path, where it comes from, and its files.
    namespaces: Vec<(String, Origin, Vec<usize>)>,
    usings: Vec<Using>,
    files: Vec<(FileUnit, Arc<SourceFile>)>,
}

impl Declared {
    pub(crate) fn of(project: Project, sources: &SourceMap) -> Self {
        let namespaces = project.namespaces.into_iter();
        let namespaces = namespaces.map(|ns| (ns.path, ns.origin, ns.files));
        let files = project.files.into_iter();
        let files = files.filter_map(|unit| {
            let source = sources.shared(unit.file)?;
            Some((unit, source))
        });
        Self {
            namespaces: namespaces.collect(),
            usings: project.usings,
            files: files.collect(),
        }
    }

    /// The files of `now` with other blocks, when it declares what this does.
    /// A fingerprint may differ if `any_fingerprint`, and a `///` comment unless
    /// the program `reads_docs`.
    fn edited(
        &self,
        now: &Self,
        any_fingerprint: bool,
        reads_docs: bool,
    ) -> Option<HashSet<FileId>> {
        let is_alike = self.namespaces == now.namespaces
            && self.usings == now.usings
            && self.files.len() == now.files.len();
        if !is_alike {
            return None;
        }

        let mut edited = HashSet::default();
        for ((old, old_source), (new, new_source)) in self.files.iter().zip(&now.files) {
            if old.file != new.file || old.path != new.path || !embeds_the_same(old, new) {
                return None;
            }
            if Arc::ptr_eq(old_source, new_source) || old_source.src == new_source.src {
                continue;
            }

            let is_builtin = old_source.name == builtin::BUILTIN_FILE;
            let is_same = if is_builtin {
                any_fingerprint && is_same_but_fingerprint(&old_source.src, &new_source.src)
            } else {
                declares_the_same((old, old_source), (new, new_source), reads_docs)
            };
            if !is_same {
                return None;
            }
            edited.insert(new.file);
        }
        Some(edited)
    }

    /// Whether only functions' blocks use the constant `def`, among `uses`.
    fn is_used_in_blocks(
        &self,
        def: DefId,
        uses: &[lilac_hir::NameSite],
        retained: &Retained,
    ) -> bool {
        is_used_in_blocks(def, uses, retained, &|file| {
            let (unit, _) = self.files.iter().find(|(unit, _)| unit.file == file)?;
            function_blocks(unit)
        })
    }
}

fn is_same_but_fingerprint(old: &str, new: &str) -> bool {
    let others = |text: &str| {
        let lines = text
            .lines()
            .filter(|line| !line.starts_with("fingerprint:"));
        lines.map(str::to_owned).collect::<Vec<_>>()
    };
    others(old) == others(new)
}

impl Session {
    /// What decides how a program is checked, its text aside.
    fn asked(&self, facts: Facts) -> String {
        let facts = Facts {
            fingerprint: 0,
            ..facts
        };
        let config = &self.config;
        format!(
            "{facts:?} {} {} {} {:?} {:?} {:?} {:?}",
            config.require_entry,
            config.library,
            config.check_unused,
            config.notes,
            config.libraries,
            config.test,
            self.output.libraries.test
        )
    }

    /// Keeps what a compile knew for the next one, when that was asked for and
    /// it found nothing to report. Gives back what is not kept. `was_plain` is
    /// [`LastCompile::fingerprint_is_plain`] of the functions not checked now.
    pub(crate) fn keep_compile(
        &mut self,
        facts: Facts,
        declared: Declared,
        resolved: &Resolved,
        types: Types,
        mut checked: Checked,
        was_plain: bool,
    ) -> Option<(Types, Checked)> {
        let is_kept = self.diags.diagnostics().is_empty();
        let retained = checked.retained.take().filter(|_| is_kept);
        let Some(retained) = retained else {
            return Some((types, checked));
        };

        let fingerprint = resolved.lookup_path(FINGERPRINT).filter(|_| was_plain);
        let fingerprint_is_plain = fingerprint
            .is_some_and(|def| declared.is_used_in_blocks(def, &checked.hir.uses, &retained));
        self.last = Some(LastCompile {
            asked: self.asked(facts),
            decisions: resolved.decisions(),
            declared,
            types,
            hir: checked.hir,
            retained,
            fingerprint_is_plain,
        });
        None
    }

    /// Compiles `project` from what the last compile knew. `None` when it has to
    /// be compiled as a whole.
    pub(crate) fn compile_again(
        &mut self,
        project: &Project,
        facts: Facts,
        options: Options,
        on_stage: &mut dyn FnMut(LirStage, &LirModule),
    ) -> Option<Result<LirModule, ErrorGuaranteed>> {
        const DONE: StageEvent = StageEvent::End { count: None };
        let last = self.last.as_ref()?;
        if self.config.check_arms
            || self.config.testing
            || !self.diags.diagnostics().is_empty()
            || last.asked != self.asked(facts)
        {
            return None;
        }
        let declared = Declared::of(project.clone(), &self.source_map);
        let reads_docs = last.retained.reads_docs();
        let edited = last
            .declared
            .edited(&declared, last.fingerprint_is_plain, reads_docs)?;
        // Until here it stays, for the build after one with a mistake.
        let last = self.last.take()?;

        self.report(Stage::Resolve, StageEvent::Begin);
        let mut diags = Diags::new();
        let resolved = lilac_resolve::resolve_as(project, &last.decisions, &mut diags);
        self.report(Stage::Resolve, DONE);
        if !diags.diagnostics().is_empty() {
            return None;
        }

        self.report(Stage::Check, StageEvent::Begin);
        let mut types = last.types;
        let known = (last.hir, last.retained);
        let checked = lilac_typeck::recheck(&resolved, &mut types, options, known, &edited);
        let checked = match checked {
            Ok(checked) => checked,
            Err(known) => {
                // The program with the mistake mended starts from here again.
                self.last = known.map(|known| LastCompile {
                    types,
                    hir: known.0,
                    retained: known.1,
                    ..last
                });
                return None;
            }
        };
        let result = self.lower_checked(&checked, &resolved, &types, on_stage);
        if self.cancelled() {
            return Some(result);
        }
        if result.is_err() || !self.diags.diagnostics().is_empty() {
            self.diags = Diags::new();
            return None;
        }

        let was_plain = last.fingerprint_is_plain;
        let unkept = self.keep_compile(facts, declared, &resolved, types, checked, was_plain);
        self.output.passes = Some((resolved, unkept));
        Some(result)
    }
}
