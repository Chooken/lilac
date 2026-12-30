//! `Profiling`'s samples of where each thread is, on this computer: a program whose shares
//! are known by design is measured within 2 of 100 (`tests/sampling/known_shares.lilac`), and one
//! whose threads allocate, lock, start others and panic never hangs while it is sampled
//! (`never_hangs.lilac`), however it ends. A thread is stopped for each sample, with whatever
//! lock it holds, so this is where mistakes would show.
//!
//! `never_hangs` takes a few seconds here. After a change of the sampler run it for ten minutes:
//! its argument is the seconds. That a library's code keeps its name after it is unloaded is in
//! `shared_library.rs`.

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// Both take seconds; the rest is for a machine busy with other tests.
const TIME_LIMIT: Duration = Duration::from_secs(300);

/// The programs of one mode, in a folder of their own.
struct Built {
    dir: PathBuf,
}

impl Built {
    /// `None` without a linker.
    fn new(name: &str, args: &[&str]) -> Option<Self> {
        let Some(sysroot) = support::sysroot() else {
            eprintln!("skipping: no lld");
            return None;
        };
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = std::env::temp_dir().join(format!(
            "lilac-sampling-{name}{}-{}",
            args.concat(),
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("creates the scratch folder");
        let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
        command
            // For the callers on Linux and macOS.
            .args(["build", "-q", "--frame-pointers=on"])
            .args(args)
            .arg(format!(
                "--lib=Standard={}",
                repository.join("lib/Standard").display()
            ))
            .arg(format!("--build-dir={}", dir.join("build").display()))
            .arg("-o")
            .arg(dir.join(format!("it{}", std::env::consts::EXE_SUFFIX)))
            .arg(repository.join(format!("tests/sampling/{name}.lilac")))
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

    /// Runs it, and fails when it takes too long.
    fn run(&self, args: &[&str]) -> Output {
        let exe = self.dir.join(format!("it{}", std::env::consts::EXE_SUFFIX));
        let mut program = Command::new(exe)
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

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The shares are off by chance too, though seldom: 12,000 samples are off by 2 of 100 about once in
/// 10,000 runs. So a second try is allowed, which hides no mistake that is there each time.
fn shares_are_right(args: &[&str]) {
    is_right("known_shares", args);
}

fn is_right(program: &str, args: &[&str]) {
    let Some(built) = Built::new(program, args) else {
        return;
    };
    let first = built.run(&[]);
    if first.status.success() {
        return;
    }
    let second = built.run(&[]);
    assert!(
        second.status.success(),
        "{args:?}:\n{}\nand again:\n{}",
        said(&first),
        said(&second)
    );
}

#[test]
fn known_shares_are_measured_right_in_debug() {
    shares_are_right(&["--mode=debug"]);
}

#[test]
fn known_shares_are_measured_right_in_release() {
    shares_are_right(&["--mode=release"]);
}

/// A sample's time has to lie in the part that went on when it was taken. Taken before the thread is
/// stopped, 16 of 100 would lie in the wrong one in Release.
#[test]
fn samples_lie_in_the_right_part() {
    is_right("right_part", &["--mode=debug"]);
    is_right("right_part", &["--mode=release"]);
}

/// The C library starts the threads there, and has signals of its own.
#[test]
fn known_shares_are_measured_right_with_the_c_library() {
    if cfg!(target_os = "linux") {
        shares_are_right(&["--mode=release", "--libc"]);
    }
}

fn goes_on(mode: &str) {
    let Some(built) = Built::new("never_hangs", &[mode]) else {
        return;
    };
    let out = built.run(&["5"]);
    assert!(out.status.success(), "{mode}:\n{}", said(&out));
    // One of the others may be stopped when the program ends, or the one that ends it.
    for _ in 0..30 {
        let out = built.run(&["0"]);
        assert_eq!(out.status.code(), Some(7), "{mode}:\n{}", said(&out));
    }
}

#[test]
fn a_busy_program_goes_on_while_it_is_sampled_in_debug() {
    goes_on("--mode=debug");
}

#[test]
fn a_busy_program_goes_on_while_it_is_sampled_in_release() {
    goes_on("--mode=release");
}
