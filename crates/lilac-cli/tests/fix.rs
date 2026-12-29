//! `lilac fix` (`docs/roadmap-done.md` 23.3): it makes the fixes that are sure, all
//! of them, and nothing else.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const STANDARD: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/Standard");

/// The project's settings, with `Standard` mounted.
fn manifest() -> String {
    format!(
        "[project]\nroot = \"src\"\n\n[libraries]\nStandard = \"{}\"\n",
        STANDARD.replace('\\', "/")
    )
}

/// A new project called `name` with the files `(path, text)`.
fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("fix")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    let manifest = manifest();
    for (path, text) in [("lilac.toml", manifest.as_str())].iter().chain(files) {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("makes the folder");
        std::fs::write(path, text).expect("writes the file");
    }
    dir
}

fn lilac(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("runs lilac")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace('\r', "")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).replace('\r', "")
}

fn read(dir: &Path, path: &str) -> String {
    std::fs::read_to_string(dir.join(path)).expect("reads the file")
}

/// The names of what is in `dir`, to see that nothing was left there.
fn listed(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).expect("lists the folder");
    let mut names: Vec<String> = entries
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .into_string()
                .expect("a name")
        })
        .collect();
    names.sort();
    names
}

/// Runs `lilac fix` on a project of one file, `text`, and gives the file after it.
fn fixed(name: &str, text: &str) -> (String, Output) {
    let dir = project(name, &[("src/main.lilac", text)]);
    let output = lilac(&dir, &["fix"]);
    (read(&dir, "src/main.lilac"), output)
}

const OLD_MAIN: &str = "using Standard // numbers and text
using Shapes

Speed: enum {
    FAST
    SLOW
}

Pair: object {
    left: Int
    right: Int
}

change: function (value: ref Int) nothing {
    value = 5
}

double: function (value: lent Int) nothing {
    value *= 2
}

apply: function (action: ref function (lent Int) nothing, value: ref Int) nothing {
    action(value)
}

on_change: ref function (Int) () = ref show

