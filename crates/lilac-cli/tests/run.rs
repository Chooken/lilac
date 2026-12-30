//! Run tests: every `tests/run/*.lilac` is built with `lilac build`,
//! executed, and compared against its header.
//!
//! Programs build natively (no C library) on Windows, Linux and macOS, with a
//! development sysroot holding the LLVM tree's `lld` (see
//! `support::sysroot`). Elsewhere, and for `// libc` programs, they
//! build with `--libc`, linking through the toolchain `clang` (as
//! `LILAC_LINKER`). Every program is written in three parts
//! (`LILAC_CODEGEN_PARTS`, `docs/roadmap-done.md` 7.4), so the split the
//! backend makes of a large program is tested on small ones; the book and
//! the test projects keep the one-part path.
//!
//! Header comments (any order, before or between items):
//!
//! - `// expect-stdout: <line>` — one expected stdout line (repeatable; lines
//!   are joined with `\n`, and the program's `\r\n` is normalized to `\n`).
//! - `// expect-stderr: <line>` — one expected stderr line, like
//!   `expect-stdout`. With none, stderr is not checked. Lines and columns in
//!   `Standard`'s own files are not compared: they move with every edit there.
//! - `// expect-exit: <n>` — the expected exit code (default `0`).
//!   `expect-exit: trap` instead expects the program to stop on a trap
//!   instruction (a signal on Unix, an exception status on Windows).
//! - `// expect-error: <code>` — the program must fail `lilac check` with this
//!   diagnostic code; nothing is linked or run. Each `expect-stderr` line
//!   must then be a line of `check`'s output (in any order, among others).
//! - `// expect-build-error: <code>` — the program checks but must fail
//!   `lilac build` with this diagnostic code (what only a build finds, such
//!   as an assembler's `E096`); nothing is run. `expect-stderr` lines are
//!   lines of the build's output, as for `expect-error`.
//! - `// pending: <reason>` — a known bug: skipped by `run_programs` and
//!   exercised by the ignored `run_pending_programs` instead. Remove the line
//!   when the fix lands.
//! - `// lib: <Name>=<dir>` — mounts a library (`--lib`); `<dir>` is relative
//!   to the repository root (repeatable). `Standard` (`lib/Standard`) is
//!   mounted for every program, so it supplies the platform hooks.
//! - `// no-standard` — does not mount `Standard` (the program brings its own
//!   runtime).
//! - `// libc` — builds with `--libc` (the program uses `Standard.C`).
//! - `// build-arg: <flag>` — an extra `lilac build` flag (repeatable).
//! - `// c-source: <file>` — a C file, relative to the program's folder,
//!   compiled freestanding by the toolchain `clang` for the host and linked
//!   in (`--link-arg=`) (repeatable).
//! - `// arg: <text>` — passes `<text>` to the program as one argument
//!   (repeatable, in order; with nothing after the colon, an empty one).
//! - `// stdin: <text>` — adds `<text>` and a newline to the program's
//!   standard input (repeatable, in order).
//! - `// stdin-raw: <text>` — adds `<text>` with Rust escapes (`\n`, `\r`,
//!   `\t`, `\\`, `\xHH`) read and no newline, for exact bytes. With neither,
//!   standard input is empty: the program reads its end at once.
//!
//! `lilac` runs in `tests/run` and is given the program's bare name, so
//! source locations (in diagnostics and stack traces) read the same on every
//! machine. The program runs in a scratch folder, where any files it
//! creates land.
//!
//! A program is a single `*.lilac` file or a folder project, whose header is
//! read from its `main.lilac`.
//!
//! Programs print with `Standard.Io` and set the exit code with
//! `Standard.Process.exit`. A program that checks only those belongs in
//! the test projects instead (`tests/language`, `tests/standard`: see
//! `testing.rs`), which build once for all their programs.

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn lilac() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lilac"))
}

fn run_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/run")
}

/// How programs are linked.
struct Toolchain {
    clang: PathBuf,
    /// The native sysroot; `None` builds every program with `--libc`.
    sysroot: Option<PathBuf>,
}

#[derive(Default)]
struct Expect {
    stdout: Vec<String>,
    stderr: Vec<String>,
    build_args: Vec<String>,
    exit: i32,
    trap: bool,
    error: Option<String>,
    build_error: Option<String>,
    pending: Option<String>,
    libs: Vec<String>,
    libc: bool,
    no_standard: bool,
    c_sources: Vec<String>,
    /// The program's standard input; `None` leaves it empty.
    stdin: Option<Vec<u8>>,
    /// The program's arguments.
    args: Vec<String>,
}

