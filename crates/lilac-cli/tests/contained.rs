//! `Threads.ContainedThread` under load: `tests/contained/thousand_jobs.lilac` starts a
//! thousand jobs twice, a third of which panic with locks, threads and memory in
//! hand. It must go on, never hang, and leave no memory behind in the jobs that
//! have their own. `memory_given_back.lilac` asks the system for the same. What each lock and thread does after a panic has small tests
//! in `tests/standard`'s `Threads`, and `lock_models.rs` and `channel_model.rs`
//! model the locks.

mod support;

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// It takes a few seconds; the rest is for a machine busy with other tests.
const TIME_LIMIT: Duration = Duration::from_secs(300);

const EXPECTED: &str = "\
outside locks: 1000 jobs, 333 failed on purpose, the rest by a broken lock
own memory: 1000 jobs, 333 failed, no memory left behind
";

#[test]
fn a_thousand_contained_jobs_end_well_in_debug() {
    run_program("thousand_jobs", "debug", EXPECTED);
}

#[test]
fn a_thousand_contained_jobs_end_well_in_release() {
    run_program("thousand_jobs", "release", EXPECTED);
}

#[test]
fn memory_of_their_own_goes_back_to_the_system() {
    run_program("memory_given_back", "release", "nothing stays\n");
}

fn run_program(name: &str, mode: &str, expected: &str) {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = std::env::temp_dir().join(format!("lilac-{name}-{mode}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("creates the scratch folder");
    let exe = dir.join(format!("jobs{}", std::env::consts::EXE_SUFFIX));

    let built = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["build", "-q", &format!("--mode={mode}")])
        .arg(format!(
            "--lib=Standard={}",
            repository.join("lib/Standard").display()
        ))
        .arg(format!(
            "--lib=ProcessMemory={}",
            repository.join("tests/libs/ProcessMemory").display()
        ))
        .arg(format!("--build-dir={}", dir.join("build").display()))
        .arg("-o")
        .arg(&exe)
        .arg(repository.join(format!("tests/contained/{name}.lilac")))
        .env("LILAC_SYSROOT", sysroot)
        .output()
        .expect("runs lilac");
    let errors = String::from_utf8_lossy(&built.stderr);
    assert!(
        built.status.success(),
        "{name} does not build in {mode}:\n{errors}"
    );

    let mut program = Command::new(&exe)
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
            panic!("{name} hangs in {mode}, after:\n{}", said(&out));
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let out = program.wait_with_output().expect("reads its output");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{name} failed in {mode}:\n{}",
        said(&out)
    );
    let printed = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert_eq!(printed, expected, "{name}, {mode}");
}

fn said(out: &std::process::Output) -> String {
    let (printed, errors) = (&out.stdout, &out.stderr);
    format!(
        "{}{}",
        String::from_utf8_lossy(printed),
        String::from_utf8_lossy(errors)
    )
}
