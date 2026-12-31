//! `lilac profile`: it builds the program so that it records itself, runs it,
//! says where the time went, and says whether a change did anything. What is
//! said of given numbers is tested in `tests/profile`.

mod support;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// `work` takes as long as `ROUNDS` says, and the program ends by itself.
const PROGRAM: &str = r#"using Standard
using Standard.Io
using Standard.Collections
using Standard.Process as Process
using Standard.Profiling as Profiling

ROUNDS: Int => 1500000

mix: function (last: Int) total: Int {
    total = 0
    loop if last > 0 {
        total = (total * 31 + last) % 1000003
        last -= 1
    }
}

work_hard: function () nothing {
    _part: Profiling.Part = Profiling.measure("Working hard")
    seed: Int = 0
    round: Int = 0
    loop if round < 40 {
        seed += mix(ROUNDS + seed % 7)
        round += 1
    }

    print_line($"worked: {seed > 0}")
}

main: function () nothing {
    Process.arguments().view().for_each((argument) {
        if argument == "fail" {
            work_hard()
            Process.exit(3)
        }
    })

    work_hard()
}
"#;

/// It never ends by itself. Told so, it presses Ctrl+C after a while: for all
/// programs of its terminal on Windows, else for its group of processes.
const ENDLESS: &str = r"using Standard
using Standard.Io
using Standard.Collections
using Standard.Process as Process
using Standard.Profiling as Profiling
using Standard.Threads
using Standard.Os.Linux as Linux
using Standard.Os.MacOs as MacOs

if @builtin.Target.os == .Windows {
    private {
        SetConsoleCtrlHandler: extern function (HandlerRoutine: ref unknown, Add: @bit32) ok: @bit32
        GenerateConsoleCtrlEvent: extern function (dwCtrlEvent: @bit32, dwProcessGroupId: @bit32) ok: @bit32
    }

    press_ctrl_c: function () nothing {
        // Whoever started the tests may have it ignored.
        SetConsoleCtrlHandler(@address_to_ptr(0x0), 0x0)
        GenerateConsoleCtrlEvent(0x0, 0x0)
    }
} else if @builtin.Target.os == .Linux {
    press_ctrl_c: function () nothing {
        Linux.kill(0x0, 0x2)
    }
} else {
    press_ctrl_c: function () nothing {
        MacOs.kill(0x0, 0x2)
    }
}

spin: function () nothing {
    began: Int = Profiling.now()
    sum: Int = began
    loop if Profiling.now() - began < 10000000 {
        // Its own work, and no system's.
        step: Int = 0
        loop if step < 10000 {
            sum = (sum * 31 + step) % 1000003
            step += 1
        }
    }

    if sum == -1 {
        Process.exit(8)
    }
}

main: function () nothing {
    presses: Bool = Process.arguments().get_count() > 0
    rounds: Int = 0

    loop {
        spin()
        rounds += 1

        if presses and rounds == 30 {
            press_ctrl_c()
        }

        // Nobody ended it for a minute.
        if rounds > 6000 {
            Process.exit(9)
        }
    }
}
";

/// Starts what it is told, with Ctrl+C as in a terminal. A program that was started
/// to ignore it, as whoever started these tests may have been, hands that on.
#[cfg(windows)]
const STARTER: &str = r#"using Standard
using Standard.Collections
using Standard.Process as Process
using Standard.Os as Os
using Standard.Os.Windows as Windows

goes_on: export function (kind: @bit32) is_handled: @bit32 {
    is_handled = 0x1
}

main: function () nothing {
    Windows.SetConsoleCtrlHandler(@address_to_ptr(0x0), 0x0)
    Os.hold_interrupts(ref goes_on)
    arguments: List[String] = Process.arguments()
    program: String = arguments.get(0)
    arguments.remove(0)
    command: Process.Command = Process.Command.new(program, arguments)
    result: Process.ProgramResult = command.run() else -> error: Process.CommandError {
        @panic($"{error}")
    }
    Process.exit(result.code)
}
"#;

struct Project {
    dir: PathBuf,
    sysroot: PathBuf,
}

