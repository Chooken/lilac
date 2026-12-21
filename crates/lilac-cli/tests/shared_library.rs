//! `build.emit = "library"`: a program loads a shared library, calls it,
//! unloads it and loads a changed one (`docs/roadmap.md` 7.1), and a value
//! the old one made outlives it (7.2).
//!
//! Each case runs in its own temporary folder, with `Standard` mounted. The
//! libraries and the Windows and macOS hosts link natively with the
//! development sysroot; a Linux host goes through the C library, as one
//! that loads a library must, with the toolchain `clang` as its linker.

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A library whose `answer` adds `amount` to its argument through
/// `Standard`'s `Int`, and which keeps a private function that must not be
/// visible.
fn plugin(amount: u32) -> String {
    format!(
        "using Standard\n\n\
         answer: export function (x: @bit32) value: @bit32 {{\n    \
             wide: @bit_native = @extend_zero(x)\n    \
             total: Int = add(wide as Int, {amount})\n    \
             value = total.to_uint32_wrapping() as @bit32\n\
         }}\n\n\
         add: function (a: Int, b: Int) sum: Int {{\n    sum = a + b\n}}\n"
    )
}

/// What every host has: loading, finding and unloading a library by the
/// system's own functions, and keeping an unloaded library's addresses
/// taken (`reserve`), so the next library cannot land where it was.
const LOADER: &str = r#"using Standard
using Standard.C as C
using Standard.Io
using Standard.Process

/// The library at `path`, with every name it shows bound now; exits when
/// it cannot be loaded.
open: function (path: @byte_buffer) library: ref unknown {
    if @builtin.Target.os == .Windows {
        library = Windows.LoadLibraryA(path)
    } else {
        // RTLD_NOW on Linux and macOS.
        library = Unix.dlopen(path, 0x2 as C.CInt)
    }
    if @ptr_to_address(library) == 0x0 {
        print_line("cannot load the library")
        exit(0x1)
    }
}

/// The address of `name` in `library`, or 0.
find: function (library: ref unknown, name: @byte_buffer) address: ref unknown {
    if @builtin.Target.os == .Windows {
        address = Windows.GetProcAddress(library, name)
    } else {
        address = Unix.dlsym(library, name)
    }
}

/// The address of `name` in `library`; exits when it has none.
need: function (library: ref unknown, name: @byte_buffer) address: ref unknown {
    address = find(library, name)
    if @ptr_to_address(address) == 0x0 {
        print_line("a name is missing from the library")
        exit(0x2)
    }
}

close: function (library: ref unknown) nothing {
    if @builtin.Target.os == .Windows {
        freed: C.CInt = Windows.FreeLibrary(library)
    } else {
        failed: C.CInt = Unix.dlclose(library)
    }
}

/// Where `library` lies in memory: its first address and its size. `name`
/// is one of its symbols.
extent: function (library: ref unknown, name: @byte_buffer) (start: @bit_native, size: @bit_native) {
    if @builtin.Target.os == .Windows {
        // A module's handle is its base; the PE header has its size.
        start = @ptr_to_address(library)
        header: @bit_native = @i_add_native(start, @extend_zero(read32(@i_add_native(start, 0x3C))))
        size = @extend_zero(read32(@i_add_native(header, 0x50)))
        return
    }
    info: Unix.DlInfo = Unix.DlInfo {
        file = @address_to_ptr(0x0)
        base = @address_to_ptr(0x0)
        symbol = @address_to_ptr(0x0)
        address = @address_to_ptr(0x0)
    }
    found: C.CInt = Unix.dladdr(need(library, name), ref info)
    start = @ptr_to_address(info.base)
    low: @bit_native = 0xFFFFFFFFFFFFFFFF
    high: @bit_native = 0x0
    if @builtin.Target.os == .Linux {
        // The ELF header, then its loaded program headers.
        table: @bit_native = @i_add_native(start, read64(@i_add_native(start, 0x20)))
        entry: @bit_native = @extend_zero(read16(@i_add_native(start, 0x36)))
        count: @bit_native = @extend_zero(read16(@i_add_native(start, 0x38)))
        index: @bit_native = 0x0
        loop {
            if index == count { break }
            at: @bit_native = @i_add_native(table, @i_mul_native(index, entry))
            if read32(at) == 0x1 {
                from: @bit_native = read64(@i_add_native(at, 0x10))
                low = lowest(low, from)
                high = highest(high, @i_add_native(from, read64(@i_add_native(at, 0x28))))
            }
            index = @i_add_native(index, 0x1)
        }
    } else {
        // The Mach-O header, then its segments.
        count: @bit32 = read32(@i_add_native(start, 0x10))
        at: @bit_native = @i_add_native(start, 0x20)
        index: @bit32 = 0x0
        loop {
            if index == count { break }
            if read32(at) == 0x19 {
                from: @bit_native = read64(@i_add_native(at, 0x18))
                low = lowest(low, from)
                high = highest(high, @i_add_native(from, read64(@i_add_native(at, 0x20))))
            }
            at = @i_add_native(at, @extend_zero(read32(@i_add_native(at, 0x4))))
            index = @i_add_32(index, 0x1)
        }
    }
    size = @i_sub_native(high, low)
}

