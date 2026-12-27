//! What a backend needs to write debug information: where each source
//! file is on disk, where its lines start, and each function's name as
//! written in source. The driver builds it beside the module
//! ([`DebugSources::new`]); spans then resolve to files, lines and columns
//! with no [`lilac_span::SourceMap`].

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use lilac_span::hash::{Fingerprint, HashMap};
use lilac_span::{line_starts, SourceMap, Span};

use crate::PlaceName;

/// A variable of the program in a function: a place a debugger shows by
/// the name the source gave it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LirVariable {
    /// The place holding it.
    pub place: PlaceName,
    /// Its name in source.
    pub name: String,
    /// For a parameter, its position from 1.
    pub argument: Option<u32>,
    /// Where it is declared.
    pub span: Span,
    /// The block it lives in, when that is not the whole function.
    pub block: Option<Span>,
}

/// One variant of an either, for a debugger that shows it by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebugVariant {
    /// Its name.
    pub name: String,
    /// Its tag number.
    pub number: u64,
    /// Whether it holds a value.
    pub has_payload: bool,
}

/// The files a module's spans point into, by [`lilac_span::FileId`], and
/// its functions' source names.
#[derive(Debug, Default)]
pub struct DebugSources {
    /// By file id: the file, or `None` for one that is not on disk
    /// (`<builtin>`, a manifest's `using`s).
    files: Vec<Option<DebugFile>>,
    /// LIR symbol -> the name a debugger shows (`Holder[@bit32].make`).
    names: HashMap<String, String>,
    /// LIR symbol -> the function's variables.
    variables: HashMap<String, Vec<LirVariable>>,
    /// Layout name -> the type's name as written (`List[Int]`).
    types: HashMap<String, String>,
    /// Layout name -> the either's variants.
    variants: HashMap<String, Vec<DebugVariant>>,
}

/// One source file on disk.
#[derive(Debug)]
pub struct DebugFile {
    /// Its folder.
    pub directory: String,
    /// Its name in that folder.
    pub name: String,
    /// Its text, for columns, which count characters.
    text: String,
    /// Where each line starts ([`line_starts`]).
    line_starts: Vec<usize>,
    /// [`Self::fingerprint`], once it was asked for.
    fingerprint: OnceLock<u128>,
}

impl DebugFile {
    /// Its place and its text, as a number.
    #[must_use]
    pub fn fingerprint(&self) -> u128 {
        *self.fingerprint.get_or_init(|| {
            let mut whole = Fingerprint::default();
            for part in [&self.directory, &self.name, &self.text] {
                whole.add(part.as_bytes());
            }
            whole.finish()
        })
    }
}

/// Where a span starts: a file of [`DebugSources`], a 1-based line and a
/// 1-based column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DebugLocation {
    /// The file's index in [`DebugSources::file`].
    pub file: u32,
    /// The line.
    pub line: u32,
    /// The column, in characters.
    pub column: u32,
}

impl DebugSources {
    /// The files of `sources` that `paths` (file id to path) places on
    /// disk, and what lowering named: `names` (LIR symbol to source name),
    /// `variables` (LIR symbol to its variables) and `types` (layout name
    /// to the type as written).
    #[must_use]
    pub fn new(
        sources: &SourceMap,
        paths: &[(lilac_span::FileId, PathBuf)],
        names: HashMap<String, String>,
        variables: HashMap<String, Vec<LirVariable>>,
        types: HashMap<String, String>,
    ) -> Self {
        let mut files: Vec<Option<DebugFile>> = Vec::new();
        for (id, path) in paths {
            let Some(file) = sources.file(*id) else {
                continue;
            };
            let index = id.0 as usize;
            if files.len() <= index {
                files.resize_with(index + 1, || None);
            }
            let (directory, name) = split(path);
            files[index] = Some(DebugFile {
                directory,
                name,
                line_starts: line_starts(&file.src),
                text: file.src.clone(),
                fingerprint: OnceLock::new(),
            });
        }
        Self {
            files,
            names,
            variables,
            types,
            variants: HashMap::default(),
        }
    }

    /// The same, with each either's variants by its layout's name.
    #[must_use]
    pub fn with_variants(mut self, variants: HashMap<String, Vec<DebugVariant>>) -> Self {
        self.variants = variants;
        self
    }

    /// The variants of the either laid out as `name`.
    #[must_use]
    pub fn variants(&self, name: &str) -> Option<&[DebugVariant]> {
        self.variants.get(name).map(Vec::as_slice)
    }

