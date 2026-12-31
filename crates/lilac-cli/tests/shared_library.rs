//! `build.emit = "library"`: a program loads a shared library, calls it,
//! unloads it and loads a changed one (`docs/roadmap-done.md` 7.1), a value
//! the old one made outlives it (7.2), and a library uses the program's
//! runtime (7.3).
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

/// A library that measures its work, and says a number and a frame. It is
/// longer than a few samples.
const MEASURES: &str = r#"using Standard
using Standard.Profiling as Profiling
using Standard.Threads

value: thread_local Float = 1.5

Helper: structure {
    run: function (self) nothing {
        set_name("the helper of the NAME one")
        end: Int = Profiling.now() + 1000000
        loop if Profiling.now() < end {}
    }
}

work: export function () nothing {
    Profiling.begin_frame()
    Thread[Helper].start(Helper {}).join()
    // The program decides who may watch.
    if Profiling.allow_live().is_on() {
        @panic("a library lets others watch")
    }

    if Profiling.OwnView.open() {
        @panic("a library has a view of its own")
    }

    _part: Profiling.Part = Profiling.measure("the NAME one")
    Profiling.count("NAME", 7)
    end: Int = Profiling.now() + 100000000

    loop if Profiling.now() < end {
        index: Int = 0
        loop if index < 1000 {
            value = value * 0.9999999 + 0.5
            index += 1
        }
    }
}
"#;

/// Records before, while and after a library is there.
const RECORDS: &str = r#"
use_library: function (recording: readonly Profiling.Recording, path: @byte_buffer, name: String) nothing {
    library: Runtime.Library = open(path)
    work: ref export function () nothing = need(library, "work") as ref export function () nothing
    work_until_sampled(recording, work, name)
}

/// How often `work` was called, over all libraries.
calls: Int = 0

/// Has a library work until somebody saw it, however busy the computer is.
work_until_sampled: function (
    recording: readonly Profiling.Recording,
    work: ref export function () nothing,
    name: String
) nothing {
    before: Int = samples_in(recording.timeline(), name)
    tries: Int = 0

    loop {
        part: Profiling.Part = Profiling.measure("around")
        work()
        part.end()
        calls += 1
        tries += 1
        timeline: Profiling.Timeline = recording.timeline()

        if samples_in(timeline, name) > before + 5 or tries == 300 {
            return
        }
    }
}

/// What was sampled, for whoever has to find out why: each file, how many samples were in it, and when it
/// was seen first and found to be gone.
print_files: function (timeline: readonly Profiling.Timeline) nothing {
    index: Int = 0
    loop if index < timeline.files.get_count() {
        file: Profiling.CodeFile = timeline.files.read(index)
        print($"{file.path} at {file.address}, {file.size} bytes, from {file.first_seen}, ")
        print($"gone {file.unloaded.get_or(-1)}: {samples_in(timeline, file.path)} samples\n")
        index += 1
    }

    use: Profiling.SamplerUse = timeline.sampler
    print($"{timeline.samples.get_count()} samples, {calls} calls, {use.looks} looks, ")
    print_line($"{use.missed} missed, {use.left_out} left out, {use.stopped} ns stopped")
}

check: function (yes: Bool, what: String) nothing {
    if not yes {
        print_line($"not {what}")
        exit(0x5)
    }
}

/// How many samples were in the file whose path ends so.
samples_in: function (timeline: readonly Profiling.Timeline, name: String) count: Int {
    count = 0
    timeline.samples.view().for_each((sample) {
        call: Int = sample.call
        is_there: Bool = false

        loop if call >= 0 {
            found: Profiling.SampledCall = timeline.calls.read(call)

            if found.file >= 0 and timeline.files.read(found.file).path.contains(name) {
                is_there = true
            }

            call = found.caller
        }

        if is_there and sample.length > 0 {
            count += 1
        }
    })
}

