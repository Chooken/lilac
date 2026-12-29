//! `lilac test`: build the program's `test "name" { … }` blocks into a test
//! executable (`<name>-test`, in the build folder like `lilac build`'s),
//! then run it once per test, in parallel, naming the test by its index in
//! the environment variable `LILAC_TEST`. A test passes when its process
//! exits 0; a panic is an abort, so each test needs a process of its own.
//! One that called `Standard.Testing.expect_panic` wrote `PANIC_MARK` and
//! the message to standard error, and passes when it then panicked with
//! that message.
//! The tests of mounted libraries are not run, nor is one that passed before
//! when nothing it reaches has changed since ([`crate::passed`]).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, ExitCode, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use lilac_driver::{Session, TestInfo, TestInputs};

use crate::build;
use crate::passed::{self, Passed};
use crate::unchanged::searches;

/// The variable the test executable reads (`Standard.Testing.run`).
const TEST_VAR: &str = "LILAC_TEST";

/// What `Standard.Testing.expect_panic` writes to standard error, before
/// the message it expects and another NUL.
const PANIC_MARK: &str = "lilac-test expects panic\0";

/// The exit code of a panic.
const PANIC_CODE: i32 = 101;

/// Splits a test's standard error into what it wrote itself and the last
/// panic it said to expect, with the text after that.
fn split_expectation(stderr: &str) -> (String, Option<(&str, &str)>) {
    let mut own = String::new();
    let mut expected = None;
    let mut rest = stderr;
    while let Some((before, after)) = rest.split_once(PANIC_MARK) {
        let Some((message, after)) = after.split_once('\0') else {
            break;
        };
        own.push_str(before);
        expected = Some((message, after));
        rest = after;
    }
    own.push_str(rest);
    (own, expected)
}

/// Whether `text` holds the panic `message`, from any thread: `panic:
/// message`, or `panic in thread "name": message`.
fn wrote_panic(text: &str, message: &str) -> bool {
    text.contains(&format!("panic: {message}\n"))
        || text
            .split("panic in thread \"")
            .skip(1)
            .any(|rest| rest.contains(&format!("\": {message}\n")))
}

/// Why a test that exited with `code` failed: `None` when it passed, and
/// empty when its output says why.
fn failure(code: Option<i32>, expected: Option<(&str, &str)>) -> Option<String> {
    let Some((message, after)) = expected else {
        return (code != Some(0)).then(String::new);
    };
    if code == Some(0) {
        return Some(format!(
            "expected the panic `{message}`, but nothing panicked\n"
        ));
    }
    if code == Some(PANIC_CODE) && wrote_panic(after, message) {
        return None;
    }
    Some(format!("expected the panic `{message}`\n"))
}

