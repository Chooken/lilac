//! `lilac report` (`docs/roadmap-done.md` 21.5): what each report lists, and that
//! it is never an error.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PROGRAM: &str = "using Standard
using Standard.Io
using Standard.Collections

Shape: either {
    Circle: Int
    Named: String
    Empty
}

Holder: structure {
    back: unsafe ref Int
}

take: function (names: List[String]) count: Int {
    count = names.get_count()
}

show: function (shape: Shape) nothing {
    match shape {
        .Named -> name: String {
            print_line(name)
        }
    }

    match shape {
        .Empty {
            print_line(\"empty\")
        }
    } else {
    }
}

twice[T]: function (value: T) both: List[T] {
    both = List[T].new()
    both.add(value)
    both.add(value)
}

main: function () nothing {
    names: List[String] = List[String].new()
    text: String = \"abc\"
    names.add(text)
    text += text
    show(.Named(@move(text)))
    print_line($\"{take(names)} {take(names)}\")
    print_line($\"{twice(1 as Int).get_count()} {twice(\"a\" as String).get_count()}\")

    count: Int = 1
    address: ref unknown = ref count as ref unknown
    again: ref Int = ref count as ref unknown as ref Int
    @write(ref again, 5)
    print_line($\"{@ptr_to_address(address) == 0x0}\")

    shared: Shared[List[String]] = Shared[List[String]].new(names)
    first: ref String = ref shared.value().get(0)
    other: Shared[List[String]] = shared
    word: String = \"b\"
    other.value().add(word)
    print_line(word)
    print_line(first)
}
";

fn report(what: &str, program: &Path, args: &[&str]) -> Output {
    let library = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/Standard");
    Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["report", what])
        .arg(program.file_name().expect("a name"))
        .current_dir(program.parent().expect("a folder"))
        .arg(format!("--lib=Standard={library}"))
        .args(args)
        .output()
        .expect("runs lilac")
}

/// A folder of the test's own with `text` as its program.
fn program(name: &str, text: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("report");
    std::fs::create_dir_all(&dir).expect("makes the folder");
    let file = dir.join(format!("{name}.lilac"));
    std::fs::write(&file, text).expect("writes the program");
    file
}

/// What the report lists: for each place, its line's text and what it says.
fn places(output: &Output) -> Vec<(String, String)> {
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
    let (listed, _) = text.split_once("\n\n").expect("a summary");
    let lines: Vec<&str> = PROGRAM.lines().collect();
    let place = |line: &str| {
        let mut parts = line.splitn(4, ':');
        let _file = parts.next();
        let number: usize = parts.next()?.parse().ok()?;
        let _column = parts.next();
        let says = parts.next()?.trim().to_owned();
        Some((lines[number - 1].trim().to_owned(), says))
    };
    let places = listed.lines().map(|line| place(line).expect(line));
    places.collect()
}

fn expect(what: &str, wanted: &[(&str, &str)]) {
    let found = places(&report(what, &program(what, PROGRAM), &[]));
    let found: Vec<(&str, &str)> = found
        .iter()
        .map(|(line, says)| (line.as_str(), says.as_str()))
        .collect();
    assert_eq!(found, wanted, "{found:#?}");
}

/// One with an `else`, though empty, is meant.
#[test]
fn matches_that_leave_variants_out() {
    let says = "a `match` does nothing for `.Circle`, `.Empty`";
    expect("matches", &[("match shape {", says)]);
}

#[test]
fn places_that_rest_on_their_author() {
    expect(
        "unsafe",
        &[
            (
                "back: unsafe ref Int",
                "stores an `unsafe ref`: `Holder.back`",
            ),
            (
                "address: ref unknown = ref count as ref unknown",
                "hands an address out as `ref unknown` (in `main`)",
            ),
            (
                "again: ref Int = ref count as ref unknown as ref Int",
                "casts, unchecked, to `ref Standard.Int` (in `main`)",
            ),
            ("@write(ref again, 5)", "raw memory: `@write` (in `main`)"),
        ],
    );
}

/// The copies are those the generated code makes.
#[test]
fn copies_that_run_a_hook_and_moves() {
    const TEXT: &str = "`Standard.String`";
    const NAMES: &str = "`Standard.Collections.List[Standard.String]`";
    let copies = |ty: &str, place: &str| format!("copies, with its hook, a {ty} (in `{place}`)");
    let moves = |ty: &str, place: &str| format!("moves a {ty} (in `{place}`)");
    let calls = "print_line($\"{take(names)} {take(names)}\")";
    let shared = "shared: Shared[List[String]] = Shared[List[String]].new(names)";
    let wanted = [
        (".Named -> name: String {", copies(TEXT, "show")),
        ("both.add(value)", copies(TEXT, "twice")),
        ("both.add(value)", moves(TEXT, "twice")),
        ("names.add(text)", copies(TEXT, "main")),
        (
            "text += text",
            format!("may copy, with its hook, a {TEXT} (in `main`)"),
        ),
        (calls, copies(NAMES, "main")),
        (calls, copies(NAMES, "main")),
        (shared, moves(NAMES, "main")),
        (
            "other: Shared[List[String]] = shared",
            copies(
                "`Standard.Shared[Standard.Collections.List[Standard.String]]`",
                "main",
            ),
        ),
        ("other.value().add(word)", copies(TEXT, "main")),
    ];
    let wanted: Vec<(&str, &str)> = wanted
        .iter()
        .map(|(line, says)| (*line, says.as_str()))
        .collect();
    expect("copies", &wanted);
}

/// The libraries are counted, and listed when asked for.
#[test]
fn libraries_are_left_out_unless_asked_for() {
    let file = program("libraries", PROGRAM);
    let short = report("unsafe", &file, &[]);
    let short = String::from_utf8_lossy(&short.stdout).into_owned();
    assert!(short.contains("more in libraries"), "{short}");
    assert!(!short.contains("Standard/"), "{short}");

    let long = report("unsafe", &file, &["--verbose"]);
    let long = String::from_utf8_lossy(&long.stdout).into_owned();
    assert!(long.contains("Standard/Heap/"), "{long}");
    assert!(!long.contains("more in libraries"), "{long}");
}

#[test]
fn what_is_no_report_or_no_program_is_an_error() {
    let file = program("wrong", "main: function () nothing { missing() }\n");
    let output = report("copys", &file, &[]);
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{said}");
    assert!(said.contains("did you mean `copies`?"), "{said}");

    let output = report("copies", &file, &[]);
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{said}");
    assert!(said.contains("E021"), "{said}");
}