main: function () nothing {
    // One that is there already hears of the recording when it begins.
    early: Runtime.Library = open(FIRST)
    options: Profiling.RecordingOptions = Profiling.RecordingOptions.DEFAULT
    options.samples_per_second = 1000
    recording: Profiling.Recording = Profiling.start_with(options)
    work: ref export function () nothing = need(early, "work") as ref export function () nothing
    work_until_sampled(recording, work, "first")
    early.unload()
    use_library(recording, FIRST, "first")
    first_calls: Int = calls
    use_library(recording, SECOND, "second")

    report: Profiling.ProfileReport = recording.report()
    timeline: Profiling.Timeline = recording.timeline()
    first: Int = 0
    inside: Int = 0
    other: Int = 0

    timeline.parts.view().for_each((part) {
        name: String = timeline.names.read(part.name).name

        if name == "the first one" {
            first += 1
            inside += part.depth
        } else if name == "the other one" {
            other += 1
            inside += part.depth
        }
    })

    // A thread that a library starts says what it did when it ends, like the program's own.
    helpers: Int = 0
    recording.work().threads.view().for_each((thread) {
        if thread.name.contains("the helper of the") and thread.has_ended {
            helpers += 1
        }
    })
    check(helpers == calls, "what the libraries' threads did")
    check(first == first_calls and other == calls - first_calls, "every part of the libraries")
    check(inside == calls, "all of them inside the program's parts")
    check(timeline.frames.get_count() == calls, "a frame each time")

    // Whoever writes the first record, the main thread is the program's.
    mains: Int = 0
    timeline.tracks.view().for_each((track) {
        if track.is_main and track.name == "main thread" {
            mains += 1
        }
    })
    check(mains == 1, "the program's main thread")
    check(timeline.numbers.get_count() == calls, "a number each time")

    if timeline.sampler.looks > 0 {
        // macOS never takes a library with `thread_local` memory away.
        gone: Int = 0
        timeline.files.view().for_each((file) {
            if file.unloaded.is_some() {
                gone += 1
            }
        })

        if @builtin.Target.os == .Windows {
            // The first one may lie where it was before, and is then one file. But it went before the
            // second one was sampled.
            check(gone >= 1, "a library gone")
        }

        if samples_in(timeline, "first") <= 10 or samples_in(timeline, "second") <= 5 {
            print_files(timeline)
        }

        check(samples_in(timeline, "first") > 10, "samples in the first library")
        check(samples_in(timeline, "second") > 5, "samples in the second library")
    }

    print_line("done")
}
"#;

/// What every host has: loading a library and finding a name in it through
/// `Standard.Runtime`, and keeping an unloaded library's addresses taken
/// (`extent`, `reserve`), so the next library cannot land where it was.
const LOADER: &str = r#"using Standard
using Standard.Io
using Standard.Process
using Standard.Profiling as Profiling
using Standard.Runtime as Runtime

/// The library at `path`; exits when it cannot be loaded.
open: function (path: @byte_buffer) library: Runtime.Library {
    library = Runtime.load(path) else -> error: Runtime.LoadError {
        print_line($"cannot load the library: {error}")
        exit(0x1)
    }
}

/// The address of `name` in `library`; exits when it has none.
need: function (library: readonly Runtime.Library, name: @byte_buffer) address: ref unknown {
    address = library.find(name) else {
        print_line("a name is missing from the library")
        exit(0x2)
    }
}

