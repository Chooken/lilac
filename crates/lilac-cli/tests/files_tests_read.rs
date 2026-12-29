//! `lilac test` skips a test that reads files while those are as they were
//! (`docs/files-tests-read-plan.md`). Each edit here is one that could fool it: it has to run
//! the tests that looked at what changed, and to say what a run of every test says.

mod support;

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

const TESTS: &str = r#"using Standard.Process as Process
using Standard.Bytes as Bytes

main: function () nothing {}

read: function (path: String) text: String {
    text = Io.read_file(path) else { fail_with($"no {path}") }
}

write: function (path: String, text: String) nothing {
    Io.write_file(path, text) else { fail_with($"no {path}") }
}

test "reads a file" {
    expect_equal[String](read("data/sun.txt"), "sun")
}

test "reads two files" {
    expect_equal[String]($"{read("data/sun.txt")} {read("data/moon.txt")}", "sun moon")
}

test "looks for a file that isn't there" {
    expect(not Io.exists("data/none.txt"))
}

test "opens a file that isn't there" {
    if Io.read_file("data/none.txt") -> _text: String {
        fail_with("it is there")
    }
}

test "asks only whether it is there" {
    expect(Io.exists("data/sun.txt"))
}

test "lists a folder" {
    names: String = ""
    entries: List[Io.FolderEntry] = Io.list_folder("data/list") else { fail_with("no list") }
    entries.for_each((entry: ref Io.FolderEntry) { names.add($"{entry.name} {entry.kind == .Folder};") })
    expect_equal[String](names, "a.txt false;b true;")
}

test "asks how large a file is" {
    info: Io.PathInfo = Io.path_info("data/moon.txt") else { fail_with("no moon") }
    expect_equal(info.size, 4)
}

test "writes a file and reads it again" {
    write("kept.txt", "written")
    expect_equal[String](read("kept.txt"), "written")
}

test "reads a file, then writes it" {
    text: String = read("count.txt")
    write("count.txt", text)
    expect_equal[String](text, "1")
}

test "makes a folder and takes it away" {
    Io.create_folder("made/deep") else { fail_with("no folder") }
    write("made/deep/x.txt", "x")
    Io.rename("made/deep", "made/other") else { fail_with("no other name") }
    expect_equal[String](read("made/other/x.txt"), "x")
    Io.remove_file("made/other/x.txt") else { fail_with("it stays") }
    entries: List[Io.FolderEntry] = Io.list_folder("made/other") else { fail_with("no list") }
    expect_equal(entries.get_count(), 0)
    Io.remove_folder("made/other") else { fail_with("it stays") }
    Io.remove_folder("made") else { fail_with("it stays") }
}

test "writes into a folder that is there" {
    write("data/list2/new.txt", "x")
    entries: List[Io.FolderEntry] = Io.list_folder("data/list2") else { fail_with("no list") }
    Io.remove_file("data/list2/new.txt") else { fail_with("it stays") }
    expect_equal(entries.get_count(), 2)
}

test "renames a file and back" {
    Io.rename("data/name.txt", "data/other.txt") else { fail_with("no other name") }
    text: String = read("data/other.txt")
    Io.rename("data/other.txt", "data/name.txt") else { fail_with("not back") }
    expect_equal[String](text, "name")
}

test "reads through a link" {
    expect_equal[String](read("linked/star.txt"), "star")
}

test "adds to a file" {
    Io.remove_file("log.txt") else { fail_with("no log") }
    write("log.txt", "a")
    file: Io.File = Io.File.open_with("log.txt", .Append) else { fail_with("no log") }
    file.write("b") else { fail_with("not written") }
    file.close() else { fail_with("not closed") }
    expect_equal[String](read("log.txt"), "ab")
}

test "asks when its own file was written" {
    write("clock.txt", "x")
    info: Io.PathInfo = Io.path_info("clock.txt") else { fail_with("no clock") }
    expect(info.modified > 0)
}

test "starts a program" {
    command: Process.Command = Process.Command.new("a program that isn't there", List[String].new())
    if command.run() -> _result: Process.ProgramResult {
        fail_with("it is there")
    }
}

test "reads nothing" {
    expect_equal[String]("a", "a")
}
"#;

/// The tests that always run: a clock, and another program.
const ALWAYS: [&str; 2] = ["asks when its own file was written", "starts a program"];