/// A test that failed: what it wrote, why, and how it ended.
fn judge(outcome: Result<Output, String>) -> Result<(), String> {
    let output = outcome.map_err(|err| format!("could not run the test: {err}\n"))?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    let (own, expected) = split_expectation(&stderr);
    let Some(why) = failure(output.status.code(), expected) else {
        return Ok(());
    };
    let end = match output.status.code() {
        Some(code) => format!("exit code {code}"),
        None => output.status.to_string(),
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    Err(format!("{stdout}{own}{why}({end})\n"))
}

/// Which tests to run.
#[derive(Debug, Default)]
struct Asked {
    /// `--filter=`s: those whose name or namespace holds one, or every test.
    filters: Vec<String>,
    /// `--all`: also those that can only pass again.
    all: bool,
}

/// Splits `--filter=TEXT` (any number) and `--all` off `args`.
fn parse_test_flags(args: &[String]) -> Result<(Asked, Vec<String>), String> {
    let mut asked = Asked::default();
    let mut rest = Vec::new();
    for arg in args {
        if let Some(text) = arg.strip_prefix("--filter=") {
            if text.is_empty() {
                return Err("--filter= needs a value".to_owned());
            }
            asked.filters.push(text.to_owned());
        } else if arg == "--all" {
            asked.all = true;
        } else {
            rest.push(arg.clone());
        }
    }
    Ok((asked, rest))
}

/// Whether a test runs: every test without a filter, else one whose name
/// (or namespace) contains a filter.
fn selected(test: &TestInfo, filters: &[String]) -> bool {
    filters.is_empty()
        || filters
            .iter()
            .any(|f| test.name.contains(f.as_str()) || test.namespace.contains(f.as_str()))
}

/// How a test reads in the results: `test "name"`, after its namespace
/// outside the root.
fn title(test: &TestInfo) -> String {
    if test.namespace.is_empty() {
        format!("test \"{}\"", test.name)
    } else {
        format!("{} test \"{}\"", test.namespace, test.name)
    }
}

/// How many of `tests` read the outside world, by what they read, the most
/// first: these always run.
fn world_report(session: &Session) -> String {
    let source_name = |symbol: &str| {
        let name = session.names().get(symbol);
        name.map_or(symbol, String::as_str).to_owned()
    };
    let tests = &session.output.tests;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for test in tests {
        let Some(TestInputs::World { through, user }) = &test.inputs else {
            continue;
        };
        let through = source_name(through.as_str());
        let reason = match user {
            Some(user) => format!("{through}, called by {}", source_name(user.as_str())),
            None => through,
        };
        *counts.entry(reason).or_default() += 1;
    }

    let total: usize = counts.values().sum();
    let mut counts: Vec<(String, usize)> = counts.into_iter().collect();
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let rows = counts
        .iter()
        .map(|(reason, count)| format!("\n    {count:>8}  {reason}"));
    format!(
        "{total} of {} tests always run, since they reach something outside the program{}",
        tests.len(),
        rows.collect::<String>()
    )
}

pub fn cmd_test(args: &[String]) -> ExitCode {
    let (asked, rest) = match parse_test_flags(args) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("{message}\n{}", crate::HELP_HINT);
            return ExitCode::from(2);
        }
    };
    let built = match build::build(&rest, true, None) {
        Ok(built) => built,
        Err(code) => return code,
    };
    let tests = &built.session.output.tests;
    if built.reporter.is_timing() {
        eprintln!("{}", world_report(&built.session));
    }
    let mut known = Passed::read(&built.object, passed::key(&built));
    let mut chosen: Vec<usize> = (0..tests.len())
        .filter(|&i| selected(&tests[i], &asked.filters))
        .collect();
    let filtered = tests.len() - chosen.len();
    if !asked.all && !searches(&built.settings) {
        chosen.retain(|&i| !known.has(&tests[i]));
    }
    let skipped = tests.len() - filtered - chosen.len();
    let noun = if chosen.len() == 1 { "test" } else { "tests" };
    built.reporter.status(
        "Running",
        &format!(
            "{} {noun} ({})",
            chosen.len(),
            build::display_path(&built.exe)
        ),
    );
    let mut failures = Vec::new();
    let mut passed = 0;
    run_each(&built.exe, &chosen, |slot, outcome| {
        let test = &tests[chosen[slot]];
        let verdict = judge(outcome);
        known.note(test, verdict.is_ok());
        match verdict {
            Ok(()) => {
                passed += 1;
                println!("{} ... ok", title(test));
            }
            Err(report) => {
                println!("{} ... FAILED", title(test));
                failures.push((test, report));
            }
        }
    });
    known.write(tests);
    if !failures.is_empty() {
        println!("\nfailures:");
        for (test, report) in &failures {
            println!("\n---- {} at {} ----", title(test), test.location);
            print!("{report}");
        }
    }
    let verdict = if failures.is_empty() { "ok" } else { "FAILED" };
    let skipped = match skipped {
        0 => String::new(),
        _ => format!("; {skipped} skipped, since nothing they reach changed"),
    };
    println!(
        "\ntest result: {verdict}. {passed} passed; {} failed; {filtered} filtered out{skipped}",
        failures.len()
    );
    if failures.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// Runs `exe` once per index in `indices`, on as many threads as the
