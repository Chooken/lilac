//! Builds the programs that `sampling.rs` and `sampling_alone.rs` run, and runs them.

#![allow(dead_code)]

use crate::support;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Both take seconds; the rest is for a machine busy with other tests.
const TIME_LIMIT: Duration = Duration::from_secs(300);

/// The programs of one mode, in a folder of their own.
pub struct Built {
    pub dir: PathBuf,
}

/// How many programs were built. Two tests may build the same one at once, and the first one that is
/// done deletes its folder.
static BUILDS: AtomicUsize = AtomicUsize::new(0);

impl Built {
    /// `None` without a linker.
    pub fn new(name: &str, args: &[&str]) -> Option<Self> {
        Self::of("tests/sampling", name, args)
    }

    /// The program `name` in `folder`.
    pub fn of(folder: &str, name: &str, args: &[&str]) -> Option<Self> {
        let Some(sysroot) = support::sysroot() else {
            eprintln!("skipping: no lld");
            return None;
        };
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = std::env::temp_dir().join(format!(
            "lilac-sampling-{name}{}-{}-{}",
            args.concat(),
            std::process::id(),
            BUILDS.fetch_add(1, Ordering::Relaxed)
        ));
        let library = |name: &str| {
            let path = repository.join("lib").join(name);
            format!("--lib={name}={}", path.display())
        };
        std::fs::create_dir_all(&dir).expect("creates the scratch folder");
        let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
        command
            // For the callers on Linux and macOS.
            .args(["build", "-q", "--frame-pointers=on"])
            .args(args)
            .args([library("Standard"), library("Profile")])
            .arg(format!("--build-dir={}", dir.join("build").display()))
            .arg("-o")
            .arg(dir.join(format!("it{}", std::env::consts::EXE_SUFFIX)))
            .arg(repository.join(format!("{folder}/{name}.lilac")))
            .env("LILAC_SYSROOT", sysroot);
        if args.contains(&"--libc") {
            let Some(clang) = support::clang() else {
                eprintln!("skipping: no clang");
                return None;
            };
            command.env("LILAC_LINKER", clang);
        }
        let built = command.output().expect("runs lilac");
        assert!(
            built.status.success(),
            "{name} does not build with {args:?}:\n{}",
            String::from_utf8_lossy(&built.stderr)
        );
        Some(Self { dir })
    }

    pub fn run(&self, args: &[&str]) -> Output {
        let exe = self.dir.join(format!("it{}", std::env::consts::EXE_SUFFIX));
        Self::run_command(Command::new(exe), args)
    }

    /// `run`, with the first processor alone.
    pub fn run_on_one_core(&self, args: &[&str]) -> Output {
        let mut command;
        if cfg!(windows) {
            // The empty text is the title of a window, which `/b` has none of.
            command = Command::new("cmd");
            command.args(["/c", "start", "", "/b", "/wait", "/affinity", "1"]);
            command.arg(self.dir.join("it.exe"));
        } else {
            command = Command::new("taskset");
            command.args(["-c", "0"]).arg(self.dir.join("it"));
        }
        Self::run_command(command, args)
    }

    /// Runs it, and fails when it takes too long.
    fn run_command(mut command: Command, args: &[&str]) -> Output {
        let mut program = command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("starts the program");
        let started = Instant::now();
        // What it writes fits a pipe, so it never waits for this one.
        while program.try_wait().expect("asks the system").is_none() {
            if started.elapsed() > TIME_LIMIT {
                program.kill().expect("stops the program");
                let out = program.wait_with_output().expect("reads its output");
                panic!("it hangs, after:\n{}", said(&out));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        program.wait_with_output().expect("reads its output")
    }
}

impl Drop for Built {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// How it ended, a signal by its name, and all that it wrote.
pub fn said(out: &Output) -> String {
    format!(
        "{}\n{}{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}
