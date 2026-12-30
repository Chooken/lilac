//! References point somewhere, and never at what is gone (`E080`; rule 2 of
//! `docs/memory-safety-plan.md`), and a value never moves by itself out
//! from under one that is still used (`E079`): each case is one function, checked
//! against `Standard`, and the error it must give, or none.

mod support;

use std::path::Path;
use std::process::Command;

const PRELUDE: &str = r#"
using Standard
using Standard.Collections
using Standard.Io

Item: structure { count: Int name: String }
Pair: structure {
    first: Item
    second: Item
    pick: function (self, other: ref Item) item: ref Item { item = ref self.first }
    first_of: function (pair: ref Pair) item: ref Item { item = ref pair.first }
}
Slot: either { Empty Full: Item }
Look: scoped structure { item: ref Item }
Holder: structure { data: unsafe ref Item }
make: function () item: Item { item = Item { count = 1, name = String.new("a") } }
yes: function () Bool => true
either_of: function (a: ref Item, b: ref Item) item: ref Item { item = ref a }
find: function (items: ref List[Item]) item: ref Item else nothing {
    if items.get_count() == 0 { fail }
    item = ref items.get(0)
}
total: Int = 0
Handle: structure {
    id: Int
    name: String
    bump: function (self) nothing { self.id += 1 }
    kept: function (self: ref Handle) nothing { self.id += 1 }
    id_ref: function (self) id: ref Int { id = ref self.id }
    pointer: function (self) Pointer => Pointer { at = ref self }
    raw: function (self) ref unknown => ref self as ref unknown
    @on_drop: function (self) nothing {}
}
Pointer: structure {
    at: unsafe ref Handle
    get_id: function (self) Int => self.at.id
}
Watcher: structure {
    at: unsafe ref Handle
    @on_drop: function (self) nothing {}
}
Spot: scoped structure { at: ref Handle }
Maybe: either { None Some: Handle }
open_handle: function () handle: Handle { handle = Handle { id = 1, name = String.new("h") } }
keep: function (handle: Handle) nothing {}
Shelf: scoped structure {
    items: List[Int]
    view: function (self) MemoryView[Int] => self.items.view()
    first: function (self) first: ref Int { first = ref self.items.get(0) }
}
shelf: function () Shelf => Shelf { items = List[Int].new() }
change: function (handle: ref Handle) nothing { handle.id = 2 }
both: function (a: ref Handle, b: Handle) nothing {}
use_id: function (id: Int) nothing {}
Reg: structure { at: unsafe ref Handle }
registry: Optional[Reg] = .None
named: function () String => String.new("a name")
same: function (name: readonly String) readonly String => ref name
numbers: function () items: List[Int] { items = List[Int].new() }
use_view: function (view: MemoryView[Int]) nothing {}
Guard: scoped structure {
    at: ref Handle
    id: function (self) id: ref Int { id = ref self.at.id }
    text: function (self) String => String.new($"{self.at.id}")
    @on_drop: function (self) nothing {}
}
guard: function (handle: ref Handle) Guard => Guard { at = ref handle }
text_and: function (text: Format, handle: Handle) nothing {}
try_handle: function () handle: Handle else nothing { handle = open_handle() }
try_over: function (items: MemoryView[Int]) view: MemoryView[Int] else nothing { view = items }
main: function () nothing {}
"#;

