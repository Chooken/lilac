//! A reference keeps its place (`E099`; rule 3 of
//! `docs/memory-safety-plan.md`): nothing replaces or moves what one points
//! into while it is still used, and what a call stores is known (`E080`).
//! Each case is one function, checked against `Standard`, and the error it
//! must give, or none.

mod support;

use std::path::Path;
use std::process::Command;

const PRELUDE: &str = r#"
using Standard
using Standard.Collections
using Standard.Sync as Sync
using Standard.Io

Item: structure { name: String size: Int }
Player: structure {
    name: String
    hp: Int
    items: List[Item]
    slot: Slot
    rename: function (self) nothing { self.name = String.new("b") }
    hurt: function (self) nothing { self.hp -= 1 }
    first_item: function (self) item: ref Item { item = ref self.items.get(0) }
    pick_up: function (self) nothing { self.items.add(make_item()) }
    reset: function (self) nothing { self = make() }
}
Slot: either { Empty Held: Item }
Tree: structure {
    value: Int
    children: List[Tree]
    child: function (self, i: Int) tree: ref Tree { tree = ref self.children.get(i) }
    grow: function (self) nothing { self.children.add(Tree { value = 1, children = List[Tree].new() }) }
}
World: structure {
    players: List[Player]
    log: List[String]
    note: function (self) nothing { self.log.add(String.new("n")) }
    spawn: function (self) nothing { self.players.add(make()) }
    maybe_spawn: function (self, n: Int) nothing { if n > 0 { self.spawn() self.maybe_spawn(n - 1) } }
}
Spot: scoped structure {
    item: ref Item
    set: function (self, item: ref Item) nothing { self.item = ref item }
    look: function (self, item: ref Item) nothing { item.size = 1 }
}
Keep: scoped structure {
    view: MemoryView[Int]
    set: function (self, view: MemoryView[Int]) nothing { self.view = view }
}
make_item: function () item: Item { item = Item { name = String.new("i"), size = 1 } }
make: function () player: Player { player = Player { name = String.new("a"), hp = 1, items = List[Item].new(), slot = .Empty } }
yes: function () Bool => true
use_int: function (n: Int) nothing {}
add_one: function (list: ref List[Int]) nothing { list.add(1) }
both: function (list: ref List[Int], n: ref Int) nothing { list.add(1) n = 2 }
count_of: function (list: readonly List[Int]) Int => list.get_count()
swap: function (a: ref Player, b: ref Player) nothing {
    held: Player = @read(ref a)
    @write(ref a, @read(ref b))
    @write(ref b, held)
}
keep_box: function (box: Box[Int]) nothing {}
run: function (f: ref function (list: ref List[Int]) nothing, list: ref List[Int]) nothing { f(ref list) }
each: function (list: ref List[Int], work: scoped function (ref Int) nothing) nothing {
    work(ref list.get(0))
}
forward: function (list: ref List[Int], work: scoped function (ref Int) nothing) nothing {
    each(ref list, work)
}
after: function (list: ref List[Int], work: scoped function () nothing) nothing {
    item: ref Int = ref list.get(0)
    work()
    use_int(item)
}
call: function (work: scoped function () nothing) nothing { work() }
drain: function (n: ref Int) nothing { NUMBERS.clear() n = 1 }
drain_others: function (n: ref Int) nothing { OTHERS.clear() n = 1 }
Lists: scoped structure {
    first: ref List[Int]
    second: ref List[Int]
    of: function (first: ref List[Int], second: ref List[Int]) lists: Lists {
        lists = Lists { first = ref first, second = ref second }
    }
    empty_second: function (self) nothing {
        item: ref Int = ref self.first.get(0)
        self.second.clear()
        use_int(item)
    }
}
NUMBERS: List[Int] = List[Int].new()
OTHERS: List[Int] = List[Int].new()
WORLD: World = World { players = List[Player].new(), log = List[String].new() }
LOCKED: Sync.Mutex[List[Int]] = Sync.Mutex[List[Int]].new(List[Int].new())
COUNT: Int = 0
PACE: Slot = .Empty
grow_numbers: function () nothing { NUMBERS.add(1) }
grow_deeper: function (n: Int) nothing { if n > 0 { grow_numbers() grow_deeper(n - 1) } }
grow_others: function () nothing { OTHERS.add(1) }
bump: function () nothing { COUNT += 1 }
number_at: function (i: Int) n: ref Int { n = ref NUMBERS.get(i) }
Table: structure { call: ref function () nothing }
Holder: scoped structure {
    n: ref Int
    aim: function (self) nothing { self.n = ref NUMBERS.get(0) }
}
main: function () nothing {}
"#;

