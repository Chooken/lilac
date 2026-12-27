//! Closures (`docs/roadmap-done.md`, stage 20): what one that borrows, and one
//! that owns, may do with the variables around it. A closure is checked as a
//! structure with a field for each of them, so most of these errors are those
//! of structures; the cases make sure none is lost. Each is one program,
//! checked against `Standard`, and the errors it must give, or none.

mod support;

use std::path::Path;
use std::process::Command;

const PRELUDE: &str = r"
using Standard
using Standard.Collections
using Standard.Sync as Sync
using Standard.Io
using Standard.Threads as Threads

each: function (work: scoped function (n: Int) nothing) nothing { work(1) work(2) }
keep: function (work: function (n: Int) nothing) nothing { work(1) }
give: function (work: scoped function (n: Int) Int) Int => work(1)
shared: function (work: scoped function (n: Int) nothing) nothing { share(work) }
share[T]: function (value: T) nothing { @require_shareable(T) }
sent: function (work: function (n: Int) nothing) nothing { send(work) }
send[T]: function (value: T) nothing { @require_sendable(T) }
yes: function () Bool => true
take: function (box: Box[Int]) nothing {}
use_int: function (n: Int) nothing {}
use_text: function (text: readonly String) nothing {}
Nothing: structure {
    @call: function (self: readonly Nothing, n: Int) nothing {}
}
COUNT: Int = 0
";

