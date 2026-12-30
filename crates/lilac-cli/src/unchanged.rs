//! Skipping a build whose program is as the last one left it
//! (`docs/roadmap-done.md` 22.3). A build writes down everything it read, in
//! `<name>.built` beside its objects: each source and folder, with what was in it,
//! what the linker was given, and the program it made. When all of that and
//! what was asked for are the same, there is nothing to do.
//!
//! The libraries the linker finds by itself, such as `kernel32.lib`, count as
//! the system's, and are taken as unchanged.

use std::io;
use std::path::{Path, PathBuf};

use lilac_driver::{Entry, Os, Session};
use lilac_manifest::{Emit, Settings};
use lilac_module::{is_identifier, is_lilac_file, Fs, ParsedFiles, MANIFEST_FILE};
use lilac_span::hash::{fingerprint, Fingerprint};

use crate::build::write_file;
use crate::kept::{number, seal, unseal};
use crate::std_fs::StdFs;

/// The variables a build reads, the linker's own among them.
const VARIABLES: [&str; 4] = [
    crate::link::SYSROOT_VAR,
    "LILAC_CODEGEN_PARTS",
    "LIB",
    "LIBPATH",
];

/// How a build looked at a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// It read the file's contents.
    Contents,
    /// It listed the folder.
    Entries,
    /// It followed the path's links.
    Target,
    /// Another program read the file: its size and age say whether it is the
    /// same, since a library may be large.
    Age,
}

impl Look {
    const ALL: [(Self, &'static str); 4] = [
        (Self::Contents, "contents"),
        (Self::Entries, "entries"),
        (Self::Target, "target"),
        (Self::Age, "age"),
    ];

    fn name(self) -> &'static str {
        let named = Self::ALL.iter().find(|(look, _)| *look == self);
        named.map_or("", |(_, name)| name)
    }

    /// What is at `path` now, looked at this way; `None` for nothing.
    /// `build_dir` is what builds add to a folder themselves.
    fn at(self, path: &Path, build_dir: &Path) -> Option<u128> {
        match self {
            Self::Contents => std::fs::read(path).ok().map(|bytes| fingerprint(&bytes)),
            Self::Entries => {
                let entries = StdFs.list_dir(path).ok()?;
                Some(of_entries(entries, build_dir))
            }
            Self::Target => StdFs.canonicalize(path).ok().map(|path| of_path(&path)),
            Self::Age => {
                let (size, changed) = size_and_age(path)?;
                let mut whole = Fingerprint::default();
                whole.add(&size.to_le_bytes());
                whole.add(&changed.to_le_bytes());
                Some(whole.finish())
            }
        }
    }
}

/// The size of the file at `path`, and when it last changed.
pub fn size_and_age(path: &Path) -> Option<(u64, u128)> {
    of_metadata(&std::fs::metadata(path).ok()?)
}

/// The size `file` gives, and when it last changed.
pub fn of_metadata(file: &std::fs::Metadata) -> Option<(u64, u128)> {
    let changed = file.modified().ok()?;
    let changed = changed.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some((file.len(), changed.as_nanos()))
}

/// Whether a folder's entry at `path` can say what a build loads: a source
/// file, a folder of them, or a manifest. An editor's own files cannot.
pub fn matters(path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str());
    is_lilac_file(path) || name.is_some_and(|name| is_identifier(name) || name == MANIFEST_FILE)
}

fn of_path(path: &Path) -> u128 {
    fingerprint(path.to_string_lossy().as_bytes())
}

fn of_entries(mut entries: Vec<PathBuf>, build_dir: &Path) -> u128 {
    entries.retain(|entry| entry != build_dir && matters(entry));
    entries.sort();
    let mut whole = Fingerprint::default();
    for entry in entries {
        whole.add(entry.to_string_lossy().as_bytes());
    }
    whole.finish()
}

/// One thing a build saw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub look: Look,
    pub path: PathBuf,
    /// What was there; `None` for nothing.
    found: Option<u128>,
}

impl Seen {
    /// What `look` finds at `path` now.
    pub fn now(look: Look, path: PathBuf, build_dir: &Path) -> Self {
        let found = look.at(&path, build_dir);
        Self { look, path, found }
    }

    /// Whether what was there still is.
    pub fn is_same(&self, build_dir: &Path) -> bool {
        self.look.at(&self.path, build_dir) == self.found
    }
}

