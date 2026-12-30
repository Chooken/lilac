//! `lilac check` checks the arms of top-level conditionals the build does
//! not pick, each as a build that picks it.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Writes `files` to a fresh folder and returns it.
fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("creates the folder");
        std::fs::write(path, text).expect("writes");
    }
    dir
}

/// What `lilac <command>` prints as errors for `input`, on Windows.
fn errors(command: &str, input: &Path, flags: &[String]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .arg(command)
        .arg("--target=x86_64-pc-windows-msvc")
        .args(flags)
        .arg(input)
        .output()
        .expect("runs lilac");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// `source` checked alone.
fn check(name: &str, source: &str) -> String {
    let dir = folder(name, &[("main.lilac", source)]);
    errors("check", &dir.join("main.lilac"), &[])
}

/// The error blocks of `stderr`, each a headline and the note on its build.
fn found(stderr: &str) -> Vec<(String, String)> {
    stderr
        .split("\n\n")
        .filter(|block| block.contains("error[") && !block.contains("aborting"))
        .map(|block| {
            let line = |start: &str| {
                let line = block.lines().find(|line| line.contains(start));
                line.unwrap_or_default().trim().to_owned()
            };
            (line("error["), line("= note:"))
        })
        .collect()
}

#[test]
fn an_arm_without_overflow_checks_names_the_flag() {
    let source = "if @builtin.Build.overflow_checks == 0x0 {
    fast: function () n: @bit32 => unchecked_typo
}
main: function () nothing {
}
";
    let found = found(&check("arms_overflow_checks", source));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].0.contains("unchecked_typo"), "{found:?}");
    let note = "when built with `--overflow-checks=off`";
    assert!(found[0].1.contains(note), "{found:?}");
}

#[test]
fn an_arm_without_nan_checks_names_the_flag() {
    // `lilac check` checks for Debug, which has them.
    let source = "if @builtin.Build.nan_checks == 0x0 {
    root: function () n: @bit32 => unchecked_typo
}
main: function () nothing {
}
";
    let found = found(&check("arms_nan_checks", source));
    assert_eq!(found.len(), 1, "{found:?}");
    let note = "when built with `--nan-checks=off`";
    assert!(found[0].1.contains(note), "{found:?}");
}

#[test]
fn an_arm_with_frame_pointers_names_the_flag() {
    let source = "if @builtin.Build.frame_pointers != 0x0 {
    walk: function () n: @bit32 => followed_typo
}
main: function () nothing {
}
";
    let found = found(&check("arms_frame_pointers", source));
    assert_eq!(found.len(), 1, "{found:?}");
    let note = "when built with `--frame-pointers=on`";
    assert!(found[0].1.contains(note), "{found:?}");
}

#[test]
fn every_arm_is_checked_as_a_build_that_picks_it() {
    let stderr = check(
        "arms_builds",
        "FAST: @bit8 => 0x1
if @builtin.Target.os == .Windows {
    size: function () n: @bit32 => 0x1
} else if @builtin.Target.os == .Linux {
    size: function () n: @bit32 => linux_typo
    if @builtin.Build.mode == .Release {
        inner: function () n: @bit32 => release_typo
    }
} else {
    Other: structure {
        field: NoSuchType
    }
}
if @builtin.Target.libc == 0x0 {
    native: function () n: @bit32 => native_typo
}
if FAST {
} else {
    slow: function () n: @bit32 => 0x1 / 0x0
}
main: function () nothing {
}
",
    );
    let expected = [
        ("E023]: unknown type `NoSuchType`", "`x86_64-apple-darwin`"),
        (
            "name `linux_typo`",
            "when built for `x86_64-unknown-linux-gnu`",
        ),
        (
            "name `release_typo`",
            "`x86_64-unknown-linux-gnu` in Release mode",
        ),
        ("name `native_typo`", "when built without `--libc`"),
        ("E085]: division by zero", "condition turned over"),
    ];
    let found = found(&stderr);
    assert_eq!(found.len(), expected.len(), "{stderr}");
    for (headline, note) in expected {
        assert!(
            found
                .iter()
                .any(|(error, build)| error.contains(headline) && build.contains(note)),
            "{headline}, {note}:\n{stderr}"
        );
    }
}

