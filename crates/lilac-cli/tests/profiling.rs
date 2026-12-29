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
using Standard.Io
using Standard.Profiling as Profiling

work: function (index: Int) nothing {
    _part: Profiling.Part = Profiling.measure_as($\"part {index}\", \"work\")
    Profiling.count(\"index\", index)
}

main: function () nothing {
    recording: Profiling.Recording = Profiling.start()
    Profiling.begin_frame()
    work(3)
    Profiling.add_part(\"card\", \"shadows\", \"\", Profiling.now(), 5)
    print_line($\"{recording.report()}\")
    recording.save(\"it.profile\") else {
        return
    }
    recording.save_trace(\"it.json\") else {
        return
    }
}
";

/// It uses threads, files and a list, but records nothing.
const RECORDS_NOTHING: &str = "\
using Standard
using Standard.Collections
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
        .filter(|line| line.contains("Profiling") || line.contains("unloaded_libraries"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_program_that_records_nothing_has_no_recorder() {
    assert_eq!(recorder_lines(RECORDS_NOTHING), Vec::<String>::new());
    // The names looked for are the right ones.
    let used = recorder_lines(RECORDS);
    for name in ["Profiling", "unloaded_libraries"] {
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
