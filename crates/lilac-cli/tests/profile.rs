//! The library `Profile`: what it says of an address is what LLVM's tools say, for every function of
//! `tests/standard` in each system's format, and damaged files don't harm it. Its small tests are
//! the project `tests/profile`.

mod support;

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

struct Tools {
    /// LLVM's programs.
    bin: PathBuf,
    sysroot: PathBuf,
    dir: PathBuf,
}

fn tools(name: &str) -> Option<Tools> {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld in LLVM_SYS_181_PREFIX");
        return None;
    };
    let bin = PathBuf::from(std::env::var_os("LLVM_SYS_181_PREFIX")?).join("bin");
    for tool in [
        "clang",
        "ld.lld",
        "llvm-nm",
        "llvm-symbolizer",
        "llvm-pdbutil",
        "dsymutil",
    ] {
        if !bin
            .join(format!("{tool}{}", std::env::consts::EXE_SUFFIX))
            .is_file()
        {
            eprintln!("skipping: no {tool} in LLVM_SYS_181_PREFIX");
            return None;
        }
    }
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("profile")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates the scratch folder");
    Some(Tools { bin, sysroot, dir })
}

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// What a program that succeeds prints.
fn run(command: &mut Command) -> String {
    let out = command.output().expect("starts the program");
    assert!(
        out.status.success(),
        "{command:?} failed:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n")
}

impl Tools {
    fn lilac(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
        command.env("LILAC_SYSROOT", &self.sysroot);
        command
    }

    fn llvm(&self, name: &str) -> Command {
        Command::new(self.bin.join(name))
    }

    /// Builds `tests/profile/programs/<name>.lilac` for this machine.
    fn program(&self, name: &str) -> PathBuf {
        let exe = self
            .dir
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        let library = |name: &str| {
            format!(
                "--lib={name}={}",
                repository().join("lib").join(name).display()
            )
        };
        run(self
            .lilac()
            .args([
                "build",
                "-q",
                "--mode=release",
                &library("Standard"),
                &library("Profile"),
            ])
            .arg(format!(
                "--build-dir={}",
                // Without `.exe` the program itself has that name.
                self.dir.join(format!("{name}-build")).display()
            ))
            .arg("-o")
            .arg(&exe)
            .arg(repository().join(format!("tests/profile/programs/{name}.lilac"))));
        exe
    }

    /// `tests/standard`, linked for `target`. No test's name has the filter in it, so none runs.
    fn standard_tests(&self, target: &str, mode: &str) -> PathBuf {
        let build = self.dir.join("standard");
        run(self
            .lilac()
            .args([
                "test",
                "-q",
                "--debug-info=on",
                "--filter=no test is called this",
            ])
            .args([format!("--mode={mode}"), format!("--target={target}")])
            .arg(format!("--build-dir={}", build.display()))
            .arg(repository().join("tests/standard")));
        let folder = products(&build, target, mode);
        ["standard-test", "standard-test.exe"]
            .map(|name| folder.join(name))
            .into_iter()
            .find(|path| path.is_file())
            .expect("the test program")
    }
}

/// Where a build for `target` puts what it makes. One for this machine has no folder of the target's
/// name.
fn products(build: &Path, target: &str, mode: &str) -> PathBuf {
    let folder = build.join(target).join(mode);
    if folder.is_dir() {
        folder
    } else {
        build.join(mode)
    }
}

impl Tools {
    fn small_program(&self, source: &Path, target: &str, mode: &str) -> PathBuf {
        let dir = self.dir.join(target);
        std::fs::create_dir_all(&dir).expect("creates a folder");
        let program = dir.join("small.exe");
        let standard = repository().join("lib/Standard");
        run(self
            .lilac()
            .args(["build", "-q", "--debug-info=on"])
            .arg(format!("--lib=Standard={}", standard.display()))
            .args([format!("--target={target}"), format!("--mode={mode}")])
            .arg(format!("--build-dir={}", dir.display()))
            .arg("-o")
            .arg(&program)
            .arg(source));
        program
    }
}

/// `tests/profile/programs/places.lilac`, built once for all tests here.
fn places(tools: &Tools) -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| tools.program("places")).clone()
}

/// A function around an address, and where in it that is.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Place {
    name: String,
    path: String,
    line: u32,
}

/// Paths come out with either slash, and on Windows in either case.
fn plain_path(path: &str) -> String {
    path.replace('\\', "/").replace("??", "").to_lowercase()
}

/// Some offsets into every function of `program`: its start, and `count - 1` places after that.
fn offsets_in(places: &Path, program: &Path, count: u64) -> Vec<u64> {
    let mut offsets = Vec::new();
    for line in run(Command::new(places).arg("functions").arg(program)).lines() {
        let mut parts = line.split('\t');
        let mut number = || {
            parts
                .next()
                .and_then(|part| part.parse::<u64>().ok())
                .expect("a number")
        };
        let (start, size) = (number(), number());
        offsets.extend((0..count).map(|index| start + size * index / count));
    }
    offsets.sort_unstable();
    offsets.dedup();
    offsets
}

