//! `lilac test` skips a test that passed when nothing it reaches has changed
//! since (`docs/roadmap-done.md` 23.1). Each edit here is tried with skipping and with
//! `--all`: the failures are the same, and only the tests named beside it ran.

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// A project of one test for each way a test can depend on something, over a copy
/// of `Standard` that an edit may change too.
struct Project {
    dir: PathBuf,
    sysroot: PathBuf,
}

const MANIFEST: &str = "[project]
name = \"game\"
root = \"src\"
usings = [\"Standard\", \"Standard.Collections\", \"Standard.Testing\"]

[libraries]
Standard = \"Standard\"

[test]
varying = [\"mood\"]
";

const MAIN: &str = r#"using Standard.Heap as Heap
using Standard.Io as Io
using Rules

mood: Int = 1

test "a constant" {
    expect_equal[Int](DOUBLED, 6)
}

test "an embedded file" {
    expect_equal[Int](String.new(@embed_file("words.txt")).get_count(), 5)
}

test "a global variable" {
    expect_equal[Int](lives, 3)
}

test "which global variable" {
    set_gold()
    expect_equal[Int](gold, 7)
}

test "an inlined function" {
    expect_equal[Int](twice(4), 8)
}

test "a hook" {
    sum: Meters = Meters { count = 1 } + Meters { count = 2 }
    expect_equal[Int](sum.count, 3)
}

test "a hook that drops" {
    {
        _noisy: Noisy = Noisy { number = 1 }
    }
    expect_equal[Int](dropped, 1)
}

test "a generic" {
    expect_equal[Int](larger[Int](3, 5), 5)
}

test "a function in a table" {
    expect_equal[Int](rules.score(2), 20)
}

test "a function by its address" {
    expect_equal[Int](apply(ref bonus), 11)
}

test "a layout" {
    expect_equal[Int](@size_of(Player) as Int, 16)
}

test "a layout behind a reference" {
    holder: Holder = Holder { held = 1 }
    expect_equal[Int](size_of_held(ref holder), 8)
}

test "a number of a variant" {
    expect(@tag(Color.Green) == 0x1)
}

test "a closure" {
    expect_equal[Int](applied(function (x: Int) Int => x + 1), 3)
}

test "a format" {
    expect_text($"<{Meters { count = 4 }}>", "<4 m>")
}

test "an allocator" {
    numbers: List[Int] = List[Int].new_using(counted())
    numbers.add(1)
    expect_equal[Int](allocations, 1)
}

test "the default allocator" {
    numbers: List[Int] = List[Int].new()
    numbers.add(1)
    expect_equal[Int](numbers.get_count(), 1)
}

test "a panic it expects" {
    expect_panic("out of gold")
    spend(9)
}

test "text that looks like a place" {
    expect_text(PLACE, "  at f (rules.lilac:1:1)\n")
}

test "a file" {
    text: String = ""
    if Io.read_file("weather.txt") -> found: String {
        text = found
    }
    expect_text(text, "sun")
}

test "a comment" {
    expect_text(@type_doc(Rules), "How points are counted.")
}

test "a variable that varies" {
    expect_equal[Int](mood, 1)
}
"#;

/// The one test that sees which line it is on.
const PLACES: &str = r#"test "where it is" {
    expect_text(@trace_site(0x0), "  at test \"where it is\" (places.lilac:2:17)\n")
}
"#;

const RULES: &str = r#"using Standard.Heap as Heap

LIMIT: Int => 3
DOUBLED: Int => LIMIT * 2
PLACE: @byte_buffer => "  at f (rules.lilac:1:1)\n"

lives: Int = 3
gold: Int = 0
silver: Int = 0
dropped: Int = 0
allocations: Int = 0

set_gold: function () nothing {
    gold = 7
}

twice: function (x: Int) Int => x * 2

unused_by_tests: function (x: Int) Int => x * 100

Meters: structure {
    count: Int
}

@add: function (a: Meters, b: Meters) Meters => Meters { count = a.count + b.count }

@format: function (value: readonly Meters, out: ref Formatter) nothing {
    out.write($"{value.count} m")
}

Noisy: structure {
    number: Int

    @on_drop: function (self) nothing {
        dropped += self.number
    }
}

larger[T]: function (a: T, b: T) most: T {
    most = a
    if b > a {
        most = b
    }
}

/// How points are counted.
Rules: structure {
    /// The points for one.
    score: ref function (x: Int) Int
}

rules: Rules = Rules { score = ref tenfold }

tenfold: function (x: Int) Int => x * 10

apply: function (change: ref function (x: Int) Int) Int => change(1)

bonus: function (x: Int) Int => x + 10

applied: function (change: function (x: Int) Int) Int => change(2)

Player: structure {
    health: Int
    mana: Int
}

Holder: structure {
    held: Int
}

size_of_held: function (holder: readonly Holder) size: Int {
    size = @size_of(Holder) as Int
}

Color: either {
    Red
    Green
}

Counted: structure {
    number: Int

    ALLOCATOR_TABLE: ref Heap.AllocatorTable[Counted] => ref counted_table

    allocate: function (self, size: Int, alignment: Int) memory: ref unknown {
        allocations += 1
        memory = Heap.get_default_allocator().allocate_raw(size, alignment)
    }

    reallocate: function (self, old: ref unknown, old_size: Int, size: Int, alignment: Int) memory: ref unknown {
        memory = Heap.get_default_allocator().reallocate_raw(old, old_size, size, alignment)
    }

    free: function (self, memory: ref unknown, size: Int, alignment: Int) nothing {
        Heap.get_default_allocator().free_raw(memory, size, alignment)
    }
}

counted_table: Heap.AllocatorTable[Counted] = Heap.AllocatorTable[Counted] {
    allocate = ref Counted.allocate
    reallocate = ref Counted.reallocate
    free = ref Counted.free
}

the_counted: Counted = Counted { number = 0 }

counted: function () Heap.Allocator => Heap.Allocator.unsafe_from[Counted](ref the_counted)

spend: function (amount: Int) nothing {
    if amount > gold {
        @panic("out of gold")
    }
}
"#;

/// One edit: its file, the text it replaces, and the text it puts there.
type Edit = (&'static str, &'static str, &'static str);

/// Edits made together, and the tests that then run beside those that always do.
/// Each test named is there for one of them, so one that goes unseen shows.
struct Group {
    what: &'static str,
    edits: &'static [Edit],
    runs: &'static [&'static str],
}

/// The test that reads the world. Which files one reads is known
/// (`files_tests_read.rs`).
const ALWAYS: [&str; 1] = ["a variable that varies"];

const MAIN_FILE: &str = "src/main.lilac";
const RULES_FILE: &str = "src/Rules/rules.lilac";
const PLACES_FILE: &str = "src/places.lilac";
const RUNTIME_FILE: &str = "Standard/Runtime/runtime.lilac";

const GROUPS: &[Group] = &[
    Group {
        what: "values and calls",
        edits: &[
            (RULES_FILE, "LIMIT: Int => 3", "LIMIT: Int => 4"),
            ("src/words.txt", "hello", "goodbye"),
            (RULES_FILE, "lives: Int = 3", "lives: Int = 4"),
            // Both start as 0, so only its name tells which one it is.
            (RULES_FILE, "    gold = 7", "    silver = 7"),
            (RULES_FILE, "=> x * 2", "=> x * 3"),
            (RULES_FILE, "a.count + b.count", "a.count - b.count"),
            (RULES_FILE, "x * 10\n", "x * 11\n"),
            (
                RULES_FILE,
                "    mana: Int\n",
                "    mana: Int\n    level: Int\n",
            ),
            (RULES_FILE, "{value.count} m", "{value.count} km"),
            (RULES_FILE, "allocations += 1", "allocations += 2"),
            // It looks like where a panic is, which doesn't count.
            (RULES_FILE, "rules.lilac:1:1", "rules.lilac:1:2"),
        ],
        runs: &[
            "a constant",
            "an embedded file",
            "a global variable",
            "which global variable",
            "an inlined function",
            "a hook",
            "a function in a table",
            "a layout",
            "a format",
            "an allocator",
            "text that looks like a place",
        ],
    },
    Group {
        what: "what is seldom named",
        edits: &[
            (RULES_FILE, "dropped += self", "dropped -= self"),
            (RULES_FILE, "if b > a {", "if b < a {"),
            (RULES_FILE, "score = ref tenfold", "score = ref twice"),
            (RULES_FILE, "x + 10", "x + 12"),
            (RULES_FILE, "    held: Int\n", "    held: Int32\n"),
            (RULES_FILE, "    Red\n", "    Red\n    Orange\n"),
            (MAIN_FILE, "=> x + 1)", "=> x + 2)"),
            (RULES_FILE, "(\"out of gold", "(\"no gold"),
            (MAIN_FILE, "twice(4), 8", "twice(4), 9"),
            (RULES_FILE, "/// How points", "/// Where points"),
        ],
        runs: &[
            "a hook that drops",
            "a generic",
            "a function in a table",
            "a function by its address",
            "a layout behind a reference",
            "a number of a variant",
            "a closure",
            "a panic it expects",
            "an inlined function",
            "a comment",
        ],
    },
    Group {
        what: "what no test reaches, and lines that move",
        edits: &[
            (RULES_FILE, "x * 100", "x * 101"),
            (RULES_FILE, "LIMIT: Int", "// How many.\nLIMIT: Int"),
            (RULES_FILE, "lives: Int", "/// Lives left.\nlives: Int"),
            (
                RULES_FILE,
                "/// The points for one",
                "/// What one is worth",
            ),
            (MAIN_FILE, "mood: Int = 1", "\n\nmood: Int = 1"),
        ],
        runs: &[],
    },
    Group {
        what: "one test more, one less, and a line above one that looks",
        edits: &[
            (
                MAIN_FILE,
                "test \"a constant\"",
                "test \"new\" { expect(true) }\n\ntest \"a constant\"",
            ),
            (
                MAIN_FILE,
                "test \"a global variable\" {\n    expect_equal[Int](lives, 3)\n}\n",
                "",
            ),
            (PLACES_FILE, "test \"where", "\ntest \"where"),
        ],
        runs: &["new", "where it is"],
    },
    Group {
        what: "what is outside the program",
        edits: &[
            ("weather.txt", "sun", "rain"),
            (MAIN_FILE, "mood: Int = 1", "mood: Int = 2"),
        ],
        runs: &["a file"],
    },
];

/// Edits of the library under every test, which all run again.
const RUNTIME_EDITS: [Edit; 3] = [
    (
        RUNTIME_FILE,
        "    Testing.run()",
        "    Heap.default_allocator = .None\n    Testing.run()",
    ),
    (RUNTIME_FILE, "    Os.exit(code)", "    Os.exit(0x7)"),
    (
        "Standard/Heap/general_allocator.lilac",
        "    allocate_raw: function (self, size: Int, alignment: Int) allocation: ref unknown {\n",
        "    allocate_raw: function (self, size: Int, alignment: Int) allocation: ref unknown {\n        if size > 0 {\n            @panic(\"broken\")\n        }\n",
    ),
];

fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("creates a folder");
    for entry in std::fs::read_dir(from).expect("lists a folder") {
        let path = entry.expect("an entry").path();
        let to = to.join(path.file_name().expect("a name"));
        if path.is_dir() {
            copy_folder(&path, &to);
        } else {
            std::fs::copy(&path, &to).expect("copies a file");
        }
    }
}

