//! A global that threads use may not change once one may run (`E103`,
//! `lilac-typeck/src/races.rs`), nor be used while a scoped thread's job has
//! it (`E101`, `places/loans.rs`): each case is a program's globals and
//! functions, checked against `Standard`, and the errors it must give.

mod support;

use std::path::Path;
use std::process::Command;

const PRELUDE: &str = r"
using Standard
using Standard.Io
using Standard.Collections
using Standard.Sync as Sync
using Standard.Threads

score: Int = 0
other: Int = 0
names: List[Int] = List[Int].new()
hits: Sync.AtomicInt = Sync.AtomicInt.new(0)
safe: Sync.Mutex[List[Int]] = Sync.Mutex[List[Int]].new(List[Int].new())
own: thread_local Int = 0

Job: structure {
    seen: Int
    run: function (self) nothing { self.seen = work() }
}
run: function () nothing {
    thread: Thread[Job] = Thread[Job].start(Job { seen = 0 })
    thread.join()
}
add_to: function (list: ref List[Int]) nothing { list.add(1) }
size_of: function (list: readonly List[Int]) Int => list.get_count()

Fill: scoped structure {
    list: ref List[Int]
    run: function (self) nothing { self.list.add(1) }
}
Look: scoped structure {
    list: readonly List[Int]
    seen: Int
    run: function (self) nothing { self.seen = self.list.get_count() }
}
Count: scoped structure {
    total: ref Int
    run: function (self) nothing { self.total += 1 }
}
grow: function () nothing { names.add(1) }
grow_deeper: function () nothing { grow() }
size: function () Int => names.get_count()
";

/// What it shows, the thread's work (a function of an `Int`), `main`'s body,
/// other declarations, and the codes.
type Case = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);

const RACE: &[&str] = &["E103"];
const LENT: &[&str] = &["E101"];