/// A change to the files, and the tests that look at what it changes.
type Edit = (&'static str, fn(&Path), &'static [&'static str]);

fn put(dir: &Path, path: &str, text: &str) {
    std::fs::write(dir.join(path), text).expect("a file can be written");
}

fn remove(dir: &Path, path: &str) {
    std::fs::remove_file(dir.join(path)).expect("the file is there");
}

/// The edits, those together that no test sees two of.
const EDITS: &[&[Edit]] = &[
    &[("nothing", |_| {}, &[])],
    &[
        (
            "another text",
            |dir| put(dir, "data/sun.txt", "sum"),
            &["reads a file", "reads two files"],
        ),
        (
            "one more in a folder",
            |dir| put(dir, "data/list/c.txt", ""),
            &["lists a folder"],
        ),
        (
            "what is behind a link",
            |dir| put(dir, "behind/star.txt", "stars"),
            &["reads through a link"],
        ),
        (
            "a file it read before it wrote it",
            |dir| put(dir, "count.txt", "2"),
            &["reads a file, then writes it"],
        ),
    ],
    &[
        (
            "the text it had",
            |dir| put(dir, "data/sun.txt", "sun"),
            &["reads a file", "reads two files"],
        ),
        (
            "one of another name",
            |dir| {
                std::fs::rename(dir.join("data/list/c.txt"), dir.join("data/list/b.txt"))
                    .expect("a file can be renamed");
            },
            &["lists a folder"],
        ),
        (
            "that again",
            |dir| put(dir, "behind/star.txt", "star"),
            &["reads through a link"],
        ),
        (
            "that again",
            |dir| put(dir, "count.txt", "1"),
            &["reads a file, then writes it"],
        ),
    ],
    &[
        (
            "the same text, written anew",
            |dir| put(dir, "data/sun.txt", "sun"),
            &[],
        ),
        (
            "one less",
            |dir| remove(dir, "data/list/b.txt"),
            &["lists a folder"],
        ),
        // It never reads what was there.
        (
            "a file it writes first",
            |dir| put(dir, "kept.txt", "other"),
            &[],
        ),
        (
            "one more beside what it writes",
            |dir| put(dir, "data/list2/b.txt", ""),
            &["writes into a folder that is there"],
        ),
    ],
    &[
        (
            // As fast as a disk's clock may miss, and as long as it was.
            "twice in a row, the size and time as before",
            |dir| {
                let path = dir.join("data/moon.txt");
                let time = std::fs::metadata(&path).and_then(|about| about.modified());
                std::fs::write(&path, "noon").expect("a file can be written");
                std::fs::write(&path, "mood").expect("a file can be written");
                let file = std::fs::File::options().write(true).open(&path);
                let file = file.expect("the file opens");
                file.set_modified(time.expect("a time"))
                    .expect("a time can be set");
            },
            &["reads two files"],
        ),
        (
            "what is in a listed file",
            |dir| put(dir, "data/list/a.txt", "more"),
            &[],
        ),
        (
            "that is gone",
            |dir| remove(dir, "data/list2/b.txt"),
            &["writes into a folder that is there"],
        ),
    ],
    &[
        (
            "a larger file",
            |dir| put(dir, "data/moon.txt", "a moon"),
            &["reads two files", "asks how large a file is"],
        ),
        (
            "a file that wasn't there",
            |dir| put(dir, "data/none.txt", ""),
            &[
                "looks for a file that isn't there",
                "opens a file that isn't there",
            ],
        ),
        (
            "a file for a folder",
            |dir| {
                std::fs::remove_dir(dir.join("data/list/b")).expect("the folder is there");
                put(dir, "data/list/b", "");
            },
            &["lists a folder"],
        ),
    ],
    &[
        (
            "back",
            |dir| put(dir, "data/moon.txt", "moon"),
            &["reads two files", "asks how large a file is"],
        ),
        (
            "gone again",
            |dir| remove(dir, "data/none.txt"),
            &[
                "looks for a file that isn't there",
                "opens a file that isn't there",
            ],
        ),
        (
            "a file that is gone",
            |dir| remove(dir, "data/sun.txt"),
            &[
                "reads a file",
                "reads two files",
                "asks only whether it is there",
            ],
        ),
    ],
    &[
        (
            "a folder in its place",
            |dir| std::fs::create_dir(dir.join("data/sun.txt")).expect("a folder can be made"),
            &[
                "reads a file",
                "reads two files",
                "asks only whether it is there",
            ],
        ),
        (
            "a folder in the way of one it makes",
            |dir| std::fs::create_dir(dir.join("made")).expect("a folder can be made"),
            &["makes a folder and takes it away"],
        ),
    ],
    &[
        (
            "the file again",
            |dir| {
                std::fs::remove_dir(dir.join("data/sun.txt")).expect("the folder is there");
                put(dir, "data/sun.txt", "sun");
            },
            &[
                "reads a file",
                "reads two files",
                "asks only whether it is there",
            ],
        ),
        (
            "no folder to write into",
            |dir| std::fs::remove_dir_all(dir.join("data/list2")).expect("the folder is there"),
            &["writes into a folder that is there"],
        ),
        (
            "what is in a file it renames",
            |dir| put(dir, "data/name.txt", "names"),
            &["renames a file and back"],
        ),
        (
            "a file it takes away",
            |dir| remove(dir, "log.txt"),
            &["adds to a file"],
        ),
    ],
];

/// A folder link, which on Windows needs no rights when it is a junction.
fn link(from: &Path, to: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, from).expect("a link can be made");
    #[cfg(windows)]
    {
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            // It takes a slash for an option.
            .args([from, to].map(|path| path.display().to_string().replace('/', "\\")))
            .output();
        assert!(made.expect("cmd runs").status.success());
    }
}

fn project(name: &str, tests: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("files_tests_read")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    for folder in ["src", "data/list/b", "data/list2", "behind"] {
        std::fs::create_dir_all(dir.join(folder)).expect("a folder can be made");
    }
    link(&dir.join("linked"), &dir.join("behind"));
    let library = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let library = library.display().to_string().replace('\\', "/");
    let manifest = format!(
        "[project]\nname = \"{name}\"\nroot = \"src\"\nusings = [\"Standard\", \"Standard.Io as Io\", \
         \"Standard.Collections\", \"Standard.Testing\"]\n\n[libraries]\nStandard = \"{library}\"\n"
    );
    for (path, text) in [
        ("lilac.toml", manifest.as_str()),
        ("src/main.lilac", tests),
        ("data/sun.txt", "sun"),
        ("data/moon.txt", "moon"),
        ("data/name.txt", "name"),
        ("data/list/a.txt", ""),
        ("data/list2/a.txt", ""),
        ("behind/star.txt", "star"),
        ("count.txt", "1"),
        ("log.txt", ""),
    ] {
        put(&dir, path, text);
    }
    dir
}

/// Which tests ran, and which of them failed.
fn run(dir: &Path, sysroot: &Path, args: &[&str]) -> (BTreeSet<String>, BTreeSet<String>) {
    let output = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .arg("test")
        .args(args)
        .current_dir(dir)
        .env("LILAC_SYSROOT", sysroot)
        .output()
        .expect("lilac runs");
    let said = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
    assert!(
        said.contains("test result: "),
        "{said}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!said.contains("looks at"), "{said}");
    let (mut ran, mut failed) = (BTreeSet::new(), BTreeSet::new());
    for line in said.lines() {
        let named = line
            .strip_prefix("test \"")
            .and_then(|rest| rest.split_once("\" ... "));
        if let Some((name, how)) = named {
            ran.insert(name.to_owned());
            if how == "FAILED" {
                failed.insert(name.to_owned());
            }
        }
    }
    (ran, failed)
}

/// Runs what still has to, until what each test starts from is known. After `failed` failed.
fn settle(dir: &Path, sysroot: &Path, failed: &BTreeSet<String>) {
    let least = failed.len() + ALWAYS.len();
    let settled = (0..3).any(|_| run(dir, sysroot, &[]).0.len() == least);
    assert!(settled, "the same tests run again and again");
}

/// Which tests fail when every one runs, with nothing between.
fn run_every_one(dir: &Path) -> BTreeSet<String> {
    let exe = dir.join(format!(
        "build/debug/edits-test{}",
        std::env::consts::EXE_SUFFIX
    ));
    let names = TESTS
        .lines()
        .filter_map(|line| line.strip_prefix("test \""));
    let names = names.filter_map(|rest| rest.split_once("\" {"));
    let failed = names.enumerate().filter(|(index, _)| {
        let output = Command::new(&exe)
            .env("LILAC_TEST", index.to_string())
            .current_dir(dir)
            .output();
        !output.expect("the test starts").status.success()
    });
    failed.map(|(_, (name, _))| name.to_owned()).collect()
}

#[test]
fn an_edit_runs_what_looks_at_it() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = project("edits", TESTS);
    // The files are new, so what they were before a test is only known the second time.
    let (ran, failed) = run(&dir, &sysroot, &[]);
    assert_eq!((ran.len(), failed.len()), (17, 0), "{failed:?}");
    settle(&dir, &sysroot, &failed);

    let mut wrong = String::new();
    let mut failing: BTreeSet<String> = BTreeSet::new();
    for edits in EDITS {
        let what: Vec<&str> = edits.iter().map(|(what, ..)| *what).collect();
        // One that failed always runs again.
        let mut wanted: BTreeSet<String> = failing.clone();
        wanted.extend(ALWAYS.map(str::to_owned));
        for (_, edit, looks) in *edits {
            edit(&dir);
            wanted.extend(looks.iter().map(|name| (*name).to_owned()));
        }

        let (ran, failed) = run(&dir, &sysroot, &[]);
        if ran != wanted {
            let _ = writeln!(wrong, "{what:?}:\n  ran:    {ran:?}\n  wanted: {wanted:?}");
        }
        let in_all = run_every_one(&dir);
        if failed != in_all {
            let _ = writeln!(
                wrong,
                "{what:?}:\n  failed: {failed:?}\n  in all: {in_all:?}"
            );
        }
        settle(&dir, &sysroot, &failed);
        failing = failed;
    }
    assert!(wrong.is_empty(), "{wrong}");
}

const THREADS: &str = r#"using Standard.Threads as Threads

main: function () nothing {}

Reader: structure {
    number: Int

    run: function (self) nothing {
        index: Int = 0

        loop if index < 200 {
            expect(not Io.exists($"data/{self.number}/{index}"))
            index += 1
        }
    }
}

Talker: structure {
    run: function (self) nothing {
        index: Int = 0

        loop if index < 400 {
            Io.print_error($"a {index} b\n")
            index += 1
        }
    }
}

test "threads that look and talk" {
    readers: Threads.ThreadGroup[Reader] = Threads.ThreadGroup[Reader].new()
    talkers: Threads.ThreadGroup[Talker] = Threads.ThreadGroup[Talker].new()
    index: Int = 0

    loop if index < 6 {
        readers.start(Reader { number = index })
        talkers.start(Talker {})
        index += 1
    }

    readers.join()
    talkers.join()
}

test "a panic it expects while others talk" {
    talkers: Threads.ThreadGroup[Talker] = Threads.ThreadGroup[Talker].new()
    index: Int = 0

    loop if index < 6 {
        talkers.start(Talker {})
        index += 1
    }

    number: Int = 7
    expect_panic($"{number} is {number} and no more")

    // The panic's own text is many writes.
    talkers.join()
    fail_with("7 is 7 and no more")
}

test "a path too long to say whole" {
    name: String = ""

    loop if name.get_count() < 4080 {
        name.add("abcdefghij")
    }

    expect(not Io.exists(name))
}
"#;

/// Each mark is one write, so those of several threads don't mix, nor with what others
/// write to standard error.
#[test]
fn marks_of_threads_stay_whole() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = project("threads", THREADS);
    for _ in 0..5 {
        let (ran, failed) = run(&dir, &sysroot, &["--all"]);
        assert_eq!((ran.len(), failed.len()), (3, 0), "{failed:?}");
    }

    let exe = format!("build/debug/threads-test{}", std::env::consts::EXE_SUFFIX);
    let marks = |test: &str| {
        let output = Command::new(dir.join(&exe))
            .env("LILAC_TEST", test)
            .current_dir(&dir)
            .output()
            .expect("the test starts");
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        let mut looks: Vec<String> = Vec::new();
        let mut rest = said.as_str();
        while let Some((_, after)) = rest.split_once("lilac-test looks at\0") {
            let (look, after) = after.split_once('\0').expect("a mark ends");
            looks.push(look.to_owned());
            rest = after;
        }
        looks.sort();
        looks
    };
    let mut wanted: Vec<String> = (0..6)
        .flat_map(|reader| (0..200).map(move |index| format!("kind data/{reader}/{index}")))
        .collect();
    wanted.sort();
    for _ in 0..5 {
        assert!(marks("0") == wanted, "some marks got mixed");
    }
    assert_eq!(marks("2"), ["long "]);
}