/// What `lilac test` said.
#[derive(Debug)]
struct Run {
    /// The tests that ran, sorted.
    ran: Vec<String>,
    failed: Vec<String>,
    said: String,
}

impl Project {
    fn new(case: &str) -> Option<Self> {
        // Placed once: the linker's age is part of what a build looks at.
        static SYSROOT: OnceLock<Option<PathBuf>> = OnceLock::new();
        let sysroot = SYSROOT.get_or_init(support::sysroot).clone()?;
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("skipped-tests")
            .join(case);
        let _ = std::fs::remove_dir_all(&dir);
        let project = Self { dir, sysroot };
        let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
        copy_folder(&standard, &project.dir.join("Standard"));
        for (file, text) in [
            ("lilac.toml", MANIFEST),
            (MAIN_FILE, MAIN),
            (RULES_FILE, RULES),
            (PLACES_FILE, PLACES),
            ("src/words.txt", "hello"),
            ("weather.txt", "sun"),
        ] {
            project.write(file, text);
        }
        Some(project)
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.dir.join(file);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("creates the folder");
        std::fs::write(path, text).expect("writes the file");
    }

    fn read(&self, file: &str) -> String {
        let text = std::fs::read_to_string(self.dir.join(file)).expect("reads the file");
        text.replace("\r\n", "\n")
    }

