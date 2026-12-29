//! What `lilac test` makes of a test with made-up inputs that fails
//! (`Standard.Testing.for_any`, `docs/made-up-inputs-plan.md`): the smallest
//! input that fails, as code that can be pasted, however the test ends.

mod support;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A type, when the test fails (`fails` over `input`), and the input that has
/// to be shown: the one a person would have picked.
type Case = (&'static str, &'static str, &'static str);

const CASES: &[Case] = &[
    ("Int", "input > 41", "42"),
    ("Int", "input < -41", "-42"),
    ("Int", "input > 1000000", "1000001"),
    ("Int32", "input == Int32.MIN", "-2147483648"),
    ("Uint8", "input % 7 == 6", "6"),
    ("Bool", "input", "true"),
    ("Float64", "input > 2.0", "3.0"),
    ("Float64", "input > 2.0 and input < 3.0", "2.1"),
    ("Float32", "input < -0.5", "-1.0"),
    ("Bits8", "input.get(3)", "(8 as Uint8).to_bits()"),
    ("Scalar", "input.value() > 0x7F", "'é'"),
    ("Character", "input == (\"é\" as String).character_at(0)", "(\"é\" as String).character_at(0)"),
    // Lists: how many there are, what is in them, and two that go together.
    ("List[Int]", "input.get_count() > 2", "List[Int] { 0, 0, 0 }"),
    ("List[Int]", "largest(input) >= 1000", "List[Int] { 1000 }"),
    ("List[Int]", "total(input) > 100", "List[Int] { 101 }"),
    ("List[Uint16]", "has_twice(input)", "List[Uint16] { 5, 5 }"),
    ("List[Int]", "not is_sorted(input)", "List[Int] { 0, -1 }"),
    ("List[List[Int]]", "input.get_count() > 1 and input.get(1).get_count() > 0", "List[List[Int]] { List[Int].new(), List[Int] { 0 } }"),
    ("Array[Int, 3]", "input.get(2) > 5", "Array[Int, 3] { 0, 0, 6 }"),
    // Texts.
    ("String", "input.get_count() > 3", "\"aaaa\""),
    ("String", "input.contains(\"\\n\")", "\"\\n\""),
    ("String", "input.contains(\"\\\"\")", "\"\\\"\""),
    ("String", "input.contains(\"\\\\\")", "\"\\\\\""),
    ("String", "input.contains(\"\\u{200d}\")", "\"\\u{200d}\""),
    // Maps and sets, whose keys can't repeat.
    ("Map[String, Int]", "input.get_count() > 1", "Map[String, Int] { .of(\"\", 0), .of(\"a\", 0) }"),
    ("Map[Int, Bool]", "input.contains(3)", "Map[Int, Bool] { .of(3, false) }"),
    ("Set[Uint8]", "input.contains(9)", "Set[Uint8] { 9 }"),
    // What is in something else.
    ("Optional[Int]", "input.is_some()", ".Some(0)"),
    ("Optional[Optional[Int]]", "input.is_some() and input != .Some(.None)", ".Some(.Some(0))"),
    ("Box[Int]", "input.read() > 9", "Box[Int].new(10)"),
    ("Shape", "input == .Square", ".Square"),
    ("Shape", "is_round(input)", ".Round(0.0)"),
    ("Card", "input.cost > 3 and input.name.get_count() > 1", "Card { name = \"aa\", cost = 4, shape = .Empty }"),
    ("Card", "input.shape == .Named(\"b\")", "Card { name = \"\", cost = 0, shape = .Named(\"b\") }"),
    // The one that fails is inside another.
    ("Tree", "sum(input) > 76", "Tree { value = 77, left = .None, right = .None }"),
    ("Tree", "input.left.is_some() and input.right.is_some()", "Tree { value = 0, left = .Some(Box[Tree].new(Tree { value = 0, left = .None, right = .None })), right = .Some(Box[Tree].new(Tree { value = 0, left = .None, right = .None })) }"),
];

const SHARED: &str = r"using Standard
using Standard.Collections
using Standard.Testing

main: function () nothing {}

Shape: either {
    Empty
    Square
    Round: Float32
    Named: String
}

Card: structure {
    name: String
    cost: Int
    shape: Shape
}

Tree: structure {
    value: Int
    left: Optional[Box[Tree]]
    right: Optional[Box[Tree]]
}

is_round: function (shape: readonly Shape) is: Bool {
    is = match shape {
        .Round => true
    } else false
}

sum: function (tree: readonly Tree) total: Int {
    total = tree.value % 1000

    if tree.left.read() -> left: readonly Box[Tree] {
        total += sum(left.read())
    }

    if tree.right.read() -> right: readonly Box[Tree] {
        total += sum(right.read())
    }
}

largest: function (numbers: List[Int]) most: Int {
    most = 0
    numbers.for_each((number: ref Int) { most = most.max(number) })
}

total: function (numbers: List[Int]) sum: Int {
    sum = 0
    numbers.for_each((number: ref Int) { sum += number % 1000 })
}

has_twice: function (numbers: List[Uint16]) is: Bool {
    is = false
    at: Int = 0

    loop if at < numbers.get_count() {
        number: Uint16 = numbers.get(at)
        numbers.remove(at)
        is = is or (number > 4 and numbers.contains(number))
        numbers.insert(at, number)
        at += 1
    }
}

is_sorted: function (numbers: List[Int]) is: Bool {
    is = true
    at: Int = 1

    loop if at < numbers.get_count() {
        is = is and numbers.get(at - 1) <= numbers.get(at)
        at += 1
    }
}
";

/// A project of its own in `name`, with this code, over the repository's
/// `Standard`.
fn project(name: &str, code: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("made_up")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).expect("a folder can be made");
    let library = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let library = library.display().to_string().replace('\\', "/");
    let manifest = format!(
        "[project]\nname = \"{name}\"\nroot = \"src\"\n\n[libraries]\nStandard = \"{library}\"\n"
    );
    std::fs::write(dir.join("lilac.toml"), manifest).expect("a file can be written");
    std::fs::write(dir.join("src/main.lilac"), code).expect("a file can be written");
    dir
}

