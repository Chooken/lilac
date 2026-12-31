//! `Profiling`'s samples of where each thread is, on this computer: a program whose shares
//! are known by design is measured within 2 of 100 (`tests/sampling/known_shares.lilac`), and one
//! whose threads allocate, lock, start others and panic never hangs while it is sampled
//! (`never_hangs.lilac`), however it ends. A thread is stopped for each sample, with whatever
//! lock it holds, so this is where mistakes would show.
//!
//! `never_hangs` takes a few seconds here. After a change of the sampler run it for ten minutes:
//! its argument is the seconds. It notes who allocates and who waits as well, and
//! `tests/noting/planted.lilac` has a leak and a lock in it that have to be named. That a library's code keeps its name after it is unloaded is in
//! `shared_library.rs`.

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Both take seconds; the rest is for a machine busy with other tests.
const TIME_LIMIT: Duration = Duration::from_secs(300);

/// The programs of one mode, in a folder of their own.
struct Built {
    dir: PathBuf,
}

/// How many programs were built. Two tests may build the same one at once, and the first one that is
/// done deletes its folder.
static BUILDS: AtomicUsize = AtomicUsize::new(0);

impl Built {
    /// `None` without a linker.
    fn new(name: &str, args: &[&str]) -> Option<Self> {
        Self::of("tests/sampling", name, args)
    }

    /// The program `name` in `folder`.
    fn of(folder: &str, name: &str, args: &[&str]) -> Option<Self> {
        let Some(sysroot) = support::sysroot() else {
            eprintln!("skipping: no lld");
            return None;
        };
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = std::env::temp_dir().join(format!(
            "lilac-sampling-{name}{}-{}-{}",
            args.concat(),
            std::process::id(),
            BUILDS.fetch_add(1, Ordering::Relaxed)
        ));
        let library = |name: &str| {
            let path = repository.join("lib").join(name);
            format!("--lib={name}={}", path.display())
        };
        std::fs::create_dir_all(&dir).expect("creates the scratch folder");
        let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
        command
            // For the callers on Linux and macOS.
            .args(["build", "-q", "--frame-pointers=on"])
            .args(args)
            .args([library("Standard"), library("Profile")])
            .arg(format!("--build-dir={}", dir.join("build").display()))
            .arg("-o")
            .arg(dir.join(format!("it{}", std::env::consts::EXE_SUFFIX)))
            .arg(repository.join(format!("{folder}/{name}.lilac")))
            .env("LILAC_SYSROOT", sysroot);
        if args.contains(&"--libc") {
            let Some(clang) = support::clang() else {
                eprintln!("skipping: no clang");
                return None;
            };
            command.env("LILAC_LINKER", clang);
        }
        let built = command.output().expect("runs lilac");
        assert!(
            built.status.success(),
            "{name} does not build with {args:?}:\n{}",
            String::from_utf8_lossy(&built.stderr)
        );
        Some(Self { dir })
    }

    fn run(&self, args: &[&str]) -> Output {
        let exe = self.dir.join(format!("it{}", std::env::consts::EXE_SUFFIX));
        Self::run_command(Command::new(exe), args)
    }

    /// `run`, with the first processor alone.
    fn run_on_one_core(&self, args: &[&str]) -> Output {
        let mut command;
        if cfg!(windows) {
            // The empty text is the title of a window, which `/b` has none of.
            command = Command::new("cmd");
            command.args(["/c", "start", "", "/b", "/wait", "/affinity", "1"]);
            command.arg(self.dir.join("it.exe"));
        } else {
            command = Command::new("taskset");
            command.args(["-c", "0"]).arg(self.dir.join("it"));
        }
        Self::run_command(command, args)
    }

