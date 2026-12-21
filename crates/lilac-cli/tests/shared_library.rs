//! `build.emit = "library"`: a program loads a shared library, calls it,
//! unloads it and loads a changed one (`docs/roadmap.md` 7.1).
//!
//! Each case runs in its own temporary folder, with `Standard` mounted. The
//! libraries and the Windows and macOS hosts link natively with the
//! development sysroot; a Linux host goes through the C library, as one
//! that loads a library must, with the toolchain `clang` as its linker.

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A library whose `answer` adds `amount` to its argument through
/// `Standard`'s `Int`, and which keeps a private function that must not be
/// visible.
fn plugin(amount: u32) -> String {
    format!(
        "using Standard\n\n\
         answer: export function (x: @bit32) value: @bit32 {{\n    \
             wide: @bit_native = @extend_zero(x)\n    \
             total: Int = add(wide as Int, {amount})\n    \
             value = total.to_uint32_wrapping() as @bit32\n\
         }}\n\n\
         add: function (a: Int, b: Int) sum: Int {{\n    sum = a + b\n}}\n"
    )
}

/// The host: loads each library in turn, calls its `answer(1)`, unloads it,
/// and prints what each gave.
const HOST: &str = r#"using Standard
using Standard.C as C
using Standard.Io
using Standard.Process

/// The library's `answer(1)`, loaded from `path` and unloaded again.
call: function (path: @byte_buffer) value: @bit32 {
    library: ref unknown = open(path)
    if @ptr_to_address(library) == 0x0 {
        print_line("cannot load the library")
        exit(0x1)
    }
    address: ref unknown = find(library, "answer")
    if @ptr_to_address(address) == 0x0 {
        print_line("no `answer` in the library")
        exit(0x2)
    }
    if @ptr_to_address(find(library, "add")) != 0x0 {
        print_line("`add` is visible")
        exit(0x3)
    }
    answer: ref export function (x: @bit32) value: @bit32 = address as ref export function (x: @bit32) value: @bit32
    value = answer(0x1)
    close(library)
}

open: function (path: @byte_buffer) library: ref unknown {
    if @builtin.Target.os == .Windows {
        library = Windows.LoadLibraryA(path)
    } else {
        // RTLD_NOW on Linux and macOS.
        library = Unix.dlopen(path, 0x2 as C.CInt)
    }
}

find: function (library: ref unknown, name: @byte_buffer) address: ref unknown {
    if @builtin.Target.os == .Windows {
        address = Windows.GetProcAddress(library, name)
    } else {
        address = Unix.dlsym(library, name)
    }
}

close: function (library: ref unknown) nothing {
    if @builtin.Target.os == .Windows {
        freed: C.CInt = Windows.FreeLibrary(library)
    } else {
        failed: C.CInt = Unix.dlclose(library)
    }
}

main: function () nothing {
    first: @bit32 = call(FIRST)
    second: @bit32 = call(SECOND)
    if first == 0x2b and second == 0x64 {
        print_line("swapped")
    } else {
        print_line("wrong answers")
    }
}
"#;

const WINDOWS: &str = "using Standard.C\n\n\
    LoadLibraryA: extern function (name: CString) library: ref unknown\n\
    GetProcAddress: extern function (library: ref unknown, name: CString) address: ref unknown\n\
    FreeLibrary: extern function (library: ref unknown) freed: CInt\n";

const UNIX: &str = "using Standard.C\n\n\
    dlopen: extern function (path: CString, flags: CInt) library: ref unknown\n\
    dlsym: extern function (library: ref unknown, name: CString) address: ref unknown\n\
    dlclose: extern function (library: ref unknown) failed: CInt\n";

/// The repository's `lib/Standard`, for a manifest.
fn standard() -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    dir.display().to_string().replace('\\', "/")
}

/// A fresh temporary folder for one case.
fn scratch(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lilac-library-{}-{case}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    dir
}

/// Writes `files` (path, text) under `dir`.
fn write(dir: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("creates the folder");
        std::fs::write(path, text).expect("writes the file");
    }
}

/// A library project named `name` with `source`.
fn library_project(dir: &Path, name: &str, source: &str) {
    let manifest = format!(
        "[project]\nname = \"{name}\"\nroot = \"src\"\n\n[build]\nemit = \"library\"\n\n\
         [libraries]\nStandard = \"{}\"\n",
        standard()
    );
    write(
        dir,
        &[("lilac.toml", &manifest), ("src/plugin.lilac", source)],
    );
}

/// Runs `lilac build -q <args>` on `dir` with the sysroot, and with `clang`
/// as the `--libc` linker when given.
fn build(dir: &Path, sysroot: &Path, clang: Option<&Path>, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
    command
        .args(["build", "-q"])
        .args(args)
        .arg(dir)
        .env("LILAC_SYSROOT", sysroot)
        .env("NO_COLOR", "1")
        .env_remove("LILAC_LINKER");
    if let Some(clang) = clang {
        command.env("LILAC_LINKER", clang);
    }
    command.output().expect("runs lilac")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The library file `name` builds to on this machine.
fn library_file(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.dll")
    } else if cfg!(target_os = "macos") {
        format!("lib{name}.dylib")
    } else {
        format!("lib{name}.so")
    }
}

