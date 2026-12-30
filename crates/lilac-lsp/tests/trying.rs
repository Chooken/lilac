//! `lilac/try`: functions run without a build.

use std::path::{Path, PathBuf};

use lilac_driver::Target;
use lilac_interpret::{End, Host, Interpreter, Limits};
use lilac_lsp::manifest;
use lilac_lsp::trying::{TryJob, Wanted};
use lsp_types::Position;
use serde_json::{json, Value};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// What `libraries/Lilac` gives with each question.
fn wanted(path: PathBuf, position: Position, inputs: &[&str]) -> Wanted {
    let library = repository().join("libraries/Lilac");
    let read = |name: &str| std::fs::read_to_string(library.join(name)).expect("reads");
    let answers: Value = serde_json::from_str(&read("answers.json")).expect("JSON");
    let params = json!({
        "position": position,
        "inputs": inputs,
        "reporter": read("reporter.txt"),
        "answers": answers["answers"],
        "guarded": answers["guarded"],
    });
    Wanted::from_json(path, &params).expect("the parameters")
}

/// This computer's system, then the others that `Standard` is for.
fn systems() -> Vec<Target> {
    let others = [
        "x86_64-pc-windows-msvc",
        "x86_64-unknown-linux-gnu",
        "aarch64-apple-darwin",
    ];
    let host = Target::host();
    let others = others.map(|system| Target::parse(system).expect("a target"));
    let others = others.into_iter().filter(|other| other.os != host.os);
    std::iter::once(host).chain(others).collect()
}

/// Tries the function `name` of `code`, a file of a project. The answer is the same on every system.
fn try_in(test: &str, code: &str, name: &str, inputs: &[&str]) -> Value {
    let mut answers = answers_in(test, code, name, inputs).into_iter();
    let (_, answer) = answers.next().expect("this computer's");
    for (system, other) in answers {
        if answer["end"] == "tooLong" {
            // Where that was differs with what goes before.
            assert_eq!(other["end"], "tooLong", "{system}");
            continue;
        }
        // Each says in its own words what it is that isn't known.
        let without_reason = |answer: &Value| {
            let mut answer = answer.clone();
            if answer["end"] == "notKnown" {
                answer["message"] = Value::Null;
            }
            answer
        };
        assert_eq!(without_reason(&other), without_reason(&answer), "{system}");
    }
    answer
}

/// What a try gives on each system, this computer's first.
fn answers_in(test: &str, code: &str, name: &str, inputs: &[&str]) -> Vec<(String, Value)> {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("try-{test}"));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("creates");
    let standard = repository()
        .join("lib/Standard")
        .display()
        .to_string()
        .replace('\\', "/");
    let manifest = format!("[libraries]\nStandard = \"{standard}\"\n");
    std::fs::write(folder.join("lilac.toml"), manifest).expect("writes");
    let path = folder.join("tried.lilac");
    std::fs::write(&path, code).expect("writes");

    let offset = code
        .find(&format!("{name}: function"))
        .expect("the function");
    let before = &code[..offset];
    let line = before.matches('\n').count();
    let character = offset - before.rfind('\n').map_or(0, |end| end + 1);
    let position = Position::new(
        line.try_into().expect("small"),
        character.try_into().expect("small"),
    );
    let systems = systems();
    let answers = systems.iter().map(|system| {
        let job = TryJob {
            overlay: lilac_span::hash::HashMap::default(),
            settings: settings(&folder),
            target: *system,
            root: folder.clone(),
            cancel: std::sync::Arc::default(),
            wanted: wanted(path.clone(), position, inputs),
        };
        let run = move || {
            job.run(&mut lilac_module::ParsedFiles::default())
                .expect("an answer")
        };
        std::thread::Builder::new()
            .stack_size(lilac_driver::COMPILE_STACK_BYTES)
            .spawn(run)
            .expect("a thread")
    });
    let answers: Vec<_> = answers.collect();
    let answers = answers
        .into_iter()
        .map(|answer| answer.join().expect("no panic"));
    systems.iter().map(Target::to_triple).zip(answers).collect()
}