/// What it is, the declaration, and the one error's code (empty: it checks).
type Case = (&'static str, &'static str, &'static str);

const CASES: &[Case] = &[
    (
        "a new local keeps the temporary its reference points into",
        r"
case: function () nothing {
    id: ref Int = ref open_handle().id_ref()
    use_id(id)
}
",
        "",
    ),
    (
        "an older local is set to a reference into a temporary",
        r"
case: function (id: ref Int) nothing {
    held: ref Int = ref id
    held = ref open_handle().id_ref()
}
",
        "E072",
    ),
    (
        "an out is set to a reference into a temporary",
        r"
case: function () id: ref Int {
    id = ref open_handle().id_ref()
}
",
        "E072",
    ),
    (
        "a `=>` function hands back a reference into a temporary",
        r"
case: function () ref Int => ref open_handle().id_ref()
",
        "E072",
    ),
    (
        "a guard sets an out to a reference into a temporary",
        r"
one: function () items: List[Item] { items = List[Item].new() }
case: function () item: ref Item else nothing {
    item = find(ref one()) else fail
}
",
        "E086",
    ),
    (
        "a guard sets an out to a reference a method made into a temporary",
        r"
Kept: structure {
    item: Optional[Item]
    maybe: function (self) ref Optional[Item] => ref self.item
}
kept: function () kept: Kept { kept = Kept { item = .None } }
case: function () item: ref Item else nothing {
    item = kept().maybe().get_ref() else fail
}
",
        "E080",
    ),
    (
        "a guard in a block sets a variable from around it to one",
        r"
Kept: structure {
    item: Optional[Item]
    maybe: function (self) ref Optional[Item] => ref self.item
}
kept: function () kept: Kept { kept = Kept { item = .None } }
case: function (other: ref Item) nothing {
    item: ref Item = ref other
    if yes() {
        item = kept().maybe().get_ref() else { return }
    }
    count: Int = item.count
}
",
        "E080",
    ),
    (
        "a reference made through a handle that is a temporary",
        r"
case: function (items: ref List[Item]) ref Item => ref items.get_unsafe_slice().get(0)
",
        "",
    ),
    (
        "a local",
        r"
case: function () out: ref Item {
    item: Item = make()
    out = ref item
}
",
        "E080",
    ),
    (
        "a local's field",
        r"
case: function () out: ref Int {
    item: Item = make()
    out = ref item.count
}
",
        "E080",
    ),
    (
        "a local as readonly",
        r"
case: function () out: readonly Item {
    item: Item = make()
    out = ref item
}
",
        "E080",
    ),
    (
        "through a ref local",
        r"
case: function () out: ref Item {
    item: Item = make()
    r: ref Item = ref item
    out = ref r
}
",
        "E080",
    ),
    (
        "a field through a ref local",
        r"
case: function () out: ref Int {
    item: Item = make()
    r: ref Item = ref item
    out = ref r.count
}
",
        "E080",
    ),
    (
        "a by-value parameter",
        r"
case: function (item: Item) out: ref Item {
    out = ref item
}
",
        "E080",
    ),
    (
        "a ref parameter",
        r"
case: function (item: ref Item) out: ref Item {
    out = ref item
}
",
        "",
    ),
    (
        "a field of a ref parameter",
        r"
case: function (item: ref Item) out: ref Int {
    out = ref item.count
}
",
        "",
    ),
    (
        "an element of a local list",
        r"
case: function () out: ref Item {
    items: List[Item] = List[Item].new()
    out = ref items.get(0)
}
",
        "E080",
    ),
    (
        "an element of a given list",
        r"
case: function (items: ref List[Item]) out: ref Item {
    out = ref items.get(0)
}
",
        "",
    ),
    (
        "from a call given a local",
        r"
case: function (a: ref Item) out: ref Item {
    item: Item = make()
    out = ref either_of(ref a, ref item)
}
",
        "E080",
    ),
    (
        "from a static given a local",
        r"
case: function () out: ref Item {
    pair: Pair = Pair { first = make(), second = make() }
    out = ref Pair.first_of(ref pair)
}
",
        "E080",
    ),
    (
        "from a method given a local besides",
        r"
case: function (pair: ref Pair) out: ref Item {
    item: Item = make()
    out = ref pair.pick(ref item)
}
",
        "",
    ),
    (
        "a method of a local",
        r"
case: function (other: ref Item) out: ref Item {
    pair: Pair = Pair { first = make(), second = make() }
    out = ref pair.pick(ref other)
}
",
        "E080",
    ),
    (
        "a capture of a local",
        r#"
case: function () out: ref Item {
    slot: Slot = .Full(make())
    match slot {
        .Full -> item: ref Item {
            out = ref item
        }
    } else {
        @panic("empty")
    }
}
"#,
        "E080",
    ),
    (
        "a capture of a parameter",
        r#"
case: function (slot: ref Slot) out: ref Item {
    match slot {
        .Full -> item: ref Item {
            out = ref item
        }
    } else {
        @panic("empty")
    }
}
"#,
        "",
    ),
    (
        "from a failing call",
        r#"
case: function () out: ref Item {
    items: List[Item] = List[Item].new()
    if find(ref items) -> item: ref Item {
        out = ref item
    } else {
        @panic("none")
    }
}
"#,
        "E080",
    ),
    (
        "a guard on a failing call",
        r#"
case: function () out: ref Item {
    items: List[Item] = List[Item].new()
    item: ref Item = find(ref items) else {
        @panic("none")
    }
    out = ref item
}
"#,
        "E080",
    ),
    (
        "on one path only",
        r"
case: function (given: ref Item) out: ref Item {
    item: Item = make()
    r: ref Item = ref given
    if yes() {
        r = ref item
    }
    out = ref r
}
",
        "E080",
    ),
    (
        "set again before it goes",
        r"
case: function (given: ref Item) out: ref Item {
    item: Item = make()
    r: ref Item = ref item
    r.count = 2
    r = ref given
    out = ref r
}
",
        "",
    ),
    (
        "from an inner block",
        r"
case: function (given: ref Item) nothing {
    r: ref Item = ref given
    if yes() {
        item: Item = make()
        r = ref item
    }
    r.count = 1
}
",
        "E080",
    ),
    (
        "from a later local of the block",
        r"
case: function (given: ref Item) nothing {
    r: ref Item = ref given
    item: Item = make()
    r = ref item
    r.count = 1
}
",
        "",
    ),
    (
        "in a loop",
        r"
case: function (given: ref Item) nothing {
    r: ref Item = ref given
    i: Int = 0
    loop if i < 3 {
        r.count = i
        item: Item = make()
        r = ref item
        i += 1
    }
}
",
        "E080",
    ),
    (
        "in a scoped out",
        r"
case: function () out: Look {
    item: Item = make()
    r: ref Item = ref item
    out = Look { item = ref r }
}
",
        "E080",
    ),
    (
        "out of a scoped local",
        r"
case: function () out: ref Item {
    item: Item = make()
    look: Look = Look { item = ref item }
    out = ref look.item
}
",
        "E080",
    ),
    (
        "out of a scoped parameter",
        r"
case: function (look: Look) out: ref Item {
    out = ref look.item
}
",
        "",
    ),
    (
        "an unsafe field",
        r"
case: function (holder: Holder) out: ref Item {
    out = ref holder.data
}
",
        "",
    ),
    (
        "a box's value",
        r"
case: function () out: ref Item {
    boxed: Box[Item] = Box[Item].new(make())
    out = ref boxed.value()
}
",
        "E080",
    ),
    (
        "a cast by hand",
        r"
case: function () out: ref Item {
    item: Item = make()
    out = ref item as ref unknown as ref Item
}
",
        "",
    ),
    (
        "a global",
        r"
case: function () out: ref Int {
    out = ref total
}
",
        "",
    ),
    (
        "a method's own field",
        r"
Wrap: structure {
    first: Item
    case: function (self) item: ref Item { item = ref self.first }
}
",
        "",
    ),
    (
        "a method's other parameter",
        r"
Wrap: structure {
    first: Item
    case: function (self, other: ref Item) item: ref Item { item = ref other }
}
",
        "E080",
    ),
    (
        "a readonly method's other parameter",
        r"
Wrap: structure {
    first: Item
    case: function (self: readonly Wrap, other: readonly Item) item: readonly Item { item = ref other }
}
",
        "E080",
    ),
    (
        "a method by value",
        r"
Wrap: structure {
    first: Item
    case: function (self: Wrap, other: ref Item) item: ref Item { item = ref other }
}
",
        "",
    ),
    (
        "a method by value, its own field",
        r"
Wrap: structure {
    first: Item
    case: function (self: Wrap) item: ref Item { item = ref self.first }
}
",
        "E080",
    ),
    (
        "a method's own type parameter",
        r"
Chooser: structure {
    seed: Int
    choose[T]: function (self, list: ref List[T]) item: ref T { item = ref list.get(self.seed) }
}
case: function (chooser: ref Chooser, given: ref List[Int]) out: ref Int {
    out = ref chooser.choose[Int](ref given)
}
",
        "",
    ),
    (
        "a method's own type parameter, from a local",
        r"
Chooser: structure {
    seed: Int
    choose[T]: function (self, list: ref List[T]) item: ref T { item = ref list.get(self.seed) }
}
case: function (chooser: ref Chooser) out: ref Int {
    items: List[Int] = List[Int].new()
    out = ref chooser.choose[Int](ref items)
}
",
        "E080",
    ),
    (
        "move: moved after a lone use",
        r"
case: function () nothing {
    a: Handle = open_handle()
    r: ref Handle = ref a
    r.id = 2
    keep(a)
}
",
        "",
    ),
    (
        "move: moved, never used",
        r"
case: function () nothing {
    a: Handle = open_handle()
    r: ref Handle = ref a
    keep(a)
}
",
        "",
    ),
    (
        "move: used after the move",
        r"
case: function () nothing {
    a: Handle = open_handle()
    r: ref Handle = ref a
    keep(a)
    r.id = 2
}
",
        "E079",
    ),
    (
        "move: used after `@move`",
        r"
case: function () nothing {
    a: Handle = open_handle()
    r: ref Handle = ref a
    keep(@move(a))
    r.id = 2
}
",
        "E099",
    ),
    (
        "move: a field's reference used after",
        r"
case: function () nothing {
    a: Handle = open_handle()
    r: ref Int = ref a.id
    keep(a)
    r = 2
}
",
        "E079",
    ),
    (
        "move: through a second reference",
        r"
case: function () nothing {
    a: Handle = open_handle()
    r: ref Handle = ref a
    s: ref Handle = ref r
    keep(a)
    use_id(s.id)
}
",
        "E079",
    ),
    (
        "move: pointed elsewhere first",
        r"
case: function () nothing {
    a: Handle = open_handle()
    b: Handle = open_handle()
    r: ref Handle = ref a
    r = ref b
    keep(a)
    r.id = 2
}
",
        "",
    ),
    (
        "move: pointed elsewhere after",
        r"
case: function () nothing {
    a: Handle = open_handle()
    b: Handle = open_handle()
    r: ref Handle = ref a
    keep(a)
    r = ref b
    r.id = 2
}
",
        "",
    ),
    (
        "move: from a method, used after",
        r"
case: function () nothing {
    a: Handle = open_handle()
    r: ref Int = ref a.id_ref()
    keep(a)
    r = 2
}
",
        "E079",
    ),
    (
        "move: from a method, not used",
        r"
case: function () nothing {
    a: Handle = open_handle()
    r: ref Int = ref a.id_ref()
    r = 2
    keep(a)
}
",
        "",
    ),
    (
        "move: a `ref` parameter lends for the call",
        r"
case: function () nothing {
    a: Handle = open_handle()
    change(ref a)
    keep(a)
}
",
        "",
    ),
    (
        "move: a `self: ref T` method does too",
        r"
case: function () nothing {
    a: Handle = open_handle()
    a.kept()
    a.bump()
    keep(a)
}
",
        "",
    ),
    (
        "move: a handle used after",
        r"
case: function () nothing {
    a: Handle = open_handle()
    p: Pointer = a.pointer()
    keep(a)
    use_id(p.get_id())
}
",
        "E079",
    ),
    (
        "move: a handle not used after",
        r"
case: function () nothing {
    a: Handle = open_handle()
    p: Pointer = a.pointer()
    use_id(p.get_id())
    keep(a)
}
",
        "",
    ),
    (
        "move: a handle written out, used after",
        r"
case: function () nothing {
    a: Handle = open_handle()
    p: Pointer = Pointer { at = ref a }
    keep(a)
    use_id(p.get_id())
}
",
        "E079",
    ),
    (
        "move: a handle set by field, used after",
        r"
case: function () nothing {
    a: Handle = open_handle()
    b: Handle = open_handle()
    p: Pointer = Pointer { at = ref b }
    p.at = ref a
    keep(a)
    use_id(p.get_id())
}
",
        "E079",
    ),
    (
        "move: a copy of a handle used after",
        r"
case: function () nothing {
    a: Handle = open_handle()
    p: Pointer = a.pointer()
    q: Pointer = p
    keep(a)
    use_id(q.get_id())
}
",
        "E079",
    ),
    (
        "move: one whose drop reads it",
        r"
case: function () nothing {
    a: Handle = open_handle()
    w: Watcher = Watcher { at = ref a }
    keep(a)
}
",
        "E079",
    ),
    (
        "move: one whose drop came first",
        r"
case: function () nothing {
    a: Handle = open_handle()
    if yes() {
        w: Watcher = Watcher { at = ref a }
    }
    keep(a)
}
",
        "",
    ),
    (
        "move: an address used after",
        r"
case: function () nothing {
    a: Handle = open_handle()
    p: ref unknown = a.raw()
    keep(a)
    q: ref unknown = p
}
",
        "E079",
    ),
    (
        "move: a scoped value used after",
        r"
case: function () nothing {
    a: Handle = open_handle()
    s: Spot = Spot { at = ref a }
    keep(a)
    use_id(s.at.id)
}
",
        "E080",
    ),
    (
        "move: a scoped value not used after",
        r"
case: function () nothing {
    a: Handle = open_handle()
    s: Spot = Spot { at = ref a }
    use_id(s.at.id)
    keep(a)
}
",
        "",
    ),
    (
        "move: kept in a global",
        r"
case: function () nothing {
    a: Handle = open_handle()
    registry = .Some(Reg { at = ref a })
    keep(a)
}
",
        "E079",
    ),
    (
        "move: two arguments of one call",
        r"
case: function () nothing {
    a: Handle = open_handle()
    both(ref a, a)
}
",
        "E079",
    ),
    (
        "move: on one path, used after",
        r"
case: function () nothing {
    a: Handle = open_handle()
    b: Handle = open_handle()
    r: ref Handle = ref b
    if yes() {
        r = ref a
    }
    keep(a)
    r.id = 2
}
",
        "E079",
    ),
    (
        "move: moved on one path, used after",
        r"
case: function () nothing {
    a: Handle = open_handle()
    r: ref Handle = ref a
    if yes() {
        keep(a)
    }
    r.id = 2
}
",
        "E079",
    ),
    (
        "move: moved on a path that ends",
        r"
case: function () nothing {
    a: Handle = open_handle()
    r: ref Handle = ref a
    if yes() {
        keep(a)
        return
    }
    r.id = 2
}
",
        "",
    ),
    (
        "move: moved in a loop, used next time round",
        r"
case: function () nothing {
    a: Handle = open_handle()
    r: ref Handle = ref a
    loop {
        r.id = 2
        if yes() {
            keep(a)
            a = open_handle()
        }
    }
}
",
        "E079",
    ),
    (
        "move: a capture used after",
        r"
case: function () nothing {
    m: Maybe = .Some(open_handle())
    match m {
        .Some -> h: ref Handle {
            n: Maybe = m
            h.id = 2
        }
    }
}
",
        "E079",
    ),
    (
        "move: a capture not used after",
        r"
case: function () nothing {
    m: Maybe = .Some(open_handle())
    match m {
        .Some -> h: ref Handle {
            h.id = 2
            n: Maybe = m
        }
    }
}
",
        "",
    ),
    (
        "move: an f-string is done with it",
        r#"
case: function () nothing {
    a: Handle = open_handle()
    text: String = String.new($"{a.id} {a.name}")
    keep(a)
}
"#,
        "",
    ),
    (
        "an arm of an argument borrows what it made",
        r#"
case: function (item: ref Item, items: ref List[Int]) nothing {
    print_line(if yes() then item.name else make().name)
    print_line(match item.count { 1 => item.name } else named())
    print_line(if yes() then item.name else if yes() then "none" else named())
    print_line(if yes() then "none" else $"<{named()}>")
    print_line(if yes() then "none" else same(named()))
    use_view(if yes() then items.view() else numbers().view())
    print_line(if yes() then "none" else numbers().view().read(0))
}
"#,
        "",
    ),
    (
        "a new local takes an arm that borrows what it made",
        r"
case: function (item: ref Item, items: ref List[Int]) nothing {
    text: Format = if yes() then item.name else named()
    view: MemoryView[Int] = if yes() then items.view() else numbers().view()
    print_line(text)
    use_view(view)
}
",
        "",
    ),
    (
        "an existing local takes an arm that borrows what it made",
        r#"
case: function (item: ref Item) nothing {
    text: Format = "none"
    text = if yes() then item.name else named()
    print_line(text)
}
"#,
        "E072",
    ),
    (
        "an existing view takes an arm that borrows what it made",
        r"
case: function (items: ref List[Int]) nothing {
    view: MemoryView[Int] = items.view()
    view = match items.get_count() { 0 => numbers().view() } else items.view()
    use_view(view)
}
",
        "E072",
    ),
    (
        "an existing format takes a reference into a temporary",
        r#"
case: function () nothing {
    text: Format = "none"
    text = same(named())
    print_line(text)
}
"#,
        "E072",
    ),
    (
        "a new format takes a reference into a temporary",
        r"
case: function () nothing {
    text: Format = same(named())
    print_line(text)
}
",
        "",
    ),
    (
        "a format in an arm borrows a capture",
        r#"
case: function (name: ref Optional[String]) nothing {
    print_line(match name {
        .Some -> found: String => found
        .None => "none"
    })
}
"#,
        "E080",
    ),
    (
        "a temporary in an arm borrows a capture, and the arm borrows that",
        r#"
case: function () nothing {
    print_line(if try_handle() -> handle: Handle then guard(ref handle).id() else "none")
}
"#,
        "E080",
    ),
    (
        "a temporary in an arm borrows a capture, and nothing of it leaves",
        r#"
case: function () nothing {
    print_line(if try_handle() -> handle: Handle then guard(ref handle).text() else "none")
}
"#,
        "",
    ),
    (
        "a new local takes an arm whose temporary borrows a capture",
        r"
case: function () nothing {
    text: Format = if try_handle() -> handle: Handle then guard(ref handle).id() else named()
    print_line(text)
}
",
        "E080",
    ),
    (
        "what an arm's temporary borrows moves in the same call",
        r#"
case: function () nothing {
    handle: Handle = open_handle()
    text_and(if yes() then guard(ref handle).id() else "none", handle)
}
"#,
        "E079",
    ),
    (
        "what a new local's arm borrows moves before its use",
        r#"
case: function () nothing {
    handle: Handle = open_handle()
    text: Format = if yes() then $"{handle.id} {named()}" else "none"
    keep(@move(handle))
    print_line(text)
}
"#,
        "E080",
    ),
    (
        "what a new local's arm borrows moves before the guard it keeps drops",
        r#"
case: function () nothing {
    handle: Handle = open_handle()
    text: Format = if yes() then guard(ref handle).id() else "none"
    print_line(text)
    keep(@move(handle))
}
"#,
        "E080",
    ),
    (
        "a view into a scoped temporary that owns it",
        r"
case: function (items: ref List[Int]) nothing {
    view: MemoryView[Int] = if yes() then shelf().view() else items.view()
    use_view(view)
    use_view(shelf().view())
}
",
        "",
    ),
    (
        "an older local is set to a view into a scoped temporary that owns it",
        r"
case: function (items: ref List[Int]) nothing {
    view: MemoryView[Int] = items.view()
    view = shelf().view()
    use_view(view)
}
",
        "E072",
    ),
    (
        "an older local is set to a reference into a scoped temporary that owns it",
        r"
case: function (id: ref Int) nothing {
    held: ref Int = ref id
    held = ref shelf().first()
}
",
        "E072",
    ),
    (
        "a capture `if`'s condition chooses a temporary",
        r"
case: function (items: ref List[Int]) nothing {
    if try_over(if yes() then numbers().view() else items.view()) -> view: MemoryView[Int] {
        use_view(view)
    }
    view: MemoryView[Int] = try_over(if yes() then numbers().view() else items.view()) else { return }
    use_view(view)
}
",
        "",
    ),
    (
        "a value `if`'s capture may point into what an arm of its condition made",
        r"
case: function (items: ref List[Int]) nothing {
    count: Int = if try_over(if yes() then numbers().view() else items.view()) -> view: MemoryView[Int] then view.get_count() else 0
}
",
        "E072",
    ),
];

#[test]
fn a_reference_never_outlives_its_value() {
    let dir = std::env::temp_dir().join(format!("lilac-references-{}", std::process::id()));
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