    /// Which tests passed, as `lilac test` keeps it.
    fn record(&self) -> PathBuf {
        self.dir.join("build/debug/obj/game-test.passed")
    }

    fn test(&self, args: &[&str]) -> Run {
        self.test_with(args, &[])
    }

    /// With these environment variables.
    fn test_with(&self, args: &[&str], variables: &[(&str, &str)]) -> Run {
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .arg("test")
            .args((!args.contains(&"--timings")).then_some("-q"))
            .args(args)
            .envs(variables.iter().copied())
            .current_dir(&self.dir)
            .env("LILAC_SYSROOT", &self.sysroot)
            .output()
            .expect("runs lilac");
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let said = format!("{stdout}{}", String::from_utf8_lossy(&out.stderr));
        assert!(stdout.contains("test result: "), "{said}");

        let ended = |end: &str| {
            let names = stdout.lines().filter_map(|line| {
                let name = line.strip_suffix(end)?.strip_prefix("test \"")?;
                name.strip_suffix("\" ... ").map(str::to_owned)
            });
            let mut names: Vec<String> = names.collect();
            names.sort();
            names
        };
        let failed = ended("FAILED");
        let mut ran = ended("ok");
        ran.extend(failed.iter().cloned());
        ran.sort();
        Run { ran, failed, said }
    }

