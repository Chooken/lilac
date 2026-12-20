//! What a session takes from `lilac.toml` and the flags
//! ([`Session::configure`]).

use std::io;
use std::path::{Path, PathBuf};

use lilac_driver::{Entry, OptimizeMode, Session, Target};
use lilac_error::Diags;
use lilac_manifest::{Manifest, Overrides, Settings};
use lilac_module::Fs;
use lilac_span::SourceMap;

/// A file system holding `proj/lilac.toml`; every folder exists.
struct OneFile(&'static str);

impl Fs for OneFile {
    fn read(&mut self, path: &Path) -> io::Result<String> {
        if path == Path::new("proj").join("lilac.toml") {
            Ok(self.0.to_owned())
        } else {
            Err(io::ErrorKind::NotFound.into())
        }
    }

    fn list_dir(&mut self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(vec![dir.join("lilac.toml")])
    }

    fn canonicalize(&mut self, path: &Path) -> io::Result<PathBuf> {
        Ok(path.to_path_buf())
    }
}

/// A session set up from the manifest `text`, over `flags`.
fn configured(text: &'static str, flags: &Overrides) -> Session {
    let mut diags = Diags::new();
    let mut sources = SourceMap::new();
    let manifest = Manifest::read(
        Path::new("proj"),
        None,
        &mut OneFile(text),
        &mut sources,
        &mut diags,
    )
    .expect("a manifest")
    .expect("no mistakes");
    assert!(!diags.has_errors(), "{diags:?}");
    let settings = Settings::resolve(Some(&manifest), flags, Target::host());
    let mut session = Session::new();
    session.source_map.add_file("other.lilac", "x");
    session.configure(&settings);
    session
}

const FULL: &str = "\
[build]
mode = \"release\"
target = \"x86_64-unknown-linux-gnu\"
dir = \"out\"
[libraries]
Util = \"util\"
[link]
libc = true
";

#[test]
fn a_manifest_sets_the_session_up() {
    let session = configured(FULL, &Overrides::default());
    let util = Path::new("proj").join("util");
    assert_eq!(session.config.libraries, [("Util".to_owned(), util)]);
    assert_eq!(
        session.config.target.to_triple(),
        "x86_64-unknown-linux-gnu"
    );
    assert_eq!(session.config.optimize, OptimizeMode::Release);
    assert_eq!(session.config.entry, Entry::CMain);
    assert_eq!(
        session.config.build_dir,
        Some(Path::new("proj").join("out"))
    );

    let native = Overrides {
        libc: Some(false),
        ..Overrides::default()
    };
    assert_eq!(configured(FULL, &native).config.entry, Entry::Native);
}

/// The manifest's text joins the session's source map, and the global
/// `using`s' spans move there.
#[test]
fn global_usings_move_into_the_session() {
    let text = "[project]\nusings = [\"Standard.Io as Io\"]\n";
    let session = configured(text, &Overrides::default());
    let [using] = session.config.usings.as_slice() else {
        panic!("{:?}", session.config.usings);
    };
    let (_, alias) = using.alias.as_ref().expect("alias");
    assert_eq!(session.source_map.span_text(*alias), Some("Io"));
    assert!(using
        .segments
        .iter()
        .chain([&using.span])
        .all(|span| span.file == alias.file));
}

/// With no manifest, what no flag gives stays the session's own, and the
/// loader still skips `<root>/build`, whatever `--build-dir` says.
#[test]
fn no_manifest_keeps_the_sessions_defaults() {
    let flags = Overrides {
        build_dir: Some(PathBuf::from("out")),
        ..Overrides::default()
    };
    let settings = Settings::resolve(None, &flags, Target::host());
    let mut session = Session::new();
    let before = (
        session.config.target,
        session.config.entry,
        session.config.optimize,
    );
    session.configure(&settings);
    assert_eq!(
        (
            session.config.target,
            session.config.entry,
            session.config.optimize
        ),
        before
    );
    assert!(session.config.build_dir.is_none());
}