const CASES: &[Case] = &[
    // ---- setting up ---------------------------------------------------
    ("set before the first thread, then read", "score", "score = 5\nrun()\nprint_line($\"{score}\")", "", &[]),
    ("raw keys after a thread began, though a thread can end the program", "0", "run()\nif Standard.Terminal.RawMode.enter() -> _raw: Standard.Terminal.RawMode {} else {}", "", &[]),
    ("set up by a function", "score", "prepare()\nrun()", "prepare: function () nothing { score = 5\nnames.add(1) }", &[]),
    ("set up by a call through a value", "score", "set: ref function () nothing = ref prepare\nset()\nrun()", "prepare: function () nothing { score = 5 }", &[]),
    ("changed after the start", "score", "run()\nscore = 5", "", RACE),
    ("changed by a function after the start", "score", "run()\nprepare()", "prepare: function () nothing { score = 5 }", RACE),
    ("the start is in a function called first", "score", "both()\nscore = 1", "both: function () nothing { run() }", RACE),
    ("changed in a loop that starts one", "score", "i: Int = 0\nloop if i < 3 { score = i\nrun()\ni += 1 }", "", RACE),
    ("changed in a loop before the one that starts", "score", "i: Int = 0\nloop if i < 3 { score = i\ni += 1 }\nrun()", "", &[]),
    ("changed on the way that starts none", "score", "if hits.get() == 1 { run() } else { score = 1 }", "", &[]),
    ("changed after a way that may start one", "score", "if hits.get() == 1 { run() }\nscore = 1", "", RACE),
    ("the way that starts one returns", "score", "if hits.get() == 1 { run()\nreturn }\nscore = 1", "", &[]),
    ("started in an arm a constant rules out", "score", "if @builtin.Target.pointer_size == 0x3 { run() }\nscore = 1", "", &[]),
    ("a compound assignment", "score", "run()\nscore += 1", "", RACE),
    ("changed after the join", "score", "thread: Thread[Job] = Thread[Job].start(Job { seen = 0 })\nthread.join()\nscore = 1", "", RACE),
    ("changed when a value drops late", "score", "last: Last = Last {}\nrun()", "Last: structure { @on_drop: function (self) nothing { score = 1 } }", RACE),
    // ---- what a thread does --------------------------------------------
    ("only the main thread uses it", "1", "run()\nscore += 1\nprint_line($\"{score}\")", "", &[]),
    ("no thread at all", "score", "score += 1", "", &[]),
    ("a thread changes it", "bump()", "run()", "bump: function () n: Int { score += 1\nn = 1 }", RACE),
    ("a thread changes another one", "bump()", "run()\nscore = 1", "bump: function () n: Int { other += 1\nn = 1 }", RACE),
    ("two of them, two errors", "score + other", "run()\nscore = 1\nother = 1", "", &["E103", "E103"]),
    ("a table nothing changes", "table.n", "run()\nprint_line($\"{table.n}\")", "Table: structure { n: Int }\ntable: Table = Table { n = 3 }", &[]),
    ("a field of one", "table.n", "run()\ntable.n = 2", "Table: structure { n: Int }\ntable: Table = Table { n = 3 }", RACE),
    ("used by a function a thread calls by value", "through(ref peek)", "run()\nscore = 1", "through: function (f: ref function () Int) Int => f()\npeek: function () Int => score", RACE),
    ("a function no thread calls", "through(ref plain)", "run()\nscore = 1\nprint_line($\"{through(ref peek)}\")", "through: function (f: ref function () Int) Int => f()\npeek: function () Int => score\nplain: function () Int => 1", RACE),
    ("a function handed on in an arm a constant rules out", "through(ref plain)", "run()\nscore = 1\nif @builtin.Target.pointer_size == 0x3 { print_line($\"{through(ref peek)}\") }\nn: Int = if @builtin.Target.pointer_size == 0x3 then through(ref peek) else 1", "through: function (f: ref function () Int) Int => f()\npeek: function () Int => score\nplain: function () Int => 1", &[]),
    ("of the same type, elsewhere", "1", "run()\npeek: ref function () Int = ref look\nscore = peek()", "look: function () Int => score", &[]),
    ("read by a format hook", "show()", "run()\nscore = 1", "Shown: structure { @format: function (self: readonly Shown, w: ref Formatter) nothing { w.write($\"{score}\") } }\nshow: function () n: Int { print_line($\"{Shown {}}\")\nn = 1 }", RACE),
    // ---- how it changes ------------------------------------------------
    ("through a `ref` parameter", "size()", "run()\nadd_to(ref names)", "", RACE),
    ("through a method", "size()", "run()\nnames.add(1)", "", RACE),
    ("only read by both", "size()", "names.add(1)\nrun()\nprint_line($\"{size_of(names)} {names.get_count()}\")", "", &[]),
    ("a `ref` accessor that is only read", "size()", "names.add(1)\nrun()\nprint_line($\"{names.get(0)}\")", "", &[]),
    ("through what an accessor hands back", "size()", "names.add(1)\nrun()\nnames.get(0) = 2", "", RACE),
    ("through a `ref` local", "score", "held: ref Int = ref score\nrun()\nheld = 2", "", RACE),
    ("through a `ref` in a scoped structure", "score", "count: Count = Count { total = ref score }\nrun()\ncount.run()", "", RACE),
    ("by `@write`", "score", "run()\n@write(ref score, 2)", "", RACE),
    ("by a call through a value", "size()", "run()\nf: ref function (list: ref List[Int]) nothing = ref add_to\nf(ref names)", "", RACE),
    ("written as text", "text.get_count()", "run()\ntext.add(\"b\")", "text: String = String.EMPTY", RACE),
    // ---- made for it ---------------------------------------------------
    ("an atomic", "hits.get_then_add(1)", "run()\nhits.set(3)", "", &[]),
    ("a mutex", "count()", "run()\nsafe.lock().value().add(1)", "count: function () n: Int { safe.lock().value().add(1)\nn = 1 }", &[]),
    ("a mutex set over", "count()", "run()\nsafe = Sync.Mutex[List[Int]].new(List[Int].new())", "count: function () n: Int { safe.lock().value().add(1)\nn = 1 }", RACE),
    ("a lazy one", "lazy.value()", "run()\nprint_line($\"{lazy.value()}\")", "lazy: Sync.Lazy[Int] = Sync.Lazy[Int].new(ref make)\nmake: function () Int => 3", &[]),
    ("thread-local", "bump()", "run()\nown = 2", "bump: function () n: Int { own += 1\nn = own }", &[]),
    ("atomic operations on plain bits", "bump()", "run()\n@atomic_add_64(ref bits, 0x1)", "bits: @bit64 = 0x0\nbump: function () n: Int { @atomic_add_64(ref bits, 0x1)\nn = 1 }", &[]),
    ("the way out", "score", "run()\nheld: ref Int = ref score as ref unknown as ref Int\nheld = 2", "", &[]),
    ("standard output from both", "say()", "run()\nstandard_output().flush() else { return }", "say: function () n: Int { n = 1\nstandard_output().write_line(\"a\") else { return }\nprint_line(\"b\") }", &[]),
    ("a type that may not be shared", "kept()", "run()\nprint_line($\"{kept()}\")", "one: Optional[Shared[Int]] = .None\nkept: function () n: Int { n = 0\nif one.is_some() { n = 1 } }", RACE),
    // ---- lent to a scoped thread ---------------------------------------
    ("lent, joined, then used", "1", "thread: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref names })\n@move(thread).join()\nnames.add(2)", "", &[]),
    ("lent and used meanwhile", "1", "thread: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref names })\nnames.add(2)\n@move(thread).join()", "", LENT),
    ("lent and another used meanwhile", "1", "thread: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref names })\nscore = 2\n@move(thread).join()", "", &[]),
    ("lent and changed by a call meanwhile", "1", "thread: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref names })\ngrow_deeper()\n@move(thread).join()", "", LENT),
    ("lent and read by a call meanwhile", "1", "thread: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref names })\nn: Int = size()\n@move(thread).join()\nprint_line($\"{n}\")", "", LENT),
    ("lent to read, and read by a call", "1", "thread: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref names, seen = 0 })\nn: Int = size()\n@move(thread).join()\nprint_line($\"{n}\")", "", &[]),
    ("lent to read, and changed by a call", "1", "thread: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref names, seen = 0 })\ngrow()\n@move(thread).join()", "", LENT),
    ("a thread-local lent and used", "1", "thread: ScopedThread[Count] = ScopedThread[Count].start(Count { total = ref own })\nown += 1\n@move(thread).join()", "", LENT),
    ("lent twice", "1", "a: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref names })\nb: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref names })\n@move(a).join()\n@move(b).join()", "", LENT),
];

