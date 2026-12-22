//! What a running scoped thread's job borrows is its own until the thread
//! is joined (`E101`, `lilac-typeck/src/places/loans.rs`): each case is the
//! body of one function, checked against `Standard`, and the error it must
//! give, or none. What the checks let through runs in `tests/standard`'s
//! `Threads`.

mod support;

use std::path::Path;
use std::process::Command;

const PRELUDE: &str = r#"
using Standard
using Standard.Collections
using Standard.Sync as Sync
using Standard.Threads

Fill: scoped structure {
    list: ref List[Int]
    run: function (self) nothing { self.list.add(1) }
}
Look: scoped structure {
    list: readonly List[Int]
    count: readonly Sync.AtomicInt
    run: function (self) nothing { self.count.get_then_add(self.list.get_count()) }
}
Two: structure { a: List[Int] b: List[Int] }
grow: function (list: ref List[Int]) nothing { list.add(2) }
size: function (list: readonly List[Int]) Int => list.get_count()
begin: function (list: ref List[Int]) thread: ScopedThread[Fill] {
    thread = ScopedThread[Fill].start(Fill { list = ref list })
}
x2: function () Bool => true
use: function (_t: ScopedThread[Fill], _n: Int) nothing {}
mix: function (_l: ref List[Int], _t: ScopedThread[Fill]) nothing {}
use2: function (_n: Int, _t: ScopedThread[Fill]) nothing {}
both: function (_a: ScopedThread[Fill], _b: ScopedThread[Fill]) nothing {}
Holder: scoped structure { thread: ScopedThread[Fill] }
Add: scoped structure {
    total: ref Int
    run: function (self) nothing { self.total += 1 }
}
begin3: function (list: readonly List[Int], count: readonly Sync.AtomicInt) thread: ScopedThread[Look] {
    thread = ScopedThread[Look].start(Look { list = ref list, count = ref count })
}
begin2: function () thread: ScopedThread[Fill] {
    @panic("no")
}

into: function (g: ref ScopedThreadGroup[Fill], x: ref List[Int]) nothing {
    g.start(Fill { list = ref x })
}
Crew: scoped structure {
    group: ScopedThreadGroup[Fill]
    list: List[Int]
}
Lead: scoped structure { group: ref ScopedThreadGroup[Fill] }

main: function () nothing {}
"#;

/// What it is, the function's parameters, its body, and the one error's
/// code (empty: it checks).
type Case = (&'static str, &'static str, &'static str, &'static str);

const CASES: &[Case] = &[
    (
        "read while filled",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    c: Int = x.get_count()
",
        "E101",
    ),
    (
        "change while filled",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    x.add(1)
",
        "E101",
    ),
    (
        "after join",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    t.join()
    x.add(1)
",
        "",
    ),
    (
        "after inner block",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    if true {
        t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    }
    x.add(1)
",
        "",
    ),
    (
        "read while read",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref x, count = ref n })
    c: Int = size(x)
    d: Int = x.get_count()
    e: Int = x.read(0)
",
        "",
    ),
    (
        "atomic while read",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref x, count = ref n })
    n.increment()
",
        "",
    ),
    (
        "change while read",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref x, count = ref n })
    x.add(1)
",
        "E101",
    ),
    (
        "get while read",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref x, count = ref n })
    c: Int = x.get(0)
",
        "E101",
    ),
    (
        "assign while read",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref x, count = ref n })
    x = List[Int].new()
",
        "E101",
    ),
    (
        "grow while read",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref x, count = ref n })
    grow(ref x)
",
        "E101",
    ),
    (
        "move while read",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref x, count = ref n })
    y: List[Int] = @move(x)
",
        "E101",
    ),
    (
        "copy while read",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref x, count = ref n })
    y: List[Int] = x
    x2: Int = x.get_count()
",
        "",
    ),
    (
        "two fill one",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    u: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
",
        "E101",
    ),
    (
        "two read one",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref x, count = ref n })
    u: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref x, count = ref n })
",
        "",
    ),
    (
        "read then fill",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref x, count = ref n })
    u: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
",
        "E101",
    ),
    (
        "two fields",
        "",
        r"
    p: Two = Two { a = List[Int].new(), b = List[Int].new() }
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref p.a })
    u: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref p.b })
