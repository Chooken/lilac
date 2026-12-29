//! `build.notes`: the files whose functions say what they do as they run.

use lilac_error::{codes, Diagnostic};
use lilac_span::Span;
use lilac_toml::{Value, ValueKind};

use super::{Reader, Spanned};

/// `build.notes`, or `--notes=`: files from the project's root on, a mounted
/// library's from its name on, with `/` between folders.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotedFiles {
    /// The files. A flag's have no place.
    pub files: Vec<Spanned<String>>,
    /// The manifest's text, which their spans are in.
    pub source: String,
}

impl NotedFiles {
    /// Those of the flags `--notes=`, where an empty one names none. `None` without
    /// a flag.
    #[must_use]
    pub fn from_flags(flags: &[String]) -> Option<Self> {
        let files = flags.iter().filter(|file| !file.is_empty());
        let files = files.map(|file| Spanned {
            value: tidy(file),
            span: Span::dummy(),
        });
        (!flags.is_empty()).then(|| Self {
            files: files.collect(),
            source: String::new(),
        })
    }
}

/// `file` as the compiler names it.
fn tidy(file: &str) -> String {
    let file = file.replace('\\', "/");
    file.strip_prefix("./").unwrap_or(&file).to_owned()
}

impl Reader<'_> {
    /// Every mistake is reported, and the setting holds the rest.
    pub(super) fn noted_files(&mut self, setting: &str, value: &Value) -> Option<NotedFiles> {
        const WANT: &str = "an array of files";
        let ValueKind::Array(items) = &value.kind else {
            self.wrong_type(setting, WANT, value);
            return None;
        };

        let mut files: Vec<Spanned<String>> = Vec::with_capacity(items.len());
        for item in items {
            let ValueKind::String(file) = &item.kind else {
                self.wrong_type(setting, WANT, item);
                continue;
            };
            let file = Spanned {
                value: tidy(file),
                span: item.span,
            };
            if files.iter().any(|earlier| earlier.value == file.value) {
                let message = format!("`{}` is listed twice", file.value);
                let twice = Diagnostic::error(codes::E076, message);
                self.diags.emit(twice.label(item.span, true, ""));
            } else {
                files.push(file);
            }
        }
        (!files.is_empty()).then(|| NotedFiles {
            files,
            source: self.text.to_owned(),
        })
    }
}
