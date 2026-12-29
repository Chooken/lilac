//! What a native link imports (`[imports]`, `docs/roadmap-done.md` 6.5): each
//! mounted library's `lilac.toml` names the system libraries its
//! namespaces' `extern`s come from, and after dead-code elimination the
//! `extern`s still in use say which symbols the link needs from each. The
//! CLI writes a stub per library from that; nothing lists them by hand.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use lilac_error::Diags;
use lilac_ir::LirModule;
use lilac_manifest::{Import, ImportKind, Manifest, TestCode};
use lilac_module::renames::Rename;
use lilac_module::Fs;
use lilac_span::hash::HashMap;
use lilac_span::{FileId, SourceMap};
use lilac_target::{Os, Target};

use crate::Session;

/// One system library a native link imports from: the symbols the program
/// uses from it, by their C names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemImport {
    /// A DLL's file name, or a dylib's install name.
    pub library: String,
    /// Its kind.
    pub kind: ImportKind,
    /// The symbols, sorted.
    pub symbols: Vec<String>,
}

/// A mounted library's `lilac.toml`: what a library says.
#[derive(Clone, Debug, Default)]
pub(crate) struct LibraryManifests {
    /// Each `[imports]` entry, with the namespace prefix its namespaces are
    /// relative to (a library's mount name, `""` for the project).
    pub imports: Vec<(String, Import)>,
    /// `ios.frameworks` of each library, in mount order.
    pub frameworks: Vec<String>,
    /// `link.natvis` of each library, in mount order.
    pub natvis: Vec<PathBuf>,
    /// `link.lldb` of each library, in mount order.
    pub lldb: Vec<PathBuf>,
    /// `[test]` of each library, with its mount name.
    pub test: Vec<(String, TestCode)>,
    /// `[renamed]` of each library that has one, with its mount name.
    pub renamed: Vec<(String, Vec<Rename>)>,
    /// The manifests of those, by the file their spans are in.
    pub files: Vec<(FileId, PathBuf)>,
}

/// The kind of system library `target`'s native link imports from: a DLL
/// on Windows, a dylib on macOS. iOS links against its SDK, which has its
/// own stubs, and other systems import nothing.
#[must_use]
pub fn import_kind(target: Target) -> Option<ImportKind> {
    match target.os {
        Os::Windows => Some(ImportKind::Dll),
        Os::Macos => Some(ImportKind::Dylib),
        _ => None,
    }
}

impl Session {
    /// Reads each mounted library's `lilac.toml`, as `<Name>/lilac.toml`.
    /// A manifest that says more than a library says (`[project]`, ...)
    /// belongs to a project that is mounted as a library: it is not read.
    /// Returns whether one had an error.
    pub(crate) fn read_library_manifests(&mut self, fs: &mut dyn Fs) -> bool {
        let mut found = LibraryManifests {
            imports: self
                .config
                .imports
                .iter()
                .map(|import| (String::new(), import.clone()))
                .collect(),
            frameworks: Vec::new(),
            natvis: Vec::new(),
            lldb: Vec::new(),
            test: Vec::new(),
            renamed: Vec::new(),
            files: Vec::new(),
        };
        let mut failed = false;
        for (name, dir) in self.config.libraries.clone() {
            let file = format!("{name}/{}", lilac_manifest::MANIFEST_FILE);
            let mut scratch = (SourceMap::new(), Diags::new());
            let Some(read) =
                Manifest::read_as(&file, &dir, None, fs, &mut scratch.0, &mut scratch.1)
            else {
                continue;
            };
            if read
                .as_ref()
                .is_ok_and(|manifest| !manifest.says_only_library())
            {
                continue;
            }
            let read =
                Manifest::read_as(&file, &dir, None, fs, &mut self.source_map, &mut self.diags);
            let Some(Ok(manifest)) = read else {
                failed = true;
                continue;
            };
            failed |= scratch.1.has_errors();
            found.imports.extend(
                manifest
                    .imports
                    .into_iter()
                    .map(|import| (name.clone(), import)),
            );
            if let Some(renamed) = manifest.renamed {
                let file = renamed.entries.first().map(|entry| entry.old_span.file);
                found.files.extend(file.map(|file| (file, manifest.path)));
                found.renamed.push((name.clone(), renamed.entries));
            }
            let natvis = manifest.natvis.map(|file| dir.join(file.value));
            found.natvis.extend(natvis);
            let lldb = manifest.lldb.map(|file| dir.join(file.value));
            found.lldb.extend(lldb);
            let test = manifest.test.map(|test| (name.clone(), test));
            found.test.extend(test);
            if let Some(frameworks) = manifest.ios.frameworks {
                found.frameworks.extend(frameworks.value);
            }
        }
        self.output.libraries = found;
        failed
    }

