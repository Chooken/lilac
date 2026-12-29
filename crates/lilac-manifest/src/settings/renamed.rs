//! `[renamed."0.3"]`: what names are called since a release
//! (`"Shapes.Dot" = "Shapes.Point"`), so that a program that still says the old ones is
//! told the new (`lilac_module::renames`).

use lilac_error::{codes, Diagnostic};
use lilac_module::is_identifier;
use lilac_module::renames::Rename;
use lilac_span::Span;
use lilac_toml::{Entry as TomlEntry, ValueKind};

use super::ios::is_version;
use super::Reader;

/// The section, and the manifest's text, which its spans are in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Renamed {
    /// Its entries, in the file's order.
    pub entries: Vec<Rename>,
    /// The manifest's text.
    pub source: String,
    /// Whether the manifest is a library's, whose entries start with its own name
    /// for itself. Set by [`super::Settings::resolve`].
    pub is_library: bool,
}

impl Reader<'_> {
    /// One release's names.
    pub(super) fn renamed(&mut self, group: &TomlEntry) {
        let version = &group.key;
        if !is_version(version) {
            self.diags.emit(
                Diagnostic::error(codes::E076, format!("`{version}` is not a release"))
                    .label(group.key_span, true, "")
                    .note("names are listed by the release that renamed them: `[renamed.\"0.3\"]`, then `\"Shapes.Dot\" = \"Shapes.Point\"`"),
            );
            return;
        }
        let ValueKind::Table(names) = &group.value.kind else {
            let setting = format!("renamed.\"{version}\"");
            self.wrong_type(&setting, "a table of old names and new ones", &group.value);
            return;
        };

        for entry in &names.entries {
            let setting = format!("renamed.\"{version}\".\"{}\"", entry.key);
            let ValueKind::String(new) = &entry.value.kind else {
                self.wrong_type(&setting, "the new name, a string", &entry.value);
                continue;
            };
            let paths = [(&entry.key, entry.key_span), (new, entry.value.span)];
            if paths.iter().all(|(path, at)| self.is_path(path, *at)) {
                self.rename(Rename {
                    old: entry.key.clone(),
                    new: new.clone(),
                    version: version.clone(),
                    version_span: group.key_span,
                    old_span: entry.key_span,
                    new_span: entry.value.span,
                });
            }
        }
    }

    /// Whether `path` can be the path of a name, which is `E076` when not.
    fn is_path(&mut self, path: &str, at: Span) -> bool {
        let is_path = path.split('.').all(is_identifier);
        if !is_path {
            self.diags.emit(
                Diagnostic::error(codes::E076, format!("`{path}` is not the path of a name"))
                    .label(at, true, "")
                    .note("a path is names joined by `.`, from the library's own: \"Shapes.Point.length\"; a hook has none"),
            );
        }
        is_path
    }

    fn rename(&mut self, rename: Rename) {
        let old = &rename.old;
        if *old == rename.new {
            self.diags.emit(
                Diagnostic::error(codes::E076, format!("`{old}` is renamed to itself")).label(
                    rename.new_span,
                    true,
                    "",
                ),
            );
            return;
        }
        let renamed = self.manifest.renamed.get_or_insert_with(|| Renamed {
            entries: Vec::new(),
            source: self.text.to_owned(),
            is_library: false,
        });
        if let Some(first) = renamed.entries.iter().find(|entry| entry.old == *old) {
            self.diags.emit(
                Diagnostic::error(codes::E076, format!("`{old}` is renamed twice"))
                    .label(rename.old_span, true, "")
                    .label(first.old_span, false, "first here")
                    .note("a name has one entry: when it changes again, change that"),
            );
            return;
        }
        renamed.entries.push(rename);
    }
}
