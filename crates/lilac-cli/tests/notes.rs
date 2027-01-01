//! `build.notes` (SPEC, "Notes"): the files it names say what they do as they run,
//! by calling the program's `@note`. The program does what it did, and without the
//! setting it is byte for byte what it was.

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

fn sysroot() -> Option<PathBuf> {
    // Placed once: the linker's age is part of what a build looks at.
    static SYSROOT: OnceLock<Option<PathBuf>> = OnceLock::new();
    let sysroot = SYSROOT.get_or_init(support::sysroot).clone();
    if sysroot.is_none() {
        eprintln!("skipping: no lld in LLVM_SYS_181_PREFIX");
    }
    sysroot
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A project of `files`, with `settings` under `[build]` and these libraries of the
/// repository.
struct Project {
    dir: PathBuf,
}

impl Project {
    fn new(case: &str, settings: &str, files: &[(&str, &str)]) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("notes")
            .join(case);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).expect("creates the project");
        let manifest = format!(
            "[project]\nname = \"noted\"\nroot = \"src\"\nusings = [\"Standard\", \"Standard.Io\", \
             \"Standard.Collections\", \"Standard.Memory\"]\n\n[build]\n{settings}\n\n[libraries]\n\
             Standard = '{}'\n",
            repository().join("lib/Standard").display()
        );
        std::fs::write(dir.join("lilac.toml"), manifest).expect("writes the manifest");
        for (file, text) in files {
            let path = dir.join("src").join(file);
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("creates a folder");
            std::fs::write(path, text).expect("writes a file");
        }
        Self { dir }
    }

    /// Runs `lilac` here: whether it worked, and what it said.
    fn lilac(&self, args: &[&str]) -> (bool, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
        command.args(args).current_dir(&self.dir);
        if let Some(sysroot) = sysroot() {
            command.env("LILAC_SYSROOT", sysroot);
        }
        let out = command.output().expect("runs lilac");
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        (out.status.success(), said)
    }

    /// What the program prints, built with `args`.
    fn run(&self, args: &[&str]) -> String {
        let mut all = vec!["build", "-q", "-o", "noted.exe"];
        all.extend(args);
        let (built, said) = self.lilac(&all);
        assert!(built, "{args:?}: {said}");
        let out = Command::new(self.dir.join("noted.exe"))
            .output()
            .expect("runs the program");
        let printed = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        assert!(out.status.success(), "{args:?}: {printed}{out:?}");
        printed
    }
}

/// Prints each call.
const PRINTING: &str =
    "@note: function (file: @byte_buffer, line: @bit_native, column: @bit_native) nothing {
    print_line($\"{file}:{line}:{column}\")
}

