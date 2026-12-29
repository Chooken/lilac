//! `build.notes`: finding the files it names, and the hook they call.

use std::sync::Arc;

use lilac_error::{closest, codes, Diagnostic};
use lilac_hir::NOTE_HOOK;
use lilac_module::Project;
use lilac_resolve::Resolved;
use lilac_span::hash::HashMap;
use lilac_span::{FileId, SourceFile};

use crate::{Keep, Session};

impl Session {
    /// The files of `project` whose functions call `@note`. One that isn't there is
    /// `E076`. An editor's compile runs nothing, so it has none.
    pub(crate) fn noted_files(&mut self, project: &Project) -> HashMap<FileId, Arc<SourceFile>> {
        let mut noted = HashMap::default();
        if self.config.notes.is_empty() || self.config.keep_analysis == Keep::Partial {
            return noted;
        }

        let sources: Vec<(FileId, Arc<SourceFile>)> = project
            .files
            .iter()
            .filter_map(|unit| Some((unit.file, self.source_map.shared(unit.file)?)))
            .collect();
        for wanted in &self.config.notes {
            let named = |name: &str| {
                // A file given to `lilac build` is known by the path given.
                let name = name.replace('\\', "/");
                name == wanted.value || is_given(&name, &wanted.value, project)
            };
            if let Some((file, source)) = sources.iter().find(|(_, source)| named(&source.name)) {
                noted.insert(*file, Arc::clone(source));
                continue;
            }

            let message = format!("no file `{}` to note", wanted.value);
            let mut missing = Diagnostic::error(codes::E076, message);
            if !wanted.span.is_dummy() {
                missing = missing.label(wanted.span, true, "");
            }
            let known = sources.iter().map(|(_, source)| source.name.as_str());
            missing = match closest(&wanted.value, known) {
                Some(name) => missing.help(format!("did you mean `{name}`?")),
                None => missing.note(
                    "a file is named from the project's root on, such as \"Enemies/bat.lilac\", \
                     and a library's from the library's name on",
                ),
            };
            self.diags.emit(missing);
        }
        noted
    }

    /// `E033` when files are to be noted and the program has no `@note` to call.
    pub(crate) fn check_note_hooks(&mut self, resolved: &Resolved) {
        let hooks = resolved.hooks.iter().map(|&hook| resolved.def(hook));
        let hooks = hooks.filter(|hook| hook.name == NOTE_HOOK && hook.parent.is_none());
        let (made, begins): (Vec<_>, Vec<_>) =
            hooks.partition(|hook| !hook.generic_params.is_empty());
        let missing = match (begins.is_empty(), made.is_empty()) {
            (false, false) => return,
            (true, true) => "",
            (true, false) => " for what begins",
            (false, true) => " for what was made",
        };

        self.diags.emit(
            Diagnostic::error(
                codes::E033,
                format!("the program defines no `{NOTE_HOOK}`{missing}; `build.notes` needs one"),
            )
            .note(
                "`@note: function (file: @byte_buffer, line: @bit_native, column: @bit_native) \
                 nothing` is called as a function or a statement begins",
            )
            .note(
                "`@note[T]: function (file: @byte_buffer, line: @bit_native, column: @bit_native, \
                 made: readonly T) nothing` is called with what a statement made",
            )
            .help("define them, or mount the library that shows what a program does"),
        );
    }
}

/// Whether `name` is the one file of `project` that isn't in a folder of it, given
/// by a path that ends in `wanted`.
fn is_given(name: &str, wanted: &str, project: &Project) -> bool {
    let root = project.namespaces.iter().find(|ns| ns.path.is_empty());
    root.is_some_and(|root| root.files.len() == 1)
        && name
            .strip_suffix(wanted)
            .is_some_and(|before| before.ends_with('/'))
}