/// machine has, and hands each outcome to `report` in `indices`' order (by
/// position) as soon as it and those before it are in.
fn run_each(exe: &Path, indices: &[usize], mut report: impl FnMut(usize, Result<Output, String>)) {
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(indices.len());
    let next = AtomicUsize::new(0);
    let (send, receive) = mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let send = send.clone();
            let next = &next;
            scope.spawn(move || loop {
                let slot = next.fetch_add(1, Ordering::Relaxed);
                let Some(&index) = indices.get(slot) else {
                    break;
                };
                let outcome = Command::new(exe)
                    .env(TEST_VAR, index.to_string())
                    .output()
                    .map_err(|err| err.to_string());
                if send.send((slot, outcome)).is_err() {
                    break;
                }
            });
        }
        drop(send);
        let mut waiting: Vec<Option<Result<Output, String>>> =
            (0..indices.len()).map(|_| None).collect();
        let mut shown = 0;
        for (slot, outcome) in receive {
            waiting[slot] = Some(outcome);
            while let Some(outcome) = waiting.get_mut(shown).and_then(Option::take) {
                report(shown, outcome);
                shown += 1;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str, namespace: &str) -> TestInfo {
        TestInfo {
            name: name.to_owned(),
            namespace: namespace.to_owned(),
            location: String::new(),
            inputs: None,
        }
    }

    #[test]
    fn an_expected_panic_passes_only_with_its_message() {
        let verdict = |code, stderr: &str| {
            let (own, expected) = split_expectation(stderr);
            (own, failure(Some(code), expected))
        };
        let said = format!("hi\n{PANIC_MARK}gone\0panic: gone\n  at f\n");
        assert_eq!(
            verdict(101, &said),
            ("hi\npanic: gone\n  at f\n".to_owned(), None)
        );
        let other = format!("{PANIC_MARK}gone\0panic: gone away\n");
        assert_eq!(
            verdict(101, &other).1.as_deref(),
            Some("expected the panic `gone`\n")
        );
        // The panic must come after the expectation, and end the program.
        let early = format!("panic: gone\n{PANIC_MARK}gone\0");
        assert!(verdict(101, &early).1.is_some());
        assert!(verdict(1, &said).1.is_some());
        assert_eq!(
            verdict(0, &early).1.as_deref(),
            Some("expected the panic `gone`, but nothing panicked\n")
        );
        // The last expectation counts.
        let twice = format!("{PANIC_MARK}a\0{PANIC_MARK}b\0panic: b\n");
        assert_eq!(verdict(101, &twice), ("panic: b\n".to_owned(), None));
        assert_eq!(verdict(0, "note\n"), ("note\n".to_owned(), None));
        assert_eq!(verdict(101, "panic: x\n").1.as_deref(), Some(""));
    }

    #[test]
    fn filters_split_from_the_rest() {
        let args: Vec<String> = ["--filter=add", "--release", "--all", "--filter=sub", "src"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let (asked, rest) = parse_test_flags(&args).expect("valid");
        assert_eq!(asked.filters, ["add", "sub"]);
        assert!(asked.all);
        assert_eq!(rest, ["--release", "src"]);
        assert!(parse_test_flags(&["--filter=".to_owned()]).is_err());
    }

    #[test]
    fn a_filter_matches_names_and_namespaces() {
        let test = info("adds two numbers", "Math.Integers");
        assert!(selected(&test, &[]));
        assert!(selected(&test, &["two".to_owned()]));
        assert!(selected(&test, &["Integers".to_owned()]));
        assert!(!selected(&test, &["floats".to_owned()]));
        assert_eq!(title(&test), "Math.Integers test \"adds two numbers\"");
        assert_eq!(title(&info("x", "")), "test \"x\"");
    }
}