/// What `Profile` says of each offset.
fn ours(tools: &Tools, places: &Path, program: &Path, offsets: &[u64]) -> Vec<Vec<Place>> {
    let list = tools.dir.join("offsets.txt");
    let text: Vec<String> = offsets.iter().map(u64::to_string).collect();
    std::fs::write(&list, text.join("\n")).expect("writes the offsets");
    let mut found: Vec<Vec<Place>> = Vec::new();
    for line in run(Command::new(places).arg("find").arg(program).arg(&list)).lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        match (parts.as_slice(), found.last_mut()) {
            ([name, path, line, _column], Some(places)) => places.push(Place {
                name: (*name).to_owned(),
                path: plain_path(path),
                line: line.parse().expect("a line"),
            }),
            _ => found.push(Vec::new()),
        }
    }
    assert_eq!(found.len(), offsets.len());
    found
}

/// What `llvm-symbolizer` says of each offset. `start` is where the program would begin, and
/// `names` which names it gives.
fn theirs(
    tools: &Tools,
    file: &Path,
    start: Option<u64>,
    names: &str,
    offsets: &[u64],
) -> Vec<Vec<Place>> {
    if offsets.is_empty() {
        return Vec::new();
    }
    let list = tools.dir.join("addresses.txt");
    let text: Vec<String> = offsets
        .iter()
        .map(|offset| format!("{:#x}", offset + start.unwrap_or(0)))
        .collect();
    std::fs::write(&list, text.join("\n") + "\n").expect("writes the addresses");
    let mut command = tools.llvm("llvm-symbolizer");
    command
        .args(["--no-demangle", names, "--output-style=LLVM"])
        .arg(format!("--obj={}", file.display()))
        .stdin(std::fs::File::open(&list).expect("opens the addresses"));
    if start.is_none() {
        command.arg("--relative-address");
    }
    let found: Vec<Vec<Place>> = run(&mut command)
        .trim_end()
        .split("\n\n")
        .map(|block| {
            let lines: Vec<&str> = block.lines().collect();
            lines
                .chunks(2)
                .map(|pair| {
                    let mut place = pair[1].rsplitn(3, ':');
                    place.next();
                    let line = place
                        .next()
                        .and_then(|line| line.parse().ok())
                        .expect("a line");
                    Place {
                        name: pair[0].replace("??", ""),
                        path: plain_path(place.next().expect("a path")),
                        line,
                    }
                })
                .filter(|place| !place.name.is_empty() || !place.path.is_empty())
                .collect()
        })
        .collect();
    assert_eq!(found.len(), offsets.len());
    found
}

fn expect_same(what: &str, offsets: &[u64], ours: &[Vec<Place>], theirs: &[Vec<Place>]) {
    let different: Vec<usize> = (0..offsets.len())
        .filter(|&at| ours[at] != theirs[at])
        .collect();
    if let Some(&first) = different.first() {
        panic!(
            "{what}: {} of {} differ. The first, {:#x}:\n{:#?}\nand not\n{:#?}",
            different.len(),
            offsets.len(),
            offsets[first],
            ours[first],
            theirs[first]
        );
    }
}

/// Compares a program whose lines are DWARF. `file` is what LLVM reads them from.
fn compare_dwarf(
    tools: &Tools,
    places: &Path,
    program: &Path,
    file: &Path,
    start: u64,
    mark: &str,
) -> usize {
    let what = program.display().to_string();
    let offsets = offsets_in(places, program, 2);
    let mut ours = ours(tools, places, program, &offsets);
    let mut theirs = theirs(tools, file, Some(start), "--functions=short", &offsets);

    // The names that only the linker has come in another mode, as the linker wrote them.
    let unnamed: Vec<usize> = (0..offsets.len())
        .filter(|&at| theirs[at].is_empty())
        .collect();
    let unnamed_offsets: Vec<u64> = unnamed.iter().map(|&at| offsets[at]).collect();
    let linked = self::theirs(
        tools,
        file,
        Some(start),
        "--functions=linkage",
        &unnamed_offsets,
    );
    for (&at, mut places) in unnamed.iter().zip(linked) {
        for place in &mut places {
            let name = place.name.strip_prefix(mark).unwrap_or(&place.name);
            place.name = lilac_ty::demangle_text(name);
            // What it gives as the file is the object's.
            assert_eq!(place.line, 0);
            place.path.clear();
        }
        theirs[at] = places;
    }
    expect_same(&what, &offsets, &ours, &theirs);

    // The test would find a wrong line.
    ours[offsets.len() / 2][0].line += 1;
    assert_ne!(ours, theirs);
    offsets.len()
}

#[test]
fn linux_programs_say_what_llvm_says() {
    for mode in ["debug", "release"] {
        let Some(tools) = tools(&format!("linux-{mode}")) else {
            return;
        };
        let places = places(&tools);
        let program = tools.standard_tests("x86_64-unknown-linux", mode);
        let count = compare_dwarf(&tools, &places, &program, &program, 0x20_0000, "");
        assert!(count > 10_000, "only {count} places");
        compare_demangled(&tools, &places, &program);
    }
}