",
        "",
    ),
    (
        "field then whole",
        "",
        r"
    p: Two = Two { a = List[Int].new(), b = List[Int].new() }
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref p.a })
    q: Two = p
",
        "E101",
    ),
    (
        "other field used",
        "",
        r"
    p: Two = Two { a = List[Int].new(), b = List[Int].new() }
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref p.a })
    p.b.add(1)
",
        "",
    ),
    (
        "old ref",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    r: ref List[Int] = ref x
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    r.add(1)
",
        "E101",
    ),
    (
        "through ref local",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    r: ref List[Int] = ref x
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref r })
    x.add(1)
",
        "E101",
    ),
    (
        "element ref",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    r: ref Int = ref x.get(0)
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    r = 1
",
        "E101",
    ),
    (
        "second ref",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    r: ref List[Int] = ref x
    s: ref List[Int] = ref r
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref r })
    s.add(1)
",
        "E101",
    ),
    (
        "job local",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    j: Fill = Fill { list = ref x }
    t: ScopedThread[Fill] = ScopedThread[Fill].start(j)
    x.add(1)
",
        "E101",
    ),
    (
        "from a call",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = begin(ref x)
    x.add(1)
",
        "E101",
    ),
    (
        "maybe joined",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    if x2() {
        @move(t).join()
    }
    x.add(1)
",
        "E101",
    ),
    (
        "joined on both",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    if x2() {
        t.join()
    } else {
        t.join()
    }
    x.add(1)
",
        "",
    ),
    (
        "loop start",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    i: Int = 0
    loop if i < 3 {
        t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
        i += 1
    }
    x.add(1)
",
        "",
    ),
    (
        "group reads",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    g: ScopedThreadGroup[Look] = ScopedThreadGroup[Look].new()
    i: Int = 0
    loop if i < 3 {
        g.start(Look { list = ref x, count = ref n })
        i += 1
    }
    g.join()
    x.add(1)
",
        "",
    ),
    (
        "group then change",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    g: ScopedThreadGroup[Look] = ScopedThreadGroup[Look].new()
    g.start(Look { list = ref x, count = ref n })
    x.add(1)
",
        "E101",
    ),
    (
        "group fills in loop",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    g: ScopedThreadGroup[Fill] = ScopedThreadGroup[Fill].new()
    i: Int = 0
    loop if i < 3 {
        g.start(Fill { list = ref x })
        i += 1
    }
",
        "E101",
    ),
    (
        "change in next round",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    g: ScopedThreadGroup[Look] = ScopedThreadGroup[Look].new()
    i: Int = 0
    loop if i < 3 {
        x.add(1)
        g.start(Look { list = ref x, count = ref n })
        i += 1
    }
",
        "E101",
    ),
    (
        "match capture",
        "",
        r"
    o: Optional[List[Int]] = .Some(List[Int].new())
    match o {
        .Some -> r: ref List[Int] {
            t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref r })
            y: Bool = o.is_some()
        }
        .None => {}
    }
",
        "E101",
    ),
    (
        "ordinary view untouched",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    v: MemoryView[Int] = x.view()
    x.add(1)
    x3: Int = x.get_count()
",
        "",
    ),
    (
        "format while read",
        "",
        r#"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref x, count = ref n })
    s: String = String.new($"{x.get_count()}")
"#,
        "",
    ),
    (
        "kept job after join",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    j: Fill = t.join()
    x.add(1)
    j.run()
",
        "",
    ),
    (
        "returned early",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    if x2() { return }
    t.join()
    x.add(1)
",
        "",
    ),
    (
        "same call",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    use(ScopedThread[Fill].start(Fill { list = ref x }), x.get_count())
",
        "E101",
    ),
    (
        "same call reversed",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    use2(x.get_count(), ScopedThread[Fill].start(Fill { list = ref x }))
",
        "",
    ),
    (
        "same call two threads",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    both(ScopedThread[Fill].start(Fill { list = ref x }), ScopedThread[Fill].start(Fill { list = ref x }))
",
        "E101",
    ),
    (
        "ref then thread",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    mix(ref x, ScopedThread[Fill].start(Fill { list = ref x }))
",
        "E101",
    ),
    (
        "moved into a call",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    use(@move(t), x.get_count())
",
        "E101",
    ),
    (
        "moved into a call last",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    use2(1, t)
    x.add(1)
",
        "",
    ),
    (
        "temporary asked",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    done: Bool = ScopedThread[Fill].start(Fill { list = ref x }).is_finished() and x.get_count() == 1
    x.add(1)
",
        "E101",
    ),
    (
        "in a condition",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    if ScopedThread[Fill].start(Fill { list = ref x }).join().list.get_count() == 1 {
        x.add(1)
    }
",
        "",
    ),
    (
        "wrapper",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    w: Holder = Holder { thread = ScopedThread[Fill].start(Fill { list = ref x }) }
    x.add(1)
",
        "E101",
    ),
    (
        "through box",
        "",
        r"
    b: Box[List[Int]] = Box[List[Int]].new(List[Int].new())
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref b.value() })
    b.value().add(1)
