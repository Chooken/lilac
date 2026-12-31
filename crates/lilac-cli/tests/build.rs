//! `lilac build`: the build folder, progress output, and failure modes.
//!
//! Every case runs in its own temporary folder, with `Standard` mounted for
//! the platform hooks. Cases that link use `--libc` with the toolchain
//! `clang` (as `LILAC_LINKER`), or the native development sysroot, and are
//! skipped when it is missing.

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use support::clang;

const HELLO: &str = "putchar: extern function (c: @bit32) result: @bit32\n\
                     main: function () nothing {\n    r: @bit32 = putchar('H')\n    r = putchar(0xA)\n}\n";

/// Prints through `Standard.Io` (no C library), so it builds natively.
const NATIVE_HELLO: &str = "using Standard.Io\nusing Standard.Process\n\n\
                            main: function () nothing {\n    print(\"Hi\\n\")\n    exit(0x3)\n}\n";

/// `--lib=Standard=<repo>/lib/Standard`.
fn standard() -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    format!("--lib=Standard={}", dir.display())
}

/// A fresh temporary folder for one case.
fn scratch(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lilac-build-{}-{case}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    dir
}

/// Runs `lilac build <args>` in `dir`, linking with `clang` when given.
fn build(dir: &Path, args: &[&str], clang: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
    command
        .arg("build")
        .arg(standard())
        .args(args)
        .current_dir(dir);
    command.env_remove("LILAC_LINKER").env("NO_COLOR", "1");
    if let Some(clang) = clang {
        command.env("LILAC_LINKER", clang);
    }
    command.output().expect("runs lilac")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

fn obj(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.obj")
    } else {
        format!("{name}.o")
    }
}