/// Takes the `size` bytes at `start`, which an unloaded library left, so
/// nothing else is put there and reading them faults; exits when it
/// cannot.
reserve: function (start: @bit_native, size: @bit_native) nothing {
    taken: ref unknown = @address_to_ptr(0x0)
    if @builtin.Target.os == .Windows {
        // MEM_RESERVE, PAGE_NOACCESS.
        taken = Windows.VirtualAlloc(@address_to_ptr(start), size, 0x2000, 0x1)
    } else {
        // PROT_NONE; MAP_PRIVATE, MAP_ANONYMOUS and MAP_FIXED.
        flags: @bit32 = if @builtin.Target.os == .Linux then 0x32 else 0x1012
        taken = Unix.mmap(@address_to_ptr(start), size, 0x0, flags, 0xFFFFFFFF, 0x0)
    }
    if @ptr_to_address(taken) != start {
        print_line("cannot keep the old library's addresses")
        exit(0x4)
    }
}

lowest: function (a: @bit_native, b: @bit_native) low: @bit_native {
    low = if @i_less_than_u_native(a, b) then a else b
}

highest: function (a: @bit_native, b: @bit_native) high: @bit_native {
    high = if @i_less_than_u_native(a, b) then b else a
}

read16: function (address: @bit_native) value: @bit16 {
    at: ref @bit16 = @address_to_ptr(address) as ref @bit16
    value = at
}

read32: function (address: @bit_native) value: @bit32 {
    at: ref @bit32 = @address_to_ptr(address) as ref @bit32
    value = at
}

read64: function (address: @bit_native) value: @bit_native {
    at: ref @bit_native = @address_to_ptr(address) as ref @bit_native
    value = at
}
"#;

/// The host of `a_program_swaps_a_library`: calls each library's
/// `answer(1)`, unloading each, and prints what they gave.
const SWAP: &str = r#"
/// The library's `answer(1)`, loaded from `path` and unloaded again.
call: function (path: @byte_buffer) value: @bit32 {
    library: ref unknown = open(path)
    address: ref unknown = need(library, "answer")
    if @ptr_to_address(find(library, "add")) != 0x0 {
        print_line("`add` is visible")
        exit(0x3)
    }
    answer: ref export function (x: @bit32) value: @bit32 = address as ref export function (x: @bit32) value: @bit32
    value = answer(0x1)
    close(library)
}

main: function () nothing {
    first: @bit32 = call(FIRST)
    second: @bit32 = call(SECOND)
    if first == 0x2b and second == 0x64 {
        print_line("done")
    } else {
        print_line("wrong answers")
    }
}
"#;

/// The first library of `an_empty_list_outlives_its_library`: it makes an
/// empty `List` in the host's place.
const MAKES_A_LIST: &str = "using Standard\nusing Standard.Collections\n\n\
    make: export function (items: ref List[Int]) nothing {\n    \
        @write(ref items, List[Int].new())\n\
    }\n";

/// The second: it adds to a list, allocating from the host's allocator.
const GROWS_A_LIST: &str =
    "using Standard\nusing Standard.Collections\nusing Standard.Heap as Heap\n\n\
    grow: export function (items: ref List[Int], allocator: ref Heap.Allocator) nothing {\n    \
        Heap.default_allocator = .Some(allocator)\n    \
        items.add(7)\n\
    }\n";

/// The host of `an_empty_list_outlives_its_library`: the first library
/// makes an empty list and is unloaded, its addresses are kept, and the
/// second grows the list.
const OUTLIVES: &str = r#"
using Standard.Collections
using Standard.Heap as Heap