/// The host loads one library, unloads it and loads a changed one, in
/// Debug and Release; neither shows its private `add`.
#[test]
fn a_program_swaps_a_library() {
    if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        return;
    }
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    // A Linux program that loads a library goes through the C library.
    let clang = if cfg!(target_os = "linux") {
        let Some(clang) = support::clang() else {
            eprintln!("skipping: no clang");
            return;
        };
        Some(clang)
    } else {
        None
    };
    for mode in ["debug", "release"] {
        let dir = scratch(&format!("swap-{mode}"));
        let out = dir.join("out");
        let mode_flag = format!("--mode={mode}");
        for (name, amount) in [("first", 42), ("second", 99)] {
            let project = dir.join(name);
            library_project(&project, name, &plugin(amount));
            let file = out.join(library_file(name));
            let built = build(
                &project,
                &sysroot,
                None,
                &[&mode_flag, "-o", file.to_str().expect("a path")],
            );
            assert!(built.status.success(), "{}", stderr(&built));
        }
        // Windows searches the program's folder; `dlopen` takes a path.
        let path = |name: &str| {
            let file = library_file(name);
            if cfg!(windows) {
                file
            } else {
                format!("./{file}")
            }
        };
        let main = format!(
            "{HOST}\nFIRST: @byte_buffer => \"{}\"\nSECOND: @byte_buffer => \"{}\"\n",
            path("first"),
            path("second")
        );
        let host = dir.join("host");
        let manifest = format!(
            "[project]\nname = \"host\"\nroot = \"src\"\n\n[libraries]\nStandard = \"{}\"\n\n\
             [imports]\n\"kernel32.dll\" = [\"Windows\"]\n\
             \"/usr/lib/libSystem.B.dylib\" = [\"Unix\"]\n",
            standard()
        );
        write(
            &host,
            &[
                ("lilac.toml", &manifest),
                ("src/main.lilac", &main),
                ("src/Windows/windows.lilac", WINDOWS),
                ("src/Unix/unix.lilac", UNIX),
            ],
        );
        let program = out.join(format!("host{}", std::env::consts::EXE_SUFFIX));
        let mut args = vec![mode_flag.as_str(), "-o", program.to_str().expect("a path")];
        if clang.is_some() {
            args.push("--libc");
        }
        let built = build(&host, &sysroot, clang.as_deref(), &args);
        assert!(built.status.success(), "{}", stderr(&built));
        let ran = Command::new(&program)
            .current_dir(&out)
            .output()
            .expect("runs the host");
        let stdout = String::from_utf8_lossy(&ran.stdout);
        assert!(
            ran.status.success() && stdout == "swapped\n",
            "{mode}: {:?}\n{stdout}{}",
            ran.status,
            stderr(&ran)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A library links for each system from any machine, named that system's
/// way, with its import library beside a DLL.
#[test]
fn libraries_link_for_each_system() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("each-system");
    library_project(&dir, "plugin", &plugin(1));
    for (triple, files) in [
        ("x86_64-pc-windows-msvc", &["plugin.dll", "plugin.lib"][..]),
        ("aarch64-pc-windows-msvc", &["plugin.dll", "plugin.lib"]),
        ("x86_64-unknown-linux-gnu", &["libplugin.so"]),
        ("aarch64-unknown-linux-gnu", &["libplugin.so"]),
        ("x86_64-apple-darwin", &["libplugin.dylib"]),
        ("aarch64-apple-darwin", &["libplugin.dylib"]),
    ] {
        let built = build(&dir, &sysroot, None, &[&format!("--target={triple}")]);
        assert!(built.status.success(), "{triple}: {}", stderr(&built));
        for file in files {
            let cross = dir.join("build").join(triple).join("debug").join(file);
            let path = if cross.is_file() {
                cross
            } else {
                dir.join("build").join("debug").join(file)
            };
            assert!(path.is_file(), "{triple}: no {}", path.display());
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A library with no `export` of its own is `E097`, and one with no
/// `@exit` is `E033`.
#[test]
fn a_library_needs_an_export_and_its_hooks() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("no-export");
    library_project(
        &dir,
        "plugin",
        "answer: function () value: @bit32 {\n    value = 0x2a\n}\n",
    );
    let built = build(&dir, &sysroot, None, &[]);
    assert!(!built.status.success());
    assert!(
        stderr(&built).contains("error[E097]: the library exports nothing"),
        "{}",
        stderr(&built)
    );

    let bare = scratch("no-hooks");
    write(
        &bare,
        &[
            (
                "lilac.toml",
                "[project]\nname = \"plugin\"\nroot = \"src\"\n\n[build]\nemit = \"library\"\n",
            ),
            (
                "src/plugin.lilac",
                "answer: export function () value: @bit32 {\n    value = 0x2a\n}\n",
            ),
        ],
    );
    let built = build(&bare, &sysroot, None, &[]);
    assert!(!built.status.success());
    let text = stderr(&built);
    assert!(
        text.contains("the program defines no `@exit`; a library needs one"),
        "{text}"
    );
    assert!(!text.contains("defines no `@entry`"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&bare);
}