/// What `lilac test` with `args` says of it.
fn run(dir: &Path, sysroot: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .arg("test")
        .args(args)
        .current_dir(dir)
        .env("LILAC_SYSROOT", sysroot)
        .output()
        .expect("lilac runs");
    let text = [output.stdout, output.stderr].concat();
    String::from_utf8_lossy(&text).replace("\r\n", "\n")
}

/// What is said of the failure of the test `name`.
fn report<'t>(said: &'t str, name: &str) -> &'t str {
    let (_, rest) = said
        .split_once(&format!("\n---- test \"{name}\" at "))
        .unwrap_or_else(|| panic!("`{name}` didn't fail:\n{said}"));
    let end = rest.find("\n---- ").or_else(|| rest.find("\ntest result:"));
    &rest[..end.unwrap_or(rest.len())]
}

/// Each planted mistake is shown with the smallest input there is, and that
/// fails too when it is pasted into a test.
#[test]
fn the_smallest_input_is_shown_as_code() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };

    let (mut tests, mut pasted) = (SHARED.to_owned(), SHARED.to_owned());
    for (index, (ty, fails, _)) in CASES.iter().enumerate() {
        let check = format!(
            "\ncheck_{index}: function (input: {ty}) nothing {{\n    if {fails} {{ fail_with(\"planted\") }}\n}}\n"
        );
        tests.push_str(&check);
        pasted.push_str(&check);
        let _ = write!(
            tests,
            "\ntest \"case {index}\" {{\n    for_any((input: {ty}) {{ check_{index}(input) }})\n}}\n"
        );
    }

    // Some of these are one input in thousands.
    let said = run(&project("cases", &tests), &sysroot, &["--inputs=20000"]);
    let mut wrong = String::new();
    for (index, (ty, fails, wanted)) in CASES.iter().enumerate() {
        let report = report(&said, &format!("case {index}"));
        let start = format!("    input: {ty} = ");
        let shown = report.lines().find_map(|line| line.strip_prefix(&start));
        let shown = shown.unwrap_or_else(|| panic!("no input for `{fails}`:\n{report}"));
        if shown != *wanted {
            let _ = writeln!(
                wrong,
                "{ty}, {fails}:\n  shown:  {shown}\n  wanted: {wanted}"
            );
        }
        let _ = write!(
            pasted,
            "\ntest \"case {index}\" {{\n    input: {ty} = {shown}\n    expect_panic(\"planted\")\n    check_{index}(input)\n}}\n"
        );
    }
    assert!(wrong.is_empty(), "{wrong}");

    let said = run(&project("pasted", &pasted), &sysroot, &[]);
    let all = format!("test result: ok. {} passed; 0 failed", CASES.len());
    assert!(said.contains(&all), "{said}");
}

const ENDINGS: &str = r#"
test "a trap" {
    for_any((input: List[Bool]) { if input.get_count() > 2 { @trap() } })
}

test "a stack that runs out" {
    for_any((input: List[Bool]) { if input.get_count() > 2 { Io.print_line($"{deeper(1)}") } })
}

test "a loop without end" {
    for_any((input: List[Bool]) { loop if input.get_count() > 2 {} })
}

