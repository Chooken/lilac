//! The compiler as a shared library, from Lilac: `libraries/Lilac`'s own tests and
//! `examples/workspace`, both over the library that `lilac-c-api` makes.

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `lilac` where it can link, and programs it makes find the library.
fn lilac(scratch: &str) -> Option<Command> {
    let Some(sysroot) = support::sysroot() else {
        println!("skipping: no lld in LLVM_SYS_181_PREFIX");
        return None;
    };
    let name = format!(
        "{}lilac_compiler{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    let library = std::env::current_exe()
        .expect("a path")
        .with_file_name(name);
    let build = Path::new(env!("CARGO_TARGET_TMPDIR")).join(scratch);
    let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
    command
        .env("LILAC_SYSROOT", sysroot)
        .env("LILAC_LIBRARY", library)
        .env("LILAC_LIB_DIR", repository().join("lib"))
        .arg(if scratch.starts_with("example") {
            "run"
        } else {
            "test"
        })
        .arg(format!("--build-dir={}", build.display()));
    // Only the C library's loader loads one there.
    if cfg!(target_os = "linux") {
        let Some(clang) = support::clang() else {
            println!("skipping: no clang");
            return None;
        };
        command.arg("--libc").env("LILAC_LINKER", clang);
    }
    Some(command)
}

#[test]
fn the_librarys_tests_pass() {
    for mode in ["debug", "release"] {
        let Some(mut lilac) = lilac(&format!("library-{mode}")) else {
            return;
        };
        let ran = lilac
            // The folder may be from an earlier run, and all of them are to run in each.
            .args(["--all", &format!("--mode={mode}")])
            .current_dir(repository().join("libraries/Lilac"))
            .output()
            .expect("runs lilac test");
        let said = String::from_utf8_lossy(&ran.stdout);
        let errors = String::from_utf8_lossy(&ran.stderr);
        assert!(ran.status.success(), "{mode}:\n{said}\n{errors}");
        assert!(said.contains("25 passed"), "{mode}:\n{said}");
    }
}

#[test]
fn the_example_asks_about_a_project() {
    let Some(mut lilac) = lilac("example-workspace") else {
        return;
    };
    let ran = lilac
        .arg("-q")
        .current_dir(repository().join("examples/workspace"))
        .output()
        .expect("runs lilac run");
    let said = String::from_utf8_lossy(&ran.stdout).replace("\r\n", "\n");
    let errors = String::from_utf8_lossy(&ran.stderr);
    let wanted = "\
1 problem(s)
lamp.lilac:18:32: no field `oyl` on `Lamp`
help: did you mean `oil`?
Behind `lamp.`:
    oil: Standard.Int
    fill: Lamp.fill: function (self) nothing
`fill` is declared at line 10
";
    assert_eq!(said, wanted, "{errors}");
}

#[test]
fn it_checks_on_every_system() {
    for target in [
        "x86_64-pc-windows-msvc",
        "aarch64-pc-windows-msvc",
        "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu",
        "x86_64-apple-darwin",
        "aarch64-apple-darwin",
    ] {
        let checked = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .args(["check", "-q"])
            .arg(format!("--target={target}"))
            .current_dir(repository().join("examples/workspace"))
            .output()
            .expect("runs lilac check");
        let errors = String::from_utf8_lossy(&checked.stderr);
        assert!(checked.status.success(), "{target}:\n{errors}");
    }
}