main: function () nothing {
    items: List[Int] = List[Int].new()
    first: ref unknown = open(FIRST)
    make: ref export function (items: ref List[Int]) nothing = need(first, "make") as ref export function (items: ref List[Int]) nothing
    make(ref items)
    start: @bit_native, size: @bit_native = extent(first, "make")
    close(first)
    reserve(start, size)

    second: ref unknown = open(SECOND)
    grow: ref export function (items: ref List[Int], allocator: ref Heap.Allocator) nothing = need(second, "grow") as ref export function (items: ref List[Int], allocator: ref Heap.Allocator) nothing
    allocator: Heap.Allocator = Heap.get_default_allocator()
    grow(ref items, ref allocator)
    close(second)
    if items.get_count() == 1 and items.get(0) == 7 {
        print_line("done")
    } else {
        print_line("the list is wrong")
    }
}
"#;

const WINDOWS: &str = "using Standard.C\n\n\
    LoadLibraryA: extern function (name: CString) library: ref unknown\n\
    GetProcAddress: extern function (library: ref unknown, name: CString) address: ref unknown\n\
    FreeLibrary: extern function (library: ref unknown) freed: CInt\n\
    VirtualAlloc: extern function (address: ref unknown, size: @bit_native, kind: @bit32, protection: @bit32) memory: ref unknown\n";

const UNIX: &str = "using Standard.C\n\n\
    dlopen: extern function (path: CString, flags: CInt) library: ref unknown\n\
    dlsym: extern function (library: ref unknown, name: CString) address: ref unknown\n\
    dlclose: extern function (library: ref unknown) failed: CInt\n\
    dladdr: extern function (address: ref unknown, info: ref DlInfo) found: CInt\n\
    mmap: extern function (address: ref unknown, size: @bit_native, protection: @bit32, flags: @bit32, file: @bit32, offset: @bit_native) memory: ref unknown\n\n\
    DlInfo: structure {\n    file: ref unknown\n    base: ref unknown\n    symbol: ref unknown\n    address: ref unknown\n}\n";

/// The repository's `lib/Standard`, for a manifest.
fn standard() -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    dir.display().to_string().replace('\\', "/")
}

/// A fresh temporary folder for one case.
fn scratch(case: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lilac-library-{}-{case}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    dir
}

/// Writes `files` (path, text) under `dir`.
fn write(dir: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("creates the folder");
        std::fs::write(path, text).expect("writes the file");
    }
}

/// A library project named `name` with `source`.
fn library_project(dir: &Path, name: &str, source: &str) {
    let manifest = format!(
        "[project]\nname = \"{name}\"\nroot = \"src\"\n\n[build]\nemit = \"library\"\n\n\
         [libraries]\nStandard = \"{}\"\n",
        standard()
    );
    write(
        dir,
        &[("lilac.toml", &manifest), ("src/plugin.lilac", source)],
    );
}

/// Runs `lilac build -q <args>` on `dir` with the sysroot, and with `clang`
/// as the `--libc` linker when given.
fn build(dir: &Path, sysroot: &Path, clang: Option<&Path>, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
    command
        .args(["build", "-q"])
        .args(args)
        .arg(dir)
        .env("LILAC_SYSROOT", sysroot)
        .env("NO_COLOR", "1")
        .env_remove("LILAC_LINKER");
    if let Some(clang) = clang {
        command.env("LILAC_LINKER", clang);
    }
    command.output().expect("runs lilac")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The library file `name` builds to on this machine.
fn library_file(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.dll")
    } else if cfg!(target_os = "macos") {
        format!("lib{name}.dylib")
    } else {
        format!("lib{name}.so")
    }
}

