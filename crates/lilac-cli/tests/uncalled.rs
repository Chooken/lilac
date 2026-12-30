//! `lilac check` and `lilac test` report what cannot be compiled (`E031`, `E078`)
//! in the project's functions that nothing calls yet; `lilac build` does not.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A library that enters the program, refuses something, and has a function that
/// nobody could call.
const KIT: &str = "@entry: function (count: @bit_native, arguments: ref unknown, environment: ref unknown) nothing {
    @root.main()
}

@test_entry: function (count: @bit_native, arguments: ref unknown, environment: ref unknown) nothing {
}

@exit: function (code: @bit32) nothing {
    @trap()
}

@compiler_print: function (text: @byte_buffer) nothing {
}

needs_run[T]: function (job: T) nothing {
    if not @has_method(T, run, function (ref T) nothing) {
        @compile_error(\"a job needs a `run`\")
    }
}

for_linux: function () nothing {
    if @builtin.Target.os != .Linux {
        @compile_error(\"only on Linux\")
    }
}

broken: function () nothing {
    for_linux()
}
";

const MAIN: &str = "
main: function () nothing {
}
";

/// A project of `source` that mounts [`KIT`].
fn project(name: &str, source: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("uncalled")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).expect("creates the project");
    std::fs::create_dir_all(dir.join("Kit")).expect("creates the library");
    let manifest = "[project]\nroot = \"src\"\n\n[build]\ntarget = \"x86_64-pc-windows-msvc\"\n\n[libraries]\nKit = \"Kit\"\n";
    std::fs::write(dir.join("lilac.toml"), manifest).expect("writes the manifest");
    std::fs::write(dir.join("Kit/kit.lilac"), KIT).expect("writes the library");
    let source = format!("using Kit\n\n{source}");
    std::fs::write(dir.join("src/main.lilac"), source).expect("writes the program");
    dir
}

/// Whether `lilac` with `args` works on the project in `dir`, and what it says.
fn lilac(dir: &Path, args: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("runs lilac");
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    (output.status.success(), said)
}

/// The messages of the errors `lilac check` has for `source`, in order.
fn check(name: &str, source: &str) -> Vec<String> {
    let (worked, said) = lilac(&project(name, source), &["check"]);
    let messages = said.lines().filter(|line| line.starts_with("error["));
    let messages: Vec<String> = messages.map(str::to_owned).collect();
    assert_eq!(worked, messages.is_empty(), "{said}");
    messages
}

/// What each program is told.
#[test]
fn what_nothing_calls_is_reported_unless_it_is_meant() {
    const NO_RUN: &str = "error[E031]: a job needs a `run`";
    const LINUX: &str = "error[E031]: only on Linux";
    const REFUSED: &str = "error[E031]: use `accept`";
    const WIDE: &str =
        "error[E078]: 128-bit float arithmetic is not available on `x86_64-pc-windows-msvc`";
    let refuse = "refuse: function () nothing {\n    @compile_error(\"use `accept`\")\n}\n";
    let job = "Job: structure {\n    count: @bit32\n}\n";
    let start = "start: function () nothing {\n    needs_run(Job { count = 0x1 })\n}\n";
    let cases: &[(&str, String, &[&str])] = &[
        ("library_refuses", format!("{job}{start}"), &[NO_RUN]),
        (
            "main_reaches_it_too",
            format!("{job}{start}other: function () nothing {{\n    start()\n}}\n@add: function (a: Job, b: Job) sum: Job {{\n    other()\n    sum = a\n}}\n"),
            &[NO_RUN],
        ),
        // It says to its callers what they should do, and has none.
        ("own_message", refuse.to_owned(), &[]),
        (
            "own_message_with_a_caller",
            format!("{refuse}ask: function () nothing {{\n    refuse()\n}}\n"),
            &[REFUSED],
        ),
        // Itself is no caller.
        (
            "own_message_calling_itself",
            "refuse: function () nothing {\n    refuse()\n    @compile_error(\"use `accept`\")\n}\n".to_owned(),
            &[],
        ),
        (
            "in_a_method",
            format!("{refuse}Door: structure {{\n    open: function (self) nothing {{\n        refuse()\n    }}\n}}\n"),
            &[REFUSED],
        ),
        (
            "in_a_hook",
            format!("{refuse}{job}@add: function (a: Job, b: Job) sum: Job {{\n    refuse()\n    sum = a\n}}\n"),
            &[REFUSED],
        ),
        (
            "by_address",
            format!("{refuse}take: function () f: ref function () nothing {{\n    f = ref refuse\n}}\n"),
            &[REFUSED],
        ),
        ("wide", "twice: function (a: @fbit128) b: @fbit128 {\n    b = @f_add_128(a, a)\n}\n".to_owned(), &[WIDE]),
        // A function that code for another system calls.
        (
            "called_where_it_never_runs",
            "prepare: function () nothing {\n    for_linux()\n}\nstart: function () nothing {\n    if @builtin.Target.os == .Linux {\n        prepare()\n    }\n}\n".to_owned(),
            &[],
        ),
        (
            "called_in_another_builds_arm",
            "prepare: function () nothing {\n    for_linux()\n}\nif @builtin.Target.os == .Linux {\n    start: function () nothing {\n        prepare()\n    }\n}\n".to_owned(),
            &[],
        ),
        (
            "operator_where_it_never_runs",
            format!("{job}@add: function (a: Job, b: Job) sum: Job {{\n    for_linux()\n    sum = a\n}}\nstart: function (a: Job) nothing {{\n    if @builtin.Target.os == .Linux {{\n        b: Job = a + a\n    }}\n}}\n"),
            &[],
        ),
        // Only a type for Linux closes this way.
        (
            "drop_where_it_never_runs",
            "File: structure {\n    number: @bit32\n\n    @on_drop: function (self) nothing {\n        for_linux()\n    }\n}\nstart: function () nothing {\n    if @builtin.Target.os == .Linux {\n        file: File = File { number = 0x1 }\n    }\n}\n".to_owned(),
            &[],
        ),
        (
            "drop",
            "File: structure {\n    number: @bit32\n\n    @on_drop: function (self) nothing {\n        for_linux()\n    }\n}\nstart: function () nothing {\n    file: File = File { number = 0x1 }\n}\n".to_owned(),
            &[LINUX],
        ),
        // Whether a generic function can be compiled depends on what it is given.
        (
            "generic_without_an_instance",
            "ask[T]: function (job: T) nothing {\n    needs_run(job)\n    for_linux()\n}\n".to_owned(),
            &[],
        ),
        (
            "called_by_a_generic_function",
            "prepare: function () nothing {\n    for_linux()\n}\nask[T]: function (job: T) nothing {\n    prepare()\n}\n".to_owned(),
            &[],
        ),
        (
            "in_a_test",
            format!("{refuse}test \"asks\" {{\n    refuse()\n}}\n"),
            &[REFUSED],
        ),
    ];

    let mut wrong = Vec::new();
    for (name, source, expected) in cases {
        let found = check(name, &format!("{source}{MAIN}"));
        if found != *expected {
            wrong.push(format!("{name}: {found:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The error says that nothing calls the function, and where that is.
#[test]
fn the_trace_says_that_nothing_calls_it() {
    let source = format!(
        "Job: structure {{\n    count: @bit32\n}}\n\nstart: function () nothing {{\n    needs_run(Job {{ count = 0x1 }})\n}}\n{MAIN}"
    );
    let dir = project("trace", &source);
    let (_, said) = lilac(&dir, &["check"]);
    let trace = "   = note: reached from:
             at Kit.needs_run[Job] (Kit/kit.lilac:17:9)
               at start (main.lilac:8:5)
   = note: nothing calls `start` (main.lilac:7:1) yet, but every call of it would be this error
";
    assert!(said.replace("\r\n", "\n").contains(trace), "{said}");

    // One that is called says who does.
    let called = source.replace(
        "main: function () nothing {\n",
        "main: function () nothing {\n    start()\n",
    );
    let dir = project("trace_called", &called);
    let (_, said) = lilac(&dir, &["check"]);
    assert!(said.contains("at main (main.lilac:12:5)"), "{said}");
    assert!(!said.contains("nothing calls"), "{said}");
    assert_eq!(said.matches("error[").count(), 1, "{said}");
}

/// Only the reports change, not what gets into a program.
#[test]
fn a_test_build_reports_it_and_a_build_does_not() {
    let start = "start: function () nothing {\n    for_linux()\n}\n";
    let uncalled = project("commands", &format!("{start}{MAIN}"));
    let (worked, said) = lilac(&uncalled, &["test", "--all"]);
    assert!(!worked, "{said}");
    assert!(
        said.contains("nothing calls `start` (main.lilac:3:1) yet"),
        "{said}"
    );
    let (worked, said) = lilac(&uncalled, &["build", "--emit=object"]);
    assert!(worked, "{said}");
}

/// A library alone may be for another system than the one it is checked on.
#[test]
fn a_library_alone_keeps_quiet() {
    let dir = project("library", MAIN);
    let (worked, said) = lilac(&dir.join("Kit"), &["check"]);
    assert!(worked, "{said}");
}

/// A file alone is checked for a machine with no system unless a flag says another,
/// and what that has against a function says nothing about the program.
#[test]
fn a_file_without_a_target_keeps_quiet() {
    let start = "start: function () nothing {\n    for_linux()\n}\n";
    let dir = project("no_target", &format!("{start}{MAIN}"));
    let file = ["check", "--lib=Kit=Kit", "src/main.lilac"];
    let (worked, said) = lilac(&dir, &file);
    assert!(worked, "{said}");

    let (worked, said) = lilac(
        &dir,
        &[&file[..], &["--target=x86_64-pc-windows-msvc"]].concat(),
    );
    assert!(!worked, "{said}");
    assert!(said.contains("nothing calls `start`"), "{said}");
}