impl Project {
    /// A project in a folder of its own. The first one waits for the tool to be built.
    fn new(name: &str, code: &str) -> Option<Self> {
        static TOOL: OnceLock<()> = OnceLock::new();
        let Some(sysroot) = support::sysroot() else {
            eprintln!("skipping: no lld in LLVM_SYS_181_PREFIX");
            return None;
        };
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("profile-command")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("creates the scratch folder");
        let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
        let manifest = format!(
            "[project]\nname = \"sample\"\n[libraries]\nStandard = '{}'\n\
             [imports]\n\"kernel32.dll\" = [\".\"]\n",
            standard.display()
        );
        std::fs::write(dir.join("lilac.toml"), manifest).expect("writes the manifest");
        let project = Self { dir, sysroot };

        TOOL.get_or_init(|| {
            project.write(PROGRAM);
            let out = project.profile(&["-q"], &[]);
            assert!(out.status.success(), "{}", text(&out));
            let _ = std::fs::remove_dir_all(project.dir.join("build"));
        });
        project.write(code);
        Some(project)
    }

    fn write(&self, code: &str) {
        std::fs::write(self.dir.join("main.lilac"), code).expect("writes the program");
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
        command
            .current_dir(&self.dir)
            .env("LILAC_SYSROOT", &self.sysroot)
            .env(
                "LILAC_CHECKOUT",
                concat!(env!("CARGO_MANIFEST_DIR"), "/../.."),
            )
            .stdin(Stdio::null());
        command
    }

    fn profile(&self, flags: &[&str], arguments: &[&str]) -> Output {
        self.command()
            .arg("profile")
            .args(flags)
            .arg("--")
            .args(arguments)
            .limited()
    }

    /// `lilac profile`, apart from the terminal and the group of these tests, which
    /// Ctrl+C would end too.
    fn profile_apart(&self, args: &[&str]) -> Output {
        let mut command = self.command();
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let folder = self.dir.join("starter");
            std::fs::create_dir_all(&folder).expect("creates its folder");
            let manifest = std::fs::read_to_string(self.dir.join("lilac.toml"));
            std::fs::write(folder.join("lilac.toml"), manifest.expect("a manifest"))
                .expect("writes the manifest");
            std::fs::write(folder.join("main.lilac"), STARTER).expect("writes the program");
            let built = self.command().args(["build", "-q", "starter"]).limited();
            assert!(built.status.success(), "{}", text(&built));
            let starter = folder.join("build/debug/sample.exe");
            let mut starter = Command::new(starter);
            starter
                .arg(command.get_program())
                .current_dir(&self.dir)
                .stdin(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW);
            for (name, value) in command.get_envs() {
                if let Some(value) = value {
                    starter.env(name, value);
                }
            }
            command = starter;
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            // `scripts/test.sh` has its groups in the background, where a shell has
            // Ctrl+C ignored, and so would all that is started here. No shell takes
            // that back, but Perl does.
            let mut perl = Command::new("perl");
            perl.args(["-e", "$SIG{INT} = 'DEFAULT'; exec @ARGV"])
                .arg(command.get_program())
                .current_dir(&self.dir)
                .stdin(Stdio::null())
                .process_group(0);
            for (name, value) in command.get_envs() {
                if let Some(value) = value {
                    perl.env(name, value);
                }
            }
            command = perl;
        }
        // By Perl where that is needed.
        command.arg("profile").args(args).limited()
    }

    fn has_profile(&self) -> bool {
        self.dir.join("build/profile/sample.profile").is_file()
    }
}

/// How long anything here may take at most. Building the tools takes minutes on a full
/// computer; what is still not over after this never would be.
const LIMIT: Duration = Duration::from_secs(600);

/// A program that is ended when the test is over, however that ends.
struct Running {
    child: Child,
    /// What was started, to name it.
    command: String,
    out: Said,
    err: Said,
}

/// What a program has written to one stream until now, and whether that has ended.
#[derive(Clone, Default)]
struct Said(Arc<Mutex<(Vec<u8>, bool)>>);

impl Said {
    /// Reads on a thread of its own: a pipe that nobody empties stops who writes to it.
    fn of(stream: Option<impl Read + Send + 'static>) -> Said {
        let said = Said::default();
        said.0.lock().expect("no reader panics").1 = stream.is_none();
        let Some(mut stream) = stream else {
            return said;
        };
        let read = said.clone();
        std::thread::spawn(move || {
            let mut piece = [0; 4096];
            loop {
                let count = stream.read(&mut piece).unwrap_or(0);
                let mut said = read.0.lock().expect("no reader panics");
                said.0.extend_from_slice(&piece[..count]);
                said.1 = count == 0;
                if count == 0 {
                    break;
                }
            }
        });
        said
    }