/// What it is, the declarations, and the errors' codes (empty: it checks).
type Case = (&'static str, &'static str, &'static str);

const CASES: &[Case] = &[
    (
        "a borrowing closure reads and changes what is around it",
        r"
case: function () nothing {
    total: Int = 0
    each(function (n) { total += n })
    use_int(total)
}
",
        "",
    ),
    (
        "a closure that borrows, where it is kept",
        r"
case: function () nothing {
    total: Int = 0
    add: scoped function (Int) nothing = function (n) { total += n }
    keep(add)
}
",
        "E072",
    ),
    (
        "a parameter that borrows, passed on to be kept",
        r"
pass_on: function (work: scoped function (Int) nothing) nothing { keep(work) }
case: function () nothing { pass_on(function (n) { use_int(n) }) }
",
        "E072",
    ),
    (
        "a parameter that borrows, passed on to be kept, in a function nobody calls",
        r"
pass_on: function (work: scoped function (Int) nothing) nothing { keep(work) }
",
        "E072",
    ),
    (
        "a closure in a list outlives what it borrows",
        r"
hold[F]: function (list: ref List[F], work: F) nothing { list.add(work) }
case: function () nothing {
    total: Int = 0
    add: function (n: Int) nothing { total += n }
    held: List[Int] = List[Int].new()
    store(add)
    use_int(held.get_count())
}
store[F]: function (work: F) nothing { list: List[F] = List[F].new() list.add(work) }
",
        "E042",
    ),
    (
        "a kept closure takes a value that only moves",
        r"
case: function () nothing {
    box: Box[Int] = Box[Int].new(1)
    keep(function (n) { use_int(box.read() + n) })
    use_int(box.read())
}
",
        "E063",
    ),
    (
        "a kept closure copies what copies",
        r#"
case: function () nothing {
    name: String = "a"
    keep(function (n) { use_text(name) })
    use_text(name)
}
"#,
        "",
    ),
    (
        "a kept closure cannot use a reference",
        r"
case: function () nothing {
    n: Int = 1
    r: ref Int = ref n
    keep(function (m) { use_int(r + m) })
}
",
        "E106",
    ),
    (
        "a kept closure cannot use `self`",
        r"
Counter: structure {
    count: Int
    go: function (self) nothing { keep(function (n) { use_int(self.count + n) }) }
}
",
        "E106",
    ),
    (
        "a borrowing closure uses `self`",
        r"
Counter: structure {
    count: Int
    go: function (self) nothing { each(function (n) { self.count += n }) }
    look: function (self: readonly Counter) nothing { each(function (n) { use_int(self.count) }) }
}
",
        "",
    ),
    (
        "a closure changes what is readonly",
        r"
Counter: structure {
    count: Int
    look: function (self: readonly Counter) nothing { each(function (n) { self.count += n }) }
}
",
        "E082",
    ),
    (
        "a closure changes a fixed local",
        r"
case: function () nothing {
    total: Int => 0
    each(function (n) { total += n })
}
",
        "E082",
    ),
    (
        "a kept closure changes a fixed local's copy",
        r"
case: function () nothing {
    total: Int => 0
    keep(function (n) { total += n })
}
",
        "E082",
    ),
    (
        "moving out of what a closure borrows",
        r"
case: function () nothing {
    box: Box[Int] = Box[Int].new(1)
    each(function (n) { take(@move(box)) })
}
",
        "E064",
    ),
    (
        "a move-only value given away in a closure",
        r"
case: function () nothing {
    box: Box[Int] = Box[Int].new(1)
    each(function (n) { take(box) })
}
",
        "E064",
    ),
    (
        "what a closure borrows moves before it is called",
        r"
case: function () nothing {
    box: Box[Int] = Box[Int].new(1)
    look: function (n: Int) nothing { use_int(box.read() + n) }
    take(@move(box))
    look(1)
}
",
        "E080",
    ),
    (
        "what a closure borrows moves after its last call",
        r"
case: function () nothing {
    box: Box[Int] = Box[Int].new(1)
    look: function (n: Int) nothing { use_int(box.read() + n) }
    look(1)
    take(@move(box))
}
",
        "",
    ),
    (
        "a list grows under an element a closure uses",
        r"
case: function () nothing {
    list: List[Int] = List[Int].new()
    first: ref Int = ref list.get(0)
    look: function (n: Int) nothing { use_int(first + n) }
    list.add(1)
    look(1)
}
",
        "E099",
    ),
    (
        "a closure grows the list an element is from",
        r"
case: function () nothing {
    list: List[Int] = List[Int].new()
    first: ref Int = ref list.get(0)
    grow: function (n: Int) nothing { list.add(n) }
    grow(1)
    use_int(first)
}
",
        "E099",
    ),
    (
        "a function given such a closure",
        r"
case: function () nothing {
    list: List[Int] = List[Int].new()
    first: ref Int = ref list.get(0)
    each(function (n) { list.add(n) })
    use_int(first)
}
",
        "E099",
    ),
    (
        "a closure changes something else",
        r"
case: function () nothing {
    list: List[Int] = List[Int].new()
    other: List[Int] = List[Int].new()
    first: ref Int = ref list.get(0)
    each(function (n) { other.add(n) })
    use_int(first)
}
",
        "",
    ),
    (
        "a closure points a variable elsewhere",
        r"
case: function () nothing {
    a: Int = 1
    b: Int = 2
    r: ref Int = ref a
    each(function (n) { r = ref b })
    use_int(r)
}
",
        "E106",
    ),
    (
        "a closure changes what a reference points at",
        r"
case: function () nothing {
    a: Int = 1
    r: ref Int = ref a
    each(function (n) { r = n })
    use_int(a)
}
",
        "",
    ),
    (
        "threads share a closure that changes a variable",
        r"
case: function () nothing {
    total: Int = 0
    shared(function (n) { total += n })
}
",
        "E042",
    ),
    (
        "threads share a closure that reads",
        r"
case: function () nothing {
    offset: Int = 0
    shared(function (n) { use_int(n + offset) })
}
",
        "",
    ),
    (
        "threads share a closure that adds to an atomic",
        r"
case: function () nothing {
    total: Sync.AtomicInt = Sync.AtomicInt.new(0)
    shared(function (n) { total.get_then_add(n) })
}
",
        "",
    ),
    (
        "a thread is sent a closure with a `Shared` of what may not be shared",
        r"
Bare: structure { address: ref unknown }
case: function () nothing {
    bare: Bare = Bare { address = ref COUNT as ref unknown }
    sent(function (n) { held: Bare = bare use_int(n) })
}
",
        "E042",
    ),
    (
        "a closure on a thread changes a global",
        r"
case: function () nothing {
    sent(function (n) { COUNT += n })
    COUNT += 1
}
",
        "",
    ),
    (
        "an exclusive value has the list a closure uses",
        r"
case: function () nothing {
    list: List[Int] = List[Int].new()
    items: Threads.ParallelItems[Int] = Threads.parallel(ref list)
    look: function (n: Int) nothing { use_int(list.get_count() + n) }
    look(1)
    items.for_each_on(Threads.ThreadPool.new(), function (n) { n += 1 })
}
",
        "E101",
    ),
    (
        "an out is not set",
        r"
case: function () nothing {
    use_int(give(function (n) result: Int { use_int(n) }))
}
",
        "E065",
    ),
    (
        "a closure where nothing takes a function",
        r"
case: function () nothing { n: Int = function () => 1 }
",
        "E105",
    ),
    (
        "a closure for a plain generic parameter",
        r"
any[T]: function (value: T) nothing {}
case: function () nothing { any(function () => 1) }
",
        "E105",
    ),
    (
        "a parameter with no type anywhere",
        r"
convert[T, U]: function (change: function (T) U) nothing {}
case: function () nothing { convert(function (n) => n) }
",
        "E105",
    ),
    (
        "an out nobody names",
        r"
case: function () nothing { use_int(give(function (n) { use_int(n) })) }
",
        "E105",
    ),
    (
        "too many parameters",
        r"
case: function () nothing { each(function (n, m) { use_int(n) }) }
",
        "E022",
    ),
    (
        "the wrong out",
        r#"
case: function () nothing { use_int(give(function (n) => "text" as String)) }
"#,
        "E043",
    ),
    (
        "a plain function of the wrong type",
        r"
case: function () nothing { each(use_text_only) }
use_text_only: function (text: String) nothing {}
",
        "E010",
    ),
    (
        "a number where a function goes",
        r"
case: function () nothing { each(1 as Int) }
",
        "E010",
    ),
    (
        "a closure that can fail",
        r"
case: function () nothing { each(function (n: Int) nothing else nothing { fail }) }
",
        "E057",
    ),
    (
        "a structure with `@call`",
        r"
case: function () nothing { each(Nothing {}) }
",
        "",
    ),
    (
        "a `@call` with no `self`",
        r"
Bad: structure { @call: function (n: Int) nothing {} }
",
        "E022",
    ),
    (
        "a function that takes any function has no address",
        r"
case: function () nothing { f: ref function () nothing = ref each }
",
        "E044",
    ),
    (
        "a closure inside a closure",
        r"
case: function () nothing {
    total: Int = 0
    each(function (n) { each(function (m) { total += n * m }) })
    use_int(total)
}
",
        "",
    ),
    (
        "a kept closure inside a borrowing one takes a borrowed variable's value",
        r"
case: function () nothing {
    total: Int = 0
    each(function (n) {
        copy: Int = total + n
        keep(function (m) { use_int(copy + m) })
    })
}
",
        "",
    ),
    (
        "a kept closure inside a borrowing one cannot take the variable itself",
        r"
case: function () nothing {
    total: Int = 0
    each(function (n) { keep(function (m) { use_int(total + m) }) })
}
",
        "E106",
    ),
    (
        "a kept value is freed where the closure is dropped, and a dangling view of it is refused",
        r#"
case: function () nothing {
    text: String = "a"
    view: StringByteView = text.bytes()
    keep(function (n) { use_int(view.get_count() + n) })
}
"#,
        "E106",
    ),
    (
        "the variable of an inner scope",
        r"
case: function () nothing {
    r: ref Int = ref COUNT
    if yes() {
        n: Int = 1
        aim: function (m: Int) result: ref Int { result = ref n }
        r = ref aim(1)
    }
    use_int(r)
}
",
        "E080",
    ),
    (
        "a closure in a pool changes a global the main thread reads",
        r"
main: function () nothing {
    pool: Threads.ThreadPool = Threads.ThreadPool.new()
    pool.start(function () { COUNT += 1 })
    use_int(COUNT)
}
",
        "E103",
    ),
    (
        "a function a closure in a pool calls changes a global",
        r"
bump: function () nothing { COUNT += 1 }
main: function () nothing {
    pool: Threads.ThreadPool = Threads.ThreadPool.new()
    pool.start(function () { bump() })
    use_int(COUNT)
}
",
        "E103",
    ),
    (
        "threads write what a closure reads",
        r#"
case: function () nothing {
    list: List[Int] = List[Int].new()
    offset: Int = 1
    names: List[String] = List[String].new()
    Threads.parallel(ref list).for_each(function (n) {
        print_line($"{n} {offset} {names.read(0)}")
        n = offset
    })
}
"#,
        "",
    ),
    (
        "threads count with a plain variable",
        r"
case: function () nothing {
    list: List[Int] = List[Int].new()
    total: Int = 0
    Threads.parallel(ref list).for_each(function (n) { total += n })
}
",
        "E042",
    ),
    (
        "threads change the list they work on",
        r"
case: function () nothing {
    list: List[Int] = List[Int].new()
    Threads.parallel(ref list).for_each(function (n) { n = list.get_count() })
}
",
        "E101",
    ),
    (
        "a kept closure sets a copy nothing reads",
        r"
case: function () nothing {
    total: Int = 0
    keep(function (n) { total += n })
}
",
        "W001",
    ),
    (
        "a kept closure counts for itself",
        r"
case: function () nothing {
    total: Int = 0
    keep(function (n) {
        total += n
        use_int(total)
    })
}
",
        "",
    ),
];

#[test]
fn closures_keep_the_rules_of_structures() {
    let dir = std::env::temp_dir().join(format!("lilac-closures-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let cases: Vec<(usize, &Case)> = CASES.iter().enumerate().collect();
    let failures: Vec<String> = support::parallel(&cases, |(index, case)| {
        let (what, code_text, code) = case;
        let file = dir.join(format!("case{index}.lilac"));
        let main = if code_text.contains("main:") {
            ""
        } else {
            "main: function () nothing {}"
        };
        let program = format!("{PRELUDE}\n{code_text}\n{main}\n");
        std::fs::write(&file, program).expect("writes the program");
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .arg("check")
            .arg("--target=host")
            .arg(format!("--lib=Standard={}", standard.display()))
            .arg(&file)
            .env("NO_COLOR", "1")
            .output()
            .expect("runs lilac");
        let text = [out.stdout, out.stderr].concat();
        let text = String::from_utf8_lossy(&text);
        let found: Vec<&str> = text
            .lines()
            .filter_map(|line| {
                line.strip_prefix("error[")
                    .or(line.strip_prefix("warning["))?
                    .split_once(']')
            })
            .map(|(code, _)| code)
            .collect();
        let right = if code.is_empty() {
            found.is_empty() && out.status.success()
        } else {
            // Every code reported, in order.
            found.join(" ") == *code
        };
        (!right).then(|| format!("{what}: expected `{code}`, found {found:?}\n{text}"))
    })
    .into_iter()
    .flatten()
    .collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