@note[T]: function (
    file: @byte_buffer, line: @bit_native, column: @bit_native, made: readonly T
) nothing {
    if @has_hook(@format, function (readonly T, ref Formatter) nothing) {
        print_line($\"{line}:{column} = {made}\")
    } else {
        print_line($\"{line}:{column} is a {@type_name(T)}\")
    }
}
";

/// A bit of every statement.
const GAME: &str = "Ball: structure {
    x: Int

    @format: function (self: readonly Ball, out: ref Formatter) nothing {
        across: Int = self.x
        out.write($\"a ball at {across}\")
    }
}

half: function (whole: Int) half: Int else nothing {
    if whole % 2 == 1 { fail }
    half = whole / 2
}

pair: function () count: Int, name: String {
    count = 1
    name = \"two\"
}

twice: function (number: Int) Int => number * 2

run: function () nothing {
    ball: Ball = Ball { x = 3 }
    ball.x += 1
    list: List[Int] = List[Int] { 4 }
    list.get(0) += 1
    list.get(0) = 7
    across: ref Int = ref ball.x
    across = twice(4)
    number: Int = half(8) else { return }
    count: Int, name: String = pair()
    loop if number > 3 {
        number -= 1
    }
    match number {
        3 => number = 7
    } else {}
    list.for_each((item) { count += item })
    mute: Mute = Mute { x = 1 }
    number = half(3) else { return }
}

Mute: structure {
    x: Int
}
";

#[test]
fn each_function_and_statement_is_noted() {
    if sysroot().is_none() {
        return;
    }
    let main = "main: function () nothing {\n    Game.run()\n}\n";
    let project = Project::new(
        "each",
        "notes = [\"Game/game.lilac\"]",
        &[
            ("main.lilac", main),
            ("Game/game.lilac", GAME),
            ("notes.lilac", PRINTING),
        ],
    );
    let wanted = "Game/game.lilac:22:1
Game/game.lilac:23:5
23:5 = a ball at 3
Game/game.lilac:24:5
24:5 = 4
Game/game.lilac:25:5
25:5 = [4]
Game/game.lilac:26:5
Game/game.lilac:27:5
Game/game.lilac:28:5
Game/game.lilac:29:5
29:5 = 8
Game/game.lilac:30:5
Game/game.lilac:10:1
10:17 = 8
Game/game.lilac:11:5
Game/game.lilac:12:5
12:5 = 4
30:5 = 4
Game/game.lilac:31:5
Game/game.lilac:15:1
Game/game.lilac:16:5
16:5 = 1
Game/game.lilac:17:5
17:5 = two
31:5 = 1
31:17 = two
Game/game.lilac:32:5
Game/game.lilac:32:10
Game/game.lilac:33:9
33:9 = 3
Game/game.lilac:32:10
Game/game.lilac:35:5
Game/game.lilac:36:14
36:14 = 7
Game/game.lilac:38:5
Game/game.lilac:38:19
38:20 = 7
Game/game.lilac:38:28
38:28 = 8
Game/game.lilac:39:5
39:5 is a Game.Mute
Game/game.lilac:40:5
Game/game.lilac:10:1
10:17 = 3
Game/game.lilac:11:5
Game/game.lilac:11:25
Game/game.lilac:40:29
";
    for mode in ["--mode=debug", "--mode=release"] {
        assert_eq!(project.run(&[mode]), wanted, "{mode}");
    }
    // None but those the flag names, or none at all.
    assert_eq!(project.run(&["--notes="]), "");
    let only = project.run(&["--notes=main.lilac"]);
    assert_eq!(only, "main.lilac:1:1\nmain.lilac:2:5\n");
}

/// Functions that are given something of every kind, each with a statement that says nothing.
const GIVEN: &str = "Lamp: structure {
    oil: Int

    @format: function (self: readonly Lamp, out: ref Formatter) nothing {
        out.write($\"a lamp with {self.oil}\")
    }

    burn: function (self, hours: Int) nothing {
        self.oil -= hours
    }

    is_lit: function (self: readonly Lamp) lit: Bool {
        lit = self.oil > 0
    }

    used_up: function (self: Lamp) nothing {
        gone: Lamp = self
    }
}

Look: scoped structure {
    lamp: readonly Lamp

    oil_of: function (self, more: Int) oil: Int {
        oil = self.lamp.oil + more
    }
}

fill: function (lamp: ref Lamp, from: readonly List[Int], _unused: Int) nothing {
    lamp.oil = from.read(0)
}

first_of[T]: function (list: readonly List[T], name: Format) first: T {
    first = list.read(0)
}

each: function (numbers: readonly List[Int], act: function (number: Int) nothing) nothing {
    act(numbers.read(0))
}

opaque: function (
    address: ref unknown,
    act: ref function (Int) Int
) result: Int {
    result = act(1)
}

next: function (number: Int) Int => number + 1

run: function () nothing {
    lamp: Lamp = Lamp { oil = 1 }
    lamp.burn(2)
    lit: Bool = lamp.is_lit()
    fill(ref lamp, List[Int] { 7, 8 }, 9)
    word: String = first_of(List[String] { \"a\" }, \"b\")
    look: Look = Look { lamp = ref lamp }
    oil: Int = look.oil_of(3)
    each(List[Int] { 4 }, (number) { oil += number })
    oil = opaque(ref lamp as ref unknown, ref next)
    lamp.used_up()
}
";

/// As a function begins it says what it was given, at each parameter's name, with what is
/// behind a reference. What can't be given to `@note[T]` isn't there: a scoped value, a
/// function, and a reference to nobody knows what.
#[test]
fn a_function_says_what_it_was_given() {
    if sysroot().is_none() {
        return;
    }
    let main = "main: function () nothing {\n    Given.run()\n}\n";
    let project = Project::new(
        "given",
        "notes = [\"Given/given.lilac\"]",
        &[
            ("main.lilac", main),
            ("Given/given.lilac", GIVEN),
            ("notes.lilac", PRINTING),
        ],
    );
    let line_of = |code: &str| GIVEN[..GIVEN.find(code).expect(code)].matches('\n').count() + 1;
    let given = |line: usize, said: &str| -> Vec<String> {
        said.lines()
            .filter_map(|said| {
                let (place, what) = said.split_once(' ')?;
                let (at, _) = place.split_once(':')?;
                (at == line.to_string()).then(|| format!("{place} {what}"))
            })
            .collect()
    };
    for mode in ["--mode=debug", "--mode=release"] {
        let said = project.run(&[mode]);
        let wanted: [(&str, &[&str]); 9] = [
            ("burn:", &["21 = a lamp with 1", "27 = 2"]),
            ("is_lit:", &["23 = a lamp with -1"]),
            ("used_up:", &["24 = a lamp with 7"]),
            ("oil_of:", &["29 = 3"]),
            ("fill:", &["17 = a lamp with -1", "33 = [7, 8]", "59 = 9"]),
            ("first_of[T]:", &["24 = [a]"]),
            ("each:", &["17 = [4]"]),
            ("address:", &[]),
            ("act: ref function", &[]),
        ];
        for (code, values) in wanted {
            let line = line_of(code);
            let values: Vec<String> = values
                .iter()
                .map(|value| format!("{line}:{value}"))
                .collect();
            assert_eq!(given(line, &said), values, "{mode}: {code}\n{said}");
        }
        // The closure's own.
        let closure = given(line_of("(number) {"), &said);
        assert_eq!(
            closure[0].split_once(" = ").map(|(_, value)| value),
            Some("4"),
            "{said}"
        );
    }
}

/// Values that say when they are copied, moved over, dropped and borrowed, used in
/// every way that decides where that happens.
const OWNERS: &str = "Token: structure {
    name: String

    @on_copy: function (self) copy: Token {
        print_line($\"copy {self.name}\")
        copy = Token { name = $\"{self.name}'\" }
    }

    @on_override: function (before: ref Token, after: ref Token) nothing {
        print_line($\"{before.name} becomes {after.name}\")
    }

    @on_drop: function (self) nothing {
        print_line($\"drop {self.name}\")
    }

    @format: function (self: readonly Token, out: ref Formatter) nothing {
        shown: String = self.name
        out.write(shown)
    }

    @add: function (left: Token, right: Token) sum: Token {
        sum = Token { name = $\"{left.name}+{right.name}\" }
    }
}

// It has no copy hook, so it only moves.
File: structure {
    number: Int

    @on_drop: function (self) nothing {
        print_line($\"close {self.number}\")
    }
}

Pair: structure {
    left: Token
    right: Optional[File]
}

// Counts who uses what it holds, and says so.
Counted: structure {
    numbers: List[Int]

    value: function (self) value: ref List[Int] {
        value = ref self.numbers
    }

    @on_borrow: function (self) nothing {
        print_line(\"borrowed\")
    }

    @on_borrow_end: function (self) nothing {
        print_line(\"given back\")
    }

    @on_change: function (self) nothing {
        print_line(\"changed\")
    }
}

new_token: function (name: String) made: Token {
    made = Token { name = name }
}

keep: function (token: Token) nothing {
    kept: Token = token
    print_line($\"kept {kept}\")
}

swap: function (token: Token) first: Token, second: Token {
    second = token
    first = new_token(\"new\")
}

maybe: function (goes: Bool) made: Token else why: Token {
    if not goes {
        why = new_token(\"refused\")
        fail
    }
    made = new_token(\"made\")
}

pass_on: function () made: Token else why: Token {
    made = maybe(true) else fail
    made = maybe(false) else fail
}

run: function () nothing {
    first: Token = new_token(\"first\")
    second: Token = first
    first = new_token(\"other\")
    second += first
    keep(second)
    third: Token = @move(first)
    first = new_token(\"again\")
    left: Token, right: Token = swap(third)

    pair: Pair = Pair { left = left, right = .Some(File { number = 1 }) }
    pair.left = right
    pair.right = .None
    pair.right = .Some(File { number = 2 })
    file: Optional[File] = @move(pair.right)
    pair.right = .None
    files: List[File] = List[File].new()
    files.add(File { number = 3 })

    round: Int = 0
    loop if round < 2 {
        round += 1
        each: Token = new_token($\"round {round}\")
        if round == 2 { break }
        each = pair.left
    }

    got: Token = maybe(false) else -> why: Token {
        print_line($\"why {why}\")
        got_again: Token = pass_on() else -> reason: Token {
            print_line($\"reason {reason}\")
            finish(pair)
            return
        }
        return
    }
}

finish: function (pair: Pair) nothing {
    names: List[Token] = List[Token].new()
    add: function (name: Token) nothing = function (name: Token) nothing {
        names.add(name)
    }
    add(pair.left)
    add(new_token(\"closed over\"))

    shared: Shared[Token] = Shared[Token].new(new_token(\"shared\"))
    other: Shared[Token] = shared
    inside: ref Token = ref shared.value()
    inside.name = \"renamed\"
    print_line($\"{inside} {other.value()}\")
    other.value() = new_token(\"replaced\")
    weak: Weak[Token] = shared.new_weak()
    if weak.to_shared() -> back: Shared[Token] {
        print_line($\"still {back.value()}\")
    }

    counted: Counted = Counted { numbers = List[Int] { 1, 2 } }
    another: Counted = Counted { numbers = List[Int] { 3 } }
    number: ref Int = ref counted.value().get(0)
    number += 1
    another.value().add(4)
    number += 1
    print_line($\"{number} {another.value().get_count()}\")
}
";

#[test]
fn a_noted_program_does_what_it_did() {
    if sysroot().is_none() {
        return;
    }
    let main = "main: function () nothing {\n    Owners.run()\n    print_line(\"end\")\n}\n";
    let project = Project::new(
        "owners",
        "",
        &[("main.lilac", main), ("Owners/owners.lilac", OWNERS)],
    );
    let library = format!(
        "--lib=Noting={}",
        repository().join("tests/libs/Noting").display()
    );
    for mode in ["--mode=debug", "--mode=release"] {
        let plain = project.run(&[mode, &library]);
        let noted = project.run(&[
            mode,
            &library,
            "--notes=main.lilac",
            "--notes=Owners/owners.lilac",
        ]);
        assert!(
            plain.contains("copy ") && plain.contains("close 3"),
            "{plain}"
        );
        assert_eq!(noted, plain, "{mode}");
    }
}

/// Every object of the project's build, by name.
fn objects(project: &Project, args: &[&str]) -> Vec<(String, Vec<u8>)> {
    let folder_of_objects = project.dir.join("objects");
    let _ = std::fs::remove_dir_all(&folder_of_objects);
    let mut all = vec!["build", "-q", "--build-dir=objects"];
    all.extend(args);
    let (built, said) = project.lilac(&all);
    assert!(built, "{args:?}: {said}");

    let mode = std::fs::read_dir(&folder_of_objects)
        .expect("lists the modes")
        .next();
    let folder = mode.expect("a mode").expect("a folder").path().join("obj");
    let files = std::fs::read_dir(folder).expect("lists the objects");
    let paths = files.map(|file| file.expect("an entry").path());
    let mut objects: Vec<(String, Vec<u8>)> = paths
        .filter(|path| {
            path.extension()
                .is_some_and(|kind| kind == "obj" || kind == "o")
        })
        .map(|path| {
            let name = path.file_name().expect("a name").to_string_lossy();
            (name.into_owned(), std::fs::read(&path).expect("reads it"))
        })
        .collect();
    objects.sort();
    objects
}

#[test]
fn a_program_without_notes_is_the_same_byte_for_byte() {
    if sysroot().is_none() {
        return;
    }
    let main = "main: function () nothing {\n    Owners.run()\n}\n";
    let files = [("main.lilac", main), ("Owners/owners.lilac", OWNERS)];
    let project = Project::new("bytes", "", &files);
    let library = format!(
        "--lib=Noting={}",
        repository().join("tests/libs/Noting").display()
    );
    for mode in ["--mode=debug", "--mode=release"] {
        let plain = objects(&project, &[mode]);
        assert!(!plain.is_empty());
        // A `@note` nobody calls is no code, nor is a list with nothing in it.
        assert!(objects(&project, &[mode, &library]) == plain, "{mode}");
        assert!(
            objects(&project, &[mode, &library, "--notes="]) == plain,
            "{mode}"
        );
        let noted = objects(&project, &[mode, &library, "--notes=main.lilac"]);
        assert!(noted != plain, "{mode}");
    }
}

/// `@note` may be in a noted file, call functions of one, and write values whose
/// `@format` is in one.
#[test]
fn a_note_does_not_note_itself() {
    if sysroot().is_none() {
        return;
    }
    let notes = "ROUNDS: Int = 0

@note: function (file: @byte_buffer, line: @bit_native, column: @bit_native) nothing {
    count_one()
}

@note[T]: function (
    file: @byte_buffer, line: @bit_native, column: @bit_native, made: readonly T
) nothing {
    if @has_hook(@format, function (readonly T, ref Formatter) nothing) {
        text: String = $\"{made}\"
        print_line(text)
    }
    count_one()
}

count_one: function () nothing {
    more: Int = ROUNDS + 1
    ROUNDS = more
}

Wide: structure {
    across: Int

    @format: function (self: readonly Wide, out: ref Formatter) nothing {
        text: String = $\"{self.across} wide\"
        out.write(text)
    }
}
";
    let main = "main: function () nothing {
    wide: Wide = Wide { across = 2 }
    print_line($\"{ROUNDS}\")
    count_one()
}
";
    let project = Project::new(
        "itself",
        "notes = [\"main.lilac\", \"notes.lilac\"]",
        &[("main.lilac", main), ("notes.lilac", notes)],
    );
    // Called by the program, `count_one` is noted as any other, and those notes count too.
    assert_eq!(project.run(&[]), "2 wide\n4\n8\n8\n");
}

#[test]
fn wrong_settings_and_hooks_are_reported() {
    let main = "main: function () nothing {\n    count: Int = 1\n}\n";
    let check = |case: &str, settings: &str, notes: &str, wanted: &[&str]| {
        let files = [("main.lilac", main), ("Parts/notes.lilac", notes)];
        let project = Project::new(case, settings, &files);
        let (built, said) = project.lilac(&["check"]);
        assert_eq!(built, wanted.is_empty(), "{case}: {said}");
        for part in wanted {
            assert!(said.contains(part), "{case}: no `{part}` in {said}");
        }
    };
    let on = "notes = [\"main.lilac\"]";
    let plain = PRINTING.split("\n@note[T]").next().unwrap_or_default();

    check("fine", on, PRINTING, &[]);
    check("no-hook", on, "", &["error[E033]", "no `@note`;"]);
    check(
        "half",
        on,
        plain,
        &["error[E033]", "no `@note` for what was made"],
    );
    check("off", "", plain, &[]);
    check(
        "no-file",
        "notes = [\"mian.lilac\"]",
        PRINTING,
        &["error[E076]", "lilac.toml:7:10", "`main.lilac`?"],
    );
    check(
        "twice",
        "notes = [\"main.lilac\", \"./main.lilac\"]",
        PRINTING,
        &["error[E076]", "`main.lilac` is listed twice"],
    );
    check(
        "no-list",
        "notes = true",
        PRINTING,
        &["error[E076]", "an array of files"],
    );
    // There is one of each, of this shape, and no other hook may be generic.
    let again = format!("{PRINTING}{plain}");
    check("again", "", &again, &["error[E034]"]);
    let shape = PRINTING.replace("made: readonly T", "made: T");
    check("shape", "", &shape, &["error[E022]", "`made: readonly T`"]);
    let other = format!("{PRINTING}\n@add[T]: function (a: T, b: T) c: T {{\n    c = a\n}}\n");
    check("other", "", &other, &["error[E052]"]);
    let inside = "Odd: structure {\n    @note[T]: function (made: readonly T) nothing {}\n}\n";
    check("inside", "", inside, &["error[E052]"]);
    // One nobody calls is checked all the same.
    let broken = PRINTING.replace("@type_name(T)", "missing");
    check("broken", "", &broken, &["error[E021]", "`missing`"]);
}

/// What `@note` keeps is what it changes: a reference into that, and a thread that
/// notes too, are mistakes as with any other call.
#[test]
fn what_a_note_changes_is_known() {
    let hooks = "KEPT: List[Int] = List[Int].new()

@note: function (file: @byte_buffer, line: @bit_native, column: @bit_native) nothing {
    KEPT.add(line as Int)
}

@note[T]: function (
    file: @byte_buffer, line: @bit_native, column: @bit_native, made: readonly T
) nothing {}
";
    let held = "main: function () nothing {
    first: ref Int = ref KEPT.get(0)
    count: Int = 1
    print_line($\"{first} {count}\")
}
";
    let threads = "using Standard.Threads as Threads

Work: structure {
    number: Int

    run: function (self) nothing {
        self.number += 1
    }
}

main: function () nothing {
    thread: Threads.Thread[Work] = Threads.Thread[Work].start(Work { number = 1 })
    print_line(\"started\")
    work: Work = thread.join()
    print_line($\"{work.number}\")
}
";
    for (case, main, code) in [("held", held, "E099"), ("threads", threads, "E103")] {
        let project = Project::new(case, "", &[("main.lilac", main), ("notes.lilac", hooks)]);
        let (fine, said) = project.lilac(&["check"]);
        assert!(fine, "{case}: {said}");
        let (noted, said) = project.lilac(&["build", "--notes=main.lilac"]);
        assert!(!noted && said.contains(code), "{case}: {said}");
    }
}

/// Each statement of the language's own tests is noted, with what it made, and
/// each does what it checks for.
#[test]
fn the_languages_tests_pass_when_noted() {
    let Some(sysroot) = sysroot() else { return };
    let tests = repository().join("tests/language");
    let mut folders = vec![tests.join("src")];
    let mut notes = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("lists a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|kind| kind == "lilac") {
                let file = path.strip_prefix(tests.join("src")).expect("one of these");
                notes.push(format!("--notes={}", file.display()));
            }
        }
    }
    assert!(notes.len() > 100, "{} files", notes.len());

    let build = Path::new(env!("CARGO_TARGET_TMPDIR")).join("notes/language");
    let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["test", "--all"])
        .arg(&tests)
        .arg(format!("--build-dir={}", build.display()))
        .arg(format!(
            "--lib=Noting={}",
            repository().join("tests/libs/Noting").display()
        ))
        .args(notes)
        .env("LILAC_SYSROOT", sysroot)
        .output()
        .expect("runs lilac");
    let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
}

/// Whether a thread is in `@note` is memory of its own on every system.
#[test]
fn a_noted_program_links_for_every_system() {
    if sysroot().is_none() {
        return;
    }
    let main = "main: function () nothing {\n    count: Int = 1\n}\n";
    let files = [("main.lilac", main), ("notes.lilac", PRINTING)];
    let project = Project::new("systems", "notes = [\"main.lilac\"]", &files);
    for target in [
        "x86_64-pc-windows-msvc",
        "aarch64-pc-windows-msvc",
        "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu",
        "x86_64-apple-darwin",
        "aarch64-apple-darwin",
    ] {
        let target = format!("--target={target}");
        let (built, said) = project.lilac(&["build", "-q", &target]);
        assert!(built, "{target}: {said}");
    }
}
