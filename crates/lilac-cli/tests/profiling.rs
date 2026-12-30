//! `Standard.Profiling` outside the machine that runs the tests: it links on
//! every native target (the processor's counter is assembly, one piece for
//! each processor and system), and a program that doesn't use it has nothing
//! of it. What it does is tested in `tests/standard/src/Profiling`.

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

/// The native targets: every `Target::link_info` pair.
const TARGETS: [&str; 6] = [
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
];

const RECORDS: &str = "\
using Standard
using Standard.Heap as Heap
using Standard.Io
using Standard.Profiling as Profiling

work: function (index: Int) nothing {
    _part: Profiling.Part = Profiling.measure_as($\"part {index}\", \"work\")
    Profiling.count(\"index\", index)
}

main: function () nothing {
    options: Profiling.RecordingOptions = Profiling.RecordingOptions.DEFAULT
    options.samples_per_second = 1000
    recording: Profiling.Recording = Profiling.start_with(options)
    Profiling.begin_frame()
    work(3)
    Profiling.add_part(\"card\", \"shadows\", \"\", Profiling.now(), 5)
    print_line($\"{recording.report()}\")
    level: Heap.ArenaAllocator = Heap.ArenaAllocator.new().named(\"level\")
    _pages: Heap.GeneralAllocator = Heap.GeneralAllocator.new().named(\"pages\")
    print_line($\"{recording.memory()}\")
    recording.save(\"it.profile\") else {
        return
    }
    recording.save_trace(\"it.json\") else {
        return
    }
}
";

/// It uses threads, files, a list and every kind of allocator, but records
/// nothing and looks at no memory.
const RECORDS_NOTHING: &str = "\
using Standard
using Standard.Collections
using Standard.Heap as Heap
using Standard.Io
using Standard.Threads

Job: structure {
    items: List[Int]

    run: function (self) nothing {
        set_name(\"a job\")
        self.items.add(self.items.get_count())
    }
}

main: function () nothing {
    job: Job = Thread[Job].start(Job { items = List[Int].new() }).join()
    print_line($\"{job.items.get_count()}\")
    arena: Heap.ArenaAllocator = Heap.ArenaAllocator.new()
    general: Heap.GeneralAllocator = Heap.GeneralAllocator.new()
    boxed: List[Box[Int]] = List[Box[Int]].new()
    boxed.add(Box[Int].new_using(1, arena.allocator()))
    boxed.add(Box[Int].new_using(2, general.allocator()))
    boxed.add(Box[Int].new_using(3, Heap.PageAllocator.ALLOCATOR))
    boxed.clear()
    scratch: Heap.LocalArena = Heap.LocalArena.new()
    scratch.unsafe_create[Int](boxed.get_count())
    write_file(\"out.txt\", \"text\") else {
        return
    }
}
";

fn standard() -> String {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    format!("--lib=Standard={}", folder.display())
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lilac-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    dir
}

#[test]
fn profiling_links_natively() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("profiling-link");
    std::fs::write(dir.join("records.lilac"), RECORDS).expect("writes the program");
    let builds: Vec<(&str, &str)> = TARGETS
        .iter()
        .flat_map(|triple| ["debug", "release"].map(|mode| (*triple, mode)))
        .collect();
    let failures: Vec<String> = support::parallel(&builds, |(triple, mode)| {
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .args(["build", "-q"])
            .arg(standard())
            .arg(format!("--target={triple}"))
            .arg(format!("--mode={mode}"))
            .arg(format!("--build-dir={triple}-{mode}"))
            .arg("records.lilac")
            .env("LILAC_SYSROOT", &sysroot)
            .current_dir(&dir)
            .output()
            .expect("runs lilac");
        (!out.status.success())
            .then(|| format!("{triple} {mode}:\n{}", String::from_utf8_lossy(&out.stderr)))
    })
    .into_iter()
    .flatten()
    .collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// What only a program that records, or looks at its memory, has.
const RECORDER_NAMES: [&str; 12] = [
    "Profiling",
    "unloaded_libraries",
    "is_looked_at",
    "look_word",
    "OtherThread",
    "copy_thread",
    "ListedAllocator",
    "AllocatorLook",
    "CountSheet",
    "GeneralLedger",
    "watching",
    "said_type",
];

/// The lines of the program's IR that name the recorder or what it looks at.
fn recorder_lines(program: &str) -> Vec<String> {
    let dir = scratch("profiling-none");
    std::fs::write(dir.join("program.lilac"), program).expect("writes the program");
    let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .arg("emit-ir")
        .arg(standard())
        .arg("--target=x86_64-pc-windows-msvc")
        .arg("program.lilac")
        .current_dir(&dir)
        .output()
        .expect("runs lilac");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .expect("the IR is text")
        .lines()
        .filter(|line| RECORDER_NAMES.iter().any(|name| line.contains(name)))
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_program_that_records_nothing_has_no_recorder() {
    assert_eq!(recorder_lines(RECORDS_NOTHING), Vec::<String>::new());
    // The names looked for are the right ones.
    // `RECORDS` unloads no library, so it counts none.
    let used = recorder_lines(&RECORDS.replace(
        "    Profiling.begin_frame()\n",
        "    Profiling.begin_frame()\n    Runtime.load(\"it\") else {\n        return\n    }\n",
    ).replace("using Standard.Io\n", "using Standard.Io\nusing Standard.Runtime as Runtime\n"));
    for name in RECORDER_NAMES {
        assert!(
            used.iter().any(|line| line.contains(name)),
            "nothing is called {name} any more"
        );
    }
}

/// Whether the program for Linux, whose file has the names of its functions,
/// has the assembly that reads the processor's counter.
fn has_counter(program: &str, sysroot: &Path, more: &[&str]) -> bool {
    let dir = scratch(&format!(
        "profiling-counter-{}-{}",
        program.len(),
        more.len()
    ));
    std::fs::write(dir.join("program.lilac"), program).expect("writes the program");
    let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["build", "-q", "--target=x86_64-unknown-linux-gnu"])
        .args(["-o", "program"])
        .args(more)
        .arg(standard())
        .arg("program.lilac")
        .env("LILAC_SYSROOT", sysroot)
        .current_dir(&dir)
        .output()
        .expect("runs lilac");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let made = std::fs::read(dir.join("program")).expect("reads the program");
    let _ = std::fs::remove_dir_all(&dir);
    let name = b"lilac_processor_ticks";
    made.windows(name.len()).any(|bytes| bytes == name)
}

/// No unused assembly of a library is in a program. Every build would start a
/// second compiler to check it, too.
#[test]
fn assembly_that_nothing_reaches_is_left_out() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    assert!(!has_counter(RECORDS_NOTHING, &sysroot, &[]));
    assert!(has_counter(RECORDS, &sysroot, &[]));
    // Whoever links the object may name it.
    assert!(has_counter(RECORDS_NOTHING, &sysroot, &["--emit=object"]));
}

/// Takes 200 MB, says what it has by its own reckoning, and waits.
const TAKES_MEMORY: &str = "\
using Standard
using Standard.Collections
using Standard.Io
using Standard.Profiling as Profiling

main: function () nothing {
    numbers: List[Int] = List[Int].new()
    index: Int = 0
    loop if index < 25000000 {
        numbers.add(index)
        index += 1
    }
    numbers.trim()

    memory: Profiling.MemoryReport = Profiling.look_at_memory()
    owned: Int = memory.owned.get_or_panic().now
    in_memory: Int = memory.in_memory.get_or_panic().now
    print_line($\"{owned} {in_memory} {memory.used.now} {numbers.get_count()}\")
    read_line() else {
        return
    }
}
";

/// What the system's own tool says that the process `id` owns and has in RAM,
/// in bytes.
fn ask_the_system(id: u32) -> Option<(f64, f64)> {
    let run = |tool: &str, args: &[&str]| {
        let out = Command::new(tool).args(args).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let id = id.to_string();
    if cfg!(windows) {
        let ask = format!(
            "$it = Get-Process -Id {id}; \"$($it.PrivateMemorySize64) $($it.WorkingSet64)\""
        );
        let said = run("powershell", &["-NoProfile", "-Command", &ask])?;
        let (owned, in_memory) = said.trim().split_once(' ')?;
        return Some((owned.parse().ok()?, in_memory.parse().ok()?));
    }
    let resident = run("ps", &["-o", "rss=", "-p", &id])?;
    let resident = resident.trim().parse::<f64>().ok()? * 1024.0;
    let owned = if cfg!(target_os = "macos") {
        // `Physical footprint:         201.3M`
        let said = run("vmmap", &["-summary", &id])?;
        let line = said
            .lines()
            .find_map(|line| line.strip_prefix("Physical footprint:"))?;
        line.trim().strip_suffix('M')?.parse::<f64>().ok()? * 1024.0 * 1024.0
    } else {
        // `mapped: 201000K    writeable/private: 197000K    shared: 0K`
        let said = run("pmap", &["-d", &id])?;
        let (_, rest) = said.split_once("writeable/private: ")?;
        let (kilobytes, _) = rest.split_once('K')?;
        kilobytes.parse::<f64>().ok()? * 1024.0
    };
    Some((owned, resident))
}

/// The four numbers are what the task manager would say, within 1%.
#[test]
fn the_memory_is_what_the_system_says() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;

    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = scratch("profiling-memory");
    std::fs::write(dir.join("takes.lilac"), TAKES_MEMORY).expect("writes the program");
    let exe = dir.join(if cfg!(windows) { "takes.exe" } else { "takes" });
    let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["build", "-q", "--release", "-o"])
        .arg(&exe)
        .arg(standard())
        .arg("takes.lilac")
        .env("LILAC_SYSROOT", &sysroot)
        .current_dir(&dir)
        .output()
        .expect("runs lilac");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut child = Command::new(&exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("starts the program");
    let mut said = String::new();
    BufReader::new(child.stdout.as_mut().expect("has an output"))
        .read_line(&mut said)
        .expect("says what it has");
    let system = ask_the_system(child.id());
    // Its input ends, and so does it.
    drop(child.stdin.take());
    child.wait().expect("ends");
    let _ = std::fs::remove_dir_all(&dir);

    let Some((owned, in_memory)) = system else {
        eprintln!("skipping: the system has no tool that says it");
        return;
    };
    let numbers: Vec<f64> = said
        .split_whitespace()
        .map(|number| number.parse().expect("a number"))
        .collect();
    let is_close = |ours: f64, theirs: f64| (ours - theirs).abs() <= theirs / 100.0;
    println!("ours: {said}the system's: {owned} {in_memory}");
    assert!(is_close(numbers[0], owned), "owned: {said} and {owned}");
    assert!(
        is_close(numbers[1], in_memory),
        "in RAM: {said} and {in_memory}"
    );
    assert!(is_close(numbers[2], 200_000_016.0), "in use: {said}");
}