/// `Profile` has the compiler's demangler written again in Lilac.
fn compare_demangled(tools: &Tools, places: &Path, program: &Path) {
    let symbols: Vec<String> = run(tools
        .llvm("llvm-nm")
        .args(["--format=just-symbols"])
        .arg(program))
    .lines()
    .map(str::to_owned)
    .collect();
    assert!(symbols.iter().filter(|symbol| symbol.contains('[')).count() > 1000);
    let list = tools.dir.join("symbols.txt");
    std::fs::write(&list, symbols.join("\n")).expect("writes the symbols");
    let ours = run(Command::new(places).arg("demangle").arg(&list));
    assert_eq!(ours.lines().count(), symbols.len());
    for (symbol, ours) in symbols.iter().zip(ours.lines()) {
        assert_eq!(ours, lilac_ty::demangle_text(symbol), "{symbol}");
    }
}

/// C code has what `lilac` doesn't write: DWARF 3 and 5, addresses of 32 bits, and entries for
/// functions that the linker left out.
#[test]
fn c_programs_say_what_llvm_says() {
    let Some(tools) = tools("c") else { return };
    let places = places(&tools);
    let sources = [
        ("first.c", FIRST),
        ("second.c", SECOND),
        ("shared.h", SHARED),
    ];
    for (name, text) in sources {
        std::fs::write(tools.dir.join(name), text).expect("writes the C code");
    }
    for target in ["x86_64-unknown-linux-gnu", "i686-unknown-linux-gnu"] {
        for version in ["-gdwarf-3", "-gdwarf-4", "-gdwarf-5", "-gdwarf-5 -gdwarf64"] {
            if version.contains("64") && !target.contains("64") {
                continue;
            }
            let mut objects = Vec::new();
            for name in ["first", "second"] {
                let object = tools.dir.join(format!("{name}.o"));
                run(tools
                    .llvm("clang")
                    .args(["-O2", "-ffreestanding", "-ffunction-sections", "-c"])
                    .arg(format!("--target={target}"))
                    .args(version.split(' '))
                    .arg(tools.dir.join(format!("{name}.c")))
                    .arg("-o")
                    .arg(&object));
                objects.push(object);
            }
            let program = tools.dir.join("program");
            run(tools
                .llvm("ld.lld")
                .args(["-static", "--gc-sections", "--image-base=0x200000", "-o"])
                .arg(&program)
                .args(&objects));
            let count = compare_dwarf(&tools, &places, &program, &program, 0x20_0000, "");
            assert!(count >= 6, "{target} {version}: only {count} places");
        }
    }
}

const SHARED: &str = "
static inline int mix(int a, int b) {
    a ^= b << 3;
    if (a > 100)
        a -= b;
    return a * 7;
}
";

const FIRST: &str = "
#include \"shared.h\"
extern int other(int *, int);
__attribute__((noinline)) int sum(int *p, int n) {
    int s = 0;
    for (int i = 0; i < n; i++) {
        if (__builtin_expect(p[i] < 0, 0))
            s -= mix(p[i], n);
        else
            s += mix(s, p[i]);
    }
    return s;
}
int unused(int x) { return mix(x, x + 1); }
void _start(void) {
    int a[4] = {1, 2, -3, 4};
    volatile int r = sum(a, 4) + other(a, 4);
    (void)r;
    for (;;);
}
";

const SECOND: &str = "
#include \"shared.h\"
static int inner(int *p) { return mix(p[0], p[1]); }
int gone(int *p) { return inner(p) * 3; }
int other(int *p, int n) {
    int s = 0;
    while (n-- > 1)
        s ^= inner(p + n - 1);
    return s;
}
";