show: function (value: Int) nothing {
    print_line($\"{value}\")
}

if @builtin.Target.os == .Linux {
    only_there: function (value: ref Int) nothing {
        change(value)
    }
} else if @builtin.Target.os == .Windows {
    only_there: function (value: ref Int) nothing {
        change(value)
    }
}

main: function () nothing {
    pair: Pair = Pair { left: 1, right : 2 }
    change(pair.left)
    double(pair.right)
    held: ref Int = pair.left
    apply(double, held)

    names: List[String] = List[String].new()
    print_line($\"{pair.left} {names.get_count()} {area(3)}\")
}
";

const NEW_MAIN: &str = "using Standard // numbers and text
using Shapes
using Standard.Collections
using Standard.Io

Speed: either {
    FAST
    SLOW
}

Pair: structure {
    left: Int
    right: Int
}

change: function (value: ref Int) nothing {
    value = 5
}

double: function (value: ref Int) nothing {
    value *= 2
}

apply: function (action: ref function (ref Int) nothing, value: ref Int) nothing {
    action(ref value)
}

on_change: ref function (Int) nothing = ref show

show: function (value: Int) nothing {
    print_line($\"{value}\")
}

if @builtin.Target.os == .Linux {
    only_there: function (value: ref Int) nothing {
        change(ref value)
    }
} else if @builtin.Target.os == .Windows {
    only_there: function (value: ref Int) nothing {
        change(ref value)
    }
}

main: function () nothing {
    pair: Pair = Pair { left = 1, right = 2 }
    change(ref pair.left)
    double(ref pair.right)
    held: ref Int = ref pair.left
    apply(ref double, ref held)

    names: List[String] = List[String].new()
    print_line($\"{pair.left} {names.get_count()} {area(3)}\")
}
";

const OLD_SHAPES: &str = "\u{FEFF}// How big a square is.\r
area: function (side: Int) size: Int {\r
    size = side * side\r
    square: Square = Square { side: side }\r
    grow(square)\r
}\r
\r
Square: object {\r
    side: Int\r
}\r
\r
grow: function (square: ref Square) nothing {\r
    square.side += 1\r
}\r
";

const NEW_SHAPES: &str = "\u{FEFF}using Standard\r
\r
// How big a square is.\r
area: function (side: Int) size: Int {\r
    size = side * side\r
    square: Square = Square { side = side }\r
    grow(ref square)\r
}\r
\r
Square: structure {\r
    side: Int\r
}\r
\r
grow: function (square: ref Square) nothing {\r
    square.side += 1\r
}\r
";

/// The roadmap's "done when": what the language called things before is brought up
/// to date, and there is nothing left for a second run. Every fix is in it, some
/// only found once others are made, and one in an arm no build here picks. The second file has
/// a byte-order mark and Windows' line endings, and keeps them.
#[test]
fn an_old_project_is_brought_up_to_date_once() {
    let files = [
        ("src/main.lilac", OLD_MAIN),
        ("src/Shapes/shapes.lilac", OLD_SHAPES),
    ];
    let dir = project("old", &files);

    let check = lilac(&dir, &["fix", "--check"]);
    assert_eq!(check.status.code(), Some(1), "{}", stderr(&check));
    let would = stdout(&check);
    assert!(
        would.contains("main.lilac:9:7: write `structure`\n"),
        "{would}"
    );
    // By its place now, though a `using` goes in above it first.
    assert!(
        would.contains("main.lilac:44:12: write `ref` to pass a reference to it\n"),
        "{would}"
    );
    assert!(
        would.ends_with("\nwould fix 21 places in 2 files\n"),
        "{would}"
    );
    assert_eq!(read(&dir, "src/main.lilac"), OLD_MAIN);
    assert_eq!(read(&dir, "src/Shapes/shapes.lilac"), OLD_SHAPES);

    let first = lilac(&dir, &["fix"]);
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    assert_eq!(stdout(&first), would.replace("would fix", "fixed"));
    assert_eq!(read(&dir, "src/main.lilac"), NEW_MAIN);
    assert_eq!(read(&dir, "src/Shapes/shapes.lilac"), NEW_SHAPES);
    assert_eq!(listed(&dir.join("src")), ["Shapes", "main.lilac"]);
    assert_eq!(listed(&dir.join("src/Shapes")), ["shapes.lilac"]);

    let second = lilac(&dir, &["fix"]);
    assert_eq!(second.status.code(), Some(0), "{}", stderr(&second));
    assert_eq!(stdout(&second), "nothing to fix\n");
    assert_eq!(read(&dir, "src/main.lilac"), NEW_MAIN);
    assert_eq!(read(&dir, "src/Shapes/shapes.lilac"), NEW_SHAPES);
    let check = lilac(&dir, &["fix", "--check"]);
    assert_eq!(check.status.code(), Some(0), "{}", stderr(&check));

    let checked = lilac(&dir, &["check"]);
    assert_eq!(checked.status.code(), Some(0), "{}", stderr(&checked));
}

/// What the compiler only guesses, and what a person has to choose, is left, each
/// with its error.
#[test]
fn a_guess_or_a_choice_is_left_alone() {
    let cases = [
        ("a misspelled name", "    count: Int = 1\n    x: Int = cuont\n", "did you mean `count`?"),
        ("a stray brace", "    text: String = $\"a } b\"\n", "did you mean `}}`?"),
        ("a move", "    a: Box[Int] = Box[Int].new(1)\n    b: ref Int = ref a.get()\n    c: Box[Int] = a\n    b = 2\n", ""),
        ("a cast", "    x: Float64 = 1.5\n    y: Int = x\n", "to convert it, which may lose something"),
        ("an address", "    x: Int = 1\n    @write(x, 2)\n", "write `ref` to pass its address"),
        ("a missing call", "    x: Int = one\n", "add `ref`"),
        ("a readonly value", "    x: Int => 1\n    change(x)\n", "write `ref` to pass a reference to it"),
        ("any address", "    x: Int = 1\n    y: ref unknown = x as ref unknown\n", "write `ref` to cast"),
    ];
    for (what, body, help) in cases {
        let text = format!(
            "using Standard\nusing Standard.Memory\n\none: function () value: Int {{\n    value = 1\n}}\n\n\
             change: function (value: ref Int) nothing {{\n    value = 2\n}}\n\n\
             main: function () nothing {{\n{body}}}\n"
        );
        let (after, output) = fixed("guess", &text);
        assert_eq!(after, text, "{what}");
        assert_eq!(output.status.code(), Some(1), "{what}: {}", stderr(&output));
        assert!(stdout(&output).starts_with("nothing to fix\n"), "{what}");
        assert!(
            stderr(&output).contains(help),
            "{what}: {}",
            stderr(&output)
        );
    }
}

/// A `ref` stored in a structure has several ways out, none of them sure.
#[test]
fn a_stored_reference_is_left_alone() {
    let text = "using Standard\n\nHolder: structure {\n    value: ref Int\n}\n\nmain: function () nothing {\n}\n";
    let (after, output) = fixed("stored", text);
    assert_eq!(after, text);
    assert!(
        stderr(&output).contains("writes `unsafe ref "),
        "{}",
        stderr(&output)
    );
}

/// A function type wants a `ref`, but not where no reference may be.
#[test]
fn a_fix_that_is_not_all_that_is_wrong_is_not_made() {
    let text = "using Standard\nusing Standard.Collections\n\nAction: alias function () nothing\n\nmain: function () nothing {\n    all: List[Action] = List[Action].new()\n    one: Action = main\n}\n";
    let (after, _) = fixed("function-type", text);
    assert_eq!(
        after,
        text.replace("one: Action = main", "one: ref Action = ref main")
    );
}

/// A name in two namespaces is a choice, and a value's name that only a function has
/// is a missing variable.
#[test]
fn a_using_is_added_only_when_it_is_the_one() {
    let shared = "Thing: structure {\n    size: Int\n}\n";
    let other = "Thing: structure {\n    size: Int\n}\n\nheight: function () value: Int {\n    value = 1\n}\n";
    let main = "using Standard\n\nmain: function () nothing {\n    x: Thing = Thing { size = height }\n}\n";
    let with_standard = |text: &str| format!("using Standard\n\n{text}");
    let dir = project(
        "using",
        &[
            ("src/main.lilac", main),
            ("src/A/a.lilac", &with_standard(shared)),
            ("src/B/b.lilac", &with_standard(other)),
        ],
    );
    let output = lilac(&dir, &["fix"]);
    assert_eq!(read(&dir, "src/main.lilac"), main);
    let shown = stderr(&output);
    for help in ["add `using A`", "add `using B`", "`height` is in `B`"] {
        assert!(shown.contains(help), "{help}: {shown}");
    }
}

/// A library's mistakes are its own project's.
#[test]
fn a_library_is_never_changed() {
    let library = "change: function (value: ref Int) nothing {\n}\n\nInt: object {\n}\n\nuse: function (value: Int) nothing {\n    change(value)\n}\n";
    let main = "main: function () nothing {\n    Tool.change(1)\n}\n";
    let dir = project(
        "library",
        &[("src/main.lilac", main), ("tool/tool.lilac", library)],
    );
    std::fs::write(
        dir.join("lilac.toml"),
        "[project]\nroot = \"src\"\n\n[libraries]\nTool = \"tool\"\n",
    )
    .expect("writes the manifest");
    let output = lilac(&dir, &["fix"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(read(&dir, "tool/tool.lilac"), library);
    assert!(
        stderr(&output).contains("write `structure`"),
        "{}",
        stderr(&output)
    );
}

/// Given a file, only that file changes.
#[test]
fn a_file_argument_is_the_only_file_changed() {
    let main = "using Shapes\n\nHolder: object {\n}\n\nmain: function () nothing {\n}\n";
    let shapes = "Square: object {\n}\n";
    let dir = project(
        "file",
        &[("src/main.lilac", main), ("src/Shapes/s.lilac", shapes)],
    );
    let output = lilac(&dir, &["fix", "src/main.lilac"]);
    assert_eq!(
        read(&dir, "src/main.lilac"),
        main.replace("object", "structure")
    );
    assert_eq!(read(&dir, "src/Shapes/s.lilac"), shapes);
    assert_eq!(output.status.code(), Some(1));
    let left = "1 error left, which `lilac fix` has no sure fix for\n";
    assert!(!stdout(&output).contains(left), "{}", stdout(&output));
}

/// While a file does not parse, what it declares is missing, so no `using` is
/// added for those names.
#[test]
fn names_wait_for_the_files_to_parse() {
    let main = "using Standard\n\nmain: function () nothing {\n    x: List = List { size: 1 }\n}\n\nList: structure {\n    size Int\n}\n";
    let (after, output) = fixed("unparsed", main);
    assert_eq!(after, main.replace("size: 1", "size = 1"));
    assert_eq!(output.status.code(), Some(1));
    let shown = stderr(&output);
    assert!(shown.contains("E001") && !shown.contains("E021"), "{shown}");
}

/// Fixes that leave more errors than there were are taken back, whole.
#[test]
fn a_program_never_gets_more_errors() {
    let main = "using Standard\n\nshow: function (names: List[String]) nothing {\n    names.one()\n    names.two()\n}\n\nmain: function () nothing {\n}\n";
    for _ in 0..2 {
        let (after, output) = fixed("worse", main);
        assert_eq!(after, main);
        assert_eq!(output.status.code(), Some(1));
        assert!(
            stdout(&output).starts_with("nothing to fix\n"),
            "{}",
            stdout(&output)
        );
        let note =
            "note: 1 fix more taken back: the program had 2 errors with them, and 1 error without";
        assert!(stderr(&output).contains(note), "{}", stderr(&output));
    }
}

/// A file that cannot be written stops them all, before any is.
#[test]
fn files_are_written_together_or_not_at_all() {
    let old = "Square: object {\n}\n";
    let main = "Holder: object {\n}\n\nmain: function () nothing {\n}\n";
    let dir = project(
        "readonly",
        &[("src/main.lilac", main), ("src/Shapes/s.lilac", old)],
    );
    let locked = dir.join("src/main.lilac");
    let mut permissions = std::fs::metadata(&locked)
        .expect("its permissions")
        .permissions();
    let writable = permissions.clone();
    permissions.set_readonly(true);
    std::fs::set_permissions(&locked, permissions).expect("locks the file");

    let output = lilac(&dir, &["fix"]);
    std::fs::set_permissions(&locked, writable).expect("unlocks the file");
    assert_eq!(output.status.code(), Some(1));
    assert!(
        stderr(&output).contains("is read-only; nothing was written"),
        "{}",
        stderr(&output)
    );
    assert_eq!(read(&dir, "src/main.lilac"), main);
    assert_eq!(read(&dir, "src/Shapes/s.lilac"), old);
    assert_eq!(listed(&dir.join("src")), ["Shapes", "main.lilac"]);
    assert_eq!(listed(&dir.join("src/Shapes")), ["s.lilac"]);
}

/// The JSON says which fixes are sure, for other tools.
#[test]
fn json_says_which_fixes_are_sure() {
    let text = "Holder: object {\n}\n\nmain: function () nothing {\n    count: Holder = Holder {}\n    x: Holder = cuont\n}\n";
    let dir = project("json", &[("src/main.lilac", text)]);
    let before = stderr(&lilac(&dir, &["check", "--error-format=json"]));
    assert!(
        before.contains("\"replacement\":\"structure\",\"sure\":true"),
        "{before}"
    );
    let after = stderr(&lilac(&dir, &["fix", "--error-format=json"]));
    assert!(
        after.contains("\"replacement\":\"count\",\"sure\":false"),
        "{after}"
    );
}
