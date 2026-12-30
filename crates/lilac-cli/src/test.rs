//! `lilac test`: build the program's `test "name" { … }` blocks into a test
//! executable (`<name>-test`, in the build folder like `lilac build`'s),
//! then run it once per test, in parallel, naming the test by its index in
//! the environment variable `LILAC_TEST` ([`crate::made_up`], which knows
//! the tests that try made-up inputs). A test passes when its process
//! exits 0; a panic is an abort, so each test needs a process of its own.
//! One that called `Standard.Testing.expect_panic` wrote `PANIC_MARK` and
//! the message to standard error, and passes when it then panicked with
//! that message.
//! The tests of mounted libraries are not run, nor is one that passed before
//! when nothing it reaches has changed since ([`crate::passed`]).

use std::collections::BTreeMap;
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use lilac_driver::{Session, TestInfo, TestInputs};

use crate::build;
use crate::looks::looks_of;
use crate::made_up::{self, Ended, Inputs};
use crate::passed::{self, Passed};
use crate::unchanged::searches;

/// What `Standard.Testing.expect_panic` writes to standard error, before
/// the message it expects and another NUL.
const PANIC_MARK: &str = "lilac-test expects panic\0";

/// The exit code of a panic.
pub const PANIC_CODE: i32 = 101;

/// What a test that passed said it looked at, `None` when that can't be read, or
/// else what to say of it.
type Verdict = Result<Option<Vec<Vec<u8>>>, String>;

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

/// Whether `stderr`, without its whole marks, still holds a part of one: what the test
/// looked at isn't known then.
pub fn holds_torn_mark(stderr: &str) -> bool {
    let (own, _) = split_expectation(stderr);
    own.contains('\0') || own.contains("lilac-test ")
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
fn judge(ended: &Ended) -> Result<(), String> {
    let (own, expected) = split_expectation(&ended.stderr);
    let Some(why) = failure(ended.code, expected) else {
        return Ok(());
    };
    Err(format!("{}{own}{why}({})\n", ended.stdout, ended.how))
}

/// Which tests to run.
#[derive(Debug, Default)]
struct Asked {
    /// `--filter=`s: those whose name or namespace holds one, or every test.
    filters: Vec<String>,
    /// `--all`: also those that can only pass again.
    all: bool,
    /// `--seed=` and `--inputs=`: which made-up inputs, for the tests that
    /// try any.
    inputs: Inputs,
}

/// Splits `--filter=TEXT` (any number), `--all`, `--seed=N` and `--inputs=N`
/// off `args`.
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
        } else if let Some(text) = arg.strip_prefix("--seed=") {
            let seed = text.parse();
            asked.inputs.seed = Some(seed.map_err(|_| "--seed= needs a whole number")?);
        } else if let Some(text) = arg.strip_prefix("--inputs=") {
            let count = text.parse().ok().filter(|&count| count > 0);
            asked.inputs.count = Some(count.ok_or("--inputs= needs a number from 1 up")?);
        } else {
            rest.push(arg.clone());
        }
    }
    asked.inputs.others.clone_from(&rest);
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

/// How many tests run since something they looked at is another one now, by its path or name.
fn changed_report(changed: impl Iterator<Item = String>) -> String {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for path in changed {
        *counts.entry(path).or_default() += 1;
    }
    if counts.is_empty() {
        return String::new();
    }

    let total: usize = counts.values().sum();
    let mut counts: Vec<(String, usize)> = counts.into_iter().collect();
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let rows = counts
        .iter()
        .map(|(path, count)| format!("    {count:>8}  {path}\n"));
    format!(
        "{total} run again for what they look at, which changed or was new\n{}",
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
    let built = match build::build(&rest, build::Purpose::Test, None) {
        Ok(built) => built,
        Err(code) => return code,
    };
    let tests = &built.session.output.tests;
    if built.reporter.is_timing() {
        eprintln!("{}", world_report(&built.session));
    }
    let mut chosen: Vec<usize> = (0..tests.len())
        .filter(|&i| selected(&tests[i], &asked.filters))
        .collect();
    let filtered = tests.len() - chosen.len();
    // Passing with other inputs says nothing of the usual ones.
    let is_usual = !asked.inputs.are_asked();
    let asked_for = chosen.iter().map(|&i| &tests[i]);
    let mut known = Passed::read(&built.object, passed::key(&built), asked_for);
    if built.reporter.is_timing() {
        let changed = chosen.iter().filter_map(|&i| known.change(&tests[i]));
        eprint!("{}", changed_report(changed));
    }
    if is_usual && !asked.all && !searches(&built.settings) {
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
    let mut ended = Vec::new();
    let mut passed = 0;
    let run =
        |index: usize| made_up::run(&built.exe, index, &tests[index].name, &asked.inputs, judge);
    run_each(&chosen, run, |slot, verdict| {
        let test = &tests[chosen[slot]];
        if is_usual {
            let looked = verdict
                .as_ref()
                .ok()
                .and_then(Option::as_deref)
                .and_then(looks_of);
            ended.push((test, looked));
        }
        match verdict {
            Ok(_) => {
                passed += 1;
                println!("{} ... ok", title(test));
            }
            Err(report) => {
                println!("{} ... FAILED", title(test));
                failures.push((test, report));
            }
        }
    });
    if is_usual {
        known.note(ended);
        known.write(tests);
    }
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

/// Calls `run` with each index in `indices`, on as many threads as the
/// machine has, and hands each verdict to `report` in `indices`' order (by
/// position) as soon as it and those before it are in.
fn run_each(
    indices: &[usize],
    run: impl Fn(usize) -> Verdict + Sync,
    mut report: impl FnMut(usize, Verdict),
) {
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(indices.len());
    let next = AtomicUsize::new(0);
    let (send, receive) = mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let send = send.clone();
            let (next, run) = (&next, &run);
            scope.spawn(move || loop {
                let slot = next.fetch_add(1, Ordering::Relaxed);
                let Some(&index) = indices.get(slot) else {
                    break;
                };
                if send.send((slot, run(index))).is_err() {
                    break;
                }
            });
        }
        drop(send);
        let mut waiting: Vec<Option<Verdict>> = vec![None; indices.len()];
        let mut shown = 0;
        for (slot, verdict) in receive {
            waiting[slot] = Some(verdict);
            while let Some(verdict) = waiting.get_mut(shown).and_then(Option::take) {
                report(shown, verdict);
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
    fn a_part_of_a_mark_shows() {
        assert!(!holds_torn_mark("a line\n"));
        assert!(!holds_torn_mark(&format!(
            "a{PANIC_MARK}gone\0panic: gone\n"
        )));
        for torn in [
            format!("{PANIC_MARK}gone"),
            format!("{}contents a", crate::looks::LOOK_MARK),
            "lilac-tesomebodyst looks at\0contents a\0".to_owned(),
            "lilac-test looks".to_owned(),
        ] {
            assert!(holds_torn_mark(&torn), "{torn:?}");
        }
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
        assert!(!asked.inputs.are_asked());
        let args = ["--seed=-3", "--inputs=9"].map(str::to_owned);
        let (asked, rest) = parse_test_flags(&args).expect("valid");
        assert_eq!((asked.inputs.seed, asked.inputs.count), (Some(-3), Some(9)));
        assert!(rest.is_empty());
        for wrong in ["--filter=", "--seed=x", "--inputs=0", "--inputs="] {
            assert!(parse_test_flags(&[wrong.to_owned()]).is_err(), "{wrong}");
        }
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