",
        "E101",
    ),
    (
        "restart",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    t = ScopedThread[Fill].start(Fill { list = ref x })
",
        "E101",
    ),
    (
        "temporary thread",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    ScopedThread[Fill].start(Fill { list = ref x }).join()
    x.add(1)
",
        "",
    ),
    (
        "temporary dropped",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    ScopedThread[Fill].start(Fill { list = ref x })
    x.add(1)
",
        "",
    ),
    (
        "operator",
        "",
        r"
    a: Int = 1
    t: ScopedThread[Add] = ScopedThread[Add].start(Add { total = ref a })
    b: Int = a + 1
",
        "E101",
    ),
    (
        "compound",
        "",
        r"
    a: Int = 1
    t: ScopedThread[Add] = ScopedThread[Add].start(Add { total = ref a })
    a += 1
",
        "E101",
    ),
    (
        "readonly alias",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    v: readonly List[Int] = ref x
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    c: Int = v.get_count()
",
        "E101",
    ),
    (
        "view alias",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    v: MemoryView[Int] = x.view()
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    c: Int = v.read(0)
",
        "E101",
    ),
    (
        "view while read",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    v: MemoryView[Int] = x.view()
    t: ScopedThread[Look] = ScopedThread[Look].start(Look { list = ref x, count = ref n })
    c: Int = v.read(0)
",
        "",
    ),
    (
        "return handle keeps",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Look] = begin3(x, n)
    x.add(1)
",
        "E101",
    ),
    (
        "if value",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = if x2() then ScopedThread[Fill].start(Fill { list = ref x }) else begin(ref x)
    x.add(1)
",
        "E101",
    ),
    (
        "while running, other local",
        "",
        r"
    x: List[Int] = List[Int].new()
    n: Sync.AtomicInt = Sync.AtomicInt.new(0)
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref x })
    y: List[Int] = List[Int].new()
    y.add(1)
",
        "",
    ),
    (
        "outlives",
        "",
        r"
    t: ScopedThread[Fill] = begin2()
",
        "",
    ),
    (
        "param list used",
        "list: ref List[Int]",
        r"
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref list })
    list.add(1)
",
        "E101",
    ),
    (
        "param joined",
        "list: ref List[Int]",
        r"
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref list })
    t.join()
    list.add(1)
",
        "",
    ),
    (
        "param fields",
        "p: ref Two",
        r"
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref p.a })
    p.b.add(1)
",
        "",
    ),
    (
        "param same field",
        "p: ref Two",
        r"
    t: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref p.a })
    p.a.add(1)