    /// Places each file named by a relative path in `base` (the folder the
    /// compiler ran in), since a debugger opens them from anywhere.
    pub fn resolve_against(&mut self, base: &Path) {
        for file in self.files.iter_mut().flatten() {
            let directory = Path::new(&file.directory);
            let whole = if directory.is_absolute() {
                directory.to_path_buf()
            } else {
                base.join(directory)
            };
            file.directory = tidy(&whole).to_string_lossy().into_owned();
        }
    }

    /// The file at `index`, when it is on disk.
    #[must_use]
    pub fn file(&self, index: u32) -> Option<&DebugFile> {
        self.files.get(index as usize).and_then(Option::as_ref)
    }

    /// Where `span` starts, when it is in a file on disk.
    #[must_use]
    pub fn locate(&self, span: Span) -> Option<DebugLocation> {
        if span.is_dummy() {
            return None;
        }
        let file = self.file(span.file.0)?;
        let offset = (span.lo.0 as usize).min(file.text.len());
        let line = file
            .line_starts
            .partition_point(|&start| start <= offset)
            .max(1);
        let start = file.line_starts[line - 1].min(offset);
        let mut end = offset;
        while !file.text.is_char_boundary(end) {
            end -= 1;
        }
        let column = file
            .text
            .get(start..end)
            .map_or(0, |text| text.chars().count())
            + 1;
        Some(DebugLocation {
            file: span.file.0,
            line: u32::try_from(line).unwrap_or(u32::MAX),
            column: u32::try_from(column).unwrap_or(u32::MAX),
        })
    }

    /// The variables of the function `symbol`.
    #[must_use]
    pub fn variables(&self, symbol: &str) -> &[LirVariable] {
        self.variables.get(symbol).map_or(&[], Vec::as_slice)
    }

    /// The name a debugger shows for the layout `name`: the type as
    /// written, else the layout's name.
    #[must_use]
    pub fn type_name<'a>(&'a self, name: &'a str) -> &'a str {
        self.types.get(name).map_or(name, String::as_str)
    }

    /// The name a debugger shows for the function `symbol`: its source
    /// name, else the symbol.
    #[must_use]
    pub fn name<'a>(&'a self, symbol: &'a str) -> &'a str {
        self.names.get(symbol).map_or(symbol, String::as_str)
    }
}

/// `path` with its `.` and `..` steps taken, as written (no links are
/// followed): `a/b/../c` is `a/c`.
fn tidy(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut tidy = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !tidy.pop() {
                    tidy.push(part);
                }
            }
            other => tidy.push(other),
        }
    }
    tidy
}

/// A path's folder and file name, as debug information keeps them.
fn split(path: &Path) -> (String, String) {
    let name = path
        .file_name()
        .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy())
        .into_owned();
    let directory = path
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned())
        .unwrap_or_default();
    (directory, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_find_their_lines_and_columns() {
        let mut sources = SourceMap::new();
        let builtin = sources.add_file("<builtin>", "x\n");
        let file = sources.add_file("main.lilac", "main: function () nothing {\n    é = 1\n}\n");
        let path = Path::new("project").join("src").join("main.lilac");
        let debug = DebugSources::new(
            &sources,
            &[(file, path)],
            HashMap::default(),
            HashMap::default(),
            HashMap::default(),
        );
        let at = |lo: u32| Span::new(lo, lo, file);
        assert_eq!(
            debug.locate(at(0)),
            Some(DebugLocation {
                file: file.0,
                line: 1,
                column: 1
            })
        );
        // `=` after the two-byte `é` is the sixth character of line 2.
        let equals = "main: function () nothing {\n    é ".len();
        assert_eq!(
            debug.locate(at(u32::try_from(equals).expect("small"))),
            Some(DebugLocation {
                file: file.0,
                line: 2,
                column: 7
            })
        );
        assert_eq!(debug.locate(Span::new(0, 0, builtin)), None);
        assert_eq!(debug.locate(Span::dummy()), None);
        let found = debug.file(file.0).expect("on disk");
        assert_eq!(found.name, "main.lilac");
        assert_eq!(
            Path::new(&found.directory),
            Path::new("project").join("src")
        );
        assert_eq!(debug.name("x"), "x");
        assert_eq!(
            tidy(&Path::new("a").join("b").join("..").join(".").join("c")),
            Path::new("a").join("c")
        );
        let mut debug = debug;
        let base = std::env::temp_dir();
        debug.resolve_against(&base);
        let found = debug.file(file.0).expect("on disk");
        assert_eq!(
            Path::new(&found.directory),
            base.join("project").join("src")
        );
    }
}