test "one that isn't the same each time" {
    for_any((_input: Int) {
        // The file is there the first time only.
        if Io.read_file("once.txt") -> _found: String {
            Io.remove_file("once.txt") else { fail_with("it stays") }
            fail_with("planted")
        }
    })
}

test "values taken one by one" {
    for_any_from((from: ref MadeUp) {
        low: Int = from.int_in(Range.of(0, 100))
        share: Float64 = from.float_in(-1.0, 1.0)
        name: String = from.any[String]()
        expect(low < 30 or share < 0.5 or name.is_empty())
    })
}

test "the second of two" {
    for_any((_input: Int) {})
    for_any((input: Int) { expect(input < 12) })
}

test "one that fails without any" {
    for_any((_input: Int) {})
    fail_with("after them")
}

test "one that has to panic" {
    expect_panic("planted")
    for_any((input: Int) { if input > 3 { fail_with("planted") } })
}

deeper: function (n: Int) Int => deeper(n + 1) + 1
"#;

/// However a test ends, the input it had is shown, with how to try it again.
#[test]
fn every_way_to_fail_shows_the_input() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let code = format!(
        "using Standard.Io as Io
{SHARED}{ENDINGS}"
    );
    let dir = project("endings", &code);
    std::fs::write(dir.join("once.txt"), "x").expect("a file can be written");
    let said = run(&dir, &sysroot, &[]);

    // Nothing smaller is looked for where the program is gone.
    for name in ["a trap", "a stack that runs out", "a loop without end"] {
        let report = report(&said, name);
        assert!(
            report.contains("    input: List[Bool] = List[Bool] { "),
            "{report}"
        );
        let again =
            format!("The input is from seed 1. To run it again: lilac test --filter=\"{name}\"\n");
        assert!(report.contains(&again), "{report}");
    }
    let endless = report(&said, "a loop without end");
    assert!(
        endless.contains("(stopped)\nIt was stopped after 20 seconds with this one input.\n"),
        "{endless}"
    );

    let changing = report(&said, "one that isn't the same each time");
    assert!(changing.contains("panic: planted\n"), "{changing}");
    assert!(
        changing.contains("so it isn't the same each time.\n"),
        "{changing}"
    );

    let several = report(&said, "values taken one by one");
    let shown =
        "with these made-up values:\n    Int: 30\n    Float64: 1.0\n    String: \"a\"\npanic: ";
    assert!(several.contains(shown), "{several}");

    let second = report(&said, "the second of two");
    assert!(second.contains("    input: Int = 12\n"), "{second}");

    let after = report(&said, "one that fails without any");
    assert!(after.contains("panic: after them\n"), "{after}");
    assert!(!after.contains("input"), "{after}");

    assert!(
        said.contains("test \"one that has to panic\" ... ok\n"),
        "{said}"
    );
    assert!(!said.contains("lilac-test"), "{said}");
}

const RARE: &str = r#"
test "seldom wrong" {
    for_any((input: Uint32) { expect(input < 5000 or input > 5100) })
}

test "never wrong" {
    for_any((input: Uint32) { expect(input / 2 <= input) })
}

Job: structure {
    run: function (self) nothing {}
}

test "one with a thread always runs" {
    Threads.Thread[Job].start(Job {}).join()
}
"#;

/// The inputs are the same each time, `--seed` and `--inputs` ask for others,
/// and a test that passed is skipped like any other.
#[test]
fn other_inputs_are_tried_when_asked() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = project(
        "rare",
        &format!("using Standard.Threads as Threads\n{SHARED}{RARE}"),
    );

    let said = run(&dir, &sysroot, &[]);
    assert!(said.contains("test result: ok. 3 passed"), "{said}");
    let said = run(&dir, &sysroot, &[]);
    assert!(
        said.contains("1 passed; 0 failed; 0 filtered out; 2 skipped"),
        "{said}"
    );

    let asked = ["--seed=7", "--inputs=20000"];
    let said = run(&dir, &sysroot, &asked);
    assert!(
        said.contains("test result: FAILED. 2 passed; 1 failed"),
        "{said}"
    );
    let found = report(&said, "seldom wrong");
    assert!(found.contains("    input: Uint32 = 5000\n"), "{found}");
    let again = "The input is from seed 7. To run it again: lilac test --filter=\"seldom wrong\" --seed=7 --inputs=20000\n";
    assert!(found.contains(again), "{found}");
    assert_eq!(
        run(&dir, &sysroot, &asked).lines().last(),
        said.lines().last()
    );

    // The usual inputs still pass, and that is what was noted.
    let said = run(&dir, &sysroot, &[]);
    assert!(
        said.contains("1 passed; 0 failed; 0 filtered out; 2 skipped"),
        "{said}"
    );
}
