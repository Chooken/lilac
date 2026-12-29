//! The workspace's `lilac.toml`, read as the CLI reads it
//! ([`lilac_manifest::Manifest::read`]), with its diagnostics converted
//! for publishing on the file.

use std::path::{Path, PathBuf};

use lilac_error::Diags;
use lilac_manifest::{Manifest, LIB_DIR_VAR, MANIFEST_FILE};
use lilac_span::hash::HashMap;
use lilac_span::SourceMap;
use lsp_types::{Diagnostic as LspDiagnostic, Url};

use crate::convert::to_lsp_diagnostic;
use crate::fs::OverlayFs;

/// A workspace's `lilac.toml` as read from disk.
#[derive(Clone, Debug)]
pub struct ManifestFile {
    /// The manifest, `None` when it is not TOML Lilac reads (`E075`). A
    /// setting with an error (`E076`) is left out of it.
    pub manifest: Option<Manifest>,
    /// The file.
    pub uri: Url,
    /// Its diagnostics, to publish on [`ManifestFile::uri`].
    pub diagnostics: Vec<LspDiagnostic>,
}

/// The nearest folder above `file` with a project's `lilac.toml`: a
/// library's (`Manifest::is_library`, such as `Standard`'s `[imports]`)
/// is passed over, since its files are compiled with what mounts it.
#[must_use]
pub fn enclosing(file: &Path, bundled: Option<&Path>) -> Option<PathBuf> {
    file.ancestors()
        .skip(1)
        .filter(|dir| dir.join(MANIFEST_FILE).is_file())
        .find(|dir| {
            !read(dir, bundled)
                .and_then(|file| file.manifest)
                .is_some_and(|manifest| manifest.is_library())
        })
        .map(Path::to_path_buf)
}

/// Where this program finds `{ bundled = true }` libraries by itself, as `lilac`
/// does. A program that isn't installed with Lilac says where they are.
#[must_use]
pub fn bundled_dir() -> Option<PathBuf> {
    lilac_manifest::bundled_dir(
        std::env::var_os(LIB_DIR_VAR).map(PathBuf::from),
        std::env::current_exe()
            .ok()
            .as_deref()
            .and_then(Path::parent),
    )
}

/// Reads `workspace/lilac.toml`, whose `{ bundled = true }` libraries are in
/// `bundled`; `None` when there is none.
#[must_use]
pub fn read(workspace: &Path, bundled: Option<&Path>) -> Option<ManifestFile> {
    let overlay = HashMap::default();
    let mut fs = OverlayFs { overlay: &overlay };
    let mut sources = SourceMap::new();
    let mut diags = Diags::new();
    let read = Manifest::read(workspace, bundled, &mut fs, &mut sources, &mut diags)?;
    let uri = Url::from_file_path(workspace.join(MANIFEST_FILE)).ok()?;
    // The manifest is the only file in `sources`.
    let uri_of = |_| Some(uri.clone());
    let diagnostics = diags
        .diagnostics()
        .iter()
        .filter_map(|diagnostic| to_lsp_diagnostic(diagnostic, &sources, &uri_of))
        .collect();
    Some(ManifestFile {
        manifest: read.ok(),
        uri,
        diagnostics,
    })
}

#[cfg(test)]
mod tests {
    use super::enclosing;

    /// A library's manifest inside a project is passed over: its files
    /// belong to the project that mounts it.
    #[test]
    fn a_library_manifest_is_not_a_project() {
        let dir = std::env::temp_dir().join(format!("lilac-enclosing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let library = dir.join("Lib");
        std::fs::create_dir_all(&library).expect("creates the folders");
        std::fs::write(dir.join("lilac.toml"), "[libraries]\nLib = \"Lib\"\n").expect("writes");
        std::fs::write(
            library.join("lilac.toml"),
            "[imports]\n\"kernel32.dll\" = [\".\"]\n",
        )
        .expect("writes");
        assert_eq!(
            enclosing(&library.join("lib.lilac"), None),
            Some(dir.clone())
        );
        std::fs::write(library.join("lilac.toml"), "[project]\nname = \"lib\"\n").expect("writes");
        assert_eq!(
            enclosing(&library.join("lib.lilac"), None),
            Some(library.clone())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