#[test]
fn a_global_threads_use_does_not_change() {
    let dir = std::env::temp_dir().join(format!("lilac-globals-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let cases: Vec<(usize, &Case)> = CASES.iter().enumerate().collect();
    let failures: Vec<String> = support::parallel(&cases, |(index, case)| {
        let (what, work, body, items, codes) = case;
        let file = dir.join(format!("case{index}.lilac"));
        let program = format!(
            "{PRELUDE}\nwork: function () Int => {work}\n{items}\nmain: function () nothing {{\n{body}\n}}\n"
        );
        std::fs::write(&file, program).expect("writes the program");
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .args(["check", "--target=host"])
            .arg(format!("--lib=Standard={}", standard.display()))
            .arg(&file)
            .env("NO_COLOR", "1")
            .output()
            .expect("runs lilac");
        let text = [out.stdout, out.stderr].concat();
        let text = String::from_utf8_lossy(&text);
        let found: Vec<&str> = text
            .lines()
            .filter_map(|line| line.strip_prefix("error[")?.split_once(']'))
            .map(|(code, _)| code)
            .collect();
        let right = found == *codes && out.status.success() == codes.is_empty();
        (!right).then(|| format!("{what}: expected {codes:?}, found {found:?}\n{text}"))
    })
    .into_iter()
    .flatten()
    .collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