    /// Makes `edits`, runs the tests with and without skipping, and takes them
    /// back. Gives the tests that ran with skipping, and with `--all`.
    fn try_edits(&self, what: &str, edits: &[Edit]) -> (Vec<String>, Vec<String>) {
        let mut before = Vec::new();
        let record = std::fs::read(self.record()).expect("a record");
        for (file, old, new) in edits {
            let text = self.read(file);
            assert_eq!(text.matches(old).count(), 1, "{what}: {old}");
            self.write(file, &text.replace(old, new));
            before.push((file, text));
        }

        let some = self.test(&[]);
        let all = self.test(&["--all"]);
        assert_eq!(some.failed, all.failed, "{what}: {}", some.said);

        for (file, text) in before.iter().rev() {
            self.write(file, text);
        }
        std::fs::write(self.record(), record).expect("puts the record back");
        (some.ran, all.ran)
    }

    /// A project whose tests all passed.
    fn passed(case: &str) -> Option<Self> {
        let Some(project) = Self::new(case) else {
            eprintln!("skipping: no lld");
            return None;
        };
        let first = project.test(&[]);
        assert_eq!(first.failed, [""; 0], "{}", first.said);
        assert!(first.ran.len() > 20, "{}", first.said);
        // The file is new, so what it was before a test is only known now.
        project.test(&[]);
        Some(project)
    }
}