/// What it gives, when it returned.
fn given(test: &str, code: &str, inputs: &[&str]) -> Value {
    let answer = try_in(test, &format!("using Standard\n\n{code}"), "f", inputs);
    assert_eq!(answer["end"], "returned", "{answer:#}");
    answer["gives"][0]["made"].clone()
}

/// What is said of the line that has `text`.
fn noted<'a>(answer: &'a Value, code: &str, text: &str) -> &'a Value {
    let line = code
        .lines()
        .position(|line| line.contains(text))
        .expect("the line");
    let notes = answer["notes"].as_array().expect("notes");
    let is_there = |note: &&Value| note["position"]["line"] == line;
    notes.iter().find(is_there).unwrap_or(&Value::Null)
}

const LAMP: &str = "\
using Standard

light_of: function (oil: Float32) light: Float32 {
    light = 1.0
    if oil < 4.0 {
        light = oil / 4.0
    } else if oil > 9.0 {
        light += 0.5
    }
}
";

#[test]
fn a_function_says_what_its_parts_made() {
    let answer = try_in("lamp", LAMP, "light_of", &["1.0"]);
    assert_eq!(answer["end"], "returned");
    assert_eq!(answer["gives"][0]["name"], "light");
    assert_eq!(answer["gives"][0]["type"], "Float32");
    assert_eq!(answer["gives"][0]["made"], "0.25");
    assert_eq!(noted(&answer, LAMP, "light = 1.0")["made"], "1");
    assert_eq!(noted(&answer, LAMP, "light = 1.0")["rounds"], 1);
    // The way it took, and the one it didn't.
    assert_eq!(noted(&answer, LAMP, "oil / 4.0")["made"], "0.25");
    assert_eq!(
        noted(&answer, LAMP, "oil / 4.0")["type"],
        "Standard.Float32"
    );
    assert_eq!(*noted(&answer, LAMP, "+= 0.5"), Value::Null);

    let answer = try_in("lamp", LAMP, "light_of", &["10.0"]);
    assert_eq!(answer["gives"][0]["made"], "1.5");
    assert_eq!(noted(&answer, LAMP, "+= 0.5")["rounds"], 1);
}

#[test]
fn loops_go_around_and_end() {
    let code = "\
using Standard
using Standard.Collections

f: function (count: Int) sum: Int {
    sum = 0
    row: Int = 0
    loop if row < count {
        row += 1
        if row == 2 {
            continue
        }
        sum += row
    }
}

endless: function () sum: Int {
    sum = 0
    loop {
        sum = sum.wrapping_add(1)
    }
}

deep: function (n: Int) Int => deep(n + 1) + 1

hungry: function () nothing {
    lamps: List[Int] = List[Int].new()
    lamps.reserve(100000000)
}
";
    let answer = try_in("loops", code, "f", &["4"]);
    assert_eq!(answer["gives"][0]["made"], "8");
    assert_eq!(noted(&answer, code, "row += 1")["rounds"], 4);
    assert_eq!(noted(&answer, code, "sum += row")["rounds"], 3);

    let answer = try_in("loops", code, "endless", &[]);
    assert_eq!(answer["end"], "tooLong", "{answer:#}");
    assert_eq!(answer["stoppedAt"]["line"], 18, "{answer:#}");
    assert_eq!(try_in("loops", code, "deep", &["1"])["end"], "tooDeep");
    let answer = try_in("loops", code, "hungry", &[]);
    assert_eq!(answer["end"], "tooMuchMemory", "{answer:#}");
}