",
        "E101",
    ),
    (
        "a group behind a parameter",
        "g: ref ScopedThreadGroup[Fill], x: ref List[Int]",
        r"
    g.start(Fill { list = ref x })
    x.add(1)
",
        "E101",
    ),
    (
        "a group behind a parameter, nothing after",
        "g: ref ScopedThreadGroup[Fill], x: ref List[Int]",
        r"
    g.start(Fill { list = ref x })
    n: Int = g.get_count()
",
        "",
    ),
    (
        "a group behind a parameter gets what drops",
        "g: ref ScopedThreadGroup[Fill]",
        r"
    x: List[Int] = List[Int].new()
    g.start(Fill { list = ref x })
",
        "E080",
    ),
    (
        "a group behind a parameter gets a job that owns",
        "g: ref ScopedThreadGroup[Fill], x: ref List[Int]",
        r"
    if x2() {
        g.start(Fill { list = ref x })
    }
    x.add(1)
",
        "E101",
    ),
    (
        "a helper fills the group",
        "",
        r"
    x: List[Int] = List[Int].new()
    g: ScopedThreadGroup[Fill] = ScopedThreadGroup[Fill].new()
    into(ref g, ref x)
    x.add(1)
",
        "E101",
    ),
    (
        "a helper fills the group, then join",
        "",
        r"
    x: List[Int] = List[Int].new()
    g: ScopedThreadGroup[Fill] = ScopedThreadGroup[Fill].new()
    into(ref g, ref x)
    @move(g).join()
    x.add(1)
",
        "",
    ),
    (
        "a group through a ref local",
        "",
        r"
    x: List[Int] = List[Int].new()
    g: ScopedThreadGroup[Fill] = ScopedThreadGroup[Fill].new()
    r: ref ScopedThreadGroup[Fill] = ref g
    r.start(Fill { list = ref x })
    x.add(1)
",
        "E101",
    ),
    (
        "a group through a ref local, then join",
        "",
        r"
    x: List[Int] = List[Int].new()
    g: ScopedThreadGroup[Fill] = ScopedThreadGroup[Fill].new()
    r: ref ScopedThreadGroup[Fill] = ref g
    r.start(Fill { list = ref x })
    n: Int = r.get_count()
    @move(g).join()
    x.add(1)
",
        "",
    ),
    (
        "a group through a ref local gets what drops first",
        "",
        r"
    g: ScopedThreadGroup[Fill] = ScopedThreadGroup[Fill].new()
    r: ref ScopedThreadGroup[Fill] = ref g
    if true {
        x: List[Int] = List[Int].new()
        r.start(Fill { list = ref x })
    }
",
        "E080",
    ),
    (
        "a group in a field behind a parameter",
        "w: ref Crew, x: ref List[Int]",
        r"
    w.group.start(Fill { list = ref x })
    x.add(1)
",
        "E101",
    ),
    (
        "a group behind a field",
        "w: Lead, x: ref List[Int]",
        r"
    w.group.start(Fill { list = ref x })
    x.add(1)
",
        "E101",
    ),
    (
        "a group behind a field gets what drops",
        "w: Lead",
        r"
    x: List[Int] = List[Int].new()
    w.group.start(Fill { list = ref x })
",
        "E080",
    ),
    (
        "a part lends to another",
        "w: ref Crew",
        r"
    w.group.start(Fill { list = ref w.list })
",
        "E080",
    ),
    (
        "a part of a local lends to another",
        "",
        r"
    w: Crew = Crew { group = ScopedThreadGroup[Fill].new(), list = List[Int].new() }
    w.group.start(Fill { list = ref w.list })
",
        "E080",
    ),
    (
        "a group behind a local field",
        "",
        r"
    x: List[Int] = List[Int].new()
    g: ScopedThreadGroup[Fill] = ScopedThreadGroup[Fill].new()
    w: Lead = Lead { group = ref g }
    w.group.start(Fill { list = ref x })
    x.add(1)
",
        "E101",
    ),
    (
        "a group behind a local field, then join",
        "",
        r"
    x: List[Int] = List[Int].new()
    g: ScopedThreadGroup[Fill] = ScopedThreadGroup[Fill].new()
    w: Lead = Lead { group = ref g }
    w.group.start(Fill { list = ref x })
    @move(g).join()
    x.add(1)
",
        "",
    ),
    (
        "a helper through a field",
        "w: Lead, x: ref List[Int]",
        r"
    into(ref w.group, ref x)
    x.add(1)
",
        "E101",
    ),
];

#[test]
fn a_running_job_has_what_it_borrows() {
    let dir = std::env::temp_dir().join(format!("lilac-loans-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let cases: Vec<(usize, &Case)> = CASES.iter().enumerate().collect();
    let failures: Vec<String> = support::parallel(&cases, |(index, case)| {
        let (what, params, body, code) = case;
        let file = dir.join(format!("case{index}.lilac"));
        let program = format!("{PRELUDE}\ncase: function ({params}) nothing {{{body}}}\n");
        std::fs::write(&file, program).expect("writes the program");
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .arg("check")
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
        let right = if code.is_empty() {
            found.is_empty() && out.status.success()
        } else {
            found == [*code]
        };
        (!right).then(|| format!("{what}: expected `{code}`, found {found:?}\n{text}"))
    })
    .into_iter()
    .flatten()
    .collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
