//! `lilac-interpret` gives what a build does: the tests of `tests/language` and `tests/standard`, which
//! `testing.rs` runs compiled, run here with no build. (`numeric_differential.rs` and
//! `vectors.rs` compare the numbers.) They go for each system, since what a program does before it asks
//! the system for anything is another thing on each, and none of it needs that system here.

mod support;

#[path = "support/interpret.rs"]
mod interpret;

use lilac_driver::Target;
use lilac_interpret::{End, Interpreter, Limits};

/// How a test ended: `None` when it passed.
type Failure = Option<(String, End)>;

const SYSTEMS: [&str; 3] = [
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-apple-darwin",
];

/// Runs each test of the project in `tests/<name>`, as compiled for `system`.
fn run_tests(name: &str, system: &str, steps: u64) -> Vec<Failure> {
    let root = interpret::repository().join("tests").join(name).join("src");
    let (module, session) =
        interpret::compile(&root, Target::parse(system).expect("a target"), true);
    let is_test = |symbol: &&str| {
        let index = symbol.rsplit_once(".test.").map(|(_, index)| index);
        index.is_some_and(|index| index.bytes().all(|byte| byte.is_ascii_digit()))
    };
    let symbols = module.funcs.iter().map(|func| func.name.as_str());
    let tests: Vec<&str> = symbols.filter(is_test).collect();
    assert!(tests.len() > 200, "{} tests", tests.len());

    let limits = Limits {
        steps,
        ..Limits::default()
    };
    support::parallel(&tests, |test| {
        let mut host = interpret::host();
        // The test alone, with everything set up around it.
        let runner = "Standard.Testing.run".to_owned();
        host.instead.insert(runner, (*test).to_owned());
        let mut interpreter = Interpreter::new(&module, &host, limits);
        let outcome = interpreter.run(".lilac.start");
        let written = String::from_utf8_lossy(&interpreter.written);
        let has_passed = match &outcome.end {
            End::Exited(0) => true,
            End::Panicked(_) => panicked_as_expected(&written),
            _ => false,
        };
        let place = outcome.calls.iter().find(|call| call.0 == *test);
        let place = place.and_then(|call| session.source_map.location(call.1));
        (!has_passed).then(|| (place.unwrap_or_default(), outcome.end))
    })
}

/// `lilac test`'s rule: the message that the test expects, a NUL, then the panic with it.
fn panicked_as_expected(written: &str) -> bool {
    let expected = written.split_once("lilac-test expects panic\0");
    let expected = expected.and_then(|(_, rest)| rest.split_once('\0'));
    expected.is_some_and(|(message, rest)| rest.contains(&format!(": {message}")))
}

#[test]
fn every_test_of_the_language_passes() {
    for system in SYSTEMS {
        let ends = run_tests("language", system, 500_000_000);
        let failures: Vec<_> = ends.into_iter().flatten().collect();
        assert!(failures.is_empty(), "{system}: {failures:#?}");
    }
}

#[test]
fn no_test_of_the_library_has_another_outcome() {
    for system in SYSTEMS {
        check_the_library(system);
    }
}

fn check_the_library(system: &str) {
    let ends = run_tests("standard", system, 20_000_000);
    let all = ends.len();
    let passed = ends.iter().filter(|end| end.is_none()).count();
    let mut wrong: Vec<_> = ends.into_iter().flatten().collect();
    // Threads, files and clocks aren't known, and some tests take a build's speed.
    wrong.retain(|(_, end)| !matches!(end, End::NotKnown(_) | End::TooLong | End::TooMuchMemory));
    // These say how many inputs they want, which `Testing.run` keeps, and get fewer without it.
    wrong.retain(|(place, end)| {
        let wants_more = place.starts_with("MadeUp/") || place.starts_with("Math/shapes.lilac");
        !(wants_more && matches!(end, End::Panicked(_)))
    });
    assert!(wrong.is_empty(), "{system}: {wrong:#?}");
    println!("{system}: {passed} of {all} tests ran to their end");
    assert!(passed > 600, "{system}: only {passed} passed");
}