/// The real filesystem, noting all that is read through it.
pub struct WatchedFs<'a> {
    build_dir: &'a Path,
    /// What the files of the builds before this one parsed to.
    parsed: Option<&'a mut ParsedFiles>,
    seen: Vec<Seen>,
}

impl<'a> WatchedFs<'a> {
    pub fn new(build_dir: &'a Path, parsed: Option<&'a mut ParsedFiles>) -> Self {
        Self {
            build_dir,
            parsed,
            seen: Vec::new(),
        }
    }

    /// All that was read.
    pub fn into_seen(self) -> Vec<Seen> {
        self.seen
    }

    fn note(&mut self, look: Look, path: &Path, found: Option<u128>) {
        // The first build makes this folder, and no source is in it.
        if path != self.build_dir {
            let path = path.to_path_buf();
            self.seen.push(Seen { look, path, found });
        }
    }
}

impl Fs for WatchedFs<'_> {
    fn read(&mut self, path: &Path) -> io::Result<String> {
        let text = StdFs.read(path);
        let found = match &text {
            Ok(text) => Some(fingerprint(text.as_bytes())),
            // It may be there and be no text.
            Err(_) => Look::Contents.at(path, self.build_dir),
        };
        self.note(Look::Contents, path, found);
        text
    }

    fn read_bytes(&mut self, path: &Path) -> io::Result<Vec<u8>> {
        let bytes = StdFs.read_bytes(path);
        let found = bytes.as_ref().ok().map(|bytes| fingerprint(bytes));
        self.note(Look::Contents, path, found);
        bytes
    }

    fn list_dir(&mut self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        let entries = StdFs.list_dir(dir);
        let found = entries.as_ref().ok();
        let found = found.map(|entries| of_entries(entries.clone(), self.build_dir));
        self.note(Look::Entries, dir, found);
        entries
    }

    fn canonicalize(&mut self, path: &Path) -> io::Result<PathBuf> {
        let target = StdFs.canonicalize(path);
        let found = target.as_ref().ok().map(|target| of_path(target));
        self.note(Look::Target, path, found);
        target
    }

    fn parsed(&mut self) -> Option<&mut ParsedFiles> {
        self.parsed.as_deref_mut()
    }
}

/// Whether the settings have the linker search folders, or take arguments from a
/// file: nobody here knows then which files it reads.
pub fn searches(settings: &Settings) -> bool {
    settings.link_args.iter().any(|arg| {
        let arg = arg.to_ascii_lowercase();
        arg == "-l"
            || arg.starts_with("-l") && arg.contains(['/', '\\', '.', ':'])
            || arg.starts_with('@')
            || arg.contains("libpath")
    })
}

/// What a build is asked for.
pub struct Request<'a> {
    pub session: &'a Session,
    pub settings: &'a Settings,
    pub emit: Emit,
    /// The file or folder to compile.
    pub input: &'a Path,
    pub build_dir: &'a Path,
    /// The first object file.
    pub object: &'a Path,
    /// What the build makes.
    pub product: &'a Path,
    /// The folder the linker runs in, when it is not this one.
    pub link_dir: Option<&'a Path>,
}