    /// The system libraries `lir`'s live `extern`s import from on the
    /// target, each with the symbols it gives, by the namespace that
    /// declared each `extern` (lowering's `symbols`, `resolved`'s defs).
    pub(crate) fn collect_imports(
        &mut self,
        lir: &LirModule,
        symbols: &HashMap<lilac_hir::FuncKey, lilac_ir::Symbol>,
        resolved: &lilac_resolve::Resolved,
    ) {
        let Some(kind) = import_kind(self.config.target) else {
            return;
        };
        let namespaces: HashMap<&str, &str> = symbols
            .iter()
            .filter(|(key, _)| {
                resolved
                    .def(key.def)
                    .func()
                    .is_some_and(|decl| decl.is_extern)
            })
            .map(|(key, symbol)| {
                let ns = resolved.def(key.def).ns;
                (symbol.as_str(), resolved.namespace_path(ns))
            })
            .collect();
        let mut by_namespace: HashMap<String, &str> = HashMap::default();
        for (prefix, import) in &self.output.libraries.imports {
            if import.kind != kind {
                continue;
            }
            for namespace in &import.namespaces {
                let path = match (prefix.as_str(), namespace.value.as_str()) {
                    (prefix, ".") => prefix.to_owned(),
                    ("", relative) => relative.to_owned(),
                    (prefix, relative) => format!("{prefix}.{relative}"),
                };
                by_namespace.entry(path).or_insert(&import.library);
            }
        }
        let assembled: BTreeSet<&str> = lir
            .assembly
            .iter()
            .map(|assembly| assembly.symbol.as_str())
            .collect();
        let mut libraries: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
        for func in lir.funcs.iter().filter(|func| func.is_extern) {
            let symbol = func.name.as_str();
            if assembled.contains(symbol) {
                continue;
            }
            let Some(library) = namespaces
                .get(symbol)
                .and_then(|namespace| by_namespace.get(*namespace))
            else {
                continue;
            };
            libraries
                .entry(library)
                .or_default()
                .insert(symbol.to_owned());
        }
        self.output.imports = libraries
            .into_iter()
            .map(|(library, symbols)| SystemImport {
                library: library.to_owned(),
                kind,
                symbols: symbols.into_iter().collect(),
            })
            .collect();
    }

    /// The last compile's system imports: each system library its live
    /// `extern`s come from on the target, with their symbols.
    #[must_use]
    pub fn imports(&self) -> &[SystemImport] {
        &self.output.imports
    }

    /// The frameworks the mounted libraries' manifests name
    /// (`ios.frameworks`), which an iOS link adds to the project's.
    #[must_use]
    pub fn library_frameworks(&self) -> &[String] {
        &self.output.libraries.frameworks
    }

    /// The `.natvis` files the mounted libraries' manifests name
    /// (`link.natvis`), which go in a PDB with the project's.
    #[must_use]
    pub fn library_natvis(&self) -> &[PathBuf] {
        &self.output.libraries.natvis
    }

    /// The Python files the mounted libraries' manifests name (`link.lldb`),
    /// which show their types in lldb.
    #[must_use]
    pub fn library_lldb(&self) -> &[PathBuf] {
        &self.output.libraries.lldb
    }
}