/// Code outside the arms may be for one system alone, and an arm turned
/// over may need another one's items.
#[test]
fn only_the_arms_are_blamed() {
    let stderr = check(
        "arms_blame",
        "FAST: @bit8 => 0x1
if @builtin.Target.os == .Windows {
    console: function () n: @bit32 => 0x1
} else {
    terminal: function () n: @bit32 => 0x2
}
uses_windows: function () n: @bit32 => console()
if FAST {
} else {
    Slow: structure { value: @bit32 }
}
if FAST {
} else {
    slow: function (it: Slow) n: @bit32 => it.value
}
main: function () nothing {
    value: @bit32 = uses_windows()
}
",
    );
    assert_eq!(stderr, "");
}

/// A global declared outside the arms is followed inside them.
#[test]
fn an_arm_changes_a_global_under_a_reference() {
    let stderr = check(
        "arms_global",
        "Slot: either {
    Empty
    Full: @bit32
}
STATE: Slot = .Empty
empty: function () nothing {
    STATE = .Empty
}
if @builtin.Target.os == .Linux {
    fill: function () nothing {
        match STATE {
            .Full -> value: ref @bit32 {
                empty()
                value = 0x1
            }
            .Empty {}
        }
    }
}
main: function () nothing {
}
",
    );
    let found = found(&stderr);
    assert_eq!(found.len(), 1, "{stderr}");
    assert!(found[0].0.contains("E099]: `STATE`"), "{stderr}");
}

/// Two arms of two conditionals clash only in the build that picks both.
#[test]
fn clashes_between_arms_are_found() {
    let stderr = check(
        "arms_clash",
        "if @builtin.Target.os == .Linux {
    same: function () nothing {}
}
if @builtin.Target.os != .Windows {
    same: function () nothing {}
}
main: function () nothing {
}
",
    );
    let found = found(&stderr);
    assert_eq!(found.len(), 1, "{stderr}");
    assert!(found[0].0.contains("E020"), "{stderr}");
    assert!(found[0].1.contains("linux"), "{stderr}");
}

/// A library's arms are the library's business, and only `check`, `test`
/// and the editor look at any.
#[test]
fn libraries_and_other_commands_are_left_alone() {
    let wrong = "if @builtin.Target.os == .Linux {\n    bad: function () n: @bit32 => typo\n}\n";
    let main = format!("{wrong}main: function () nothing {{\n}}\n");
    let dir = folder(
        "arms_library",
        &[
            ("app/main.lilac", "main: function () nothing {\n}\n"),
            ("wrong/main.lilac", &main),
            ("Lib/lib.lilac", wrong),
        ],
    );
    let mounted = [format!("--lib=Lib={}", dir.join("Lib").display())];
    assert_eq!(errors("check", &dir.join("app"), &mounted), "");
    assert!(errors("check", &dir.join("wrong"), &[]).contains("`typo`"));
    let emitted = errors("emit-ir", &dir.join("wrong"), &[]);
    assert!(!emitted.contains("error"), "{emitted}");
}

/// Two builds of one program: `prepare` changes the global the thread reads,
/// which only one of them does.
const THREAD_AND_ARM: &str = "using Standard
using Standard.Threads

score: Int = 0

Job: structure {
    run: function (self) nothing {
        seen: Int = score
    }
}

main: function () nothing {
    thread: Thread[Job] = Thread[Job].start(Job {})
    prepare()
    thread.join()
}

if @builtin.Target.os == .Linux {
    prepare: function () nothing {
        LINUX
    }
} else {
    prepare: function () nothing {
        WINDOWS
    }
}
";

/// A global changed while a thread may use it is found in another system's
/// code too, and once when both do it.
#[test]
fn globals_across_threads_are_checked_in_other_builds() {
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let flags = [format!("--lib=Standard={}", standard.display())];
    let check = |name: &str, linux: &str, windows: &str| {
        let source = THREAD_AND_ARM
            .replace("LINUX", linux)
            .replace("WINDOWS", windows);
        let dir = folder(name, &[("main.lilac", &source)]);

        found(&errors("check", &dir.join("main.lilac"), &flags))
    };
    let changes = "error[E103]: `score` changes while a thread may be using it".to_owned();

    assert_eq!(check("arms_globals_none", "return", "return"), []);
    assert_eq!(
        check("arms_globals_linux", "score = 1", "return"),
        [(
            changes.clone(),
            "= note: when built for `x86_64-unknown-linux-gnu`".to_owned()
        )]
    );
    assert_eq!(
        check("arms_globals_windows", "return", "score = 1"),
        [(changes, String::new())]
    );
}