/// Two overloads of a hook have one name, and so have two closures. A PDB knows an inlined function by
/// its name and its type, so without their types all would be in the place of the first, for debuggers
/// too.
#[test]
fn overloads_that_are_inlined_keep_their_places() {
    let Some(tools) = tools("overloads") else {
        return;
    };
    let places = places(&tools);
    let project = tools.dir.join("fruit");
    std::fs::create_dir_all(&project).expect("creates a folder");
    let pears = APPLES
        .replace("Apples", "Pears")
        .replace("apples", "pears")
        // LLVM moves less than a real multiplication to where its result is used, and gives it the line there.
        .replace("n * n * 9", "(n + 11) * (n + 5)");
    let files = [
        ("main.lilac", FRUIT.to_owned()),
        ("apples.lilac", APPLES.to_owned()),
        (
            "pears.lilac",
            format!("// The line of this one is another.\n\n{pears}"),
        ),
    ];
    for (name, text) in files {
        std::fs::write(project.join(name), text).expect("writes the program");
    }

    for (target, start) in [
        ("x86_64-pc-windows-msvc", None),
        ("x86_64-unknown-linux", Some(0x20_0000)),
        ("aarch64-apple-darwin", Some(0x1_0000_0000)),
    ] {
        for mode in ["debug", "release"] {
            let program = tools.small_program(&project, target, mode);
            let functions = run(Command::new(&places).arg("functions").arg(&program));
            // The function that adds may be a part of another one.
            let offsets: Vec<u64> = functions
                .lines()
                .filter(|line| !line.contains("Standard.") && !line.contains("\t.lilac."))
                .flat_map(|line| {
                    let mut numbers = line.split('\t').map(str::parse::<u64>);
                    let mut number = || numbers.next().and_then(Result::ok).expect("a number");
                    let begin = number();
                    begin..begin + number()
                })
                .collect();
            let ours = ours(&tools, &places, &program, &offsets);

            for (name, expected) in [
                ("@add", [("apples.lilac", 8), ("pears.lilac", 10)]),
                ("closure", [("apples.lilac", 11), ("pears.lilac", 13)]),
            ] {
                let found: BTreeSet<(&str, u32)> = ours
                    .iter()
                    .flatten()
                    // Code that LLVM made of two places has line 0.
                    .filter(|place| place.name == name && place.line != 0)
                    .map(|place| (place.path.rsplit('/').next().unwrap_or(""), place.line))
                    .collect();
                assert_eq!(found, BTreeSet::from(expected), "{target}, {mode}: {name}");
            }

            let (offsets, ours): (Vec<u64>, Vec<Vec<Place>>) = offsets
                .into_iter()
                .zip(ours)
                .filter(|(_, places)| {
                    places
                        .iter()
                        .any(|place| place.name == "@add" || place.name == "closure")
                })
                .unzip();
            if let Some(start) = start {
                let lines = if target.contains("apple") {
                    let bundle = tools.dir.join("fruit.dSYM");
                    run(tools.llvm("dsymutil").arg("-o").arg(&bundle).arg(&program));
                    bundle.join("Contents/Resources/DWARF/small.exe")
                } else {
                    program
                };
                let theirs = theirs(&tools, &lines, Some(start), "--functions=short", &offsets);
                expect_same(&format!("{target}, {mode}"), &offsets, &ours, &theirs);
            } else {
                let records = Records::read(&tools, &program.with_extension("pdb"));
                for (offset, places) in offsets.iter().zip(&ours) {
                    let lines: Vec<(String, u32)> = places
                        .iter()
                        .map(|place| (place.path.clone(), place.line))
                        .collect();
                    assert_eq!(lines, records.lines(*offset, places.len()), "{offset:#x}");
                }
            }
        }
    }
}

const FRUIT: &str = "
using Standard
using Standard.Io
using Standard.Process as Process

