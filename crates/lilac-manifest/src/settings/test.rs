//! `[test]`: what `lilac test` cannot tell from the code of a function that
//! calls the system or C, whether it answers a test the same every time. A
//! library's manifest says it of its own.

use lilac_error::{codes, Diagnostic};
use lilac_module::is_identifier;
use lilac_toml::{Entry, Value, ValueKind};

use super::{Reader, Spanned};

/// `[test]`: names in the manifest's code, dotted and relative to it (a library's
/// mount name, or a project's root namespace).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestCode {
    /// Functions that give a test the same answer every time.
    pub repeatable: Vec<Spanned<String>>,
    /// Functions and global variables that don't, though they call nothing.
    pub varying: Vec<Spanned<String>>,
    /// Environment variables, each with the functions whose answer goes by it.
    pub variables: Vec<(String, Vec<Spanned<String>>)>,
    /// The manifest's text, which the names' spans are in.
    pub source: String,
}

impl TestCode {
    /// Every name in it.
    pub fn names_mut(&mut self) -> impl Iterator<Item = &mut Spanned<String>> {
        let read = self.variables.iter_mut().flat_map(|(_, names)| names);
        self.repeatable
            .iter_mut()
            .chain(&mut self.varying)
            .chain(read)
    }
}

impl Reader<'_> {
    pub(super) fn test_setting(&mut self, key: &str, setting: &str, value: &Value) {
        if key == "variables" {
            self.variables(setting, value);
            return;
        }
        let Some(names) = self.names(setting, value) else {
            return;
        };
        if names.is_empty() {
            return;
        }
        match key {
            "repeatable" => self.test_code().repeatable = names,
            _ => self.test_code().varying = names,
        }
    }

    fn test_code(&mut self) -> &mut TestCode {
        self.manifest.test.get_or_insert_with(|| TestCode {
            source: self.text.to_owned(),
            ..TestCode::default()
        })
    }

    fn variables(&mut self, setting: &str, value: &Value) {
        let ValueKind::Table(table) = &value.kind else {
            self.wrong_type(setting, "a table of environment variables", value);
            return;
        };
        for entry in &table.entries {
            self.variable(setting, entry);
        }
    }

    /// `NAME = ["Path.of_a_function"]`.
    fn variable(&mut self, setting: &str, entry: &Entry) {
        let name = &entry.key;
        if name.is_empty() || name.contains(|c: char| c == '=' || c.is_control()) {
            let message = format!("`{name}` is not an environment variable's name");
            let diagnostic = Diagnostic::error(codes::E076, message);
            self.diags.emit(diagnostic.label(entry.key_span, true, ""));
            return;
        }
        let Some(names) = self.names(&format!("{setting}.{name}"), &entry.value) else {
            return;
        };
        if !names.is_empty() {
            self.test_code().variables.push((name.clone(), names));
        }
    }

    /// An array of names in the code. Every mistake is reported, and the setting
    /// holds the rest.
    fn names(&mut self, setting: &str, value: &Value) -> Option<Vec<Spanned<String>>> {
        let ValueKind::Array(items) = &value.kind else {
            self.wrong_type(setting, "an array of functions", value);
            return None;
        };

        let mut names: Vec<Spanned<String>> = Vec::with_capacity(items.len());
        for item in items {
            let ValueKind::String(name) = &item.kind else {
                self.wrong_type(setting, "an array of functions", item);
                continue;
            };
            let problem = if !name.split('.').all(is_identifier) {
                Some((
                    format!("`{name}` is not a function's name"),
                    "a function is named by its path from this file's code, such as \"Os.map_pages\" or \"Files.File.read\"",
                ))
            } else if names.iter().any(|earlier| earlier.value == *name) {
                Some((format!("`{name}` is listed twice"), ""))
            } else {
                None
            };
            let Some((message, note)) = problem else {
                names.push(Spanned {
                    value: name.clone(),
                    span: item.span,
                });
                continue;
            };

            let mut diagnostic = Diagnostic::error(codes::E076, message).label(item.span, true, "");
            if !note.is_empty() {
                diagnostic = diagnostic.note(note);
            }
            self.diags.emit(diagnostic);
        }
        Some(names)
    }
}