fn sorted(names: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
    names.sort();
    names
}

#[test]
fn an_edit_runs_only_the_tests_that_reach_it() {
    let Some(project) = Project::passed("edits") else {
        return;
    };
    assert_eq!(project.test(&[]).ran, sorted(&ALWAYS), "nothing changed");
    for Group { what, edits, runs } in GROUPS {
        let (ran, _) = project.try_edits(what, edits);
        assert_eq!(ran, sorted(&[&ALWAYS[..], runs].concat()), "{what}");
    }
}

#[test]
fn what_runs_around_a_test_counts_for_all() {
    let Some(project) = Project::passed("runtime") else {
        return;
    };
    for edit in RUNTIME_EDITS {
        let (ran, all) = project.try_edits(edit.2, &[edit]);
        assert_eq!(ran, all, "{}", edit.2);
    }
}

/// A failed test runs until it passes, `--filter` leaves the rest as they were,
/// and other settings start afresh.
#[test]
fn a_record_is_of_what_passed() {
    let Some(project) = Project::passed("record") else {
        return;
    };
    let main = project.read(MAIN_FILE);
    let wrong = main.replace("twice(4), 8", "twice(4), 9");
    project.write(MAIN_FILE, &wrong);
    let with_failed = sorted(&[&ALWAYS[..], &["an inlined function"]].concat());
    for _ in 0..2 {
        let run = project.test(&[]);
        assert_eq!(run.failed, ["an inlined function"], "{}", run.said);
        assert_eq!(run.ran, with_failed, "{}", run.said);
    }

    // Mended while only another test is asked for: that one is still to run.
    project.write(MAIN_FILE, &main);
    let run = project.test(&["--filter=a hook"]);
    assert_eq!(run.ran, [""; 0], "{}", run.said);
    let summary =
        "0 passed; 0 failed; 21 filtered out; 2 skipped, since nothing they reach changed";
    assert!(run.said.contains(summary), "{}", run.said);
    assert_eq!(project.test(&[]).ran, with_failed);
    assert_eq!(project.test(&[]).ran, sorted(&ALWAYS));

    for flag in ["--overflow-checks=off", "--nan-checks=off"] {
        let run = project.test(&[flag]);
        assert_eq!(run.ran.len(), 23, "{flag}: {}", run.said);
    }
}

const READERS: &str = r#"using Standard.Os as Os
using Standard.Process as Process

/// How long a variable is, `-1` for none. It asks the system, and tells nobody.
length_of: function (name: @byte_buffer) length: Int {
    room: @array(@bit8, 64) = @array(@bit8, 64) {}
    found: Optional[@bit_native] = Os.environment_variable(name, ref @array_at(ref room, 0x0), 0x40)
    length = -1

    if found.get() -> bytes: @bit_native {
        length = bytes as Int
    }
}

sky: function () Int => length_of("LILAC_SKY")
both: function () Int => sky() + length_of("LILAC_WIND")
wrapped: function () Int => sky()
unnamed: function () Int => 1

standard: function (name: String) length: Int {
    length = -1

    if Process.environment_variable(name) -> value: String {
        length = value.get_count()
    }
}

main: function () nothing {}

test "one that a library names" {
    expect(sky() < 4)
}

test "one of two" {
    expect(both() < 6)
}

test "one behind a function that is repeatable" {
    expect(wrapped() < 9)
}

test "one that tells which it reads" {
    expect(standard("LILAC_SEA") < 4)
}

test "none" {
    expect(unnamed() == 1)
}

test "one that nobody named" {
    expect(length_of("LILAC_OTHER") < 9)
}

test "its own number" {
    expect(standard("LILAC_TEST") > 0)
}
"#;

