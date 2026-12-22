//! References point somewhere, and never at what is gone (`E080`; rule 2 of
//! `docs/memory-safety-plan.md`): each case is one function, checked
//! against `Standard`, and the error it must give, or none.

mod support;

use std::path::Path;
use std::process::Command;

const PRELUDE: &str = r#"
using Standard
using Standard.Collections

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
main: function () nothing {}
"#;

/// What it is, the declaration, and the one error's code (empty: it checks).
type Case = (&'static str, &'static str, &'static str);

const CASES: &[Case] = &[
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