#[test]
fn builds_into_the_mode_folder_and_runs() {
    let Some(clang) = clang() else {
        eprintln!("skipping: no clang");
        return;
    };
    let dir = scratch("hello");
    std::fs::write(dir.join("hello.lilac"), HELLO).expect("writes source");
    let out = build(&dir, &["--libc", "hello.lilac"], Some(&clang));
    let err = stderr(&out);
    assert!(out.status.success(), "{err}");

    let mode = dir.join("build").join("debug");
    assert!(mode.join("obj").join(obj("hello")).is_file(), "{err}");
    let run = Command::new(mode.join(exe("hello")))
        .output()
        .expect("runs hello");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).replace("\r\n", "\n"),
        "H\n"
    );

    let verbs: Vec<&str> = err
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    assert_eq!(
        verbs,
        [
            "Compiling",
            "Loading",
            "Checking",
            "Lowering",
            "Optimizing",
            "Writing",
            "Linking",
            "Finished"
        ],
        "{err}"
    );
    assert!(
        err.lines()
            .any(|line| line.split_whitespace().eq(["Optimizing", "Debug"])),
        "{err}"
    );

    let release = build(
        &dir,
        &["--libc", "--release", "-q", "hello.lilac"],
        Some(&clang),
    );
    assert!(release.status.success(), "{}", stderr(&release));
    assert!(dir
        .join("build")
        .join("release")
        .join(exe("hello"))
        .is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn release_unsafe_ends_with_a_notice_unless_quiet() {
    let dir = scratch("unsafe-notice");
    std::fs::write(dir.join("hello.lilac"), NATIVE_HELLO).unwrap();
    for flag in [
        "--mode=release-unsafe",
        "-q",
        "--error-format=json",
        "--release",
    ] {
        let mode = if flag == "--release" {
            flag
        } else {
            "--mode=release-unsafe"
        };
        let mut args = vec!["--emit=object", mode, "hello.lilac"];
        if flag != mode {
            args.push(flag);
        }
        let out = build(&dir, &args, None);
        let err = stderr(&out);
        assert!(out.status.success(), "{err}");
        let notice = "If a skipped check would fail, anything can happen.";
        assert_eq!(
            err.matches(notice).count(),
            usize::from(flag == "--mode=release-unsafe"),
            "{err}"
        );
        if flag == "--mode=release-unsafe" {
            assert!(err.trim_end().ends_with(notice), "{err}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn quiet_and_json_print_no_progress() {
    let Some(clang) = clang() else {
        eprintln!("skipping: no clang");
        return;
    };
    let dir = scratch("quiet");
    std::fs::write(dir.join("hello.lilac"), HELLO).expect("writes source");
    let quiet = build(&dir, &["--libc", "-q", "hello.lilac"], Some(&clang));
    assert!(quiet.status.success(), "{}", stderr(&quiet));
    assert_eq!(stderr(&quiet), "");
    let json = build(
        &dir,
        &["--libc", "--error-format=json", "hello.lilac"],
        Some(&clang),
    );
    assert!(json.status.success(), "{}", stderr(&json));
    assert_eq!(stderr(&json), "");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn overrides_place_the_output() {
    let Some(clang) = clang() else {
        eprintln!("skipping: no clang");
        return;
    };
    let dir = scratch("overrides");
    std::fs::write(dir.join("hello.lilac"), HELLO).expect("writes source");
    let out = build(
        &dir,
        &[
            "--libc",
            "-q",
            "--build-dir=out",
            "-o",
            "bin/h",
            "hello.lilac",
        ],
        Some(&clang),
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(dir.join("bin").join("h").is_file() || dir.join("bin").join(exe("h")).is_file());
    assert!(dir
        .join("out")
        .join("debug")
        .join("obj")
        .join(obj("hello"))
        .is_file());
    assert!(!dir.join("build").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A folder project builds into `<project>/build`, named after the folder.
#[test]
fn folder_project_builds_into_its_own_folder() {
    let Some(clang) = clang() else {
        eprintln!("skipping: no clang");
        return;
    };
    let dir = scratch("project");
    let project = dir.join("app");
    std::fs::create_dir_all(&project).expect("creates project");
    std::fs::write(project.join("main.lilac"), HELLO).expect("writes source");
    let out = build(&dir, &["--libc", "-q", "app"], Some(&clang));
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(project
        .join("build")
        .join("debug")
        .join(exe("app"))
        .is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Names for a profiler cost nothing: an optimized program has the same code with debug information
/// as without. It kept all variables in memory for debuggers once, and took three times as long.
#[test]
fn debug_information_leaves_optimized_code_as_it_is() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let prefix = std::env::var_os("LLVM_SYS_181_PREFIX").unwrap_or_default();
    let size = Path::new(&prefix).join("bin").join(exe("llvm-size"));
    if !size.is_file() {
        eprintln!("skipping: no {}", size.display());
        return;
    }
    let dir = scratch("debug-info-release");
    std::fs::write(dir.join("words.lilac"), WORDS).expect("writes source");
    let code = |flag: &str| -> u32 {
        let program = dir.join(format!("words{flag}"));
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .args([
                "build",
                "-q",
                "--release",
                "--target=x86_64-unknown-linux-gnu",
            ])
            .args([format!("--debug-info={flag}").as_str(), "-o"])
            .arg(&program)
            .arg(standard())
            .arg("words.lilac")
            .current_dir(&dir)
            .env("LILAC_SYSROOT", &sysroot)
            .output()
            .expect("runs lilac");
        assert!(out.status.success(), "{}", stderr(&out));
        let sections = Command::new(&size)
            .arg("--format=sysv")
            .arg(&program)
            .output()
            .expect("runs llvm-size");
        let sections = String::from_utf8_lossy(&sections.stdout).into_owned();
        let text = sections
            .lines()
            .find_map(|line| line.strip_prefix(".text"))
            .expect("a section with code");
        let size = text.split_whitespace().next().expect("a size");
        size.parse().expect("a number")
    };
    // Where two pieces of code are the same, LLVM looks at their lines too.
    let (without, with) = (code("off"), code("on"));
    assert!(
        with.abs_diff(without) * 50 < without,
        "{without} bytes of code without, {with} with"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

const WORDS: &str = "using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    counts: Map[String, Int] = Map[String, Int].new()
    text: String = \"a b a c b a\"
    words: List[String] = text.split(\" \")

    words.view().for_each((word) {
        if counts.get(word) -> known: ref Int {
            known += 1
        } else {
            counts.add(word, 1)
        }
    })

    print_line($\"{counts.get_count()}\")
}
";

/// A C compiler is told to ask its linker for a build id on Linux, before what
/// the user says.
#[test]
fn a_c_compiler_asks_for_a_build_id() {
    let dir = scratch("libc-build-id");
    std::fs::write(dir.join("hello.lilac"), HELLO).expect("writes source");
    for (triple, asks) in [
        ("x86_64-unknown-linux-gnu", true),
        ("x86_64-pc-windows-msvc", false),
    ] {
        // `cargo` is a program that is there and refuses all of it.
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
        let out = build(
            &dir,
            &[
                "--libc",
                "-q",
                &format!("--target={triple}"),
                &format!("--linker={cargo}"),
                "--link-arg=-Wl,--build-id=none",
                "hello.lilac",
            ],
            None,
        );
        assert!(!out.status.success());
        let text = stderr(&out);
        let ours = "-Wl,--build-id=sha1 -Wl,--build-id=none";
        assert_eq!(text.contains(ours), asks, "{triple}: {text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A cross target nests the mode folder under the triple. The object is
/// written before linking, whether or not the host can link for it.
#[test]
fn cross_target_uses_a_triple_folder() {
    let dir = scratch("cross");
    std::fs::write(dir.join("hello.lilac"), HELLO).expect("writes source");
    let triple = if cfg!(target_os = "linux") {
        "aarch64-apple-darwin"
    } else {
        "x86_64-unknown-linux-gnu"
    };
    let _ = build(
        &dir,
        &[
            "--libc",
            "-q",
            &format!("--target={triple}"),
            "--linker=does-not-exist",
            "hello.lilac",
        ],
        None,
    );
    assert!(dir
        .join("build")
        .join(triple)
        .join("debug")
        .join("obj")
        .join("hello.o")
        .is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_main_is_e032_with_no_output() {
    let dir = scratch("e032");
    std::fs::write(dir.join("lib.lilac"), "helper: function () nothing {\n}\n")
        .expect("writes source");
    let out = build(&dir, &["--libc", "lib.lilac"], None);
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("error[E032]"), "{err}");
    assert!(err.contains("which `@entry` calls"), "{err}");
    assert!(err.contains("could not compile `lib` (1 error)"), "{err}");
    assert!(!dir.join("build").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn type_error_could_not_compile() {
    let dir = scratch("type-error");
    std::fs::write(
        dir.join("bad.lilac"),
        "main: function () nothing {\n    x: @bit8 = nope\n}\n",
    )
    .expect("writes source");
    let out = build(&dir, &["--libc", "-q", "bad.lilac"], None);
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("error[E021]"), "{err}");
    assert!(
        err.contains("error: could not compile `bad` (1 error)"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_linker_is_a_clear_error() {
    let dir = scratch("no-linker");
    std::fs::write(dir.join("hello.lilac"), HELLO).expect("writes source");
    let out = build(
        &dir,
        &["--libc", "-q", "--linker=does-not-exist", "hello.lilac"],
        None,
    );
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("cannot run linker does-not-exist"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A native build links with the sysroot's `lld` and needs no C library.
#[test]
fn native_build_runs_without_libc() {
    if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        return;
    }
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("native");
    std::fs::write(dir.join("hi.lilac"), NATIVE_HELLO).expect("writes source");
    let exe = format!("hi{}", std::env::consts::EXE_SUFFIX);
    for mode in ["--mode=debug", "--release"] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
        command
            .args(["build", mode, "hi.lilac"])
            .arg(standard())
            .current_dir(&dir)
            .env("NO_COLOR", "1")
            .env("LILAC_SYSROOT", &sysroot);
        let out = command.output().expect("runs lilac");
        let err = stderr(&out);
        assert!(out.status.success(), "{err}");
        assert!(err.contains(&format!("Linking {exe} (lld)")), "{err}");
    }
    for mode in ["debug", "release"] {
        let run = Command::new(dir.join("build").join(mode).join(&exe))
            .output()
            .expect("runs hi");
        assert_eq!(String::from_utf8_lossy(&run.stdout), "Hi\n");
        assert_eq!(run.status.code(), Some(3));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A program whose `square` starts on line 10, with a local of each kind
/// of type: a structure that reaches itself through a `ref`, an either, a
/// C union, an array.
const SQUARES: &str = "\
using Standard
using Standard.Io

main: function () nothing {
    squared: Int = square(3)
    node: Node = Node { value = squared, next = .None }
    print_line($\"{node.value}\")
}

square: function (value: Int) result: Int {
    result = value * value
    shape: Shape = .Circle(1.5)
    bits: Bits = Bits.whole(0x1)
    row: @array(Int, 3) = @array(Int, 3) {}
    if value > 9 {
        twin: Int = value
        result = twin
    } else {
        twin: Float64 = 0.5
        if twin > 1.0 { result = 0 }
    }
}

Node: structure {
    value: Int
    next: Optional[Box[Node]]
}

Shape: either {
    Circle: Float64
    Empty
}

Bits: tagless either {
    whole: @bit32
    half: @bit16
}
";

/// A debug build writes debug information a debugger reads: on Windows a
/// PDB beside the program, elsewhere DWARF in it (on macOS, in the objects
/// it names). It names each function as written and places its lines in
/// its file. `--debug-info=off` writes none.
#[test]
#[allow(clippy::too_many_lines)]
fn debug_builds_say_where_the_code_came_from() {
    if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        return;
    }
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let Some(prefix) = std::env::var_os("LLVM_SYS_181_PREFIX") else {
        eprintln!("skipping: no LLVM tree");
        return;
    };
    let tool = if cfg!(windows) {
        "llvm-pdbutil"
    } else {
        "llvm-dwarfdump"
    };
    let tool = Path::new(&prefix).join("bin").join(exe(tool));
    if !tool.is_file() {
        eprintln!("skipping: no {}", tool.display());
        return;
    }
    let dir = scratch("debug-info");
    std::fs::write(dir.join("squares.lilac"), SQUARES).expect("writes source");
    let built = |flag: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .args(["build", flag, "squares.lilac"])
            .arg(standard())
            .current_dir(&dir)
            .env("NO_COLOR", "1")
            .env("LILAC_SYSROOT", &sysroot)
            .output()
            .expect("runs lilac");
        assert!(out.status.success(), "{}", stderr(&out));
        let ran = Command::new(dir.join("build/debug").join(exe("squares")))
            .output()
            .expect("runs squares");
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "9\n");
    };
    // What the debugger reads: the PDB, the program, or the object.
    let read = || -> String {
        let debug = dir.join("build/debug");
        let out = if cfg!(windows) {
            let pdb = debug.join("squares.pdb");
            if !pdb.is_file() {
                return String::new();
            }
            Command::new(&tool)
                .args(["dump", "-l", "-symbols", "-types"])
                .arg(pdb)
                .output()
        } else {
            let files = if cfg!(target_os = "macos") {
                // It stays in the objects, one for each part of the program.
                let first = debug.join("obj").join(obj("squares"));
                let others = (1..).map(|part| first.with_file_name(format!("squares.{part}.o")));
                std::iter::once(first.clone())
                    .chain(others)
                    .take_while(|file| file.is_file())
                    .collect()
            } else {
                vec![debug.join("squares")]
            };
            Command::new(&tool)
                .args(["--debug-info", "--debug-line"])
                .args(files)
                .output()
        }
        .expect("runs the reader");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    built("--debug-info=on");
    let text = read();
    let source = dir.join("squares.lilac");
    let named = if cfg!(windows) {
        "`square`"
    } else {
        "(\"square\")"
    };
    assert!(text.contains(named), "no `square` in:\n{text}");
    assert!(text.contains("squares.lilac"), "no source file in:\n{text}");
    if cfg!(windows) {
        // The file by its whole path, and `square`'s first line.
        let path = source.to_string_lossy().into_owned();
        assert!(
            text.to_lowercase().contains(&path.to_lowercase()),
            "no {path} in:\n{text}"
        );
        assert!(text.contains("    10 0"), "no line 10 in:\n{text}");
        // Each `twin` is there in its own block only.
        let twins: Vec<&str> = text
            .split("S_LOCAL")
            .filter(|local| local.contains("`twin`"))
            .filter_map(|local| local.split("range = ").nth(1)?.split_once(')'))
            .map(|(range, _)| range)
            .collect();
        assert_eq!(twins.len(), 2, "in:\n{text}");
        assert_ne!(twins[0], twins[1], "in:\n{text}");
        // Types by C++ names, which the `.natvis` files in the PDB match:
        // the build's own for eithers, and `Standard`'s.
        assert!(text.contains("`Standard::Int`"), "in:\n{text}");
        let streams = Command::new(&tool)
            .args(["dump", "-named-streams"])
            .arg(dir.join("build/debug/squares.pdb"))
            .output()
            .expect("runs llvm-pdbutil");
        let streams = String::from_utf8_lossy(&streams.stdout).into_owned();
        for file in ["squares.natvis", "standard.natvis"] {
            assert!(streams.contains(file), "no {file} in:\n{streams}");
        }
        let own = std::fs::read_to_string(dir.join("build/debug/obj/squares.natvis"));
        let own = own.expect("the build writes one");
        assert!(
            own.contains("Condition=\"tag == 1\">Linux</DisplayString>"),
            "{own}"
        );
    } else {
        assert!(text.contains("DW_TAG_lexical_block"), "in:\n{text}");
    }

    let _ = std::fs::remove_dir_all(dir.join("build"));
    built("--debug-info=off");
    let text = read();
    assert!(
        !text.contains(named),
        "debug information with it off:\n{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `standard.natvis` names types and private fields of `Standard`, which no
/// compile checks: each type is still there, and so are the fields.
#[test]
fn standards_natvis_names_what_is_there() {
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let natvis = std::fs::read_to_string(standard.join("standard.natvis")).expect("reads it");
    let mut source = String::new();
    let mut folders = vec![standard];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("lists it") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|kind| kind == "lilac") {
                source.push_str(&std::fs::read_to_string(path).expect("reads source"));
                // One without a line break at its end would swallow the next one's first line.
                source.push('\n');
            }
        }
    }
    let declared: std::collections::HashSet<&str> = source
        .lines()
        .filter(|line| line.contains(": structure") || line.contains("either"))
        .filter_map(|line| line.trim().split([':', '[']).next())
        .collect();
    let named = natvis.split("Name=\"Standard::").skip(1);
    for name in named.filter_map(|rest| rest.split(['"', '&']).next()) {
        let last = name.rsplit("::").next().unwrap_or(name);
        assert!(declared.contains(last), "`{name}` is no type of Standard's");
    }
    for field in [
        "block: MemoryBlock",
        "address: @bit_native",
        "data: Memory[T]",
        "data: Memory[MapGroup[K, V]]",
        "used: Int",
        "tags: @bit64",
        "slots: @array(MapSlot[K, V], 8)",
        "map: Map[K, Empty]",
        "slots: List[PoolSlot[T]]",
        "value: Optional[T]",
        "layout: StringLayout",
        "buffer: @array(Uint8, 23)",
        "memory: Memory.Memory[Byte]",
        "length: Int",
        "ptr: unsafe ref SharedData[T]",
        "strong_references: Sync.AtomicInt",
        "allocator: Heap.Allocator",
    ] {
        let there = source.lines().any(|line| line.trim() == field);
        assert!(there, "standard.natvis reads `{field}`, which is gone");
    }
}

/// A native build with no sysroot says where it looked.
#[test]
fn missing_sysroot_is_a_clear_error() {
    if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        return;
    }
    let dir = scratch("no-sysroot");
    std::fs::write(dir.join("hi.lilac"), NATIVE_HELLO).expect("writes source");
    let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
    command
        .args(["build", "-q", "hi.lilac"])
        .arg(standard())
        .current_dir(&dir)
        .env("LILAC_SYSROOT", dir.join("missing"));
    let out = command.output().expect("runs lilac");
    let err = stderr(&out);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("LILAC_SYSROOT"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Linux executables link from any host with the sysroot's `lld`: static,
/// with no C library and no loader.
#[test]
fn native_linux_cross_links() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("native-linux");
    std::fs::write(dir.join("hi.lilac"), NATIVE_HELLO).expect("writes source");
    for triple in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"] {
        let exe = dir.join(triple);
        let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
        command
            .arg("build")
            .arg(standard())
            .args(["-q", "--release", "-o"])
            .arg(&exe)
            .arg(format!("--target={triple}"))
            .arg("hi.lilac")
            .current_dir(&dir)
            .env("LILAC_SYSROOT", &sysroot);
        let out = command.output().expect("runs lilac");
        assert!(out.status.success(), "{triple}: {}", stderr(&out));
        let bytes = std::fs::read(&exe).expect("reads the executable");
        assert!(bytes.starts_with(b"ELF"), "{triple}: not ELF");
        let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
        assert!(!has(b"ld-linux"), "{triple}: names a loader");
        if cfg!(target_os = "linux") && triple.starts_with(std::env::consts::ARCH) {
            let run = Command::new(&exe).output().expect("runs hi");
            assert_eq!(
                String::from_utf8_lossy(&run.stdout),
                "Hi
"
            );
            assert_eq!(run.status.code(), Some(3));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Where only equality matters, the optimizer turns `memcmp` into `bcmp`,
/// which a native program has to bring too.
#[test]
fn native_linux_compares_large_values() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("native-linux-compares");
    let program = "using Standard\n\n\
        Block: structure {\n    bytes: @array(@bit8, 100)\n}\n\n\
        same_blocks: export function (a: ref Block, b: ref Block) result: @bit8 {\n    \
            result = a == b\n}\n\n\
        main: function () nothing {}\n";
    std::fs::write(dir.join("compare.lilac"), program).expect("writes source");

    for triple in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"] {
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .arg("build")
            .arg(standard())
            .args(["-q", "--release", "-o", triple])
            .arg(format!("--target={triple}"))
            .arg("compare.lilac")
            .current_dir(&dir)
            .env("LILAC_SYSROOT", &sysroot)
            .output()
            .expect("runs lilac");
        assert!(out.status.success(), "{triple}: {}", stderr(&out));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A program for a machine with no OS: its own hooks, no library.
const BARE: &str = "counter: @bit64 = 0x0\n\n\
@entry: function (count: @bit_native, arguments: ref unknown, environment: ref unknown) nothing {\n    @root.main()\n}\n\n\
@exit: function (code: @bit32) never {\n    loop {\n        @spin_hint()\n    }\n}\n\n\
@compiler_print: function (message: @byte_buffer) nothing {\n}\n\n\
main: function () nothing {\n    counter = @i_add_64(counter, 0x1)\n}\n";

/// An ELF file's type, machine, entry address, the address of its first
/// loaded segment, and whether it names a program loader.
fn elf_facts(bytes: &[u8]) -> (u16, u16, u64, Option<u64>, bool) {
    assert!(
        bytes.starts_with(b"\x7fELF") && bytes[4] == 2,
        "not a 64-bit ELF"
    );
    let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let u64_at = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
    let phoff = usize::try_from(u64_at(32)).expect("an offset");
    let (phentsize, phnum) = (usize::from(u16_at(54)), u16_at(56));
    let mut first_load = None;
    let mut interp = false;
    for index in 0..usize::from(phnum) {
        let header = phoff + index * phentsize;
        match u32_at(header) {
            1 if first_load.is_none() => first_load = Some(u64_at(header + 16)),
            3 => interp = true,
            _ => {}
        }
    }
    (u16_at(16), u16_at(18), u64_at(24), first_load, interp)
}

/// With no OS, `lilac build` links a static ELF entered at
/// `.lilac.native_entry`, where a linker script puts it; `--emit=object`
/// stops at the object file, for any target.
#[test]
fn no_os_links_a_static_elf() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("no-os");
    std::fs::write(dir.join("bare.lilac"), BARE).expect("writes source");
    std::fs::write(
        dir.join("virt.ld"),
        "SECTIONS {\n    . = 0x40080000;\n    .text : { *(.text*) }\n    .rodata : { *(.rodata*) }\n    .data : { *(.data*) }\n    .bss : { *(.bss*) }\n}\n",
    )
    .expect("writes the script");
    let lilac = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .arg("build")
            .args(["-q", "bare.lilac"])
            .args(args)
            .current_dir(&dir)
            .env("LILAC_SYSROOT", &sysroot)
            .output()
            .expect("runs lilac");
        assert!(out.status.success(), "{args:?}: {}", stderr(&out));
    };
    for (triple, machine) in [
        ("x86_64-unknown-none", 0x3E),
        ("aarch64-unknown-none", 0xB7),
    ] {
        let out = format!("{triple}.elf");
        lilac(&[&format!("--target={triple}"), "-o", &out]);
        let bytes = std::fs::read(dir.join(&out)).expect("reads the executable");
        let (kind, found, _, _, interp) = elf_facts(&bytes);
        assert_eq!((kind, found, interp), (2, machine, false), "{triple}");
    }
    lilac(&[
        "--target=aarch64-unknown-none",
        "--link-script=virt.ld",
        "--code-model=large",
        "-o",
        "placed.elf",
    ]);
    let bytes = std::fs::read(dir.join("placed.elf")).expect("reads the executable");
    let (_, _, entry, first, _) = elf_facts(&bytes);
    assert_eq!(first, Some(0x4008_0000));
    assert!(entry > 0x4008_0000, "{entry:#x}");
    lilac(&["--target=riscv64-unknown-none", "--emit=object"]);
    let object = dir
        .join("build")
        .join("riscv64-unknown-none")
        .join("debug")
        .join("bare.o");
    let bytes = std::fs::read(&object).expect("reads the object");
    let (kind, machine, _, _, _) = elf_facts(&bytes);
    assert_eq!((kind, machine), (1, 0xF3));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `examples/bare` links for QEMU's `virt` machine: entered at its own
/// `boot`, where its linker script puts it. CI boots it in QEMU.
#[test]
fn the_bare_example_links() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("bare-example");
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/bare");
    for file in [
        "lilac.toml",
        "virt.ld",
        "src/main.lilac",
        "Machine/boot.lilac",
        "Machine/serial.lilac",
    ] {
        let to = dir.join(file);
        std::fs::create_dir_all(to.parent().expect("a folder")).expect("creates the folder");
        std::fs::copy(example.join(file), &to).expect("copies the example");
    }
    let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["build", "-q"])
        .current_dir(&dir)
        .env("LILAC_SYSROOT", &sysroot)
        .output()
        .expect("runs lilac");
    assert!(out.status.success(), "{}", stderr(&out));
    let program = dir
        .join("build")
        .join("aarch64-unknown-none")
        .join("debug")
        .join("bare");
    let bytes = std::fs::read(&program).expect("reads the program");
    let (kind, machine, entry, first, interp) = elf_facts(&bytes);
    assert_eq!((kind, machine, interp), (2, 0xB7, false));
    assert_eq!(first, Some(0x4008_0000));
    assert_eq!(entry, 0x4008_0000, "`boot` comes first");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A native Linux program that links a shared library is dynamically
/// linked: it names the loader, which brings in the library (and, for a
/// real library, the C library it needs). It runs on a Linux host.
#[test]
fn native_linux_links_shared_libraries() {
    let (Some(clang), Some(sysroot)) = (clang(), support::sysroot()) else {
        eprintln!("skipping: no clang or lld");
        return;
    };
    let triple = if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "aarch64-unknown-linux-gnu"
    } else {
        "x86_64-unknown-linux-gnu"
    };
    let dir = scratch("native-shared");
    std::fs::write(
        dir.join("greet.c"),
        "int greet(int x) { return x + 1; }
",
    )
    .expect("writes greet.c");
    let library = Command::new(&clang)
        .arg(format!("--target={triple}"))
        .args(["-shared", "-fPIC", "-nostdlib", "-fuse-ld=lld"])
        .args(["greet.c", "-o", "libgreet.so"])
        .current_dir(&dir)
        .output()
        .expect("runs clang");
    if !library.status.success() {
        eprintln!("skipping: clang cannot link a {triple} shared library");
        return;
    }
    std::fs::write(
        dir.join("main.lilac"),
        "using Standard.Process
greet: extern function (x: @bit32) result: @bit32
main: function () nothing {
    r: @bit32 = greet(0x2)
    exit(r)
}
",
    )
    .expect("writes main.lilac");
    let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["build", "-q", "-o", "greeter", "--link-arg=libgreet.so"])
        .arg(standard())
        .arg(format!("--target={triple}"))
        .arg("main.lilac")
        .current_dir(&dir)
        .env("LILAC_SYSROOT", &sysroot)
        .output()
        .expect("runs lilac");
    assert!(out.status.success(), "{}", stderr(&out));
    let bytes = std::fs::read(dir.join("greeter")).expect("reads the executable");
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(has(b"ld-linux"), "names the loader");
    assert!(has(b"libgreet.so"), "needs the library");
    if cfg!(target_os = "linux") {
        let run = Command::new(dir.join("greeter"))
            .env("LD_LIBRARY_PATH", &dir)
            .output()
            .expect("runs greeter");
        assert_eq!(run.status.code(), Some(3));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// macOS executables link from any host with the sysroot's `lld` and the
/// `libSystem.tbd` stub: entered through `LC_MAIN`, importing only from
/// `libSystem`, and ad-hoc signed on Apple silicon. They run on a macOS host.
#[test]
fn native_macos_cross_links() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("native-macos");
    std::fs::write(dir.join("hi.lilac"), NATIVE_HELLO).expect("writes source");
    for triple in ["aarch64-apple-darwin", "x86_64-apple-darwin"] {
        let exe = dir.join(triple);
        let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
        command
            .arg("build")
            .arg(standard())
            .args(["-q", "--release", "-o"])
            .arg(&exe)
            .arg(format!("--target={triple}"))
            .arg("hi.lilac")
            .current_dir(&dir)
            .env("LILAC_SYSROOT", &sysroot);
        let out = command.output().expect("runs lilac");
        assert!(out.status.success(), "{triple}: {}", stderr(&out));
        let bytes = std::fs::read(&exe).expect("reads the executable");
        assert!(
            bytes.starts_with(&[0xcf, 0xfa, 0xed, 0xfe]),
            "{triple}: not Mach-O"
        );
        let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
        assert!(has(b"/usr/lib/libSystem.B.dylib"), "{triple}: no libSystem");
        if triple.starts_with("aarch64") {
            // `LC_CODE_SIGNATURE` (0x1d) as a little-endian load command.
            assert!(has(&[0x1d, 0, 0, 0, 0x10, 0, 0, 0]), "{triple}: unsigned");
        }
        let arch = if cfg!(target_arch = "aarch64") {
            "aarch64"
        } else {
            "x86_64"
        };
        if cfg!(target_os = "macos") && triple.starts_with(arch) {
            let run = Command::new(&exe).output().expect("runs hi");
            assert_eq!(
                String::from_utf8_lossy(&run.stdout),
                "Hi
"
            );
            assert_eq!(run.status.code(), Some(3));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_usage_exits_2() {
    let dir = scratch("usage");
    for args in [&["-o"][..], &["--target=wasm32-unknown-unknown"][..]] {
        let out = build(&dir, args, None);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", stderr(&out));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