/// Builds the libraries `first` and `second` from their sources and a host
/// of `LOADER` and `main`, in Debug and Release, runs the host beside
/// them, and wants it to print `done`. Skipped where no host can.
fn swap(case: &str, first: &str, second: &str, main: &str) {
    if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        return;
    }
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    // A Linux program that loads a library goes through the C library.
    let clang = if cfg!(target_os = "linux") {
        let Some(clang) = support::clang() else {
            eprintln!("skipping: no clang");
            return;
        };
        Some(clang)
    } else {
        None
    };
    for mode in ["debug", "release"] {
        let dir = scratch(&format!("{case}-{mode}"));
        let out = dir.join("out");
        let mode_flag = format!("--mode={mode}");
        for (name, source) in [("first", first), ("second", second)] {
            let project = dir.join(name);
            library_project(&project, name, source);
            let file = out.join(library_file(name));
            let built = build(
                &project,
                &sysroot,
                None,
                &[&mode_flag, "-o", file.to_str().expect("a path")],
            );
            assert!(built.status.success(), "{}", stderr(&built));
        }
        // Windows searches the program's folder; `dlopen` takes a path.
        let path = |name: &str| {
            let file = library_file(name);
            if cfg!(windows) {
                file
            } else {
                format!("./{file}")
            }
        };
        let source = format!(
            "{LOADER}{main}\nFIRST: @byte_buffer => \"{}\"\nSECOND: @byte_buffer => \"{}\"\n",
            path("first"),
            path("second")
        );
        let host = dir.join("host");
        let manifest = format!(
            "[project]\nname = \"host\"\nroot = \"src\"\n\n[libraries]\nStandard = \"{}\"\n\n\
             [imports]\n\"kernel32.dll\" = [\"Windows\"]\n\
             \"/usr/lib/libSystem.B.dylib\" = [\"Unix\"]\n",
            standard()
        );
        write(
            &host,
            &[
                ("lilac.toml", &manifest),
                ("src/main.lilac", &source),
                ("src/Windows/windows.lilac", WINDOWS),
                ("src/Unix/unix.lilac", UNIX),
            ],
        );
        let program = out.join(format!("host{}", std::env::consts::EXE_SUFFIX));
        let mut args = vec![mode_flag.as_str(), "-o", program.to_str().expect("a path")];
        if clang.is_some() {
            args.push("--libc");
        }
        let built = build(&host, &sysroot, clang.as_deref(), &args);
        assert!(built.status.success(), "{}", stderr(&built));
        let ran = Command::new(&program)
            .current_dir(&out)
            .output()
            .expect("runs the host");
        let stdout = String::from_utf8_lossy(&ran.stdout);
        assert!(
            ran.status.success() && stdout == "done\n",
            "{case}, {mode}: {:?}\n{stdout}{}",
            ran.status,
            stderr(&ran)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The host loads one library, unloads it and loads a changed one; neither
/// shows its private `add`.
#[test]
fn a_program_swaps_a_library() {
    swap("swap", &plugin(42), &plugin(99), SWAP);
}

/// An empty `List` the first library made outlives it: the second one,
/// which cannot land where the first was, adds to it. An empty list once
/// pointed at a global in the code that made it.
#[test]
fn an_empty_list_outlives_its_library() {
    swap("outlives", MAKES_A_LIST, GROWS_A_LIST, OUTLIVES);
}

/// A library links for each system from any machine, named that system's
/// way, with its import library beside a DLL.
#[test]
fn libraries_link_for_each_system() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("each-system");
    library_project(&dir, "plugin", &plugin(1));
    for (triple, files) in [
        ("x86_64-pc-windows-msvc", &["plugin.dll", "plugin.lib"][..]),
        ("aarch64-pc-windows-msvc", &["plugin.dll", "plugin.lib"]),
        ("x86_64-unknown-linux-gnu", &["libplugin.so"]),
        ("aarch64-unknown-linux-gnu", &["libplugin.so"]),
        ("x86_64-apple-darwin", &["libplugin.dylib"]),
        ("aarch64-apple-darwin", &["libplugin.dylib"]),
    ] {
        let built = build(&dir, &sysroot, None, &[&format!("--target={triple}")]);
        assert!(built.status.success(), "{triple}: {}", stderr(&built));
        for file in files {
            let cross = dir.join("build").join(triple).join("debug").join(file);
            let path = if cross.is_file() {
                cross
            } else {
                dir.join("build").join("debug").join(file)
            };
            assert!(path.is_file(), "{triple}: no {}", path.display());
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A library with no `export` of its own is `E097`, and one with no
/// `@exit` is `E033`.
#[test]
fn a_library_needs_an_export_and_its_hooks() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("no-export");
    library_project(
        &dir,
        "plugin",
        "answer: function () value: @bit32 {\n    value = 0x2a\n}\n",
    );
    let built = build(&dir, &sysroot, None, &[]);
    assert!(!built.status.success());
    assert!(
        stderr(&built).contains("error[E097]: the library exports nothing"),
        "{}",
        stderr(&built)
    );

    let bare = scratch("no-hooks");
    write(
        &bare,
        &[
            (
                "lilac.toml",
                "[project]\nname = \"plugin\"\nroot = \"src\"\n\n[build]\nemit = \"library\"\n",
            ),
            (
                "src/plugin.lilac",
                "answer: export function () value: @bit32 {\n    value = 0x2a\n}\n",
            ),
        ],
    );
    let built = build(&bare, &sysroot, None, &[]);
    assert!(!built.status.success());
    let text = stderr(&built);
    assert!(
        text.contains("the program defines no `@exit`; a library needs one"),
        "{text}"
    );
    assert!(!text.contains("defines no `@entry`"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&bare);
}