/// What it is, the declaration, and the one error's code (empty: it checks).
type Case = (&'static str, &'static str, &'static str);

const CASES: &[Case] = &[
    (
        "a closure over a list and a reference into it",
        r"
case: function () nothing {
    nums: List[Int] { 1, 2 }
    first: ref Int = ref nums.get(0)
    call({ nums.clear() use_int(first) })
}
",
        "E099",
    ),
    (
        "a closure over a reference and another list",
        r"
case: function () nothing {
    nums: List[Int] { 1, 2 }
    other: List[Int] = .new()
    first: ref Int = ref nums.get(0)
    call({ other.clear() other.add(first) use_int(first) })
}
",
        "",
    ),
    (
        "a closure over two lists of one value",
        r#"
case: function () nothing {
    world: World = World { players = .new(), log = .new() }
    line: ref String = ref world.log.get(0)
    call({ world.players.clear() line.add("x") })
}
"#,
        "",
    ),
    (
        "a closure that clears the list of a value it reads from",
        r#"
case: function () nothing {
    world: World = World { players = .new(), log = .new() }
    line: ref String = ref world.log.get(0)
    call({ world.log.clear() line.add("x") })
}
"#,
        "E099",
    ),
    (
        "a capture that comes before the list it is called over",
        r#"
case: function () nothing {
    other: List[Int] = .new()
    world: World = World { players = .new(), log = .new() }
    world.log.for_each((line) { other.add(1) world.log.clear() line.add("x") })
}
"#,
        "E099",
    ),
    (
        "one list in two fields of a scoped value",
        r"
case: function () nothing {
    nums: List[Int] { 1, 2 }
    lists: Lists { first = ref nums, second = ref nums }
    lists.empty_second()
}
",
        "E099",
    ),
    (
        "one list in two fields, set by a function",
        r"
case: function () nothing {
    nums: List[Int] { 1, 2 }
    lists: Lists = .of(ref nums, ref nums)
    lists.empty_second()
}
",
        "E099",
    ),
    (
        "two lists in two fields",
        r"
case: function () nothing {
    nums: List[Int] { 1, 2 }
    other: List[Int] = .new()
    lists: Lists = .of(ref nums, ref other)
    lists.empty_second()
}
",
        "",
    ),
    (
        "a named function clearing the global it is called over",
        r"
case: function () nothing {
    NUMBERS.for_each(ref drain)
}
",
        "E099",
    ),
    (
        "a named function clearing another global",
        r"
case: function () nothing {
    NUMBERS.for_each(ref drain_others)
}
",
        "",
    ),
    (
        "a pair used after its key was removed",
        r"
case: function () nothing {
    ages: Map[Int, Int] = .new()
    walk: MapIterator[Int, Int] = ages.iterator()
    loop if walk.next() -> pair: KeyValue[Int, Int] { ages.remove(pair.key) use_int(pair.value) }
}
",
        "E099",
    ),
    (
        "a pair used after a key was added",
        r"
case: function () nothing {
    ages: Map[Int, Int] = .new()
    walk: MapIterator[Int, Int] = ages.iterator()
    loop if walk.next() -> pair: KeyValue[Int, Int] { ages.add(1, 2) pair.value = 3 }
}
",
        "E099",
    ),
    (
        "removing a pair after its last use",
        r"
case: function () nothing {
    ages: Map[Int, Int] = .new()
    walk: MapIterator[Int, Int] = ages.iterator()
    loop if walk.next() -> pair: KeyValue[Int, Int] { pair.value += 1 ages.remove(pair.key) }
}
",
        "",
    ),
    (
        "a pool's value used after it was removed",
        r#"
case: function () nothing {
    pool: Pool[String] = .new()
    walk: PoolIterator[String] = pool.iterator()
    loop if walk.next() -> item: PoolItem[String] { pool.remove(item.handle) item.value.add("x") }
}
"#,
        "E099",
    ),
    (
        "reading the list and changing the item and a different list",
        r"
case: function () nothing {
    nums: List[Int] { 1, 2 }
    other: List[Int] = .new()
    nums.for_each((n) { other.add(nums.get_count()) n += 1 })
}
",
        "",
    ),
    (
        "a callback cannot free a string on loan",
        r#"
case: function () nothing {
    names: List[String] = .new()
    names.add("a string that is long enough for the heap")
    names.for_each((name) { names.clear() print_line(name) })
}
"#,
        "E099",
    ),
    (
        "clearing the list from a callback",
        r"
case: function () nothing {
    nums: List[Int] { 1, 2 }
    nums.for_each((n) { nums.clear() use_int(n) })
}
",
        "E099",
    ),
    (
        "growing the list from a callback",
        r"
case: function () nothing {
    nums: List[Int] { 1, 2 }
    nums.for_each((n) { nums.add(2) use_int(n) })
}
",
        "E099",
    ),
    (
        "removing from the list behind a view",
        r"
case: function () nothing {
    nums: List[Int] { 1, 2 }
    nums.view().for_each((n) { nums.remove(0) use_int(n) })
}
",
        "E099",
    ),
    (
        "changing the list from the comparator",
        r"
case: function () nothing {
    nums: List[Int] { 1, 2 }
    nums.sort_by((a, b) before: Bool { nums.clear() before = a < b })
}
",
        "E099",
    ),
    (
        "changing a global list from its callback",
        r"
case: function () nothing {
    NUMBERS.for_each((n) { NUMBERS.clear() use_int(n) })
}
",
        "E099",
    ),
    (
        "changing an array element from a callback",
        r#"
case: function () nothing {
    a: Array[String, 2] { "one", "two" }
    a.for_each((s) { a.get(0) = "new" print_line(s) })
}
"#,
        "E099",
    ),
    (
        "forwarding a callback",
        r"
case: function () nothing {
    nums: List[Int] { 1, 2 }
    forward(ref nums, (n) { nums.clear() use_int(n) })
}
",
        "E099",
    ),
    (
        "using a reference after the callback",
        r"
case: function () nothing {
    nums: List[Int] { 1, 2 }
    after(ref nums, { nums.clear() })
}
",
        "E099",
    ),
    (
        "an array's element replaced under what points into it",
        r"
case: function () nothing {
    names: Array[List[Int], 2] = .from((index: Int) => List[Int].new())
    names.get(0).add(1)
    first: ref Int = ref names.get(0).get(0)
    names.get(1) = List[Int].new()
    first = 2
}
",
        "E099",
    ),
    (
        "an array's element itself replaced: the place stays",
        r#"
case: function () nothing {
    names: Array[String, 2] = .filled(String.new("a"))
    first: ref String = ref names.get(0)
    names.get(0) = String.new("b")
    first.add("c")
}
"#,
        "",
    ),
    (
        "add under a view's element",
        r"
case: function () nothing {
    n: List[String] = List[String].new()
    view: MemoryView[String] = n.view()
    first: readonly String = view.next() else { return }
    n.add(first)
    n.add(first)
}
",
        "E099",
    ),
    (
        "add while a view goes on, each element used before",
        r"
case: function () nothing {
    n: List[String] = List[String].new()
    view: MemoryView[String] = n.view()
    loop if view.next() -> each: readonly String { n.add(each) }
}
",
        "",
    ),
    (
        "add under an element",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    n.add(1)
    first = 2
}
",
        "E099",
    ),
    (
        "add, the element not used after",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    first = 2
    n.add(1)
}
",
        "",
    ),
    (
        "taken again after",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    n.add(1)
    first = ref n.get(0)
    first = 2
}
",
        "",
    ),
    (
        "a copy of the element",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: Int = n.get(0)
    n.add(1)
    use_int(first)
}
",
        "",
    ),
    (
        "reading beside it",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    use_int(count_of(n))
    use_int(n.get(1))
    first = 2
}
",
        "",
    ),
    (
        "writing another element",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    n.get(1) = 5
    first = 2
}
",
        "",
    ),
    (
        "two elements changed",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    second: ref Int = ref n.get(1)
    first = 2
    second = 3
    first = 4
}
",
        "",
    ),
    (
        "clear",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    n.clear()
    first = 2
}
",
        "E099",
    ),
    (
        "pop",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    if n.pop() -> last: Int { use_int(last) }
    first = 2
}
",
        "E099",
    ),
    (
        "remove",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    n.remove(0)
    first = 2
}
",
        "E099",
    ),
    (
        "the whole list replaced",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    n = List[Int].new()
    first = 2
}
",
        "E099",
    ),
    (
        "through a function",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    add_one(ref n)
    first = 2
}
",
        "E099",
    ),
    (
        "through a function value",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    run(ref add_one, ref n)
    first = 2
}
",
        "E099",
    ),
    (
        "through a reference to the list",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    r: ref List[Int] = ref n
    first: ref Int = ref n.get(0)
    r.add(1)
    first = 2
}
",
        "E099",
    ),
    (
        "from a reference, changed by name",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    r: ref List[Int] = ref n
    first: ref Int = ref r.get(0)
    n.add(1)
    first = 2
}
",
        "E099",
    ),
    (
        "the list by reference survives",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    r: ref List[Int] = ref n
    n.add(1)
    r.add(2)
    n.add(3)
    use_int(r.get_count())
}
",
        "",
    ),
    (
        "a view survives",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    v: MemoryView[Int] = n.view()
    n.add(1)
    use_int(v.get_count())
}
",
        "",
    ),
    (
        "an element of a view does not",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    v: MemoryView[Int] = n.view()
    first: readonly Int = ref v.read(0)
    n.add(1)
    use_int(first)
}
",
        "E099",
    ),
    (
        "both arguments of one call",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    both(ref n, ref n.get(0))
}
",
        "E099",
    ),
    (
        "swap of two elements",
        r"
case: function () nothing {
    a: List[Player] = List[Player].new()
    swap(ref a.get(0), ref a.get(1))
}
",
        "",
    ),
    (
        "a field written",
        r#"
case: function () nothing {
    p: Player = make()
    name: ref String = ref p.name
    p.name = String.new("c")
    name.add("d")
}
"#,
        "",
    ),
    (
        "the whole written, a field held",
        r#"
case: function () nothing {
    p: Player = make()
    name: ref String = ref p.name
    p = make()
    name.add("d")
}
"#,
        "",
    ),
    (
        "the whole written, an item held",
        r"
case: function () nothing {
    p: Player = make()
    item: ref Item = ref p.first_item()
    p = make()
    item.size = 2
}
",
        "E099",
    ),
    (
        "a method that replaces itself",
        r"
case: function () nothing {
    p: Player = make()
    item: ref Item = ref p.first_item()
    p.reset()
    item.size = 2
}
",
        "E099",
    ),
    (
        "a method that changes another field",
        r"
case: function () nothing {
    p: Player = make()
    item: ref Item = ref p.first_item()
    p.rename()
    p.hurt()
    item.size = 2
}
",
        "",
    ),
    (
        "a method that grows its list",
        r"
case: function () nothing {
    p: Player = make()
    item: ref Item = ref p.first_item()
    p.pick_up()
    item.size = 2
}
",
        "E099",
    ),
    (
        "a name in one element, a reference to another",
        r#"
case: function () nothing {
    w: World = World { players = List[Player].new(), log = List[String].new() }
    a: ref Player = ref w.players.get(0)
    b: ref Player = ref w.players.get(1)
    b.name = String.new("x")
    a.hp = 1
}
"#,
        "",
    ),
    (
        "items of one element, a reference to another",
        r"
case: function () nothing {
    w: World = World { players = List[Player].new(), log = List[String].new() }
    a: ref Player = ref w.players.get(0)
    b: ref Player = ref w.players.get(1)
    b.pick_up()
    a.hp = 1
}
",
        "",
    ),
    (
        "an unrelated list of the same value",
        r"
case: function () nothing {
    w: World = World { players = List[Player].new(), log = List[String].new() }
    a: ref Player = ref w.players.get(0)
    w.note()
    a.hp = 1
}
",
        "",
    ),
    (
        "the list it is in, two calls down",
        r"
case: function () nothing {
    w: World = World { players = List[Player].new(), log = List[String].new() }
    a: ref Player = ref w.players.get(0)
    w.spawn()
    a.hp = 1
}
",
        "E099",
    ),
    (
        "a recursive change",
        r"
case: function () nothing {
    w: World = World { players = List[Player].new(), log = List[String].new() }
    a: ref Player = ref w.players.get(0)
    w.maybe_spawn(3)
    a.hp = 1
}
",
        "E099",
    ),
    (
        "through itself",
        r#"
case: function () nothing {
    w: World = World { players = List[Player].new(), log = List[String].new() }
    a: ref Player = ref w.players.get(0)
    a.pick_up()
    a.name = String.new("x")
    a.reset()
    a.hp = 1
}
"#,
        "",
    ),
    (
        "its own item, changed through it",
        r"
case: function () nothing {
    w: World = World { players = List[Player].new(), log = List[String].new() }
    a: ref Player = ref w.players.get(0)
    item: ref Item = ref a.first_item()
    a.pick_up()
    item.size = 1
}
",
        "E099",
    ),
    (
        "down a tree",
        r"
case: function () nothing {
    t: Tree = Tree { value = 0, children = List[Tree].new() }
    c: ref Tree = ref t.child(0)
    c = ref c.child(0)
    c.grow()
    c.value = 1
}
",
        "",
    ),
    (
        "a parent after its child grew",
        r"
case: function () nothing {
    t: Tree = Tree { value = 0, children = List[Tree].new() }
    c: ref Tree = ref t.child(0)
    d: ref Tree = ref c.child(0)
    d.grow()
    c.value = 1
}
",
        "",
    ),
    (
        "a child after its parent grew",
        r"
case: function () nothing {
    t: Tree = Tree { value = 0, children = List[Tree].new() }
    c: ref Tree = ref t.child(0)
    d: ref Tree = ref c.child(0)
    c.grow()
    d.value = 1
}
",
        "E099",
    ),
    (
        "a payload, another variant set",
        r"
case: function () nothing {
    p: Player = make()
    match p.slot {
        .Held -> item: ref Item {
            p.slot = .Empty
            item.size = 1
        }
    }
}
",
        "E099",
    ),
    (
        "a payload, used first",
        r"
case: function () nothing {
    p: Player = make()
    match p.slot {
        .Held -> item: ref Item {
            item.size = 1
            p.slot = .Empty
        }
    }
}
",
        "",
    ),
    (
        "a payload changed in place",
        r#"
case: function () nothing {
    p: Player = make()
    match p.slot {
        .Held -> item: ref Item {
            item.name = String.new("z")
            item.size = 1
        }
    }
}
"#,
        "",
    ),
    (
        "on one path",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    if yes() {
        n.add(1)
    }
    first = 2
}
",
        "E099",
    ),
    (
        "on a path that ends",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    if yes() {
        n.add(1)
        return
    }
    first = 2
}
",
        "",
    ),
    (
        "in a loop, the next time round",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref n.get(0)
    i: Int = 0
    loop if i < 3 {
        first = i
        n.add(i)
        i += 1
    }
}
",
        "E099",
    ),
    (
        "in a loop, taken each time",
        r"
case: function () nothing {
    n: List[Int] = List[Int].new()
    i: Int = 0
    loop if i < 3 {
        first: ref Int = ref n.get(0)
        first = i
        n.add(i)
        i += 1
    }
}
",
        "",
    ),
    (
        "a map's value, another key set",
        r"
case: function () nothing {
    m: Map[Int, Int] = Map[Int, Int].new()
    m.add(1, 1)
    v: ref Int = m.get(1) else { return }
    m.add(2, 2)
    v = 3
}
",
        "E099",
    ),
    (
        "a string's characters",
        r#"
case: function () nothing {
    s: String = String.new("abc")
    v: StringByteView = s.bytes()
    s.add("d")
    use_int(v.get_count())
}
"#,
        "",
    ),
    (
        "moved with `@move`",
        r"
case: function () nothing {
    b: Box[Int] = Box[Int].new(1)
    r: ref Int = ref b.value()
    keep_box(@move(b))
    r = 2
}
",
        "E099",
    ),
    (
        "moved with `@move`, used first",
        r"
case: function () nothing {
    b: Box[Int] = Box[Int].new(1)
    r: ref Int = ref b.value()
    r = 2
    keep_box(@move(b))
}
",
        "",
    ),
    (
        "stored in a scoped value, then broken",
        r"
case: function () nothing {
    p: Player = make()
    other: Item = make_item()
    s: Spot = Spot { item = ref other }
    s.set(ref p.first_item())
    p.pick_up()
    s.item.size = 1
}
",
        "E099",
    ),
    (
        "given to one that stores nothing",
        r"
case: function () nothing {
    p: Player = make()
    other: Item = make_item()
    s: Spot = Spot { item = ref other }
    s.look(ref p.first_item())
    p.pick_up()
    s.item.size = 1
}
",
        "",
    ),
    (
        "stored in one that outlives it",
        r"
case: function () nothing {
    other: Item = make_item()
    s: Spot = Spot { item = ref other }
    if yes() {
        mine: Item = make_item()
        s.set(ref mine)
    }
    s.item.size = 1
}
",
        "E080",
    ),
    (
        "a view of a local, stored through a `ref` parameter",
        r"
case: function (v: ref Keep) nothing {
    n: List[Int] = List[Int].new()
    v.set(n.view())
}
",
        "E080",
    ),
    (
        "a view of a local, stored through a reference",
        r"
case: function (v: ref Keep) nothing {
    n: List[Int] = List[Int].new()
    r: ref Keep = ref v
    r.set(n.view())
}
",
        "E080",
    ),
    (
        "a view of a parameter, stored",
        r"
case: function (v: ref Keep, n: ref List[Int]) nothing {
    v.set(n.view())
}
",
        "",
    ),
    (
        "a parameter's element, the parameter changed",
        r"
case: function (n: ref List[Int]) nothing {
    first: ref Int = ref n.get(0)
    n.add(1)
    first = 2
}
",
        "E099",
    ),
    (
        "two parameters",
        r"
case: function (a: ref List[Int], b: ref List[Int]) nothing {
    first: ref Int = ref a.get(0)
    b.add(1)
    first = 2
}
",
        "",
    ),
    (
        "a value of an inner block, given to one that stores nothing",
        r"
case: function () nothing {
    other: Item = make_item()
    s: Spot = Spot { item = ref other }
    if yes() {
        shared: Shared[Item] = Shared[Item].new(make_item())
        s.look(ref shared.value())
    }
    s.item.size = 1
}
",
        "",
    ),
    (
        "a global's element, the global grown",
        r"
case: function () nothing {
    first: ref Int = ref NUMBERS.get(0)
    NUMBERS.add(1)
    first = 2
}
",
        "E099",
    ),
    (
        "a global's element, grown by a function",
        r"
case: function () nothing {
    first: ref Int = ref NUMBERS.get(0)
    grow_numbers()
    first = 2
}
",
        "E099",
    ),
    (
        "a global's element, grown far below",
        r"
case: function () nothing {
    first: ref Int = ref NUMBERS.get(0)
    grow_deeper(2)
    first = 2
}
",
        "E099",
    ),
    (
        "a global's element, another global grown",
        r"
case: function () nothing {
    first: ref Int = ref NUMBERS.get(0)
    grow_others()
    OTHERS.clear()
    bump()
    first = 2
}
",
        "",
    ),
    (
        "a global's element, used before",
        r"
case: function () nothing {
    first: ref Int = ref NUMBERS.get(0)
    first = 2
    grow_numbers()
}
",
        "",
    ),
    (
        "a global's element, a local list grown",
        r#"
case: function () nothing {
    n: List[Int] = List[Int].new()
    first: ref Int = ref NUMBERS.get(0)
    n.add(1)
    print_line($"{n.get_count()}")
    first = 2
}
"#,
        "",
    ),
    (
        "a global's element from a function",
        r"
case: function () nothing {
    first: ref Int = ref number_at(0)
    grow_numbers()
    first = 2
}
",
        "E099",
    ),
    (
        "a global's element from a function, another grown",
        r"
case: function () nothing {
    first: ref Int = ref number_at(0)
    grow_others()
    first = 2
}
",
        "",
    ),
    (
        "a global replaced",
        r"
case: function () nothing {
    first: ref Int = ref NUMBERS.get(0)
    NUMBERS = List[Int].new()
    first = 2
}
",
        "E099",
    ),
    (
        "a global's field, its sibling grown",
        r"
case: function () nothing {
    p: ref Player = ref WORLD.players.get(0)
    WORLD.note()
    p.hurt()
}
",
        "",
    ),
    (
        "a global's field, itself grown",
        r"
case: function () nothing {
    p: ref Player = ref WORLD.players.get(0)
    WORLD.spawn()
    p.hurt()
}
",
        "E099",
    ),
    (
        "a global number written",
        r"
case: function () nothing {
    n: ref Int = ref COUNT
    bump()
    COUNT = 4
    n += 1
}
",
        "",
    ),
    (
        "a global either under its payload",
        r"
case: function () nothing {
    match PACE {
        .Held -> item: ref Item {
            PACE = .Empty
            item.size = 2
        }
        .Empty {}
    }
}
",
        "E099",
    ),
    (
        "a function value that grows a global",
        r"
case: function () nothing {
    first: ref Int = ref NUMBERS.get(0)
    table: Table = Table { call = ref grow_numbers }
    table.call()
    first = 2
}
",
        "E099",
    ),
    (
        "a global given to what grows it by itself",
        r"
case: function () nothing {
    both(ref OTHERS, ref NUMBERS.get(0))
}
",
        "",
    ),
    (
        "a global and its element in one call",
        r"
case: function () nothing {
    both(ref NUMBERS, ref NUMBERS.get(0))
}
",
        "E099",
    ),
    (
        "a global's element stored by a method",
        r"
case: function () nothing {
    n: Int = 1
    h: Holder = Holder { n = ref n }
    h.aim()
    grow_numbers()
    h.n = 2
}
",
        "E099",
    ),
    (
        "a locked global, used through its guard",
        r"
case: function () nothing {
    guard: Sync.MutexGuard[List[Int]] = LOCKED.lock()
    guard.value().add(1)
    first: ref Int = ref guard.value().get(0)
    bump()
    first = 2
}
",
        "",
    ),
    (
        "a locked global, grown under its element",
        r"
case: function () nothing {
    guard: Sync.MutexGuard[List[Int]] = LOCKED.lock()
    first: ref Int = ref guard.value().get(0)
    guard.value().add(1)
    first = 2
}
",
        "E099",
    ),
    (
        "a writer in a structure",
        r"
Log: structure { out: Writer }
case: function () nothing {}
",
        "E072",
    ),
    (
        "a writer in a list",
        r"
case: function (file: ref File) nothing {
    writers: List[Writer] = List[Writer].new()
    writers.add(file.writer())
}
",
        "E042",
    ),
    (
        "a writer handed back over a local file",
        r"
case: function () out: Writer {
    file: File = File.standard_output()
    out = file.writer()
}
",
        "E080",
    ),
    (
        "a writer handed back over a given file",
        r"
case: function (file: ref File) out: Writer {
    out = file.writer()
}
",
        "",
    ),
    (
        "a writer used after its file moved",
        r"
close: function (file: File) nothing {}
case: function () nothing {
    file: File = File.standard_output()
    out: Writer = file.writer()
    close(@move(file))
    out.flush() else { return }
}
",
        "E080",
    ),
    (
        "a buffered writer over a file, used in place",
        r#"
case: function (file: ref File) nothing {
    buffered: BufferedWriter = BufferedWriter.over(file.writer(), false)
    out: Writer = buffered.writer()
    out.write_line("hi") else { return }
    out.flush() else { return }
}
"#,
        "",
    ),
    (
        "a formatter over text that is replaced",
        r#"
sink: function (text: ref String, bytes: UnsafeSlice[Byte]) nothing {}
case: function () nothing {
    out: Formatter = make_out()
    out.write("a")
}
make_out: function () out: Formatter {
    text: String = ""
    out = Formatter.over[String](ref text, ref sink)
}
"#,
        "E080",
    ),
];

#[test]
fn a_reference_keeps_its_place() {
    let dir = std::env::temp_dir().join(format!("lilac-stays-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let cases: Vec<(usize, &Case)> = CASES.iter().enumerate().collect();
    let failures: Vec<String> = support::parallel(&cases, |(index, case)| {
        let (what, code_text, code) = case;
        let file = dir.join(format!("case{index}.lilac"));
        let program = format!("{PRELUDE}\n{code_text}");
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