#[test]
fn values_of_every_kind_are_said() {
    let made = |code: &str, inputs: &[&str]| given("kinds", code, inputs);
    assert_eq!(
        made("f: function (a: Int) String => $\"{a} lamps\"\n", &["4"]),
        "4 lamps"
    );
    assert_eq!(
        made(
            "f: function (a: Int) Bool => a > 2 and not (a == 4)\n",
            &["4"]
        ),
        "false"
    );
    assert_eq!(made("f: function (a: Int) Int => a / 3\n", &["-7"]), "-2");
    assert_eq!(
        made(
            "f: function (x: Float) Float => Float.sin(x) + x.max(2.0)\n",
            &["0.0"]
        ),
        "2"
    );

    let names =
        "using Standard.Collections\n\nf: function (names: List[String]) longest: List[String] {
    longest = List[String].new()
    longest.add(names.read(0))
    counts: Map[String, Int] = Map[String, Int].new()
    counts.add(\"a\", 3)
    longest.add($\"{counts.contains(\"a\")}\")
}\n";
    let inputs = ["List[String] { \"oil\", \"wick\" }"];
    assert_eq!(made(names, &inputs), "[oil, true]");

    let shapes = "Mood: either {\n    Calm\n    Loud: Int\n}\n
Lamp: structure {\n    oil: Int\n    mood: Mood\n    lit: Optional[Bool]\n}\n
f: function (lamp: readonly Lamp) lit: Lamp {\n    lit = lamp\n    lit.mood = .Loud(3)\n}\n";
    let inputs = ["Lamp { oil = 2, mood = .Calm, lit = .None }"];
    assert_eq!(
        made(shapes, &inputs),
        "{ oil = 2, mood = Loud(3), lit = None }"
    );
}

#[test]
fn methods_and_functions_that_fail_are_tried() {
    let code = "\
using Standard

Job: structure {
    from: Int
    to: Int

    run: function (self) sum: Int {
        sum = 0
        at: Int = self.from
        loop if at < self.to {
            sum += at
            at += 1
        }
        self.from = at
    }

    of: function (count: Int) Job => Job { from = 0, to = count }
}

half: function (value: Int) half: Int else why: String {
    if value % 2 != 0 {
        why = $\"{value} is odd\"
        fail
    }
    half = value / 2
}

broken: function (value: Int) Int => if value > 3 then @panic(\"too many\") else value

each: function (count: Int, work: function (Int) Int) sum: Int {
    sum = work(count) + work(1)
}

quiet: function () nothing else nothing {
    fail
}
";
    let answer = try_in("methods", code, "run", &["Job { from = 3, to = 5 }"]);
    assert_eq!(answer["gives"][0]["made"], "7", "{answer:#}");
    let answer = try_in("methods", code, "of", &["5"]);
    assert_eq!(
        answer["gives"][0]["made"], "{ from = 0, to = 5 }",
        "{answer:#}"
    );

    let answer = try_in("methods", code, "half", &["8"]);
    assert_eq!(
        (&answer["hasFailed"], &answer["gives"][0]["made"]),
        (&json!(false), &json!("4"))
    );
    let answer = try_in("methods", code, "half", &["7"]);
    assert_eq!(answer["hasFailed"], true, "{answer:#}");
    assert_eq!(answer["gives"][0]["made"], Value::Null);
    assert_eq!(answer["gives"][1]["made"], "7 is odd");
    assert_eq!(answer["gives"][1]["isFailure"], true);
    assert_eq!(try_in("methods", code, "quiet", &[])["hasFailed"], true);

    let answer = try_in("methods", code, "broken", &["4"]);
    assert_eq!(answer["end"], "panicked", "{answer:#}");
    assert!(
        answer["message"]
            .as_str()
            .is_some_and(|text| text.contains("too many")),
        "{answer:#}"
    );
    let answer = try_in("methods", code, "each", &["4", "(n) => n * 10"]);
    assert_eq!(answer["gives"][0]["made"], "50", "{answer:#}");
}

#[test]
fn what_is_outside_is_not_known() {
    let code = "\
using Standard
using Standard.Io
using Standard.Os as Os

f: function (a: Int) b: Int {
    b = 1
    now: Int = (Os.monotonic_nanos() as Uint64).to_int_wrapping()
    later: Int = now + a
    b = 2
    print_line($\"{a} lamps\")
    if later > 4 {
        b = 3
    }
    b = 4
}

read: function (path: String) length: Int {
    length = 0
    if read_file(path) -> text: String {
        length = text.get_count()
    }
}

overwrite: function (path: String) nothing {
    write_file(path, \"gone\") else {
        return
    }
}
";
    let answer = try_in("outside", code, "f", &["5"]);
    assert_eq!(answer["end"], "notKnown", "{answer:#}");
    assert_eq!(answer["stoppedAt"]["line"], 10, "{answer:#}");
    assert_eq!(noted(&answer, code, "now: Int")["made"], Value::Null);
    assert_eq!(noted(&answer, code, "now: Int")["rounds"], 1);
    assert_eq!(noted(&answer, code, "later: Int")["made"], Value::Null);
    assert_eq!(noted(&answer, code, "b = 2")["made"], "2");
    assert_eq!(answer["written"], "5 lamps\n");
    assert_eq!(answer["gives"][0]["made"], Value::Null);

    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join("try-outside.txt");
    std::fs::write(&file, "kept").expect("writes");
    let path = format!("\"{}\"", file.display().to_string().replace('\\', "/"));
    let answer = try_in("outside", code, "read", &[&path]);
    assert_eq!(answer["end"], "notKnown", "{answer:#}");
    let answer = try_in("outside", code, "overwrite", &[&path]);
    assert_eq!(answer["end"], "notKnown", "{answer:#}");
    assert_eq!(std::fs::read_to_string(&file).expect("reads"), "kept");
}

/// Whatever only the system knows, however `Standard` comes by it there: a function of the system, one of the
/// processor's instructions, or what the program was started with.
#[test]
fn nothing_that_only_the_system_knows_is_made_up() {
    let given = [
        "Process.arguments().get_count()",
        "Process.program_name()",
        "if Process.environment_variable(\"PATH\") -> path: String then path else \"none\"",
        "if current_folder() -> path: String then path else \"none\"",
        "exists(\"lilac.toml\")",
        "if Terminal.size() -> size: Terminal.TerminalSize then size.columns else 0",
        "if Os.process_memory() -> _: Os.ProcessMemory then 1 else 0",
        "Threads.available_parallelism()",
        "Random.Random.new().next()",
        "Os.processor_ticks() as Uint64",
        "Os.wall_clock_nanos() as Uint64",
        "Os.monotonic_nanos() as Uint64",
    ];
    let types = [
        "Int", "String", "String", "String", "Bool", "Int", "Int", "Int", "Uint64", "Uint64",
        "Uint64", "Uint64",
    ];
    let mut code = "\
using Standard
using Standard.Io
using Standard.Os as Os
using Standard.Process as Process
using Standard.Random as Random
using Standard.Terminal as Terminal
using Standard.Threads as Threads
"
    .to_owned();
    for (index, (given, ty)) in given.iter().zip(types).enumerate() {
        let function = format!("\nf{index}: function () value: {ty} {{\n    value = {given}\n}}\n");
        code.push_str(&function);
    }
    for (index, given) in given.iter().enumerate() {
        for (system, answer) in answers_in("system", &code, &format!("f{index}"), &[]) {
            let end = answer["end"].as_str();
            assert!(
                matches!(end, Some("returned" | "notKnown")),
                "{given} for {system}: {answer:#}"
            );
            assert_eq!(
                answer["gives"][0]["made"],
                Value::Null,
                "{given} for {system}: {answer:#}"
            );
        }
    }
}

/// A foreign function may write to whatever it is told of, in whatever way it is told.
#[test]
fn what_a_foreign_function_can_reach_is_not_known() {
    let code = "\
using Standard

fill: extern function (where: @bit_native) nothing
fill_all: extern function (where: ref Pair) nothing

Pair: structure {
    first: unsafe ref Int
    count: Int
}

by_number: function () seen: Int {
    seen = 1
    other: Int = 2
    fill(@ptr_to_address(ref seen as ref unknown))
    left: Int = other
    changed: Int = seen
}

by_a_variable: function () seen: Int {
    seen = 1
    pair: Pair = Pair { first = ref seen, count = 65600 }
    fill_all(ref pair)
    changed: Int = seen
}

by_a_count: function () seen: Int {
    seen = 1
    fill(65600)
}
";
    let answer = try_in("foreign", code, "by_number", &[]);
    assert_eq!(answer["end"], "returned", "{answer:#}");
    assert_eq!(noted(&answer, code, "left: Int")["made"], "2");
    assert_eq!(noted(&answer, code, "changed: Int")["made"], Value::Null);
    let answer = try_in("foreign", code, "by_a_variable", &[]);
    assert_eq!(answer["end"], "returned", "{answer:#}");
    assert_eq!(answer["gives"][0]["made"], Value::Null);
    let answer = try_in("foreign", code, "by_a_count", &[]);
    assert_eq!(answer["gives"][0]["made"], "1", "{answer:#}");
}

#[test]
fn a_mistake_is_said_where_it_is() {
    let answer = try_in("mistakes", LAMP, "light_of", &["\"four\""]);
    assert_eq!(answer["problem"]["input"], 0, "{answer:#}");
    let answer = try_in("mistakes", LAMP, "light_of", &[]);
    let message = answer["problem"]["message"].as_str().expect("a message");
    assert_eq!(message, "`light_of` takes 1 input: oil: Float32");

    // Only what the function uses has to be right.
    let code = format!("{LAMP}\nwrong: function () nothing {{\n    missing()\n}}\n");
    let answer = try_in("mistakes", &code, "light_of", &["1.0"]);
    assert_eq!(answer["gives"][0]["made"], "0.25", "{answer:#}");
    let answer = try_in("mistakes", &code, "wrong", &[]);
    let message = answer["problem"]["message"].as_str().expect("a message");
    assert!(message.contains("missing"), "{message}");
}

/// Whoever closes a workspace doesn't wait for an endless loop.
#[test]
fn a_run_ends_when_nobody_wants_it() {
    let mut module = lilac_ir::LirModule::default();
    let text = |name: &str| lilac_ir::Label::from(name);
    module.funcs.push(lilac_ir::LirFunc {
        name: "endless".into(),
        blocks: vec![lilac_ir::LirBlock {
            label: text("start"),
            insts: Vec::new(),
            term: lilac_ir::LirTerm::Branch {
                target: text("start"),
                span: lilac_span::Span::dummy(),
            },
            span: lilac_span::Span::dummy(),
        }],
        ins: Vec::new(),
        outs: Vec::new(),
        is_extern: false,
        abi: lilac_ir::LirAbi::Places,
        origin: lilac_ir::LirOrigin::Program,
        export: None,
        variadic: false,
        inline: false,
    });
    let host = Host {
        cancel: Some(std::sync::Arc::new(true.into())),
        ..Host::default()
    };
    let limits = Limits {
        steps: u64::MAX,
        ..Limits::default()
    };
    let outcome = Interpreter::new(&module, &host, limits).run("endless");
    assert_eq!(outcome.end, End::Cancelled);
}

#[test]
fn no_address_leads_out() {
    let code = "\
using Standard

read: function (address: Uint) Int => @read(@address_to_ptr(address as @bit_native) as ref Int)

write: function (address: Uint) nothing {
    @write(@address_to_ptr(address as @bit_native) as ref Int, 1)
}

call: function (address: Uint) nothing {
    work: ref function () nothing = @address_to_ptr(address as @bit_native) as ref function () nothing
    work()
}
";
    // Nothing, before all memory, behind it, and the last there is.
    for address in ["0", "8", "0x7FF000000000", "0xFFFFFFFFFFFFFFFC"] {
        for name in ["read", "write", "call"] {
            let answer = try_in("addresses", code, name, &[address]);
            assert_eq!(answer["end"], "broken", "{name} {address}: {answer:#}");
        }
    }
}

#[test]
fn odd_values_and_places_are_no_trouble() {
    let code = "\
using Standard
using Standard.Collections

// 🏮 stands before what follows.
Handle: structure {
    raw: unsafe ref Int
    private {
        count: Int
    }
}

numbers: List[Int] = List[Int].new()

@note: function (_file: @byte_buffer, _line: @bit_native, _column: @bit_native) nothing {}

/* 🏮 */ f: function (count: Int) sum: Int {
    raw: @array(Int, 3) { count, 2, 3 }
    sum = @array_at(ref raw, 1) + count
    handle: Handle = Handle { raw = ref sum as ref unknown as ref Int, count = sum }
    sum += handle.count
    numbers.add(sum)
}

first: function (from: readonly List[Int]) number: readonly Int {
    number = ref from.read(0)
}

find: function (from: readonly List[Int]) number: readonly Int else nothing {
    fail
}

many: function () a: Int, b: String {
    a = 1
    b = \"two\"
}

only[T]: function (value: T) T => value
";
    let code = &code.replace("/* 🏮 */ ", "");
    let answer = try_in("odd", code, "f", &["1 // one"]);
    assert_eq!(answer["gives"][0]["made"], "6", "{answer:#}");
    assert_eq!(noted(&answer, code, "handle: Handle")["type"], "Handle");
    assert_eq!(
        noted(&answer, code, "handle: Handle")["made"],
        "{ count = 3 }"
    );
    let inputs = ["List[Int] { 4 }"];
    let answer = try_in("odd", code, "first", &inputs);
    assert_eq!(answer["end"], "returned", "{answer:#}");
    let answer = try_in("odd", code, "find", &inputs);
    assert_eq!(answer["hasFailed"], true, "{answer:#}");
    let answer = try_in("odd", code, "many", &[]);
    assert_eq!(answer["gives"][0]["made"], "1", "{answer:#}");
    assert_eq!(answer["gives"][1]["made"], "two", "{answer:#}");
    let answer = try_in(
        "odd",
        &code.replace("only[T]: function", "only: function"),
        "only",
        &["1"],
    );
    assert!(answer["problem"]["message"].is_string(), "{answer:#}");
}

/// Every program of `tests/language` compiles by itself, with all that drops and copies its values.
#[test]
fn programs_of_the_language_are_tried() {
    let root = repository().join("tests/language/src");
    let mut files = Vec::new();
    for folder in std::fs::read_dir(root).expect("a folder").flatten() {
        let inside = std::fs::read_dir(folder.path())
            .into_iter()
            .flatten()
            .flatten();
        let inside = inside.map(|file| file.path());
        files.extend(inside.filter(|path| path.is_file()));
    }
    // All of them for this computer, and a quarter for each other system, which is another one for each.
    let systems = systems();
    let shares = (0..4).map(|share| (systems[0], share));
    let others = systems[1..].iter().copied().zip(0..);
    let threads: Vec<_> = shares
        .chain(others)
        .map(|(system, share)| {
            let files: Vec<PathBuf> = files.iter().skip(share).step_by(4).cloned().collect();
            std::thread::Builder::new()
                .stack_size(lilac_driver::COMPILE_STACK_BYTES)
                .spawn(move || try_programs(&files, system))
                .expect("a thread")
        })
        .collect();
    for thread in threads {
        thread.join().expect("all are tried");
    }
}

/// Tries the `program` of each file that has one.
fn try_programs(files: &[PathBuf], system: Target) {
    let project = repository().join("tests/language");
    let mut tried = 0;
    let mut wrong = Vec::new();
    let mut parsed = lilac_module::ParsedFiles::default();
    for path in files {
        let code = std::fs::read_to_string(path).expect("reads");
        let Some(line) = code
            .lines()
            .position(|line| line.starts_with("program: function ()"))
        else {
            continue;
        };
        let position = Position::new(line.try_into().expect("small"), 0);
        let job = TryJob {
            overlay: lilac_span::hash::HashMap::default(),
            settings: settings(&project),
            target: system,
            root: project.join("src"),
            cancel: std::sync::Arc::default(),
            wanted: wanted(path.clone(), position, &[]),
        };
        let answer = job.run(&mut parsed).expect("an answer");
        tried += 1;
        if answer["end"] != "returned" {
            wrong.push(format!("{}: {:.600}", path.display(), answer.to_string()));
        }
    }
    assert!(tried > 15, "{tried}");
    assert!(
        wrong.is_empty(),
        "{} of {tried} for {}\n{}",
        wrong.len(),
        system.to_triple(),
        wrong.join("\n")
    );
}

/// Its `lilac.toml`'s.
fn settings(folder: &Path) -> lilac_manifest::Settings {
    let read = manifest::read(folder, None).expect("a manifest");
    lilac_manifest::Settings::resolve(
        read.manifest.as_ref(),
        &lilac_manifest::Overrides::default(),
        Target::host(),
    )
}