impl Request<'_> {
    /// Whether a build of this can be skipped. One another program finishes
    /// (a C compiler, Xcode) reads files nobody here sees, as does a linker
    /// given folders to search.
    fn can_skip(&self) -> bool {
        let config = &self.session.config;
        let by_c_compiler = config.entry == Entry::CMain && self.emit != Emit::Library;
        let is_linked = self.emit != Emit::Object && config.target.os != Os::Ios;
        is_linked && !by_c_compiler && !searches(self.settings) && !config.testing
    }

    /// Everything asked for, as a number.
    fn key(&self) -> u128 {
        let config = &self.session.config;
        let mut whole = Fingerprint::default();
        let mut add = |text: &str| whole.add(text.as_bytes());
        add(&crate::kept::compiler());
        add(&format!("{:?}", std::env::current_dir().ok()));
        add(&format!("{:?} {:?}", self.settings, self.emit));
        for path in [self.input, self.product] {
            add(&path.to_string_lossy());
        }
        add(&format!(
            "{:?} {:?} {:?} {:?} {:?} {:?} {}",
            config.target,
            config.cpu,
            config.optimize,
            config.entry,
            config.overflow_checks,
            config.nan_checks,
            config.frame_pointers
        ));
        add(&format!(
            "{} {} {} {} {}",
            config.is_profiled,
            config.stack_traces,
            config.debug_info,
            config.check_unused,
            config.verify_ir
        ));
        for name in VARIABLES {
            add(&format!("{:?}", std::env::var_os(name)));
        }
        whole.finish()
    }

    /// The record beside the object files.
    fn record_path(&self) -> PathBuf {
        self.object.with_extension("built")
    }

    /// Whether the last build was asked for this, and everything it read and
    /// made is as it left it.
    pub fn is_done(&self) -> bool {
        if !self.can_skip() {
            return false;
        }
        let text = std::fs::read_to_string(self.record_path()).unwrap_or_default();
        let Some(seen) = parse(&text, self.key()) else {
            return false;
        };
        seen.iter().all(|seen| seen.is_same(self.build_dir))
    }

    /// The files the settings give the linker.
    pub fn link_inputs(&self) -> Vec<Seen> {
        let link_dir = self.link_dir.unwrap_or(Path::new("."));
        let args = self.settings.link_args.iter();
        let args = args.map(|arg| link_dir.join(arg));
        let given = [
            &self.settings.link_script,
            &self.settings.natvis,
            &self.settings.lldb,
        ];
        let given = given.into_iter().flatten().cloned();
        let files = args.chain(given);
        files
            .map(|file| Seen::now(Look::Age, file, self.build_dir))
            .collect()
    }

    /// Writes down what a build that worked read (`seen`, and the linker's
    /// `files`), and what it made. A record that cannot be written only costs
    /// the next build its time.
    pub fn note_done(&self, mut seen: Vec<Seen>, files: &[PathBuf]) {
        if !self.can_skip() {
            return;
        }
        let files = files.iter().map(|file| (Look::Age, file.clone()));
        let made = [
            (Look::Contents, self.product.to_path_buf()),
            (Look::Contents, self.product.with_extension("pdb")),
        ];
        for (look, path) in files.chain(made) {
            seen.push(Seen::now(look, path, self.build_dir));
        }

        let text = record(&seen, self.key());
        let _ = write_file(&self.record_path(), text.as_bytes());
    }
}

/// The record of a build asked for as `key`, which `seen` says what it read and
/// made: a line for each thing.
fn record(seen: &[Seen], key: u128) -> String {
    let mut text = format!("{key:x}\n");
    for Seen { look, path, found } in seen {
        let found = found.map_or_else(|| "-".to_owned(), |found| format!("{found:x}"));
        let line = format!("{} {found} {}\n", look.name(), path.display());
        text.push_str(&line);
    }
    seal(&text)
}

/// What the record `text` says, when it is whole and of a build asked for as
/// `key`.
fn parse(text: &str, key: u128) -> Option<Vec<Seen>> {
    let mut lines = unseal(text)?.lines();
    if number(lines.next()?)? != key {
        return None;
    }

    let seen = lines.map(|line| {
        let (look, rest) = line.split_once(' ')?;
        let (found, path) = rest.split_once(' ')?;
        let (look, _) = Look::ALL.iter().find(|(_, name)| *name == look)?;
        let found = match found {
            "-" => None,
            found => Some(number(found)?),
        };
        Some(Seen {
            look: *look,
            path: PathBuf::from(path),
            found,
        })
    });
    seen.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reads_back() {
        let seen = |look, path: &str, found| Seen {
            look,
            path: PathBuf::from(path),
            found,
        };
        let all = vec![
            seen(Look::Contents, "C:\\my game\\main.lilac", Some(7)),
            seen(Look::Entries, "src", Some(0)),
            seen(Look::Target, "src", None),
            seen(Look::Age, "SDL3.lib", Some(u128::MAX)),
        ];
        let text = record(&all, 5);
        assert_eq!(parse(&text, 5), Some(all));
        assert_eq!(parse(&text, 6), None, "asked for something else");
        assert_eq!(parse(&text[..text.len() - 9], 5), None, "cut short");
    }

    /// A folder's build folder is no part of what is in it, nor is what no
    /// build loads.
    #[test]
    fn a_folder_is_its_other_entries() {
        let build = Path::new("game/build");
        let of = |names: &[&str]| {
            let entries = names.iter().map(|name| Path::new("game").join(name));
            of_entries(entries.collect(), build)
        };
        assert_eq!(of(&["a.lilac", "a.lilac~", ".a.swp"]), of(&["a.lilac"]));
        assert_ne!(of(&["lilac.toml"]), of(&[]));
        assert_eq!(of(&["a", "b", "build"]), of(&["b", "a"]));
        assert_ne!(of(&["a", "b"]), of(&["a", "c"]));
    }
}