fn parse_header(text: &str) -> Expect {
    let mut expect = Expect::default();
    for line in text.lines() {
        let Some(comment) = line.trim().strip_prefix("//") else {
            continue;
        };
        let comment = comment.trim_start();
        if let Some(rest) = comment.strip_prefix("expect-stdout:") {
            expect
                .stdout
                .push(rest.strip_prefix(' ').unwrap_or(rest).to_owned());
        } else if let Some(rest) = comment.strip_prefix("expect-stderr:") {
            expect
                .stderr
                .push(rest.strip_prefix(' ').unwrap_or(rest).to_owned());
        } else if let Some(rest) = comment.strip_prefix("stdin-raw:") {
            let text = rest.strip_prefix(' ').unwrap_or(rest);
            let input = expect.stdin.get_or_insert_with(Vec::new);
            input.extend(unescape(text));
        } else if let Some(rest) = comment.strip_prefix("stdin:") {
            let text = rest.strip_prefix(' ').unwrap_or(rest);
            let input = expect.stdin.get_or_insert_with(Vec::new);
            input.extend_from_slice(text.as_bytes());
            input.push(b'\n');
        } else if let Some(rest) = comment.strip_prefix("arg:") {
            let text = rest.strip_prefix(' ').unwrap_or(rest);
            expect.args.push(text.to_owned());
        } else if let Some(rest) = comment.strip_prefix("build-arg:") {
            expect.build_args.push(rest.trim().to_owned());
        } else if let Some(rest) = comment.strip_prefix("c-source:") {
            expect.c_sources.push(rest.trim().to_owned());
        } else if let Some(rest) = comment.strip_prefix("expect-exit:") {
            if rest.trim() == "trap" {
                expect.trap = true;
            } else {
                expect.exit = rest.trim().parse().expect("expect-exit is an integer");
            }
        } else if let Some(rest) = comment.strip_prefix("expect-error:") {
            expect.error = Some(rest.trim().to_owned());
        } else if let Some(rest) = comment.strip_prefix("expect-build-error:") {
            expect.build_error = Some(rest.trim().to_owned());
        } else if comment.trim_end() == "libc" {
            expect.libc = true;
        } else if comment.trim_end() == "no-standard" {
            expect.no_standard = true;
        } else if let Some(rest) = comment.strip_prefix("pending:") {
            expect.pending = Some(rest.trim().to_owned());
        } else if let Some(rest) = comment.strip_prefix("lib:") {
            let (name, dir) = rest.trim().split_once('=').expect("lib: is Name=dir");
            expect.libs.push(lib_flag(name, dir));
        }
    }
    if !expect.no_standard {
        expect.libs.push(lib_flag("Standard", "lib/Standard"));
    }
    expect
}

/// The bytes of a `stdin-raw:` line: `\n`, `\r`, `\t`, `\\` and `\xHH`
/// escapes, everything else as it is.
fn unescape(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        rest = after;
        if byte != b'\\' {
            bytes.push(byte);
            continue;
        }
        let (&kind, after) = rest.split_first().expect("stdin-raw: `\\` ends the line");
        rest = after;
        match kind {
            b'n' => bytes.push(b'\n'),
            b'r' => bytes.push(b'\r'),
            b't' => bytes.push(b'\t'),
            b'\\' => bytes.push(b'\\'),
            b'x' => {
                let digits = rest.get(..2).expect("stdin-raw: `\\x` takes two digits");
                let digits = std::str::from_utf8(digits).expect("stdin-raw: hex digits");
                bytes.push(u8::from_str_radix(digits, 16).expect("stdin-raw: hex digits"));
                rest = &rest[2..];
            }
            other => panic!("stdin-raw: unknown escape `\\{}`", other as char),
        }
    }
    bytes
}

/// `--lib=<name>=<dir>`, with `dir` relative to the repository root.
fn lib_flag(name: &str, dir: &str) -> String {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(dir);
    format!("--lib={name}={}", dir.display())
}

fn programs() -> Vec<PathBuf> {
    let mut sources: Vec<PathBuf> = std::fs::read_dir(run_dir())
        .expect("reads tests/run")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "lilac") || path.join("main.lilac").is_file()
        })
        .collect();
    sources.sort();
    sources
}