const VARIABLES: &str = "[test]
repeatable = [\"wrapped\"]

[test.variables]
LILAC_SKY = [\"sky\", \"both\"]
LILAC_WIND = [\"both\"]
";

/// What is set, and which tests then run.
type Step<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a [&'a [&'a str]]);

/// A test runs again when a variable that it reads has another value, and only then.
#[test]
fn a_variable_counts_for_the_tests_that_read_it() {
    let Some(project) = Project::new("variables") else {
        eprintln!("skipping: no lld");
        return;
    };
    let manifest = MANIFEST.replace("[test]\nvarying = [\"mood\"]\n", VARIABLES);
    project.write("lilac.toml", &manifest);
    project.write(MAIN_FILE, READERS);
    std::fs::remove_file(project.dir.join(PLACES_FILE)).expect("it was there");
    let always = ["its own number", "one that nobody named"];
    let sky = [
        "one behind a function that is repeatable",
        "one of two",
        "one that a library names",
    ];
    let sea = ["one that tells which it reads"];

    let first = project.test(&[]);
    assert_eq!(
        (first.ran.len(), first.failed.len()),
        (7, 0),
        "{}",
        first.said
    );

    // Each from where the one before it left off.
    let steps: [Step; 9] = [
        ("nothing", &[], &[]),
        ("one that nobody reads", &[("LILAC_SUN", "hot")], &[]),
        ("a value", &[("LILAC_SKY", "red")], &[&sky]),
        ("the same", &[("LILAC_SKY", "red")], &[]),
        ("empty is not none", &[("LILAC_SKY", "")], &[&sky]),
        ("none again", &[], &[&sky]),
        (
            "the other of two",
            &[("LILAC_WIND", "x")],
            &[&["one of two"]],
        ),
        (
            "one that is told",
            &[("LILAC_WIND", "x"), ("LILAC_SEA", "calm")],
            &[&sea],
        ),
        (
            "two at once",
            &[("LILAC_SKY", "a long red one")],
            &[&sky, &sea],
        ),
    ];
    for (what, variables, runs) in steps {
        let some = project.test_with(&[], variables);
        assert_eq!(
            some.ran,
            sorted(&[&always[..], &runs.concat()].concat()),
            "{what}: {}",
            some.said
        );
        let record = std::fs::read(project.record()).expect("a record");
        let all = project.test_with(&["--all"], variables);
        assert_eq!(some.failed, all.failed, "{what}: {}", some.said);
        std::fs::write(project.record(), record).expect("puts the record back");
    }

    // A name that is new in the manifest: what it was before is not known.
    project.test(&[]);
    let named = format!("{manifest}LILAC_OTHER = [\"unnamed\"]\n");
    project.write("lilac.toml", &named);
    assert_eq!(
        project.test(&[]).ran,
        sorted(&[&always[..], &["none"]].concat())
    );

    let said = project
        .test_with(&["--timings"], &[("LILAC_OTHER", "x")])
        .said;
    let line = "1  the environment variable LILAC_OTHER";
    assert!(said.contains(line), "{said}");
}

/// A name in `[test]` has to be a function there.
#[test]
fn a_wrong_name_in_the_manifest_is_an_error() {
    let Some(project) = Project::new("names") else {
        eprintln!("skipping: no lld");
        return;
    };
    let names = "repeatable = [\"Rules.twise\", \"mood\"]\nvarying = [\"moot\"]\nvariables = { TZ = [\"Rules.twide\"] }";
    project.write(
        "lilac.toml",
        &MANIFEST.replace("varying = [\"mood\"]", names),
    );
    let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["check"])
        .current_dir(&project.dir)
        .output()
        .expect("runs lilac");
    let said = String::from_utf8_lossy(&out.stderr);
    for expected in [
        "error[E076]: there is no function `Rules.twise`",
        "did you mean `\"Rules.twice\"`?",
        "error[E076]: there is no function `mood`",
        "error[E076]: there is no function `Rules.twide`",
        "error[E076]: there is no function or global variable `moot`",
        "did you mean `\"mood\"`?",
    ] {
        assert!(said.contains(expected), "no {expected} in:\n{said}");
    }
}
