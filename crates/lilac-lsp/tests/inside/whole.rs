//! A whole project, checked as the server does it.
//!
//! `LILAC_MEANING_LIBRARIES` says where its libraries are (`Name=folder;Name=folder`).

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use lilac_lsp::compile::Job;
use lilac_lsp::documents::Documents;
use lilac_lsp::index::Retained;
use lilac_lsp::manifest;
use lilac_manifest::{Overrides, Settings};
use lilac_module::ParsedFiles;

pub fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The project in `folder` once it is checked, and its settings.
pub fn check(folder: &Path) -> (Retained, Settings) {
    let bundled = repository().join("lib");
    let given = std::env::var("LILAC_MEANING_LIBRARIES").unwrap_or_default();
    let libraries = given.split(';').filter_map(|one| one.split_once('='));
    let libraries: Vec<(String, PathBuf)> = libraries
        .map(|(name, folder)| (name.to_owned(), PathBuf::from(folder)))
        .collect();
    let file = manifest::read(folder, Some(&bundled)).expect("it has a lilac.toml");
    let overrides = Overrides {
        libraries: libraries.clone(),
        ..Overrides::default()
    };
    let target = lilac_driver::Target::host();
    let settings = Settings::resolve(file.manifest.as_ref(), &overrides, target);
    let job = Job {
        generation: 0,
        documents: Documents::default(),
        root: settings.root.clone().or_else(|| Some(folder.to_owned())),
        settings: settings.clone(),
        setting_libraries: libraries,
        manifest: None,
        cancel: Arc::new(AtomicBool::new(false)),
        capture_lir: false,
        bundled: Some(bundled),
        keep_meaning: std::env::var_os("LILAC_MEANING_OFF").is_none(),
        parsed: ParsedFiles::default(),
        copy_hints: false,
        sends_hints: true,
        planted: None,
    };
    let start = Instant::now();
    let compiled = job.run().expect("nobody cancels it");
    println!("checked in {:.2} s", start.elapsed().as_secs_f64());
    (compiled.project.expect("a project"), settings)
}
