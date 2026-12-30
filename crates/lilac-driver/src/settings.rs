//! Sets a session up from the project's settings.

use lilac_ir::Entry;
use lilac_manifest::{Settings, MANIFEST_FILE};
use lilac_module::Using;
use lilac_span::Span;

use crate::Session;

impl Session {
    /// Takes what a compile reads from `settings`: the
    /// libraries, the global `using`s and `[test]` (the manifest's text added to
    /// the source map, so their spans are the session's), the target, the
    /// mode, the entry (from `libc`) and, with a manifest, the build
    /// folder the loader skips. A setting given by
    /// neither the flags nor a manifest leaves the session's own; without a
    /// manifest the loader skips `<root>/build`, whatever `--build-dir`
    /// says, as it always has.
    pub fn configure(&mut self, settings: &Settings) {
        self.config.libraries.clone_from(&settings.libraries);
        self.config.imports.clone_from(&settings.imports);
        self.config.test = settings.test.clone().map(|mut test| {
            let file = self.source_map.add_file(MANIFEST_FILE, &test.source);
            for name in test.repeatable.iter_mut().chain(&mut test.varying) {
                name.span.file = file;
            }
            test
        });
        self.config.notes = settings.notes.clone().map_or_else(Vec::new, |mut notes| {
            if !notes.source.is_empty() {
                let file = self.source_map.add_file(MANIFEST_FILE, &notes.source);
                for name in &mut notes.files {
                    name.span.file = file;
                }
            }
            notes.files
        });
        self.config.usings = settings.usings.as_ref().map_or_else(Vec::new, |globals| {
            let file = self.source_map.add_file(MANIFEST_FILE, &globals.source);
            let moved = |span: Span| Span::new(span.lo.0, span.hi.0, file);
            globals
                .usings
                .iter()
                .map(|using| Using {
                    path: using.path.clone(),
                    span: moved(using.span),
                    alias: using
                        .alias
                        .as_ref()
                        .map(|(name, span)| (name.clone(), moved(*span))),
                    segments: using.segments.iter().copied().map(moved).collect(),
                })
                .collect()
        });
        self.config.renamed = settings.renamed.clone().map(|mut renamed| {
            let file = self.source_map.add_file(MANIFEST_FILE, &renamed.source);
            for entry in &mut renamed.entries {
                let spans = [
                    &mut entry.version_span,
                    &mut entry.old_span,
                    &mut entry.new_span,
                ];
                for span in spans {
                    span.file = file;
                }
            }
            renamed
        });
        if let Some(target) = settings.target {
            self.config.target = target;
            self.config.has_chosen_target = true;
        }
        self.config.optimize = settings.mode;
        self.config.overflow_checks = settings.overflow_checks;
        self.config.nan_checks = settings.nan_checks;
        self.config.frame_pointers = settings.frame_pointers.unwrap_or(false);
        self.config.cpu = settings.cpu;
        if let Some(libc) = settings.libc {
            self.config.entry = if libc { Entry::CMain } else { Entry::Native };
        }
        self.config.build_dir = if settings.manifest_dir.is_some() {
            settings.build_dir.clone()
        } else {
            None
        };
    }
}
