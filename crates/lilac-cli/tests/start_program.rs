//! `Standard.Process.Command` starts other programs: `start_program/children.lilac`
//! starts itself in every way there is, `start_program/linker.lilac` starts
//! `lld` and passes on what it says. Both are built in Debug and Release and run
//! here, and linked for the six native targets, where a missing import or a wrong
//! declaration shows (`CreateProcessW` and named pipes on Windows, `posix_spawn` on
//! macOS, system calls on Linux).

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The native targets: every `Target::link_info` pair.
const TARGETS: [&str; 6] = [
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
];

const MODES: [&str; 2] = ["debug", "release"];

fn programs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/start_program")
}

/// An empty folder of this test's own.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lilac-start-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    dir
}

/// Builds `<program>.lilac` as `dir/<name>`.
fn build(sysroot: &Path, dir: &Path, program: &str, name: &str, args: &[String]) -> Output {
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["build", "-q"])
        .arg(format!("--lib=Standard={}", standard.display()))
        .arg(format!(
            "--build-dir={}",
            dir.join(format!("build-{name}")).display()
        ))
        .args(args)
        .arg("-o")
        .arg(dir.join(name))
        .arg(programs().join(format!("{program}.lilac")))
        .env("LILAC_SYSROOT", sysroot)
        .env("NO_COLOR", "1")
        .output()
        .expect("runs lilac")
}

/// `program` for this machine in `mode`.
fn build_here(sysroot: &Path, dir: &Path, program: &str, mode: &str) -> PathBuf {
    let name = format!("{program}-{mode}{}", std::env::consts::EXE_SUFFIX);
    let out = build(sysroot, dir, program, &name, &[format!("--mode={mode}")]);
    assert!(
        out.status.success(),
        "{program} ({mode}):\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    dir.join(name)
}

#[test]
fn starting_programs_links_natively() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("link");
    let builds: Vec<(&str, &str)> = TARGETS
        .iter()
        .flat_map(|triple| MODES.map(|mode| (*triple, mode)))
        .collect();
    let failures: Vec<String> = support::parallel(&builds, |(triple, mode)| {
        let args = [format!("--target={triple}"), format!("--mode={mode}")];
        let out = build(
            &sysroot,
            &dir,
            "children",
            &format!("{triple}-{mode}"),
            &args,
        );
        (!out.status.success()).then(|| {
            format!(
                "{triple} ({mode}):\n{}",
                String::from_utf8_lossy(&out.stderr)
            )
        })
    })
    .into_iter()
    .flatten()
    .collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_program_starts_itself_in_every_way() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("children");
    support::parallel(&MODES, |mode| {
        let program = build_here(&sysroot, &dir, "children", mode);
        let place = dir.join(format!("run-{mode}"));
        std::fs::create_dir_all(&place).expect("creates the folder");
        let out = Command::new(program)
            .current_dir(&place)
            .output()
            .expect("runs the program");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"),
            "done\n",
            "{mode}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.status.success(), "{mode}: {}", out.status);
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// What the roadmap asks for (30.2): what `lld` says and its exit code are
/// those of `lld` started by itself.
#[test]
fn a_program_starts_lld() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("lld");
    let lld = sysroot
        .join("bin")
        .join(format!("lld{}", std::env::consts::EXE_SUFFIX));
    support::parallel(&MODES, |mode| {
        let program = build_here(&sysroot, &dir, "linker", mode);
        for args in [
            ["-flavor", "gnu", "--version"],
            ["-flavor", "gnu", "no such file.o"],
        ] {
            let alone = Command::new(&lld).args(args).output().expect("runs lld");
            let out = Command::new(&program)
                .arg(&lld)
                .args(args)
                .output()
                .expect("runs the program");
            let expected =
                |words: &str, said: &[u8]| format!("{words}: {}", String::from_utf8_lossy(said));
            assert_eq!(
                String::from_utf8_lossy(&out.stdout),
                expected("it says", &alone.stdout)
            );
            assert_eq!(
                String::from_utf8_lossy(&out.stderr),
                expected("it complains", &alone.stderr)
            );
            assert_eq!(out.status.code(), alone.status.code());
        }
        // The second one has to be a failure, or its code would show nothing.
        let failed = Command::new(&program)
            .arg(&lld)
            .args(["-flavor", "gnu", "no such file.o"])
            .status()
            .expect("runs the program");
        assert_eq!(failed.code(), Some(1));
    });
    let _ = std::fs::remove_dir_all(&dir);
}
