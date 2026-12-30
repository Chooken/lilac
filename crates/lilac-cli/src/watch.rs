//! `lilac build --watch` (`docs/roadmap-done.md` 22.4): builds, waits until
//! something the build read changes, and builds again. The compiler stays open,
//! so a file that did not change is not parsed again.
//!
//! It looks for changes by listing the folders it read, a few times a second:
//! the standard library has no way to be told of one.
//!
//! An editor that starts it asks for [`Until::InputEnds`]: the system closes the
//! input when the editor ends, however it ends, so no compiler is left behind.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use lilac_driver::LastCompile;
use lilac_module::{is_lilac_file, ParsedFiles, MANIFEST_FILE};
use lilac_span::hash::Fingerprint;

use crate::build;
use crate::progress::Reporter;
use crate::unchanged::{matters, of_metadata, size_and_age, Look, Seen};

pub const WATCH_FLAG: &str = "--watch";

/// The value of [`WATCH_FLAG`] for [`Until::InputEnds`].
const INPUT_ENDS: &str = "until-input-ends";

/// When a watch stops.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Until {
    /// Someone stops it, in a terminal.
    Stopped,
    /// Its standard input ends. For the program that started it, it says on
    /// standard output how each build went.
    InputEnds,
}

impl Until {
    /// What `arg` asks for, when it is the watch's flag.
    pub fn of_flag(arg: &str) -> Option<Result<Self, String>> {
        let rest = arg.strip_prefix(WATCH_FLAG)?;
        if rest.is_empty() {
            return Some(Ok(Self::Stopped));
        }

        let value = rest.strip_prefix('=')?;
        if value == INPUT_ENDS {
            return Some(Ok(Self::InputEnds));
        }
        Some(Err(format!(
            "{WATCH_FLAG} takes no value, or `{INPUT_ENDS}`, not `{value}`"
        )))
    }
}

/// How long it waits, at least, between two looks.
const SHORTEST_WAIT: Duration = Duration::from_millis(50);

/// A look takes at most one part in this many of its thread's time.
const SHARE_OF_TIME: u32 = 10;

/// How long nothing may change before a change counts as finished: an editor
/// may empty a file before it writes it.
const SETTLING: Duration = Duration::from_millis(10);

/// What a build leaves for the next one of the same watch.
#[derive(Default)]
pub struct Watch {
    pub parsed: ParsedFiles,
    /// What the last compile knew.
    pub last: Option<LastCompile>,
    /// What the last build read, whether or not it worked.
    pub seen: Vec<Seen>,
    /// Where builds are put, which is no change.
    pub build_dir: PathBuf,
    pub reporter: Option<Reporter>,
}

impl Watch {
    /// A build of `input` begins. Its manifest is watched before it is read,
    /// so that one with a mistake can be mended.
    pub fn start(&mut self, input: &str, reporter: Reporter) {
        self.reporter = Some(reporter);
        let manifest = Path::new(input).join(MANIFEST_FILE);
        let manifest = Seen::now(Look::Contents, manifest, &self.build_dir);
        self.seen = vec![manifest];
    }

    /// The build read `seen`, and puts what it makes in `build_dir`.
    pub fn note(&mut self, build_dir: &Path, seen: Vec<Seen>) {
        self.build_dir = build_dir.to_path_buf();
        self.seen.extend(seen);
    }
}

/// Builds what `args` name, now and after each change. It returns only when
/// there is nothing to watch.
pub fn watch(args: &[String], until: Until) -> ExitCode {
    if until == Until::InputEnds {
        std::thread::spawn(stop_when_input_ends);
    }

    let mut watch = Watch::default();
    loop {
        watch.seen.clear();
        let built = build::build(args, build::Purpose::Use, Some(&mut watch));
        if watch.seen.is_empty() {
            return built.err().unwrap_or(ExitCode::SUCCESS);
        }
        if until == Until::InputEnds {
            say_how_it_went(built.is_ok());
        }

        let places = Places::of(&watch.seen, &watch.build_dir);
        let before = places.glance();
        if let Some(reporter) = &watch.reporter {
            reporter.status("Watching", "for changes (Ctrl+C stops)");
        }
        drop(built);

        // One may have come while it built.
        let is_same = |seen: &Seen| seen.is_same(&watch.build_dir);
        if watch.seen.iter().all(is_same) {
            places.wait(before);
        }
    }
}

/// Ends the process, in the middle of a build too, once nobody holds the other
/// end of its input. What it is given until then means nothing.
fn stop_when_input_ends() {
    let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
    std::process::exit(0);
}

/// The one line a build leaves on standard output. Whoever read it may be gone,
/// which is no mistake.
fn say_how_it_went(is_built: bool) {
    let line = if is_built {
        "build finished"
    } else {
        "build failed"
    };
    let mut output = std::io::stdout().lock();
    let _ = writeln!(output, "{line}").and_then(|()| output.flush());
}

/// Where a change shows.
struct Places<'a> {
    folders: BTreeSet<&'a Path>,
    /// The files that are in none of the folders.
    files: BTreeSet<&'a Path>,
    build_dir: &'a Path,
}

impl<'a> Places<'a> {
    fn of(seen: &'a [Seen], build_dir: &'a Path) -> Self {
        let looked = |look: Look| {
            let seen = seen.iter().filter(move |seen| seen.look == look);
            seen.map(|seen| seen.path.as_path())
        };
        let folders: BTreeSet<&Path> = looked(Look::Entries).collect();

        let is_listed = |path: &&Path| {
            let folder = path.parent();
            is_lilac_file(path) && folder.is_some_and(|folder| folders.contains(folder))
        };
        let files = looked(Look::Contents).chain(looked(Look::Age));
        let files = files.filter(|path| !is_listed(path)).collect();
        Self {
            folders,
            files,
            build_dir,
        }
    }

    /// The names, sizes and ages of everything there, as a number.
    fn glance(&self) -> u128 {
        let mut found = Vec::new();
        for folder in &self.folders {
            // Listing gives a file's size and age on Windows, for nothing.
            let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
            for entry in entries {
                let path = entry.path();
                if path == self.build_dir || !matters(&path) {
                    continue;
                }
                let is_link = entry.file_type().is_ok_and(|kind| kind.is_symlink());
                let age = if !is_lilac_file(&path) {
                    None
                } else if is_link {
                    size_and_age(&path)
                } else {
                    entry.metadata().ok().as_ref().and_then(of_metadata)
                };
                found.push((path, age));
            }
        }
        let files = self.files.iter();
        found.extend(files.map(|file| (file.to_path_buf(), size_and_age(file))));
        found.sort();

        let mut whole = Fingerprint::default();
        for (path, age) in found {
            whole.add(path.to_string_lossy().as_bytes());
            whole.add(format!("{age:?}").as_bytes());
        }
        whole.finish()
    }

    /// Returns once a look differs from `before` and no longer changes.
    fn wait(&self, before: u128) {
        let mut wait = SHORTEST_WAIT;
        let mut now = before;
        while now == before {
            std::thread::sleep(wait);
            let started = Instant::now();
            now = self.glance();
            wait = SHORTEST_WAIT.max(started.elapsed() * SHARE_OF_TIME);
        }

        loop {
            std::thread::sleep(SETTLING);
            let next = self.glance();
            if next == now {
                return;
            }
            now = next;
        }
    }
}