    fn bytes(&self) -> Vec<u8> {
        self.0.lock().expect("no reader panics").0.clone()
    }

    fn has_ended(&self) -> bool {
        self.0.lock().expect("no reader panics").1
    }
}

impl Running {
    fn start(command: &mut Command) -> Running {
        let mut child = command.spawn().expect("starts the program");
        Running {
            command: format!("{command:?}"),
            out: Said::of(child.stdout.take()),
            err: Said::of(child.stderr.take()),
            child,
        }
    }

    fn said(&self) -> String {
        let all = [self.out.bytes(), self.err.bytes()].concat();
        String::from_utf8_lossy(&all).replace("\r\n", "\n")
    }

    /// Waits until `is_so`, and fails with what it waited for once that takes too long.
    fn wait_until(&mut self, awaited: &str, is_so: impl Fn(&mut Running) -> bool) {
        let began = Instant::now();
        while !is_so(self) {
            assert!(
                began.elapsed() < LIMIT,
                "waited {} s for {awaited}: {}\nit said:\n{}",
                LIMIT.as_secs(),
                self.command,
                self.said()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn is_running(&mut self) -> bool {
        self.child.try_wait().expect("asks for it").is_none()
    }

    /// Waits until it says `awaited`.
    fn wait_for(&mut self, awaited: &str) {
        self.wait_until(&format!("`{awaited}`"), |program| {
            // Asked before what it said is looked at, or its last words would be missed.
            let is_over = program.out.has_ended();
            let has_said = program.said().contains(awaited);
            assert!(has_said || !is_over, "it ended after\n{}", program.said());
            has_said
        });
    }

    /// All it says, once it and whoever has its pipes have ended.
    fn finish(mut self) -> Output {
        self.wait_until("the end of a program", |program| {
            !program.is_running() && program.out.has_ended() && program.err.has_ended()
        });
        Output {
            status: self.child.wait().expect("it has ended"),
            stdout: self.out.bytes(),
            stderr: self.err.bytes(),
        }
    }

    fn end(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.end();
    }
}

/// `Command::output`, but for at most [`LIMIT`].
trait Limited {
    fn limited(&mut self) -> Output;
}

impl Limited for Command {
    fn limited(&mut self) -> Output {
        self.stdin(Stdio::null());
        Running::start(self.stdout(Stdio::piped()).stderr(Stdio::piped())).finish()
    }
}

fn text(out: &Output) -> String {
    let all = [&out.stdout[..], &out.stderr[..]].concat();
    String::from_utf8_lossy(&all).replace("\r\n", "\n")
}

fn expect_all(text: &str, wanted: &[&str]) {
    for wanted in wanted {
        assert!(text.contains(wanted), "no `{wanted}` in\n{text}");
    }
}

#[test]
fn it_says_where_the_time_went() {
    let Some(project) = Project::new("tells", PROGRAM) else {
        return;
    };
    let out = project.profile(&["-q"], &[]);
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    expect_all(
        &said,
        &[
            "worked: true",
            "sample ran for ",
            ", nearly all of that in one thread",
            "Where the time went in the code of sample",
            "mix",
            "main.lilac",
            "Working hard",
            "owned by the process",
            " page faults",
            "Kept in ",
        ],
    );
    assert!(project.has_profile());

    // How the program ends is told, and that `lilac profile` worked.
    let out = project.profile(&["-q"], &["fail"]);
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    expect_all(&said, &["and ended with code 3", "mix"]);
}

/// What `code` says of itself, from the memory's table on.
fn told_of(name: &str, code: &str) -> Option<String> {
    Some(memory_told(&Project::new(name, code)?))
}

fn memory_told(project: &Project) -> String {
    let out = project.profile(&["-q"], &[]);
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    let at = said.find("\nMemory\n").expect("a table of the memory");
    said[at..].to_owned()
}

/// What a leak is judged by, which the report doesn't say: for each place, when it
/// allocated first, and what is still there of each quarter of the time.
fn ages(project: &Project) -> String {
    let dir = project.dir.join("ages");
    std::fs::create_dir_all(&dir).expect("creates a folder");
    std::fs::write(dir.join("ages.lilac"), AGES).expect("writes the program");
    let libraries = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib");
    let mut command = project.command();
    command.args(["build", "-q", "ages/ages.lilac", "--build-dir=ages/build"]);
    for library in ["Standard", "Profile"] {
        let folder = libraries.join(library);
        command.arg(format!("--lib={library}={}", folder.display()));
    }
    let built = command.limited();
    if !built.status.success() {
        return text(&built);
    }
    let program = format!("ages/build/debug/ages{}", std::env::consts::EXE_SUFFIX);
    let out = Command::new(project.dir.join(program))
        .current_dir(&project.dir)
        .limited();
    text(&out)
}

const AGES: &str = r#"using Standard
using Standard.Io
using Standard.Profiling as Profiling
using Profile

main: function () nothing {
    profile: SavedProfile = SavedProfile.load("build/profile/sample.profile") else -> error: ProfileError {
        @panic($"{error}")
    }

    print_line($"looked at after {profile.allocations.at / 1000000} ms")

    profile.allocations.sites.view().for_each((site) {
        print($"first {site.first / 1000000} ms, {site.noted} noted, still there of each quarter:")
        site.in_use_by_age.view().for_each((bytes) => print($" {bytes / 1024}"))
        print_line(" KiB")
    })
}
"#;

/// It keeps something of all that it does, for three seconds or longer. A full computer
/// can have it stand still for two and more, again and again, so that nothing is left
/// of a quarter of its time, and then it doesn't grow all the time. So it goes on until
/// it did. Before that it does nothing for a while, as a program that loads something
/// does.
#[test]
fn a_leak_is_told_with_who_took_it() {
    let code = r#"using Standard
using Standard.Collections
using Standard.Io
using Standard.Profiling as Profiling
using Standard.Threads

answers: List[String] = List[String].new()

remember: function (answer: readonly String) nothing {
    answers.add(answer)
}

forget: function (answer: readonly String) nothing {
    copy: String = answer
    print(if copy.is_empty() then "!" else "")
}

/// Whether each quarter of the time but the first has a sixth of the steps.
is_steady: function (steps: readonly List[Int]) is_steady: Bool {
    counts: Array[Int, 4] = Array[Int, 4].filled(0)
    quarter: Int = steps.read(steps.get_count() - 1) / 4 + 1
    steps.view().for_each((step) {
        counts.get(step / quarter) += 1
    })
    least: Int = counts.read(1).min(counts.read(2)).min(counts.read(3))
    is_steady = least >= steps.get_count() / 6
}

main: function () nothing {
    answer: String = String.repeat("so it is. ", 20000)
    question: Int = 0
    began: Int = Profiling.now()
    steps: List[Int] = List[Int].new()
    sleep(700)
    loop if question < 250 or question < 3000 and not is_steady(steps) {
        remember(answer)
        forget(answer)
        sleep(12)
        question += 1
        steps.add(Profiling.now() - began)
    }
}
"#;
    let Some(project) = Project::new("leak", code) else {
        return;
    };
    let said = memory_told(&project);
    assert!(
        said.contains("looks like a leak"),
        "{said}\n{}",
        ages(&project)
    );
    expect_all(
        &said,
        &[
            "Who took memory, by one allocation in 512.0 KiB",
            "remember (main.lilac:10)",
            "forget (main.lilac:14)",
            "This looks like a leak: ",
            "that `remember` (main.lilac:10) took are still there",
        ],
    );
    assert_eq!(said.matches("looks like a leak").count(), 1, "{said}");
    assert!(!said.contains("waited"), "{said}");
}

/// Six threads want one lock, and each has it for some milliseconds at once.
#[test]
fn a_lock_is_told_with_who_had_it() {
    let code = r#"using Standard
using Standard.Io
using Standard.Sync as Sync
using Standard.Threads

till: Sync.Mutex[Int] = Sync.Mutex[Int].new(0)

Clerk: structure {
    number: Int

    run: function (self) nothing {
        times: Int = 0
        loop if times < 10 {
            count_money()
            times += 1
        }
    }
}

count_money: function () nothing {
    money: Sync.MutexGuard[Int] = till.lock()
    sleep(5)
    money.value() += 1
}

main: function () nothing {
    clerks: ThreadGroup[Clerk] = ThreadGroup[Clerk].new()
    number: Int = 0
    loop if number < 6 {
        clerks.start(Clerk { number = number })
        number += 1
    }
    clerks.join()
    print_line($"{till.lock().value()}")
}
"#;
    let Some(said) = told_of("lock", code) else {
        return;
    };
    expect_all(
        &said,
        &[
            "What the threads waited for, all together",
            " for a lock: Mutex[Int], ",
            "    held in count_money (main.lilac:",
            "    waited in count_money (main.lilac:",
            "The threads waited ",
            "`count_money` (main.lilac:",
        ],
    );
    assert!(!said.contains("Who took memory"), "{said}");
}

/// Three threads work, and as many only wait.
#[test]
fn it_says_how_many_threads_did_the_work() {
    let code = ENDLESS.replace(
        "main: function () nothing {",
        r"Worker: structure {
    is_busy: Bool

    run: function (self) nothing {
        rounds: Int = 0
        loop if rounds < 30 {
            if self.is_busy { spin() } else { sleep(10) }
            rounds += 1
        }
    }
}

main: function () nothing {
    group: ThreadGroup[Worker] = ThreadGroup[Worker].new()
    number: Int = 0
    loop if number < 6 {
        group.start(Worker { is_busy = number % 2 == 0 })
        number += 1
    }
    group.join()
    Process.exit(0)
",
    );
    let Some(project) = Project::new("threads", &code) else {
        return;
    };
    let out = project.profile(&["-q"], &[]);
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    expect_all(
        &said,
        &[", nearly all of that in 3 threads, ", " cores on average"],
    );
}

/// Threads that sleep, that have nothing to do, or that wait for one another as
/// they should lose nothing, and a few small allocations are none of anybody's business.
#[test]
fn a_healthy_program_is_told_nothing_of_it() {
    let code = r#"using Standard
using Standard.Collections
using Standard.Io
using Standard.Sync as Sync
using Standard.Threads

Baker: structure {
    orders: Sync.Receiver[Int]

    run: function (self) nothing {
        loop if self.orders.receive() -> order: Int {
            sleep(1)
            print_line($"bread {order}")
        }
    }
}

main: function () nothing {
    pool: ThreadPool = ThreadPool.with_count(3)
    orders: Sync.Sender[Int], to_bake: Sync.Receiver[Int] = Sync.Channel[Int].new()
    baker: Thread[Baker] = .start(Baker { orders = @move(to_bake) })
    order: Int = 0
    loop if order < 20 {
        sleep(10)
        expect_order: Bool = orders.send(order)
        pool.start(() { sleep(1) })
        if not expect_order {
            print_line("closed")
        }
        order += 1
    }
    orders.close()
    _baker: Baker = baker.join()
}
"#;
    let Some(said) = told_of("healthy", code) else {
        return;
    };
    // On a busy computer Linux says how long the threads waited for a core, which is not the program's doing.
    for unwanted in [
        "What the threads waited for",
        "for a lock",
        "Who took memory",
        "leak",
    ] {
        assert!(!said.contains(unwanted), "`{unwanted}` in\n{said}");
    }
}

/// The recorder has threads of its own from the beginning on, and samples may be
/// asked for in `main`. Neither uses a global of the program's, so it may still
/// set one before it starts a thread.
#[test]
fn threads_of_the_recorder_are_none_of_the_programs() {
    let code = r#"using Standard
using Standard.Io
using Standard.Process as Process
using Standard.Profiling as Profiling
using Standard.Threads

rounds: Int = 0

Worker: structure {
    sum: Int

    run: function (self) nothing {
        self.sum = rounds
    }
}

main: function () nothing {
    options: Profiling.RecordingOptions = Profiling.RecordingOptions.DEFAULT
    options.samples_per_second = 100

    if Process.arguments().get_count() > 5 {
        recording: Profiling.Recording = Profiling.start_with(options)
        print_line($"{recording.report()}")
    }

    rounds = 7
    thread: Thread[Worker] = .start(Worker { sum = 0 })
    print_line($"sum {thread.join().sum}")
}
"#;
    let Some(project) = Project::new("globals", code) else {
        return;
    };
    let out = project.profile(&["-q"], &[]);
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    expect_all(&said, &["sum 7", "sample ran for "]);
}

/// A program that is built as ever has nothing of all that.
#[test]
fn an_ordinary_program_records_nothing() {
    let Some(project) = Project::new("ordinary", PROGRAM) else {
        return;
    };
    let out = project
        .command()
        .args(["build", "-q", "--release"])
        .limited();
    assert!(out.status.success(), "{}", text(&out));
    let program = project
        .dir
        .join("build/release")
        .join(format!("sample{}", std::env::consts::EXE_SUFFIX));
    let place = project.dir.join("recorded");
    let out = Command::new(&program)
        .env("LILAC_PROFILE", &place)
        .limited();
    assert!(out.status.success(), "{}", text(&out));
    assert!(!place.exists());
    let code = std::fs::read(&program).expect("reads the program");
    assert!(!code.windows(13).any(|part| part == b"LILAC_PROFILE"));
}

#[test]
fn it_says_whether_a_change_did_anything() {
    let Some(project) = Project::new("compares", PROGRAM) else {
        return;
    };
    let out = project.profile(&["-q", "--compare"], &[]);
    assert_eq!(out.status.code(), Some(1));
    expect_all(&text(&out), &["to compare with: run `lilac profile` first"]);

    let before = project.profile(&["-q"], &[]);
    assert!(before.status.success(), "{}", text(&before));
    project.write(&PROGRAM.replace("=> 1500000", "=> 4500000"));
    let out = project.profile(&["-q", "--compare", "--runs=6"], &[]);
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    expect_all(
        &said,
        &[
            "sample, by 6 runs of each version",
            "mix",
            "  memory taken  ",
        ],
    );
    let work = said
        .lines()
        .find(|line| line.contains("work of all threads"))
        .expect("a line about the work");
    assert!(work.contains("more, by "), "{said}");

    // What the programs print is no part of it.
    assert!(!said.contains("worked: true"), "{said}");
}

#[test]
fn it_ends_an_endless_program_in_time() {
    let Some(project) = Project::new("window", ENDLESS) else {
        return;
    };
    let out = project.profile(&["-q", "--after=0.2", "--seconds=0.5"], &[]);
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    assert!(!said.contains("ended with code"), "{said}");
    expect_all(&said, &["sample ran for ", "Kept in "]);
    assert!(project.has_profile());
}

#[test]
fn ctrl_c_ends_the_program_and_keeps_its_profile() {
    let Some(project) = Project::new("interrupted", ENDLESS) else {
        return;
    };
    let out = project.profile_apart(&["-q", "--", "press"]);
    let said = text(&out);
    assert!(out.status.success(), "{:?}\n{said}", out.status);
    assert!(!said.contains("ended with code"), "{said}");
    expect_all(&said, &["sample ran for ", "Kept in "]);
    assert!(project.has_profile());
}

/// The first program presses Ctrl+C and ends, so there is none to end then: the
/// next one isn't started. It would run for a minute.
#[test]
fn ctrl_c_between_two_programs_starts_no_other() {
    let code = ENDLESS.replace(
        "    rounds: Int = 0\n",
        r#"    rounds: Int = 0

    if not exists("pressed") {
        if presses {
            create_folder("pressed") else {
                Process.exit(7)
            }
            press_ctrl_c()
        }

        Process.exit(0)
    }

    create_folder("another") else {
        Process.exit(7)
    }
"#,
    );
    let Some(project) = Project::new("between", &code) else {
        return;
    };
    let out = project.profile(&["-q"], &[]);
    assert!(out.status.success(), "{}", text(&out));
    let out = project.profile_apart(&["-q", "--compare", "--", "press"]);
    let said = text(&out);
    assert!(project.dir.join("pressed").is_dir(), "{said}");
    assert!(!out.status.success(), "{said}");
    assert!(!project.dir.join("another").exists(), "{said}");
    // It ends right after it pressed, and may do so before it is known to have begun.
    expect_all(&said, &["error: Ctrl+C came "]);
}

/// The program prints, and ends by itself: here is no terminal, so what is shown
/// live comes line after line.
#[test]
fn it_shows_what_the_program_does_meanwhile() {
    let code = ENDLESS.replace(
        "    rounds: Int = 0\n",
        "    rounds: Int = 0\n    print_line($\"it printed this\")\n",
    );
    let Some(project) = Project::new("live", &code) else {
        return;
    };
    let out = project.profile(&["-q", "--live", "--seconds=2"], &[]);
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    let (live, after) = said.split_once("it printed this").expect("its output");
    expect_all(
        live,
        &[
            "sample has run for ",
            "your functions",
            "spin",
            "all functions",
            "Int.@",
            "Ctrl+C ends it",
        ],
    );
    expect_all(after, &["sample ran for ", "spin", "Kept in "]);
    assert!(project.has_profile());
    assert!(project.dir.join("build/profile/sample.txt").is_file());
}

/// What `lilac profile` built, started by hand, lets itself be watched. It is
/// named by its number and by its name, watched twice, and ended from outside.
#[test]
fn a_program_that_runs_already_is_shown() {
    let Some(project) = Project::new("watched", ENDLESS) else {
        return;
    };
    let manifest = std::fs::read_to_string(project.dir.join("lilac.toml")).expect("a manifest");
    // Other tests may run a `sample`.
    let manifest = manifest.replace("\"sample\"", "\"spinner\"");
    std::fs::write(project.dir.join("lilac.toml"), manifest).expect("writes the manifest");
    let out = project.profile(&["-q", "--seconds=0.2"], &[]);
    assert!(out.status.success(), "{}", text(&out));

    let program = format!(
        "build/release/spinner-profile{}",
        std::env::consts::EXE_SUFFIX
    );
    let mut program = Running::start(Command::new(project.dir.join(program)).stdout(Stdio::null()));
    // It lets itself be watched right at its beginning, but on a full computer
    // that can be a while away.
    let began = Instant::now();
    let look = format!("--live={}", program.child.id());
    loop {
        let out = project
            .command()
            .args(["profile", &look, "--seconds=0.1"])
            .limited();
        if out.status.success() {
            break;
        }
        assert!(began.elapsed().as_secs() < 40, "{}", text(&out));
        std::thread::sleep(Duration::from_millis(50));
    }

    for name in [program.child.id().to_string(), "spinner".to_owned()] {
        let watch = format!("--live={name}");
        let out = project
            .command()
            .args(["profile", &watch, "--seconds=1.5"])
            .limited();
        let said = text(&out);
        assert!(out.status.success(), "{name}: {said}");
        let (live, after) = said.split_once("spinner ran for").expect("a report");
        expect_all(live, &["spinner has run for ", "spin", "Ctrl+C stops"]);
        expect_all(after, &["spin", "Kept in "]);
        assert!(program.is_running(), "{said}");
    }

    // It is gone in the middle of whatever it says, once something is shown.
    let mut watcher = Running::start(
        project
            .command()
            .args(["profile", &look])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    );
    watcher.wait_for("spinner has run for ");

    // Somebody else in the same folder is sent away, and leaves the first one's file alone.
    let out = project.command().args(["profile", &look]).limited();
    let said = text(&out);
    assert_eq!(out.status.code(), Some(1), "{said}");
    expect_all(
        &said,
        &["can't be watched: somebody else watches it already"],
    );
    program.end();
    let out = watcher.finish();
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    expect_all(&said, &["spinner ran for", "spin", "Kept in "]);

    let out = project.command().args(["profile", &look]).limited();
    let said = text(&out);
    assert_eq!(out.status.code(), Some(1), "{said}");
    expect_all(&said, &["no program called", "lets others watch it"]);
}

/// It has recorded 58 MiB when somebody comes, who stops at once.
const LONG_AGO: &str = r#"using Standard
using Standard.Io
using Standard.Profiling as Profiling
using Standard.Threads as Threads

main: function () nothing {
    _live: Profiling.LiveAccess = Profiling.allow_live()
    _recording: Profiling.Recording = Profiling.start()
    count: Int = 0
    loop if count < 1900000 {
        _part: Profiling.Part = Profiling.measure("small")
        count += 1
    }

    print_line("ready")
    Threads.sleep(600000)
}
"#;

/// Whoever stops early has what was recorded before all the same, or is told that
/// some of it is missing: on a full computer it can take too long to read.
#[test]
fn what_was_recorded_before_somebody_came_is_read_to_the_end() {
    let Some(project) = Project::new("before", LONG_AGO) else {
        return;
    };
    let out = project
        .command()
        .args(["build", "-q", "--mode=release", "-o", "before.exe"])
        .limited();
    assert!(out.status.success(), "{}", text(&out));

    let mut program =
        Running::start(Command::new(project.dir.join("before.exe")).stdout(Stdio::piped()));
    program.wait_for("ready");
    let look = format!("--live={}", program.child.id());
    let out = project
        .command()
        .args(["profile", &look, "--seconds=0.001"])
        .limited();
    program.end();

    let said = text(&out);
    assert!(out.status.success(), "{said}");
    let has_all = said.contains("1,900,000");
    assert!(has_all || said.contains("more than was read"), "{said}");
}

/// It sleeps, and says how long it did not, by the clock.
const SLEEPY: &str = r#"using Standard
using Standard.Io
using Standard.Profiling as Profiling
using Standard.Threads as Threads

main: function () nothing {
    awake: Int = 0
    value: Float = 1.5
    round: Int = 0
    loop if round < 20 {
        Threads.sleep(100)
        began: Int = Profiling.now()
        loop if Profiling.now() - began < 1000000 {
            value = value * 0.9999999 + 0.5
        }

        awake += Profiling.now() - began
        round += 1
    }

    print_line($"awake for {awake} ns, {value > 0.0}")
}
"#;

/// The profiler works about as long as this program does, and that is not what
/// anyone asked for. On a full computer the program was awake for longer than it
/// worked, so the most that may stand there only grows.
#[test]
fn the_profilers_own_work_is_not_the_programs() {
    let Some(project) = Project::new("sleepy", SLEEPY) else {
        return;
    };
    let out = project.profile(&["-q"], &[]);
    let said = text(&out);
    assert!(out.status.success(), "{said}");
    let awake: f64 = between(&said, "awake for ", " ns").parse().expect("a time");
    let worked = between(&said, "It worked for ", " ms");
    let worked: f64 = worked.parse().expect("less than a second");
    assert!(
        worked * 1e6 < awake * 1.4,
        "{worked} ms of {awake} ns: {said}"
    );
}

fn between<'a>(said: &'a str, before: &str, after: &str) -> &'a str {
    let (_, rest) = said.split_once(before).expect(before);
    rest.split_once(after).expect(after).0
}

/// What each system needs for it is only compiled in such a build. One for another
/// machine is linked, and then refused.
#[test]
fn what_other_systems_need_links() {
    let Some(project) = Project::new("systems", ENDLESS) else {
        return;
    };
    for target in [
        "x86_64-pc-windows-msvc",
        "x86_64-unknown-linux",
        "aarch64-unknown-linux",
        "aarch64-apple-darwin",
    ] {
        let target = format!("--target={target}");
        let out = project.profile(&["-q", "--seconds=0.2", &target], &[]);
        let said = text(&out);
        let is_refused = said.contains("runs programs for this machine");
        assert!(out.status.success() || is_refused, "{target}:\n{said}");
    }
}

#[test]
fn a_program_without_standard_says_why_there_is_nothing() {
    let Some(project) = Project::new("tiny", "start: function () nothing {}\n") else {
        return;
    };
    let runtime = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/libs/TinyRuntime");
    let manifest = format!(
        "[project]\nname = \"sample\"\n[libraries]\nTinyRuntime = '{}'\n",
        runtime.display()
    );
    std::fs::write(project.dir.join("lilac.toml"), manifest).expect("writes the manifest");
    let out = project.profile(&["-q"], &[]);
    let said = text(&out);
    assert_eq!(out.status.code(), Some(1), "{said}");
    expect_all(&said, &["left no profile", "whose runtime is `Standard`"]);
}

/// For a program that starts it itself: it has one line to read, whatever the
/// build says, and the program there leaves a profile where it is told to.
#[test]
fn it_builds_for_somebody_else_to_run() {
    let Some(project) = Project::new("built", PROGRAM) else {
        return;
    };
    let out = project.profile(&["--build-only"], &[]);
    assert!(out.status.success(), "{}", text(&out));
    let printed = String::from_utf8(out.stdout).expect("a path");
    let program = PathBuf::from(printed.trim_end());
    assert_eq!(printed.lines().count(), 1, "{printed}");
    assert!(program.is_absolute(), "{printed}");
    let progress = String::from_utf8_lossy(&out.stderr);
    assert!(progress.contains("Finished"), "{progress}");
    assert!(!project.dir.join("build/profile").exists(), "it ran");

    let kept = project.dir.join("kept");
    let out = Command::new(&program).env("LILAC_PROFILE", &kept).limited();
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("worked: true"), "{}", text(&out));
    assert!(kept.join("program.profile").is_file());

    // A mistake is said where it always is.
    project.write("main: function () nothing { no_such_thing() }\n");
    let out = project.profile(&["--build-only"], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out));
    assert!(out.stdout.is_empty(), "{}", text(&out));
    assert!(text(&out).contains("no_such_thing"), "{}", text(&out));
}

#[test]
fn what_it_cannot_take_is_said_at_once() {
    for flags in [
        &["--runs=2.5"][..],
        &["--seconds=never"],
        &["--live="],
        &["--live=game", "--compare"],
        &["-o", "x"],
        &["--emit=object"],
        &["--build-only", "--compare"],
        &["--build-only", "--live"],
        &["--build-only", "--", "fail"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .arg("profile")
            .args(flags)
            .limited();
        assert_eq!(out.status.code(), Some(2), "{flags:?}: {}", text(&out));
    }
}
