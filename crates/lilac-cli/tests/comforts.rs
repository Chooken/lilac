//! Small comforts: parse errors that say what they found, unclosed blocks
//! at their `{`, help for operators on raw numbers, and the CLI's
//! did-you-mean, `explain`, `--timings` and `-q`.

use std::process::{Command, Output};

fn lilac(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(args)
        .output()
        .expect("runs lilac")
}

fn ui(name: &str) -> String {
    format!("../../tests/ui/{name}")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn parse_error_names_what_it_found() {
    let output = lilac(&["check", &ui("FAILS_parse_found.lilac")]);
    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(
        text.contains("expected `:` after declaration name, found `function`"),
        "{text}"
    );
}

#[test]
fn parse_error_at_end_of_file_says_so() {
    let dir = std::env::temp_dir().join("lilac-comforts-eof");
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let file = dir.join("main.lilac");
    std::fs::write(&file, "main:").expect("writes source");
    let output = lilac(&["check", file.to_str().expect("utf-8 path")]);
    let text = stderr(&output);
    assert!(text.contains("found end of file"), "{text}");
}

#[test]
fn unclosed_block_points_at_its_brace() {
    let output = lilac(&["check", &ui("FAILS_unclosed_block.lilac")]);
    assert!(!output.status.success());
    let text = stderr(&output);
    // Of the two that are open at the end of the file, it is the one whose lines ended before a `}`.
    assert!(text.contains("FAILS_unclosed_block.lilac:4:17"), "{text}");
    assert!(text.contains("this `{` is never closed"), "{text}");
    assert!(text.contains("it should end before this"), "{text}");
}

#[test]
fn each_mistake_is_one_error() {
    let output = lilac(&["check", &ui("FAILS_three_mistakes.lilac")]);
    assert!(!output.status.success());
    let text = stderr(&output);
    for error in [
        "expected a condition after `if`, found `{`",
        "expected capture name, found `0x2`",
        "unterminated block; add a closing `}`",
        "aborting due to 3 previous errors",
    ] {
        assert!(text.contains(error), "no `{error}` in {text}");
    }
}

/// An operator on raw bits names the intrinsic, and the types that wrap
/// the raw type with that operator, found by shape in whatever is mounted.
#[test]
fn operator_on_raw_bits_names_wrappers_and_the_intrinsic() {
    let output = lilac(&["check", &ui("FAILS_raw_operator.lilac")]);
    assert!(!output.status.success());
    let text = stderr(&output);
    assert!(
        text.contains("help: `@bit32` has no operators; call `@i_add_32`"),
        "{text}"
    );
    assert!(
        text.contains("help: `@fbit16` has no operators; call `@f_mul_16`"),
        "{text}"
    );

    let output = lilac(&[
        "check",
        "--lib=Standard=../../lib/Standard",
        &ui("FAILS_raw_operator.lilac"),
    ]);
    let text = stderr(&output);
    assert!(
        text.contains(
            "help: `@bit32` has no operators; use a type that wraps it, such as \
             `Standard.Int32` or `Standard.Uint32`, or call `@i_add_32`"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "help: `@fbit16` has no operators; use `Standard.Float16`, which wraps it, \
             or call `@f_mul_16`"
        ),
        "{text}"
    );
}

#[test]
fn misspelled_command_suggests_the_closest() {
    let output = lilac(&["chek", "x.lilac"]);
    assert_eq!(output.status.code(), Some(2));
    let text = stderr(&output);
    assert!(text.contains("did you mean `check`?"), "{text}");
    assert!(text.contains("run `lilac help` for all options"), "{text}");
    assert!(!text.contains("usage:"), "{text}");
}

#[test]
fn misspelled_flag_suggests_the_closest() {
    let output = lilac(&["check", "--relase", "x.lilac"]);
    assert_eq!(output.status.code(), Some(2));
    let text = stderr(&output);
    assert!(text.contains("did you mean `--release`?"), "{text}");
    assert!(!text.contains("usage:"), "{text}");

    let output = lilac(&["check", "--mod=release", "x.lilac"]);
    assert!(
        stderr(&output).contains("did you mean `--mode=release`?"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn explain_prints_the_code_page() {
    let output = lilac(&["explain", "e042"]);
    assert!(output.status.success(), "{}", stderr(&output));
    let page = String::from_utf8_lossy(&output.stdout);
    assert!(page.starts_with("# E042: "), "{page}");

    let output = lilac(&["explain", "E04"]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("unknown error code: E04"));
}

#[test]
fn check_takes_timings_and_quiet() {
    let output = lilac(&["check", "--timings", &ui("arrays.lilac")]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stderr(&output);
    assert!(text.contains("Checking"), "{text}");
    assert!(text.contains("conditions"), "{text}");

    let output = lilac(&["check", "-q", &ui("FAILS_raw_operator.lilac")]);
    let quiet = stderr(&output);
    assert!(quiet.contains("error[E043]"), "{quiet}");
    assert!(!quiet.contains("aborting"), "{quiet}");

    for command in ["emit-ir", "emit-llvm"] {
        let output = lilac(&[command, "-q", "--timings", &ui("arrays.lilac")]);
        assert!(output.status.success(), "{command}: {}", stderr(&output));
        assert!(stderr(&output).is_empty(), "{command}: {}", stderr(&output));
    }
}

/// `lilac calls` prints the ways one function reaches another, and says
/// which calls it cannot follow (`docs/roadmap-done.md` 10.5); `--timings` says
/// which functions are big (10.6).
#[test]
fn calls_and_weights_say_what_the_program_is_made_of() {
    let dir = std::env::temp_dir().join(format!("lilac-calls-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    let file = dir.join("main.lilac");
    let source = "\
Holder[T]: structure {
    value: T
    fill: function (self) nothing { leaf() }
}
leaf: function () nothing {}
lonely: function () nothing {}
twice: function () nothing {
    a: Holder[@bit8] = Holder[@bit8] { value = 0x1 }
    b: Holder[@bit32] = Holder[@bit32] { value = 0x1 }
    a.fill()
    b.fill()
}
start: export function () nothing {
    twice()
    f: ref function () nothing = ref lonely
    f()
}
";
    std::fs::write(&file, source).expect("writes source");
    let path = file.to_str().expect("utf-8 path");
    let calls = |from: &str, to: &str| {
        let output = lilac(&["calls", from, to, path]);
        (
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
            stderr(&output),
        )
    };
    let (text, _) = calls("start", "leaf");
    for line in [
        "`leaf` is reached from:",
        "at Holder[@bit8].fill",
        "at Holder[@bit32].fill",
        "at start",
        "calls through a function value, which are not followed:\n  start",
    ] {
        assert!(text.contains(line), "no {line:?} in:\n{text}");
    }
    // A generic's name stands for each instance, and the end of a path for it.
    let (text, _) = calls("twice", "Holder.fill");
    assert!(
        text.contains("at twice") && !text.contains("start"),
        "{text}"
    );
    let (text, _) = calls("leaf", "twice");
    assert!(text.contains("`leaf` does not reach `twice`"), "{text}");
    let (_, error) = calls("start", "leef");
    assert!(error.contains("did you mean `leaf`?"), "{error}");

    let output = lilac(&["check", "--timings", path]);
    let text = stderr(&output);
    assert!(text.contains("Holder.fill (2 instances)"), "{text}");
    assert!(text.contains("biggest functions"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}