count_both: function (count: Int) nothing {
    apples: Apples = Apples { count = count } + Apples { count = count * 3 }
    pears: Pears = Pears { count = count * 5 } + Pears { count = count * 7 }
    print_line($\"{apples.count} {pears.count} {changed_apples(count)} {changed_pears(count)}\")
}

change: function (count: Int, how: function (Int) Int) Int => how(count)

main: function () nothing {
    count_both(Process.arguments().get_count())
}
";

const APPLES: &str = "using Standard

Apples: structure {
    count: Int
}

@add: function (a: Apples, b: Apples) Apples =>
    Apples { count = a.count * b.count }

changed_apples: function (count: Int) Int =>
    change(count, (n) => n * n * 9)
";

/// The names are in another file, which can be gone, or be of another build.
#[test]
fn a_pdb_of_another_build_is_refused() {
    let Some(tools) = tools("other-build") else {
        return;
    };
    let places = places(&tools);
    let build = |text: &str| {
        let source = tools.dir.join("small.lilac");
        std::fs::write(&source, text).expect("writes the program");
        tools.small_program(&source, "x86_64-pc-windows-msvc", "debug")
    };
    let program = build(SMALL);
    let pdb = program.with_extension("pdb");
    let functions = || {
        let out = Command::new(&places)
            .arg("functions")
            .arg(&program)
            .output()
            .expect("runs");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    assert!(functions().0);
    let first = std::fs::read(&program).expect("reads the program");
    build(&SMALL.replace("< 10", "< 12"));
    std::fs::write(&program, first).expect("writes the first program");
    let (_, said) = functions();
    assert!(said.contains("has the names of another build"), "{said}");
    std::fs::remove_file(&pdb).expect("removes the names");
    let (_, said) = functions();
    assert!(
        said.contains("it has no names of its functions, and there is no"),
        "{said}"
    );
}

/// What tells one build from another is what LLVM's tools read in the file.
#[test]
fn a_file_says_which_build_it_is() {
    let Some(tools) = tools("identity") else {
        return;
    };
    for tool in ["llvm-readobj", "llvm-readelf"] {
        let file = format!("{tool}{}", std::env::consts::EXE_SUFFIX);
        if !tools.bin.join(file).is_file() {
            eprintln!("skipping: no {tool} in LLVM_SYS_181_PREFIX");
            return;
        }
    }
    let places = places(&tools);
    let source = tools.dir.join("small.lilac");
    std::fs::write(&source, "main: function () nothing {}\n").expect("writes the program");
    let identity = |program: &Path| run(Command::new(&places).arg("identity").arg(program));
    let number = |text: &str, name: &str| -> u64 {
        let line = text
            .lines()
            .find_map(|line| line.trim().strip_prefix(name))
            .unwrap_or_else(|| panic!("no {name} in\n{text}"));
        // The time is there as a date too: `2026-12-30 05:00:00 (0x6953...)`.
        match line.split_once("(0x") {
            Some((_, hex)) => u64::from_str_radix(hex.trim_end_matches(')'), 16),
            None => line.trim().parse(),
        }
        .expect("a number")
    };

    let windows = tools.small_program(&source, "x86_64-pc-windows-msvc", "debug");
    let head = run(tools
        .llvm("llvm-readobj")
        .arg("--file-headers")
        .arg(&windows));
    let bytes = [
        number(&head, "TimeDateStamp:"),
        number(&head, "SizeOfImage:"),
    ];
    let mut wanted = String::new();
    for byte in bytes.iter().flat_map(|number| number.to_le_bytes()) {
        write!(wanted, "{byte:02x}").expect("writes to a string");
    }
    assert_eq!(identity(&windows).trim(), wanted);

    let mac = tools.small_program(&source, "aarch64-apple-darwin", "debug");
    let head = run(tools
        .llvm("llvm-objdump")
        .args(["--macho", "--private-headers"])
        .arg(&mac));
    let wanted = head
        .lines()
        .find_map(|line| line.trim().strip_prefix("uuid "))
        .expect("an LC_UUID")
        .replace('-', "")
        .to_lowercase();
    assert_eq!(identity(&mac).trim(), wanted);

    // Built twice it is the same file, and changed code is another build.
    let build_id = |program: &Path| {
        let notes = run(tools.llvm("llvm-readelf").arg("--notes").arg(program));
        let id = notes
            .lines()
            .find_map(|line| line.trim().strip_prefix("Build ID: "))
            .unwrap_or_else(|| panic!("no build id in\n{notes}"));
        assert_eq!(id.len(), 40);
        assert_eq!(identity(program).trim(), &id[..32]);
        id.to_owned()
    };
    for target in ["x86_64-unknown-linux", "aarch64-unknown-linux"] {
        let linux = tools.small_program(&source, target, "release");
        let first = std::fs::read(&linux).expect("reads the program");
        let id = build_id(&linux);
        std::fs::remove_file(&linux).expect("removes the program");
        let again = tools.small_program(&source, target, "release");
        assert_eq!(std::fs::read(&again).expect("reads the program"), first);

        let other = tools.dir.join("other.lilac");
        let text = "using Standard.Io\nmain: function () nothing { print_line(\"\") }\n";
        std::fs::write(&other, text).expect("writes the program");
        assert_ne!(
            build_id(&tools.small_program(&other, target, "release")),
            id
        );
    }

    // Programs in C have one of any kind, or none.
    let object = tools.dir.join("main.o");
    let code = tools.dir.join("main.c");
    std::fs::write(&code, "void _start(void) { for (;;); }\n").expect("writes the C code");
    run(tools
        .llvm("clang")
        .args(["--target=x86_64-unknown-linux-gnu", "-c"])
        .arg(&code)
        .arg("-o")
        .arg(&object));
    let linux = tools.dir.join("main");
    let id = "00112233445566778899aabbccddeeff01234567";
    for (arg, wanted) in [
        (format!("--build-id=0x{id}"), &id[..32]),
        ("--build-id=none".to_string(), ""),
    ] {
        run(tools
            .llvm("ld.lld")
            .arg(arg)
            .arg("-o")
            .arg(&linux)
            .arg(&object));
        assert_eq!(identity(&linux).trim(), wanted);
    }
}

/// The small tests of the library, which are Lilac.
#[test]
fn the_library_passes_its_own_tests() {
    let Some(tools) = tools("own") else { return };
    for mode in ["debug", "release"] {
        let said = run(tools
            .lilac()
            .args(["test", "--all", &format!("--mode={mode}")])
            .arg(format!("--build-dir={}", tools.dir.join("tests").display()))
            .arg(repository().join("tests/profile")));
        assert!(said.contains("test result: ok"), "{said}");
    }
}

/// `Profile` reads the object files, and LLVM's tool only what `dsymutil` makes of them. Then
/// `Profile` reads that too.
#[test]
fn mac_programs_say_what_llvm_says() {
    for mode in ["debug", "release"] {
        let Some(tools) = tools(&format!("mac-{mode}")) else {
            return;
        };
        let places = places(&tools);
        let program = tools.standard_tests("aarch64-apple-darwin", mode);
        let bundle = tools.dir.join("lines.dSYM");
        run(tools.llvm("dsymutil").arg("-o").arg(&bundle).arg(&program));
        let lines = bundle.join("Contents/Resources/DWARF/standard-test");
        compare_dwarf(&tools, &places, &program, &lines, 0x1_0000_0000, "_");
        let beside = program.with_file_name("standard-test.dSYM");
        std::fs::rename(&bundle, &beside).expect("puts the lines beside the program");
        let lines = beside.join("Contents/Resources/DWARF/standard-test");
        compare_dwarf(&tools, &places, &program, &lines, 0x1_0000_0000, "_");
    }
}

/// Where a `.dSYM` has its file.
const LINES: &str = "Contents/Resources/DWARF";

/// A universal file has a program for each processor, and an address means another
/// function in each. What is asked is that with the profile's identity.
#[test]
fn a_universal_file_has_each_of_its_programs() {
    let Some(tools) = tools("universal") else {
        return;
    };
    let places = places(&tools);
    let source = tools.dir.join("small.lilac");
    std::fs::write(
        &source,
        "using Standard.Io\nmain: function () nothing { print_line(\"small\") }\n",
    )
    .expect("writes the program");
    let targets = ["x86_64-apple-darwin", "aarch64-apple-darwin"];
    let programs = targets.map(|target| tools.small_program(&source, target, "debug"));
    let bundles = programs.clone().map(|program| {
        let bundle = program.with_extension("dSYM");
        run(tools.llvm("dsymutil").arg("-o").arg(&bundle).arg(&program));
        bundle
    });
    let one = |program: &Path| {
        let said = run(Command::new(&places).arg("identity").arg(program));
        said.trim().to_owned()
    };
    let identities = programs.clone().map(|program| one(&program));
    assert_ne!(identities[0], identities[1]);

    let join = |parts: &[PathBuf], out: &Path, wide: bool| {
        let mut lipo = tools.llvm("llvm-lipo");
        lipo.arg("-create").args(parts).arg("-output").arg(out);
        if wide {
            lipo.arg("-fat64");
        }
        run(&mut lipo);
    };
    // By their object files, and then by lines beside them that are universal too.
    for has_lines in [false, true] {
        if has_lines {
            for (program, bundle) in programs.iter().zip(&bundles) {
                let beside = PathBuf::from(format!("{}.dSYM", program.display()));
                std::fs::rename(bundle, beside).expect("puts the lines beside the program");
            }
        }
        for wide in [false, true] {
            let name = format!("both-{wide}");
            let both = tools.dir.join(&name);
            join(&programs, &both, wide);
            let first = std::fs::read(&both).expect("reads it");
            assert_eq!(first[..4], [0xca, 0xfe, 0xba, 0xbe + u8::from(wide)]);
            let mut said: Vec<String> = one(&both).lines().map(str::to_owned).collect();
            said.sort();
            let mut wanted = identities.to_vec();
            wanted.sort();
            assert_eq!(said, wanted);

            if has_lines {
                let folder = tools.dir.join(format!("{name}.dSYM/{LINES}"));
                std::fs::create_dir_all(&folder).expect("makes the bundle");
                let lines = programs.clone().map(|program| {
                    PathBuf::from(format!("{}.dSYM/{LINES}/small.exe", program.display()))
                });
                join(&lines, &folder.join(&name), wide);
            }
            for (program, identity) in programs.iter().zip(&identities) {
                let offsets = offsets_in(&places, program, 2);
                assert!(offsets.len() > 100);
                let alone = ours(&tools, &places, program, &offsets);
                let named = PathBuf::from(format!("{}#{identity}", both.display()));
                assert_eq!(offsets_in(&places, &named, 2), offsets);
                let inside = ours(&tools, &places, &named, &offsets);
                expect_same(identity, &offsets, &inside, &alone);
            }
        }
    }
}

/// The names are `llvm-symbolizer`'s. Its lines aren't always the ones in the file: it searches a list that
/// isn't in order for a function whose lines are from several files, and takes the next line for the
/// first one of an inlined function. So the lines are compared with the records, as `llvm-pdbutil`
/// prints them.
#[test]
fn windows_programs_say_what_llvm_says() {
    for mode in ["debug", "release"] {
        let Some(tools) = tools(&format!("windows-{mode}")) else {
            return;
        };
        let places = places(&tools);
        let program = tools.standard_tests("x86_64-pc-windows-msvc", mode);
        let offsets = offsets_in(&places, &program, 2);
        let ours = ours(&tools, &places, &program, &offsets);
        let theirs = theirs(&tools, &program, None, "--functions=short", &offsets);
        let records = Records::read(&tools, &program.with_extension("pdb"));
        let names = |places: &[Place]| -> Vec<String> {
            places.iter().map(|place| place.name.clone()).collect()
        };
        for (at, &offset) in offsets.iter().enumerate() {
            let lines: Vec<(String, u32)> = ours[at]
                .iter()
                .map(|place| (place.path.clone(), place.line))
                .collect();
            assert_eq!(
                lines,
                records.lines(offset, ours[at].len()),
                "{mode}, {offset:#x}: {:#?}",
                ours[at]
            );
            // It leaves out what only the linker has a name for, or takes another one of the
            // same place, made for a weak symbol.
            let known = theirs[at]
                .iter()
                .any(|place| !place.name.starts_with(".weak."));
            if known {
                assert_eq!(names(&ours[at]), names(&theirs[at]), "{mode}, {offset:#x}");
            } else {
                assert!(
                    ours[at].len() == 1 && ours[at][0].path.is_empty(),
                    "{mode}, {offset:#x}"
                );
            }
        }
    }
}

/// The lines in a `.pdb`, as its records say.
struct Records {
    /// Runs of lines: where each begins and ends, and its rows.
    runs: Vec<(u64, u64, Vec<Row>)>,
    /// The inlined functions' lines, by how deep they are.
    inlined: Vec<(u64, u64, usize, String, u32)>,
}

struct Row {
    start: u64,
    path: String,
    line: u32,
}

/// Where the program's code begins.
const CODE: u64 = 0x1000;

impl Records {
    fn read(tools: &Tools, pdb: &Path) -> Self {
        // For a module without lines, such as a DLL's, it prints those of the one before again.
        let dump = |what: &str| {
            let mut is_object = false;
            run(tools.llvm("llvm-pdbutil").args(["dump", what]).arg(pdb))
                .lines()
                .filter(|line| {
                    if line.trim_start().starts_with("Mod ") {
                        is_object = line.contains(".obj`");
                    }
                    is_object
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let mut records = Self {
            runs: read_runs(&dump("-l")),
            inlined: Vec::new(),
        };
        records.runs.sort_by_key(|(start, ..)| *start);
        let sources = read_sources(&dump("-il"));
        let files = read_files(&dump("--files"));
        records.read_inlined(&dump("-symbols"), &sources, &files);
        records
            .inlined
            .sort_by_key(|(start, end, ..)| (*start, *end));
        records
    }

    /// The path and line at each depth, the deepest first. `count` is how many there are.
    fn lines(&self, offset: u64, count: usize) -> Vec<(String, u32)> {
        // One function's lines are one run.
        let run = self
            .runs
            .partition_point(|(start, ..)| *start <= offset)
            .checked_sub(1)
            .map(|index| &self.runs[index])
            .filter(|(_, end, _)| offset < *end);
        let (first, last) = run.map_or((offset, offset + 1), |(start, end, _)| (*start, *end));
        let from = self.inlined.partition_point(|(start, ..)| *start < first);
        let until = self.inlined.partition_point(|(start, ..)| *start < last);
        let mut found: Vec<&(u64, u64, usize, String, u32)> = self.inlined[from..until]
            .iter()
            .filter(|(start, end, ..)| *start <= offset && offset < *end)
            .collect();
        found.sort_by_key(|(_, _, depth, ..)| std::cmp::Reverse(*depth));
        let mut lines: Vec<(String, u32)> = found
            .into_iter()
            .map(|(_, _, _, path, line)| (path.clone(), *line))
            .collect();
        if lines.len() < count {
            let row = run.and_then(|(_, _, rows)| {
                let start = rows
                    .iter()
                    .map(|row| row.start)
                    .filter(|start| *start <= offset)
                    .max()?;
                // Of several that begin at one address the first is the one there, and the last
                // the one after it.
                let mut rows = rows.iter().filter(|row| row.start == start);
                if start == offset {
                    rows.next()
                } else {
                    rows.next_back()
                }
            });
            lines.push(row.map_or((String::new(), 0), |row| (row.path.clone(), row.line)));
        }
        lines
    }

    fn read_inlined(
        &mut self,
        text: &str,
        sources: &HashMap<(String, String), (String, u32)>,
        files: &HashMap<String, Vec<String>>,
    ) {
        let mut module = String::new();
        let mut code = 0;
        // Where each inlined function around this one ends.
        let mut around: Vec<u64> = Vec::new();
        let mut lines = text.lines().peekable();
        while let Some(line) = lines.next() {
            if let Some(name) = line.trim_start().strip_prefix("Mod ") {
                name.split(' ').next().unwrap_or("").clone_into(&mut module);
            }
            let Some((place, record)) = line.split_once(" | S_") else {
                continue;
            };
            let place: u64 = place.trim().parse().expect("a place");
            around.retain(|end| place < *end);
            if record.starts_with("GPROC32") || record.starts_with("LPROC32") {
                let next = lines.next().expect("where it is");
                let address = after(next, "addr = 0001:").expect("its address");
                code = CODE + address.parse::<u64>().expect("a number");
                around.clear();
            } else if record.starts_with("INLINESITE [") {
                let next = lines.next().expect("what it is");
                let id = after(next, "inlinee = ").expect("its number").to_owned();
                let (mut path, base) = sources
                    .get(&(module.clone(), id))
                    .cloned()
                    .unwrap_or((String::new(), 0));
                let depth = around.len();
                around.push(
                    after(next, "end = ")
                        .and_then(|end| end.parse().ok())
                        .expect("its end"),
                );
                let mut delta = 0;
                let mut open: Option<(u64, String, u32)> = None;
                while let Some(step) = lines.next_if(|line| is_step(line)) {
                    if let Some(file) = after(step, "setfile ") {
                        // Each of the files takes 8 bytes in the list that this counts in.
                        let number = usize::from_str_radix(file, 16).expect("a file") / 8;
                        path.clone_from(&files[&module][number]);
                    }
                    let mut close = |open: &mut Option<(u64, String, u32)>, at: u64| {
                        if let Some((start, path, line)) = open.take() {
                            self.inlined
                                .push((code + start, code + at, depth, path, line));
                        }
                    };
                    let begins = !step.contains("code end");
                    let moved = after(step, "code end ").or_else(|| after(step, "code "));
                    let line = after(step, "line ").and_then(|line| line.parse::<i64>().ok());
                    if let Some(line) = line {
                        delta = line;
                    }
                    if let Some(moved) = moved {
                        let at = u64::from_str_radix(moved.trim_start_matches("0x"), 16)
                            .expect("a place");
                        close(&mut open, at);
                        if begins {
                            let line = i64::from(base) + delta;
                            open = Some((at, path.clone(), u32::try_from(line).unwrap_or(0)));
                        }
                    }
                }
            }
        }
    }
}

/// Whether a line of the dump is a step of an inlined function: bytes, and what they say.
fn is_step(line: &str) -> bool {
    !line.contains(" | ")
        && line.split_whitespace().next().is_some_and(|word| {
            word.len() >= 4
                && word
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'A'..=b'F').contains(&byte))
        })
}

/// The word after `mark`.
fn after<'t>(text: &'t str, mark: &str) -> Option<&'t str> {
    let rest = &text[text.find(mark)? + mark.len()..];
    rest.split([' ', ',']).next()
}

/// `path (no checksum)`, without the end.
fn path_in(line: &str) -> String {
    plain_path(line.trim().split(" (").next().unwrap_or(""))
}

fn read_runs(text: &str) -> Vec<(u64, u64, Vec<Row>)> {
    let mut runs: Vec<(u64, u64, Vec<Row>)> = Vec::new();
    let mut path = String::new();
    let hex = |text: &str| u64::from_str_radix(text, 16).expect("a number");
    for line in text.lines() {
        if let Some(place) = after(line, "0001:").filter(|_| line.contains("entries = ")) {
            let (start, end) = place.split_once('-').expect("a range");
            let (start, end) = (CODE + hex(start), CODE + hex(end));
            // The next file of the same run.
            if runs
                .last()
                .is_none_or(|(first, last, _)| (*first, *last) != (start, end))
            {
                runs.push((start, end, Vec::new()));
            }
        } else if line.contains("checksum)") {
            path = path_in(line);
        } else if line.contains(" ! ") {
            let words: Vec<&str> = line
                .split_whitespace()
                .filter(|word| *word != "!")
                .collect();
            for pair in words.chunks(2) {
                runs.last_mut().expect("a run").2.push(Row {
                    start: CODE + hex(pair[1]),
                    path: path.clone(),
                    line: pair[0].parse().expect("a line"),
                });
            }
        }
    }
    runs
}

/// Where the lines of each module's inlined functions count from. Each has a number of its own.
fn read_sources(text: &str) -> HashMap<(String, String), (String, u32)> {
    let mut sources = HashMap::new();
    let mut module = String::new();
    for line in text.lines() {
        if let Some(name) = line.trim_start().strip_prefix("Mod ") {
            name.split(' ').next().unwrap_or("").clone_into(&mut module);
        }
        let parts: Vec<&str> = line.split(" | ").map(str::trim).collect();
        let [id, line, path] = parts.as_slice() else {
            continue;
        };
        if id.starts_with("0x") {
            let place = (path_in(path), line.parse().expect("a line"));
            let known = sources
                .entry((module.clone(), (*id).to_owned()))
                .or_insert_with(|| place.clone());
            assert_eq!(*known, place, "{module}: {id} is two functions");
        }
    }
    sources
}

/// The files of each module, in the order that the module knows them in.
fn read_files(text: &str) -> HashMap<String, Vec<String>> {
    let mut files: HashMap<String, Vec<String>> = HashMap::new();
    let mut module = String::new();
    for line in text.lines() {
        if let Some(name) = line.trim_start().strip_prefix("Mod ") {
            name.split(' ').next().unwrap_or("").clone_into(&mut module);
        } else if let Some((_, path)) = line.split_once("(None: ) ") {
            files
                .entry(module.clone())
                .or_default()
                .push(plain_path(path));
        }
    }
    files
}

/// Files that `lilac` writes, damaged in a few thousand ways: a program that reads them neither
/// panics nor takes much more memory than they are large.
#[test]
fn damaged_files_do_no_harm() {
    let Some(tools) = tools("damage") else { return };
    let source = tools.dir.join("small.lilac");
    std::fs::write(&source, SMALL).expect("writes the program");
    let mut files = Vec::new();
    for (target, mode) in [
        ("x86_64-pc-windows-msvc", "release"),
        ("x86_64-unknown-linux", "release"),
        ("aarch64-apple-darwin", "debug"),
    ] {
        let program = tools.small_program(&source, target, mode);
        if target.contains("windows") {
            files.push(program.with_extension("pdb"));
        } else {
            files.push(program);
        }
    }
    let mac = "aarch64-apple-darwin";
    files.push(products(&tools.dir.join(mac), mac, "debug").join("obj/small.o"));
    let damage = tools.program("damage");
    let said = run(Command::new(damage).arg("250").args(&files));
    assert_eq!(said.lines().count(), files.len(), "{said}");
}

const SMALL: &str = r#"
using Standard
using Standard.Collections
using Standard.Io

square: function (number: Int) Int => number * number

main: function () nothing {
    numbers: List[Int] = List[Int].new()

    loop if numbers.get_count() < 10 {
        numbers.add(square(numbers.get_count()))
    }

    print_line($"{numbers.get(3)}")
}
"#;