    /// Runs it, and fails when it takes too long.
    fn run_command(mut command: Command, args: &[&str]) -> Output {
        let mut program = command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("starts the program");
        let started = Instant::now();
        // What it writes fits a pipe, so it never waits for this one.
        while program.try_wait().expect("asks the system").is_none() {
            if started.elapsed() > TIME_LIMIT {
                program.kill().expect("stops the program");
                let out = program.wait_with_output().expect("reads its output");
                panic!("it hangs, after:\n{}", said(&out));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        program.wait_with_output().expect("reads its output")
    }
}

impl Drop for Built {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// How it ended, a signal by its name, and all that it wrote.
fn said(out: &Output) -> String {
    format!(
        "{}\n{}{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The shares are off by chance too, though seldom: more than the program allows about once in 300
/// runs. So a second try is allowed, which hides no mistake that is there each time.
fn shares_are_right(args: &[&str]) {
    is_right("known_shares", args);
}

fn is_right(program: &str, args: &[&str]) {
    is_right_by(program, args, |built| built.run(&[]));
}

fn is_right_by(program: &str, args: &[&str], run: impl Fn(&Built) -> Output) {
    let Some(built) = Built::new(program, args) else {
        return;
    };
    let first = run(&built);
    if first.status.success() {
        return;
    }
    let second = run(&built);
    assert!(
        second.status.success(),
        "{args:?}:\n{}\nand again:\n{}",
        said(&first),
        said(&second)
    );
}

#[test]
fn known_shares_are_measured_right_in_debug() {
    shares_are_right(&["--mode=debug"]);
}

#[test]
fn known_shares_are_measured_right_in_release() {
    shares_are_right(&["--mode=release"]);
}

/// Whoever looks has the processor that the program worked on until then, each time.
#[test]
fn known_shares_are_measured_right_on_one_core() {
    if cfg!(any(target_os = "linux", windows)) {
        for mode in ["--mode=debug", "--mode=release"] {
            is_right_by("known_shares", &[mode], |built| built.run_on_one_core(&[]));
        }
    }
}

/// A thread that sleeps most of the time is measured as well as one that always works. Not yet on Windows,
/// where every wait ends on one beat, nor on one core, where whoever looks can come too late:
/// `docs/profiling-plan.md` has the numbers.
#[test]
fn short_bursts_are_measured_right() {
    if !cfg!(windows) {
        for mode in ["--mode=debug", "--mode=release"] {
            is_right("bursts", &[mode]);
        }
    }
}

/// `Profile` finds the names again, and gives each function its share: a function that was inlined
/// is still one, and `deep`, which calls itself up to 30 times, has no more than all of it.
fn names_have_their_shares(mode: &str) {
    let Some(program) = Built::new("known_shares", &[mode, "--debug-info=on"]) else {
        return;
    };
    let Some(reader) = Built::of("tests/profile/programs", "functions", &[mode]) else {
        return;
    };
    let profile = program.dir.join("it.profile");
    let mut problems = Vec::new();
    // Chance can be against it once, as in `is_right`.
    for _ in 0..2 {
        let ran = program.run(&["2500", profile.to_str().expect("a plain path")]);
        let read = reader.run(&[profile.to_str().expect("a plain path")]);
        assert!(read.status.success(), "{}", said(&read));
        match wrong_share(&String::from_utf8_lossy(&read.stdout)) {
            None => return,
            Some(problem) => {
                problems.push(format!("{problem}\n{}\n{}", said(&ran), said(&read)));
            }
        }
    }
    panic!("{mode}:\n{}", problems.join("\n"));
}

/// The first function without the share that it has by design.
fn wrong_share(text: &str) -> Option<String> {
    let known = [
        ("one_tenth", 10.0),
        ("two_tenths", 20.0),
        ("three_tenths", 30.0),
        ("four_tenths", 40.0),
        ("work", 100.0),
        ("deep", 100.0),
        ("Worker.run", 100.0),
    ];
    known.iter().find_map(|(name, wanted)| {
        let Some(found) = text.lines().find_map(|line| {
            let mut words = line.split('\t').skip(1);
            let share: f64 = words.next()?.parse().ok()?;
            let margin: f64 = words.next()?.parse().ok()?;
            (words.next()? == *name).then_some((share, margin))
        }) else {
            return Some(format!("no `{name}`"));
        };
        let (share, margin) = found;
        // The margin is for 95 of 100, and there are seven of these.
        let is_near = (share - wanted).abs() <= margin * 1.7 + 0.3;
        let is_right = is_near && margin < 4.0 && share <= 100.000_1;
        (!is_right).then(|| format!("`{name}` has {share} ±{margin}, not {wanted}"))
    })
}

#[test]
fn functions_have_their_names_and_shares_in_debug() {
    names_have_their_shares("--mode=debug");
}

#[test]
fn functions_have_their_names_and_shares_in_release() {
    names_have_their_shares("--mode=release");
}

/// A sample's time has to lie in the part that went on when it was taken. Taken before the thread is
/// stopped, 16 of 100 would lie in the wrong one in Release.
#[test]
fn samples_lie_in_the_right_part() {
    is_right("right_part", &["--mode=debug"]);
    is_right("right_part", &["--mode=release"]);
}

/// Twice as many threads as processors, and a function where a stop costs more: the shares are right,
/// no thread loses more than 2 of 100 of its time, and no stop waits for a processor.
#[test]
fn a_full_computer_is_measured_right_and_goes_on() {
    is_right("full_computer", &["--mode=debug"]);
    is_right("full_computer", &["--mode=release"]);
}

/// Where every processor is busy a new thread waits for its turn, and so would the
/// one that takes the samples.
#[test]
fn samples_begin_at_once_on_a_full_computer() {
    is_right("first_look", &["--mode=debug"]);
}

/// The number before `unit` in the last column of `line` that has one, in milliseconds.
fn milliseconds(line: &str) -> f64 {
    let mut words: Vec<&str> = line.split_whitespace().collect();
    let unit = words.pop().unwrap_or_default();
    let number: f64 = words
        .pop()
        .and_then(|word| word.parse().ok())
        .unwrap_or_else(|| panic!("no time ends `{line}`"));
    match unit {
        "s" => number * 1000.0,
        "ms" => number,
        "µs" => number / 1000.0,
        "ns" => number / 1_000_000.0,
        _ => panic!("no time ends `{line}`"),
    }
}

/// 16 bytes are left of a million allocations: the first line has them, with the function that
/// took them and their type.
fn a_leak_is_named(built: &Built, mode: &str) {
    let file = built.dir.join("leak.profile");
    let out = built.run(&["leak", file.to_str().expect("a plain path")]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{mode}:\n{}", said(&out));
    let rows: Vec<&str> = text.lines().skip(1).collect();
    assert!(
        rows[0].starts_with("sell_tickets (planted.lilac:"),
        "{text}"
    );
    assert!(
        rows[0].contains(" 16 bytes ") && rows[0].contains(" 500,000 "),
        "{text}"
    );
    assert!(rows[0].ends_with(" Ticket"), "{text}");
    assert!(rows[1].starts_with("let_in (planted.lilac:"), "{text}");
    assert!(
        rows[1].contains(" 0 bytes ") && rows[1].contains(" 500,000 "),
        "{text}"
    );
    assert!(rows[1].ends_with(" Visitor"), "{text}");
    assert!(rows[2].is_empty(), "nothing else allocated:\n{text}");
}

/// Six wait while one works with the lock: that one is named first, with nearly all of their time.
fn a_holder_is_named(built: &Built, mode: &str) {
    let file = built.dir.join("lock.profile");
    let out = built.run(&["lock", file.to_str().expect("a plain path")]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{mode}:\n{}", said(&out));
    let mut lines = text.lines();
    let lock = lines.next().unwrap_or_default();
    assert!(
        lock.contains(" for a lock: Mutex[Int], 6 times, "),
        "{text}"
    );
    let holder = lines.next().unwrap_or_default();
    assert!(
        holder.starts_with("  held in count_the_money (planted.lilac:"),
        "{text}"
    );
    assert!(holder.contains(", by the cashier: "), "{text}");
    // Six times the 200 ms that it worked, and what a busy computer adds.
    let total = milliseconds(lock.split(" for ").next().unwrap_or_default());
    assert!(
        milliseconds(holder.split(": ").last().unwrap_or_default()) > 1100.0,
        "{text}"
    );
    assert!(total > 1100.0, "{text}");
    let waiting = text.lines().find(|line| line.starts_with("  waited in "));
    assert!(
        waiting.is_some_and(|line| line.starts_with("  waited in pay (planted.lilac:")),
        "{text}"
    );
}

fn what_was_planted_is_named(mode: &str) {
    let Some(built) = Built::of("tests/noting", "planted", &[mode, "--debug-info=on"]) else {
        return;
    };
    a_leak_is_named(&built, mode);
    a_holder_is_named(&built, mode);
}

#[test]
fn a_planted_leak_and_a_planted_lock_are_named_in_debug() {
    what_was_planted_is_named("--mode=debug");
}

#[test]
fn a_planted_leak_and_a_planted_lock_are_named_in_release() {
    what_was_planted_is_named("--mode=release");
}

/// The C library starts the threads there, and has signals of its own.
#[test]
fn known_shares_are_measured_right_with_the_c_library() {
    if cfg!(target_os = "linux") {
        shares_are_right(&["--mode=release", "--libc"]);
    }
}

/// On Linux the piece of memory that a stack is in may end in somebody else's, which goes.
#[test]
fn what_is_above_a_stack_may_go() {
    for args in [
        &["--mode=debug"][..],
        &["--mode=release"],
        &["--mode=debug", "--frame-pointers=off"],
        &["--mode=release", "--frame-pointers=off"],
    ] {
        let Some(built) = Built::new("gone_above", args) else {
            return;
        };
        let out = built.run(&[]);
        assert!(out.status.success(), "{args:?}:\n{}", said(&out));
    }
}

fn goes_on(mode: &str) {
    let Some(built) = Built::new("never_hangs", &[mode]) else {
        return;
    };
    let out = built.run(&["5"]);
    assert!(out.status.success(), "{mode}:\n{}", said(&out));
    // One of the others may be stopped when the program ends, or the one that ends it.
    for turn in 0..30 {
        let out = built.run(&["0"]);
        assert_eq!(
            out.status.code(),
            Some(7),
            "{mode}, turn {turn}:\n{}",
            said(&out)
        );
    }
}

#[test]
fn a_busy_program_goes_on_while_it_is_sampled_in_debug() {
    goes_on("--mode=debug");
}

#[test]
fn a_busy_program_goes_on_while_it_is_sampled_in_release() {
    goes_on("--mode=release");
}
