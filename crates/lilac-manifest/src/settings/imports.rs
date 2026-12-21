//! `[imports]`: the system libraries a native link imports from, each with
//! the namespaces whose `extern`s it provides (`"kernel32.dll" =
//! ["Os.Windows"]`). A library's manifest names its own; the build writes
//! a stub for each from the `extern`s still in use (an import library per
//! DLL, a `.tbd` per dylib), so nothing lists them by hand.

use lilac_error::{codes, Diagnostic};
use lilac_module::is_identifier;
use lilac_span::Span;
use lilac_toml::{Entry as TomlEntry, ValueKind};

use super::{Reader, Spanned};

/// What kind of system library an `[imports]` key names, read from its
/// extension: the targets it is linked on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImportKind {
    /// A Windows DLL (`kernel32.dll`): an import library.
    Dll,
    /// An Apple dylib, by its install name
    /// (`/usr/lib/libSystem.B.dylib`): a `.tbd` text stub.
    Dylib,
}

impl ImportKind {
    /// The kind `library` names, by its extension; `None` for any other.
    #[must_use]
    pub fn of(library: &str) -> Option<Self> {
        let path = std::path::Path::new(library);
        let stem = path.file_stem().is_some_and(|stem| !stem.is_empty());
        match path.extension().and_then(|ext| ext.to_str()) {
            Some(ext) if stem && ext.eq_ignore_ascii_case("dll") => Some(Self::Dll),
            Some(ext) if stem && ext.eq_ignore_ascii_case("dylib") => Some(Self::Dylib),
            _ => None,
        }
    }
}

/// One `[imports]` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    /// The system library: a DLL's file name or a dylib's install name.
    pub library: String,
    /// Its kind.
    pub kind: ImportKind,
    /// The key as written.
    pub library_span: Span,
    /// The namespaces whose `extern`s it provides, dotted and relative to
    /// the manifest's code (a library's mount name, or a project's root
    /// namespace); `"."` is that code's own namespace. Only `extern`s
    /// declared directly in one count.
    pub namespaces: Vec<Spanned<String>>,
}

impl Reader<'_> {
    /// One `[imports]` entry.
    pub(super) fn import(&mut self, entry: &TomlEntry) {
        let library = &entry.key;
        let setting = format!("imports.\"{library}\"");
        let Some(kind) = ImportKind::of(library) else {
            self.diags.emit(
                Diagnostic::error(
                    codes::E076,
                    format!("`{library}` is not a system library Lilac links"),
                )
                .label(entry.key_span, true, "")
                .note("a native link imports from a Windows DLL (`kernel32.dll`) or an Apple dylib, by its install name (`/usr/lib/libSystem.B.dylib`)"),
            );
            return;
        };
        let ValueKind::Array(items) = &entry.value.kind else {
            self.wrong_type(&setting, "an array of namespaces", &entry.value);
            return;
        };
        let mut namespaces = Vec::with_capacity(items.len());
        for item in items {
            let ValueKind::String(text) = &item.kind else {
                self.wrong_type(&setting, "an array of namespaces", item);
                return;
            };
            if text != "." && (text.is_empty() || !text.split('.').all(is_identifier)) {
                self.diags.emit(
                    Diagnostic::error(codes::E076, format!("`{text}` is not a namespace"))
                        .label(item.span, true, "")
                        .note("a namespace is names joined by `.`, such as \"Os.Windows\", relative to this file's code; \".\" is the code's own"),
                );
                return;
            }
            if namespaces
                .iter()
                .any(|namespace: &Spanned<String>| namespace.value == *text)
            {
                self.diags.emit(
                    Diagnostic::error(codes::E076, format!("namespace `{text}` is listed twice"))
                        .label(item.span, true, ""),
                );
                return;
            }
            let taken = self.manifest.imports.iter().find(|import| {
                import.kind == kind
                    && import
                        .namespaces
                        .iter()
                        .any(|namespace| namespace.value == *text)
            });
            if let Some(other) = taken {
                self.diags.emit(
                    Diagnostic::error(
                        codes::E076,
                        format!(
                            "namespace `{text}` is in `{}` and `{library}`",
                            other.library
                        ),
                    )
                    .label(item.span, true, "")
                    .label(other.library_span, false, "first here")
                    .note("each `extern` comes from one library on a target; split the namespace, one per library"),
                );
                return;
            }
            namespaces.push(Spanned {
                value: text.clone(),
                span: item.span,
            });
        }
        self.manifest.imports.push(Import {
            library: library.clone(),
            kind,
            library_span: entry.key_span,
            namespaces,
        });
    }
}