/// Compiles a `// c-source:` file to an object in `scratch` for the host,
/// freestanding: native programs link no C library.
fn compile_c(file: &Path, toolchain: &Toolchain, scratch: &Path) -> Result<PathBuf, String> {
    let stem = file.file_stem().expect("C source has a name");
    let object = scratch.join(stem).with_extension("o");
    let mut clang = Command::new(&toolchain.clang);
    clang.args([
        "-c",
        "-O1",
        "-ffreestanding",
        "-fno-builtin",
        "-fno-stack-protector",
    ]);
    let out = clang
        .arg(file)
        .arg("-o")
        .arg(&object)
        .output()
        .expect("runs clang");
    if !out.status.success() {
        return Err(format!(
            "clang failed on {}:\n{}",
            file.display(),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(object)
}

/// `text` with no line and column behind the name of a file of `Standard`.
fn without_library_places(text: &str) -> String {
    let (name, end) = ("Standard/", ".lilac:");
    let mut out = String::new();
    let mut rest = text;
    while let Some(file) = rest.find(name) {
        let length = rest[file..].find(|c: char| c.is_whitespace() || c == ')');
        let place = &rest[file..length.map_or(rest.len(), |length| file + length)];
        let kept = place.find(end).map_or(place.len(), |at| at + end.len());
        out.push_str(&rest[..file + kept]);
        rest = rest[file + kept..].trim_start_matches(|c: char| c.is_ascii_digit() || c == ':');
    }
    out + rest
}

#[test]
fn only_places_in_the_library_are_left_out() {
    let text = "  at Standard.f (Standard/Heap/a.lilac:10:3)\n  at main (b.lilac:20:5)\n --> Standard/c.lilac:7:1\n";
    let want = "  at Standard.f (Standard/Heap/a.lilac:)\n  at main (b.lilac:20:5)\n --> Standard/c.lilac:\n";
    assert_eq!(without_library_places(text), want);
}

/// That `out` (of `what`) failed with diagnostic `code`, each of `lines` a
/// line of its output.
fn failed_with(out: &Output, code: &str, lines: &[String], what: &str) -> Result<(), String> {
    let stderr = String::from_utf8_lossy(&out.stderr).replace("\r\n", "\n");
    if out.status.success() {
        return Err(format!("expected {code}, but {what} succeeded"));
    }
    if !stderr.contains(&format!("[{code}]")) {
        return Err(format!("expected {code}, got:\n{stderr}"));
    }
    for line in lines {
        let line = without_library_places(line);
        if !stderr
            .lines()
            .any(|got| without_library_places(got) == line)
        {
            return Err(format!("expected the line {line:?} in:\n{stderr}"));
        }
    }
    Ok(())
}

/// Compiles, links and runs one program in its own folder of `scratch`;
/// `Err` describes the first mismatch.
fn run_one(
    source: &Path,
    expect: &Expect,
    toolchain: &Toolchain,
    scratch: &Path,
) -> Result<(), String> {
    let name = source.file_stem().unwrap().to_string_lossy().into_owned();
    let scratch = &scratch.join(&name);
    std::fs::create_dir_all(scratch).expect("creates the program's scratch folder");
    let file = source.file_name().expect("program has a name");
    if let Some(code) = &expect.error {
        let out = lilac()
            .current_dir(run_dir())
            .arg("check")
            .args(&expect.libs)
            .arg(file)
            .output()
            .expect("runs lilac");
        return failed_with(&out, code, &expect.stderr, "`check`");
    }

    let mut link_args = Vec::new();
    for c_source in &expect.c_sources {
        let folder = if source.is_dir() {
            source
        } else {
            source.parent().unwrap()
        };
        link_args.push(format!(
            "--link-arg={}",
            compile_c(&folder.join(c_source), toolchain, scratch)?.display()
        ));
    }
    let exe = scratch.join(format!("{name}.exe"));
    let mut build = lilac();
    build
        .current_dir(run_dir())
        .args(["build", "-q", "-o"])
        .arg(&exe)
        .arg(format!("--build-dir={}", scratch.join("build").display()))
        .args(&expect.libs)
        .args(&expect.build_args)
        .args(&link_args)
        .arg(file)
        .env("LILAC_LINKER", &toolchain.clang)
        .env("LILAC_CODEGEN_PARTS", "3");
    match &toolchain.sysroot {
        Some(sysroot) if !expect.libc => build.env("LILAC_SYSROOT", sysroot),
        _ => build.arg("--libc"),
    };
    let out = build.output().expect("runs lilac");
    if let Some(code) = &expect.build_error {
        return failed_with(&out, code, &expect.stderr, "the build");
    }
    if !out.status.success() {
        return Err(format!(
            "build failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    // In the scratch folder, so a program's files land there.
    let run = run_program(&exe, scratch, &expect.args, expect.stdin.as_deref());

    let stdout = String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n");
    let want = if expect.stdout.is_empty() {
        String::new()
    } else {
        expect.stdout.join("\n") + "\n"
    };
    if stdout != want {
        return Err(format!(
            "stdout mismatch:\n got: {stdout:?}\nwant: {want:?}"
        ));
    }
    if !expect.stderr.is_empty() {
        let stderr = String::from_utf8_lossy(&run.stderr).replace("\r\n", "\n");
        let want = expect.stderr.join("\n") + "\n";
        if without_library_places(&stderr) != without_library_places(&want) {
            return Err(format!(
                "stderr mismatch:\n got: {stderr:?}\nwant: {want:?}"
            ));
        }
    }
    if expect.trap {
        if !ended_by_trap(run.status) {
            return Err(format!("exit code {:?}, want a trap", run.status.code()));
        }
        return Ok(());
    }
    if run.status.code() != Some(expect.exit) {
        return Err(format!(
            "exit code {:?}, want {}",
            run.status.code(),
            expect.exit
        ));
    }
    Ok(())
}

/// Runs `exe` with `args` in `scratch`, with `stdin` as its standard input. Without
/// one, `output()` gives the child an empty one. The input is written from
/// a thread: a write larger than the pipe's buffer blocks until the child
/// reads, while the child may wait for its output to be read.
fn run_program(
    exe: &Path,
    scratch: &Path,
    args: &[String],
    stdin: Option<&[u8]>,
) -> std::process::Output {
    use std::io::Write;
    use std::process::Stdio;

    let mut command = Command::new(exe);
    command.current_dir(scratch).args(args);
    let Some(input) = stdin else {
        return command.output().expect("runs executable");
    };
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("runs executable");
    let mut pipe = child.stdin.take().expect("piped stdin");
    let input = input.to_vec();
    // A child that exits without reading it all closes the pipe: no error.
    let writer = std::thread::spawn(move || {
        let _ = pipe.write_all(&input);
    });
    let output = child.wait_with_output().expect("waits for executable");
    writer.join().expect("stdin writer");
    output
}

/// Whether a process stopped on a trap instruction rather than exiting:
/// killed by a signal on Unix, or ended with an exception status (a negative
/// code, such as `STATUS_ILLEGAL_INSTRUCTION`) on Windows.
fn ended_by_trap(status: std::process::ExitStatus) -> bool {
    if cfg!(windows) {
        status.code().is_some_and(|code| code < 0)
    } else {
        status.code().is_none()
    }
}

fn run_all(pending: bool) {
    let Some(clang) = support::clang() else {
        eprintln!("skipping run tests: no clang (set LLVM_SYS_181_PREFIX)");
        return;
    };
    let sysroot = if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        let Some(sysroot) = support::sysroot() else {
            eprintln!("skipping run tests: no lld in LLVM_SYS_181_PREFIX");
            return;
        };
        Some(sysroot)
    } else {
        None
    };
    let toolchain = Toolchain { clang, sysroot };
    let scratch = std::env::temp_dir().join(format!(
        "lilac-run-{}-{}",
        std::process::id(),
        u8::from(pending)
    ));
    std::fs::create_dir_all(&scratch).expect("creates scratch dir");
    let selected: Vec<(PathBuf, Expect)> = programs()
        .into_iter()
        .filter_map(|source| {
            let header = if source.is_dir() {
                source.join("main.lilac")
            } else {
                source.clone()
            };
            let text = std::fs::read_to_string(&header).expect("reads program");
            let expect = parse_header(&text);
            (expect.pending.is_some() == pending).then_some((source, expect))
        })
        .collect();
    let ran = selected.len();
    let failures: Vec<String> = support::parallel(&selected, |(source, expect)| {
        run_one(source, expect, &toolchain, &scratch)
            .err()
            .map(|why| {
                let note = expect
                    .pending
                    .as_deref()
                    .map(|p| format!(" (pending: {p})"))
                    .unwrap_or_default();
                format!("{}{note}: {why}", source.display())
            })
    })
    .into_iter()
    .flatten()
    .collect();
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(
        failures.is_empty(),
        "{} of {ran} programs failed:\n\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

#[test]
fn run_programs() {
    run_all(false);
}

/// Known bugs. Run with `cargo test -p lilac-cli --test run -- --ignored` to
/// see which still fail.
#[test]
#[ignore = "known bugs; each program names the phase that fixes it"]
fn run_pending_programs() {
    run_all(true);
}