/// Where the library holding `address` lies in memory: its first address
/// and its size.
extent: function (address: ref unknown) (start: @bit_native, size: @bit_native) {
    if @builtin.Target.os == .Windows {
        // The region's allocation base is the module's; the PE header has
        // its size.
        info: @array(@bit_native, 6) = @array(@bit_native, 6) {}
        queried: @bit_native = Windows.VirtualQuery(address, ref info as ref unknown, 0x30)
        start = @array_at(ref info, 0x1)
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
    found: @bit32 = Unix.dladdr(address, ref info)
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
    // macOS keeps a library with `thread_local` memory where it was, so
    // nothing else can be put there anyway.
    if @builtin.Target.os == .MacOs and is_loaded(@address_to_ptr(start)) {
        return
    }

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

/// Whether a library still holds `address` (macOS and Linux).
is_loaded: function (address: ref unknown) loaded: @bit8 {
    info: Unix.DlInfo = Unix.DlInfo {
        file = @address_to_ptr(0x0)
        base = @address_to_ptr(0x0)
        symbol = @address_to_ptr(0x0)
        address = @address_to_ptr(0x0)
    }

    loaded = Unix.dladdr(address, ref info) != 0x0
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
Answer: alias export function (x: @bit32) value: @bit32

/// The library's `answer(1)`, loaded from `path` and unloaded again.
call: function (path: @byte_buffer) value: @bit32 {
    library: Runtime.Library = open(path)
    answer: ref Answer = need(library, "answer") as ref Answer
    if library.find("add") -> found: ref unknown {
        print_line("`add` is visible")
        exit(0x3)
    }
    value = answer(0x1)
    library.unload()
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
const GROWS_A_LIST: &str = "using Standard\nusing Standard.Collections\n\n\
    grow: export function (items: ref List[Int]) nothing {\n    \
        items.add(7)\n\
    }\n";

/// The host of `an_empty_list_outlives_its_library`: the first library
/// makes an empty list and is unloaded, its addresses are kept, and the
/// second grows the list.
const OUTLIVES: &str = r#"
using Standard.Collections

Change: alias export function (items: ref List[Int]) nothing

main: function () nothing {
    items: List[Int] = List[Int].new()
    first: Runtime.Library = open(FIRST)
    make: ref Change = need(first, "make") as ref Change
    make(ref items)
    start: @bit_native, size: @bit_native = extent(need(first, "make"))
    first.unload()
    reserve(start, size)

    second: Runtime.Library = open(SECOND)
    grow: ref Change = need(second, "grow") as ref Change
    grow(ref items)
    second.unload()
    if items.get_count() == 1 and items.get(0) == 7 {
        print_line("done")
    } else {
        print_line("the list is wrong")
    }
}
"#;

/// A library that uses the program's runtime without saying so: `speak`
/// adds to a list with the default allocator (the program's), prints and
/// adds an exit hook.
const SPEAKS: &str = r#"using Standard
using Standard.Collections
using Standard.Io

speak: export function (items: ref List[Int]) nothing {
    items.add(7)
    print_line($"library: {items.get_count()}")
    at_exit(ref goodbye)
}

goodbye: function () nothing {
    print_line("the library's exit hook")
}
"#;

/// The host of `a_library_uses_the_program_runtime`. Text it leaves in
/// its buffer comes out before the library's line, so they share one; each
/// library's exit hook is taken back when it is unloaded (the first's
/// before its addresses are kept, so running it would fault; the second's
/// when it drops at the end of `main`), and the program's runs.
const CONNECTS: &str = r#"
using Standard.Collections

Speak: alias export function (items: ref List[Int]) nothing

main: function () nothing {
    at_exit(ref goodbye)
    items: List[Int] = List[Int].new()
    standard_output().write("program, ") else {
        exit(0x6)
    }

    first: Runtime.Library = open(FIRST)
    speak: ref Speak = need(first, "speak") as ref Speak
    speak(ref items)
    start: @bit_native, size: @bit_native = extent(need(first, "speak"))
    first.unload()
    reserve(start, size)

    second: Runtime.Library = open(SECOND)
    speak = need(second, "speak") as ref Speak
    speak(ref items)
    print_line("done")
}

goodbye: function () nothing {
    print_line("the program's exit hook")
}
"#;

/// A library that panics in `give_up`.
const PANICS: &str = r#"using Standard

give_up: export function () nothing {
    @panic("the library gave up")
}
"#;

/// The host of `a_panic_in_a_library_ends_the_program_cleanly`: the
/// program's exit hook runs and its unflushed text comes out.
const CALLS_A_PANIC: &str = r#"
GiveUp: alias export function () nothing

main: function () nothing {
    at_exit(ref goodbye)
    standard_output().write("unflushed, ") else {
        exit(0x6)
    }
    library: Runtime.Library = open(FIRST)
    give_up: ref GiveUp = need(library, "give_up") as ref GiveUp
    give_up()
}

goodbye: function () nothing {
    print_line("the program's exit hook")
}
"#;

/// The host of `a_library_built_differently_is_refused`, which also loads
/// a file that is not there.
const REFUSED: &str = r#"
main: function () nothing {
    missing()
    library: Runtime.Library = Runtime.load(FIRST) else -> error: Runtime.LoadError {
        print_line($"refused: {error}")
        return
    }
    print_line("loaded")
}

missing: function () nothing {
    library: Runtime.Library = Runtime.load("./no-such-library") else -> error: Runtime.LoadError {
        print_line($"missing: {error}")
        return
    }
    print_line("loaded nothing")
}
"#;

/// A library that starts a thread and never joins it.
const LEAVES_A_THREAD: &str = r#"using Standard
using Standard.Os as Os

start: export function () nothing {
    thread: Os.Thread = Os.spawn(ref work, @address_to_ptr(0x0)).get() else {
        @panic("no thread")
    }
}

work: function (argument: ref unknown) nothing {
}
"#;

/// The host of `unloading_with_a_thread_running_panics`.
const UNLOADS_EARLY: &str = r#"
Start: alias export function () nothing

main: function () nothing {
    library: Runtime.Library = open(FIRST)
    start: ref Start = need(library, "start") as ref Start
    start()
    library.unload()
    print_line("unloaded")
}
"#;

const WINDOWS: &str = "VirtualAlloc: extern function (address: ref unknown, size: @bit_native, kind: @bit32, protection: @bit32) memory: ref unknown\n\
    VirtualQuery: extern function (address: ref unknown, info: ref unknown, length: @bit_native) written: @bit_native\n";

const UNIX: &str = "dladdr: extern function (address: ref unknown, info: ref DlInfo) found: @bit32\n\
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

/// What a host should give: its exit code, all of its standard output,
/// and text its standard error holds.
struct Expect<'a> {
    code: i32,
    stdout: &'a str,
    stderr: &'a str,
}

/// Builds the libraries `first` and `second` from their sources and a host
/// of `LOADER` and `main`, in Debug and Release, runs the host beside
/// them, and wants it to print `done`. Skipped where no host can.
fn swap(case: &str, first: &str, second: &str, main: &str) {
    let done = Expect {
        code: 0,
        stdout: "done\n",
        stderr: "",
    };
    run(case, [first, second], main, false, &done);
}

/// `swap`, wanting `expect`; with `other_mode`, the libraries are built
/// in Release under a Debug host and the other way round.
fn run(case: &str, [first, second]: [&str; 2], main: &str, other_mode: bool, expect: &Expect) {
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
        let library_mode = match (other_mode, mode) {
            (true, "debug") => "--mode=release".to_owned(),
            (true, _) => "--mode=debug".to_owned(),
            (false, _) => mode_flag.clone(),
        };
        for (name, source) in [("first", first), ("second", second)] {
            let project = dir.join(name);
            library_project(&project, name, source);
            let file = out.join(library_file(name));
            let built = build(
                &project,
                &sysroot,
                None,
                &[&library_mode, "-o", file.to_str().expect("a path")],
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
        let errors = stderr(&ran);
        assert!(
            ran.status.code() == Some(expect.code)
                && stdout == expect.stdout
                && errors.contains(expect.stderr),
            "{case}, {mode}: {:?}\n{stdout}{errors}",
            ran.status,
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

/// What a library measures is in the program's recording: its parts inside the
/// program's, by the names of its own literals, though the second library may lie
/// where the first one did. Its code stays its own after it is gone.
#[test]
fn a_library_is_in_the_recording() {
    let first = MEASURES.replace("NAME", "first");
    let second = MEASURES.replace("NAME", "other");
    swap("recording", &first, &second, RECORDS);
}

/// An empty `List` the first library made outlives it: the second one,
/// which cannot land where the first was, adds to it. An empty list once
/// pointed at a global in the code that made it.
#[test]
fn an_empty_list_outlives_its_library() {
    swap("outlives", MAKES_A_LIST, GROWS_A_LIST, OUTLIVES);
}

/// A library uses the program's allocator, standard output and exit hooks
/// without being told to, and gives its exit hook back when it is
/// unloaded.
#[test]
fn a_library_uses_the_program_runtime() {
    let expect = Expect {
        code: 0,
        stdout: "program, library: 1\nlibrary: 2\ndone\nthe program's exit hook\n",
        stderr: "",
    };
    run("runtime", [SPEAKS, SPEAKS], CONNECTS, false, &expect);
}

/// A panic in a loaded library runs the program's exit hooks and writes
/// out the program's output before it ends the program with 101.
#[test]
fn a_panic_in_a_library_ends_the_program_cleanly() {
    let expect = Expect {
        code: 101,
        stdout: "unflushed, the program's exit hook\n",
        stderr: "panic: the library gave up",
    };
    run("panic", [PANICS, PANICS], CALLS_A_PANIC, false, &expect);
}

/// A library built in another mode than the program will not load, and
/// neither will a file that is not there.
#[test]
fn a_library_built_differently_is_refused() {
    let expect = Expect {
        code: 0,
        stdout: "missing: the system could not load it\n\
                 refused: it was built differently from the program \
                 (another compiler, target or mode, or other library sources)\n",
        stderr: "",
    };
    run("refused", [SPEAKS, SPEAKS], REFUSED, true, &expect);
}

/// Unloading a library while a thread it started is unjoined panics.
#[test]
fn unloading_with_a_thread_running_panics() {
    let expect = Expect {
        code: 101,
        stdout: "",
        stderr: "panic: unloading a library while a thread it started has not been joined",
    };
    run(
        "thread",
        [LEAVES_A_THREAD, LEAVES_A_THREAD],
        UNLOADS_EARLY,
        false,
        &expect,
    );
}

/// `examples/reload`: its game, and the game with its greeting changed,
/// built ahead, then its host runs three frames of each over one state.
#[test]
fn the_reload_example_keeps_its_state() {
    if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        return;
    }
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    // The host loads libraries, so on Linux it goes through the C library.
    let clang = if cfg!(target_os = "linux") {
        let Some(clang) = support::clang() else {
            eprintln!("skipping: no clang");
            return;
        };
        Some(clang)
    } else {
        None
    };
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/reload");
    let dir = scratch("reload");
    let first = dir.join(library_file("first"));
    let second = dir.join(library_file("second"));
    let path = |path: &Path| path.to_str().expect("a path").to_owned();

    let built = build(
        &example.join("game"),
        &sysroot,
        None,
        &[
            &format!("--build-dir={}", path(&dir.join("first-build"))),
            "-o",
            &path(&first),
        ],
    );
    assert!(built.status.success(), "{}", stderr(&built));

    let source = std::fs::read_to_string(example.join("game/src/game.lilac")).expect("the game");
    let changed = source.replace("\"Hello from the game\"", "\"Hello again\"");
    assert_ne!(source, changed, "the greeting is where the test changes it");
    let project = dir.join("changed");
    library_project(&project, "game", &changed);
    let built = build(&project, &sysroot, None, &["-o", &path(&second)]);
    assert!(built.status.success(), "{}", stderr(&built));

    let host = dir.join(format!("host{}", std::env::consts::EXE_SUFFIX));
    let host_build = format!("--build-dir={}", path(&dir.join("host-build")));
    let mut args = vec![host_build.as_str(), "-o", host.to_str().expect("a path")];
    if clang.is_some() {
        args.push("--libc");
    }
    let built = build(&example.join("host"), &sysroot, clang.as_deref(), &args);
    assert!(built.status.success(), "{}", stderr(&built));

    let ran = Command::new(&host)
        .arg("--check")
        .arg(&first)
        .arg(&second)
        .current_dir(&dir)
        .output()
        .expect("runs the host");
    let stdout = String::from_utf8_lossy(&ran.stdout);
    assert!(
        ran.status.success()
            && stdout == "Hello from the game, after 3 frames\nHello again, after 6 frames\n",
        "{:?}\n{stdout}{}",
        ran.status,
        stderr(&ran)
    );
    let _ = std::fs::remove_dir_all(&dir);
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
            // The note of kind 3: 4 bytes of name, 20 of build id.
            let bytes = std::fs::read(&path).expect("reads the library");
            let note = b"\x04\0\0\0\x14\0\0\0\x03\0\0\0GNU\0";
            let has_id = bytes.windows(note.len()).any(|part| part == note);
            assert_eq!(has_id, triple.contains("linux"), "{triple}");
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

/// A debugger keeps a loaded library's PDB open, which must not stop the
/// next build (`docs/roadmap-done.md` 10.3).
#[cfg(windows)]
#[test]
fn a_held_pdb_does_not_stop_a_rebuild() {
    use std::os::windows::fs::OpenOptionsExt;

    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = std::env::temp_dir().join(format!("lilac-held-pdb-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let build = |amount: u32| {
        std::fs::write(dir.join("game.lilac"), plugin(amount)).expect("writes source");
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .args(["build", "--emit=library", "game.lilac"])
            .arg(format!("--lib=Standard={}", standard.display()))
            .current_dir(&dir)
            .env("LILAC_SYSROOT", &sysroot)
            .output()
            .expect("runs lilac");
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{text}");
        let debug = dir.join("build/debug");
        let library = std::fs::read(debug.join("game.dll")).expect("reads the library");
        let names = |pdb: &str| library.windows(pdb.len()).any(|at| at == pdb.as_bytes());
        (
            names("game.1.pdb"),
            debug.join("game.pdb").is_file(),
            debug.join("game.1.pdb").is_file(),
        )
    };
    assert_eq!(build(1), (false, true, false));
    // Others may read it, as a debugger allows.
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(dir.join("build/debug/game.pdb"))
        .expect("opens the PDB");
    assert_eq!(build(2), (true, true, true));
    assert_eq!(build(3), (true, true, true));
    drop(held);
    assert_eq!(build(4), (false, true, false));
    let _ = std::fs::remove_dir_all(&dir);
}
