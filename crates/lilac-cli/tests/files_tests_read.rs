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

/// A folder of this repository, as a manifest writes it.
fn in_repository(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    path.display().to_string().replace('\\', "/")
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
    let library = in_repository("lib/Standard");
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

/// `program`, for which the shared libraries in `libraries` are where the system looks.
fn with_libraries(program: impl AsRef<std::ffi::OsStr>, dir: &Path) -> Command {
    let variable = if cfg!(windows) {
        "PATH"
    } else if cfg!(target_os = "macos") {
        "DYLD_LIBRARY_PATH"
    } else {
        "LD_LIBRARY_PATH"
    };
    let before = std::env::var_os(variable).unwrap_or_default();
    let folders = std::iter::once(dir.join("libraries")).chain(std::env::split_paths(&before));
    let mut command = Command::new(program);
    command.env(variable, std::env::join_paths(folders).expect("they join"));
    command
}

/// Which tests ran, and which of them failed.
fn run(dir: &Path, sysroot: &Path, args: &[&str]) -> (BTreeSet<String>, BTreeSet<String>) {
    let output = with_libraries(env!("CARGO_BIN_EXE_lilac"), dir)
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
fn settle(dir: &Path, sysroot: &Path, always: &[&str], failed: &BTreeSet<String>) {
    let mut least = failed.clone();
    least.extend(always.iter().map(|name| (*name).to_owned()));
    let mut ran = BTreeSet::new();
    for _ in 0..3 {
        ran = run(dir, sysroot, &[]).0;
        if ran == least {
            return;
        }
    }
    panic!("the same tests run again and again: {ran:?}, not {least:?}");
}

/// Which tests fail when every one runs, with nothing between.
fn run_every_one(dir: &Path, tests: &str) -> BTreeSet<String> {
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    let exe = dir.join(format!(
        "build/debug/{name}-test{}",
        std::env::consts::EXE_SUFFIX
    ));
    let names = tests
        .lines()
        .filter_map(|line| line.strip_prefix("test \""));
    let names = names.filter_map(|rest| rest.split_once("\" {"));
    let failed = names.enumerate().filter(|(index, _)| {
        let output = with_libraries(&exe, dir)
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
    follow_edits(&dir, &sysroot, TESTS, &ALWAYS, EDITS);
}

/// Makes each of `edits` in the project `dir`, and wants the tests to run that it says, and what a run of
/// every one of `tests` says. Those of `always` run every time.
fn follow_edits(dir: &Path, sysroot: &Path, tests: &str, always: &[&str], edits: &[&[Edit]]) {
    // The files are new, so what they were before a test is only known the second time.
    let count = tests
        .lines()
        .filter(|line| line.starts_with("test \""))
        .count();
    let (ran, failed) = run(dir, sysroot, &[]);
    assert_eq!((ran.len(), failed.len()), (count, 0), "{failed:?}");
    settle(dir, sysroot, always, &failed);

    let mut failing: BTreeSet<String> = BTreeSet::new();
    for edits in edits {
        let what: Vec<&str> = edits.iter().map(|(what, ..)| *what).collect();
        // One that failed always runs again.
        let mut wanted: BTreeSet<String> = failing.clone();
        wanted.extend(always.iter().map(|name| (*name).to_owned()));
        for (_, edit, looks) in *edits {
            edit(dir);
            wanted.extend(looks.iter().map(|name| (*name).to_owned()));
        }

        let mut wrong = String::new();
        let (ran, failed) = run(dir, sysroot, &[]);
        if ran != wanted {
            let _ = writeln!(wrong, "{what:?}:\n  ran:    {ran:?}\n  wanted: {wanted:?}");
        }
        let in_all = run_every_one(dir, tests);
        if failed != in_all {
            let _ = writeln!(
                wrong,
                "{what:?}:\n  failed: {failed:?}\n  in all: {in_all:?}"
            );
        }
        // A test that should have run may have left something for the next ones.
        assert!(wrong.is_empty(), "{wrong}");
        settle(dir, sysroot, always, &failed);
        failing = failed;
    }
}

/// What `libraries/SDL` calls here, in SDL's place, so that no test needs SDL itself. Nothing it does
/// is told to `lilac test`: its `Standard` is another one than the program's.
const STAND_IN: &str = r#"using Standard.Heap
using Standard.Heap as Heap

SDL_LoadFile: export function (path: CString, size: ref Uint) data: ref unknown {
    data = @address_to_ptr(0x0)
    Heap.default_allocator = .Some(PageAllocator.ALLOCATOR)
    text: String = Io.read_file($"{path}") else { return }
    text = changed(text)
    bytes: UnsafeSlice[Byte] = text.bytes().unsafe_slice()
    size = bytes.get_count().to_uint_wrapping()
    data = SDL_malloc(size + 1)
    @memcpy(data, ref bytes.base() as ref unknown, size as @bit_native)
}

SDL_SaveFile: export function (path: CString, data: ref unknown, size: Uint) done: CBool {
    done = false
    file: Io.File = Io.File.create($"{path}") else { return }
    file.write_bytes(@byte_buffer_from(data as ref @bit8, size as @bit_native)) else { return }
    done = true
}

PathInfo: structure {
    type: CInt
    size: Uint64
    create_time: Int64
    modify_time: Int64
    access_time: Int64
}

SDL_GetPathInfo: export function (path: CString, info: ref PathInfo) done: CBool {
    done = false
    found: Io.PathInfo = Io.path_info($"{path}") else { return }
    info.type = if found.kind == .Folder then 2 else 1
    done = true
}

SDL_CreateDirectory: export function (path: CString) done: CBool {
    done = false
    if not Io.exists($"{path}") {
        Io.create_folder($"{path}") else { return }
    }
    done = true
}

SDL_RemovePath: export function (path: CString) done: CBool {
    done = true
    if Io.remove_file($"{path}") {
        return
    }
    if Io.remove_folder($"{path}") {
        return
    }
    done = false
}

SDL_GetError: export function () text: CString {
    text = CString.literal("it didn't work")
}

SDL_malloc: export function (size: Uint) memory: ref unknown {
    memory = PageAllocator.ALLOCATOR.allocate_raw(size.to_int_wrapping(), 16)
}

SDL_free: export function (memory: ref unknown) nothing {}
"#;

const LIBRARY_TESTS: &str = r#"using SDL.Filesystem

main: function () nothing {}

text_of: function (path: String) text: String {
    bytes: List[Byte] = load_file(path) else -> _why: SDL.Error { fail_with($"no {path}") }
    text = String.from_bytes_lossy(bytes.get_unsafe_slice())
}

save: function (path: String, text: String) nothing {
    bytes: List[Byte] = List[Byte].new()
    bytes.add_slice(text.bytes().unsafe_slice())
    save_file(path, bytes) else -> _why: SDL.Error { fail_with($"no {path}") }
}

remove: function (path: String) nothing {
    remove_path(path) else -> _why: SDL.Error { fail_with($"{path} stays") }
}

make: function (path: String) nothing {
    create_directory(path) else -> _why: SDL.Error { fail_with($"no {path}") }
}

// Named in `lilac.toml`, as a library does it.
own_size_of: function (path: String) size: Uint {
    tell_look(.Contents, path)
    size = 0
    SDL.C.SDL_free(SDL.C.SDL_LoadFile(path, ref size))
}

test "loads a file" {
    expect_equal[String](text_of("data/sun.txt"), "sun")
}

test "loads a file that isn't there" {
    if load_file("data/none.txt") -> _bytes: List[Byte] {
        fail_with("it is there")
    }
}

test "asks only whether it is there" {
    expect(exists("data/sun.txt"))
}

test "saves a file and loads it again" {
    save("kept.txt", "kept")
    expect_equal[String](text_of("kept.txt"), "kept")
}

test "makes a folder and takes it away" {
    make("made/deep")
    save("made/deep/x.txt", "x")
    expect_equal[String](text_of("made/deep/x.txt"), "x")
    remove("made/deep/x.txt")
    remove("made/deep")
    remove("made")
}

test "wants a folder that is there" {
    make("data/list")
    expect(not exists("data/list/new.txt"))
}

test "loads with a wrapper of its own" {
    expect_equal(own_size_of("data/moon.txt"), 4)
}

test "calls the C library past the wrappers" {
    size: Uint = 0
    SDL.C.SDL_free(SDL.C.SDL_LoadFile("data/moon.txt", ref size))
    expect_equal(size, 4)
}

test "asks when a file was read" {
    info: PathInfo = path_info("data/moon.txt") else -> _why: SDL.Error { fail_with("no moon") }
    expect(info.type == .File)
}

test "uses its memory" {
    SDL.C.SDL_free(SDL.C.SDL_malloc(10))
}

test "uses nothing of it" {
    expect(true)
}
"#;

const LIBRARY_ALWAYS: [&str; 2] = [
    "calls the C library past the wrappers",
    "asks when a file was read",
];

const LIBRARY_EDITS: &[&[Edit]] = &[
    &[("nothing", |_| {}, &[])],
    &[
        (
            "another text",
            |dir| put(dir, "data/sun.txt", "sum"),
            &["loads a file"],
        ),
        (
            "another size",
            |dir| put(dir, "data/moon.txt", "a moon"),
            &["loads with a wrapper of its own"],
        ),
        (
            "a file in a folder it wanted",
            |dir| put(dir, "data/list/new.txt", ""),
            &["wants a folder that is there"],
        ),
        (
            "a file it saves first",
            |dir| put(dir, "kept.txt", "other"),
            &[],
        ),
        (
            "a file that wasn't there",
            |dir| put(dir, "data/none.txt", ""),
            &["loads a file that isn't there"],
        ),
    ],
    &[
        (
            "a file that is gone",
            |dir| remove(dir, "data/sun.txt"),
            &["loads a file", "asks only whether it is there"],
        ),
        (
            "that size again",
            |dir| put(dir, "data/moon.txt", "moon"),
            &["loads with a wrapper of its own"],
        ),
        (
            "that is gone",
            |dir| remove(dir, "data/list/new.txt"),
            &["wants a folder that is there"],
        ),
        (
            "gone again",
            |dir| remove(dir, "data/none.txt"),
            &["loads a file that isn't there"],
        ),
        (
            "something in a folder it makes",
            |dir| {
                std::fs::create_dir(dir.join("made")).expect("a folder can be made");
                put(dir, "made/other.txt", "");
            },
            &["makes a folder and takes it away"],
        ),
    ],
    &[
        (
            "the file again",
            |dir| put(dir, "data/sun.txt", "sun"),
            &["loads a file", "asks only whether it is there"],
        ),
        (
            "nothing in its way",
            |dir| std::fs::remove_dir_all(dir.join("made")).expect("the folder is there"),
            &["makes a folder and takes it away"],
        ),
    ],
    // The program is the same, and so is what it was linked with.
    &[(
        "another shared library",
        |dir| {
            let name = library_name();
            std::fs::copy(
                dir.join("other").join(&name),
                dir.join("libraries").join(&name),
            )
            .expect("a library can be copied");
        },
        &[
            "loads a file",
            "loads a file that isn't there",
            "asks only whether it is there",
            "saves a file and loads it again",
            "makes a folder and takes it away",
            "wants a folder that is there",
            "loads with a wrapper of its own",
            "uses its memory",
            "uses nothing of it",
        ],
    )],
];

fn library_name() -> String {
    let (prefix, suffix) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    format!("{prefix}SDL3{suffix}")
}

/// Builds the stand-in for SDL, whose `changed` gives `text`, into the project's folder `into`.
fn build_stand_in(dir: &Path, sysroot: &Path, text: &str, into: &str) {
    let source = dir.join("stand-in");
    let _ = std::fs::remove_dir_all(&source);
    std::fs::create_dir_all(source.join("src")).expect("a folder can be made");
    std::fs::create_dir_all(dir.join(into)).expect("a folder can be made");
    let changed =
        format!("\nchanged: function (text: String) other: String {{ other = {text} }}\n");
    put(&source, "src/main.lilac", &(STAND_IN.to_owned() + &changed));
    let manifest = format!(
        "[project]\nname = \"SDL3\"\nroot = \"src\"\nusings = [\"Standard\", \"Standard.C\", \"Standard.Io as Io\"]\n\n\
         [libraries]\nStandard = \"{}\"\n\n[build]\nemit = \"library\"\n",
        in_repository("lib/Standard")
    );
    put(&source, "lilac.toml", &manifest);
    let output = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["build", "-o"])
        .arg(dir.join(into).join(library_name()))
        .current_dir(&source)
        .env("LILAC_SYSROOT", sysroot)
        .output()
        .expect("lilac runs");
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{said}");
}

/// A library that has C open its files takes part when it says what it looks at, as `libraries/SDL` does.
#[test]
fn a_library_says_what_it_looks_at() {
    let (Some(sysroot), Some(clang)) = (support::sysroot(), support::clang()) else {
        eprintln!("skipping: no lld or clang");
        return;
    };
    let dir = project("library", LIBRARY_TESTS);
    build_stand_in(&dir, &sysroot, "text", "libraries");
    build_stand_in(&dir, &sysroot, "$\"{text}!\"", "other");

    let mut manifest = std::fs::read_to_string(dir.join("lilac.toml")).expect("it is there");
    let linked = if cfg!(windows) {
        "SDL3.lib".to_owned()
    } else {
        library_name()
    };
    let _ = write!(
        manifest,
        "SDL = \"{}\"\n\n[link]\nargs = [\"libraries/{linked}\"]\n",
        in_repository("libraries/SDL")
    );
    if cfg!(target_os = "linux") {
        // The stand-in needs a C library, and brings none.
        let clang = clang.display();
        let _ = write!(manifest, "libc = true\nlinker = \"{clang}\"\n");
    }
    manifest.push_str("\n[test]\nrepeatable = [\"own_size_of\"]\n");
    put(&dir, "lilac.toml", &manifest);
    follow_edits(
        &dir,
        &sysroot,
        LIBRARY_TESTS,
        &LIBRARY_ALWAYS,
        LIBRARY_EDITS,
    );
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

    // They still talk, and go on until the program ends.
    fail_with("7 is 7 and no more")
}

test "a panic whose message takes several writes" {
    long: String = String.repeat("a€b", 4000)
    expect_panic(long)
    fail_with(long)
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
        assert_eq!((ran.len(), failed.len()), (4, 0), "{failed:?}");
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
    assert_eq!(marks("3"), ["long "]);
}
