//! Nodes keep their numbers through edits, and none gets another one's.
//!
//! A program is made up here as statements that each know who they are, and changed at
//! random, so what is the same afterwards is known and not worked out.
//!
//! `LILAC_SEED=<number>` makes up other programs, and `LILAC_ROUNDS=<number>` as many times as many.

use std::collections::HashMap;

use lilac_tree::{Known, NodeKind};

/// What `LILAC_SEED` and `LILAC_ROUNDS` say: other made-up code than usual, and how many times as much.
fn asked(name: &str, otherwise: u64) -> u64 {
    std::env::var(name).map_or(otherwise, |text| text.parse().expect("a number"))
}

/// Numbers that only look like chance, the same ones on every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % sides as u64).expect("small")
    }

    fn word(&mut self) -> &'static str {
        ["lamp", "oil", "wick", "count", "speed", "x", "y"][self.roll(7)]
    }
}

#[derive(Clone, Debug)]
enum Form {
    /// `callee(argument, 3)`
    Call(&'static str, &'static str, usize),
    /// `name: Int = value + 3`
    Variable(&'static str, &'static str, usize),
    /// `target = value`
    Assign(&'static str, &'static str),
    /// `if a == 3 { … }`
    If(&'static str, usize, Vec<Statement>),
}

#[derive(Clone, Debug)]
struct Statement {
    who: usize,
    form: Form,
}

/// The statements, and who the next one will be.
struct Program {
    dice: Dice,
    next: usize,
    body: Vec<Statement>,
}

/// Where a statement is in the text, and what it says.
#[derive(Clone, Debug, PartialEq)]
struct Written {
    kind: NodeKind,
    start: usize,
    end: usize,
    text: String,
}

impl Program {
    fn new(seed: u64) -> Self {
        let mut program = Self {
            dice: Dice(seed),
            next: 0,
            body: Vec::new(),
        };
        for _ in 0..12 {
            let statement = program.statement(2);
            program.body.push(statement);
        }
        program
    }

    fn statement(&mut self, depth: usize) -> Statement {
        let (first, second) = (self.dice.word(), self.dice.word());
        let number = self.dice.roll(5);
        let form = match self.dice.roll(if depth > 0 { 8 } else { 6 }) {
            0..=2 => Form::Call(first, second, number),
            3 | 4 => Form::Variable(first, second, number),
            5 => Form::Assign(first, second),
            _ => {
                let count = 1 + self.dice.roll(4);
                let inner = (0..count).map(|_| self.statement(depth - 1)).collect();
                Form::If(first, number, inner)
            }
        };
        self.next += 1;
        Statement {
            who: self.next - 1,
            form,
        }
    }

    /// A list of statements, one of the program's, and a place in it.
    fn list(&mut self) -> &mut Vec<Statement> {
        fn count(body: &[Statement]) -> usize {
            1 + body
                .iter()
                .map(|statement| match &statement.form {
                    Form::If(_, _, inner) => count(inner),
                    _ => 0,
                })
                .sum::<usize>()
        }
        fn find(body: &mut Vec<Statement>, mut at: usize) -> Result<&mut Vec<Statement>, usize> {
            if at == 0 {
                return Ok(body);
            }
            at -= 1;
            for statement in body {
                if let Form::If(_, _, inner) = &mut statement.form {
                    match find(inner, at) {
                        Ok(found) => return Ok(found),
                        Err(rest) => at = rest,
                    }
                }
            }
            Err(at)
        }
        let at = self.dice.roll(count(&self.body));
        find(&mut self.body, at).expect("there are as many")
    }

    fn change(&mut self) -> &'static str {
        let new = self.statement(1);
        let (word, number) = (self.dice.word(), self.dice.roll(9));
        let (kind, first, second) = (self.dice.roll(9), self.dice.roll(100), self.dice.roll(100));
        let who = self.next;
        self.next += 1;
        let list = self.list();
        let at = first % (list.len() + 1);
        if at == list.len() {
            list.push(new);
            return "add";
        }
        let other = second % list.len();
        match kind {
            0 | 1 => {
                list.insert(at, new);
                "insert"
            }
            2 => {
                list.remove(at);
                "remove"
            }
            3 => {
                let moved = list.remove(at);
                list.insert(other.min(list.len()), moved);
                "move"
            }
            4 => {
                list.swap(at, other);
                "swap"
            }
            5 => {
                let inner = vec![list.remove(at)];
                let form = Form::If(word, number, inner);
                list.insert(at, Statement { who, form });
                "wrap"
            }
            6 => {
                if let Form::If(_, _, inner) = &list[at].form {
                    let inner = inner.clone();
                    list.splice(at..=at, inner);
                }
                "unwrap"
            }
            _ => {
                match &mut list[at].form {
                    Form::Call(_, argument, _) => *argument = word,
                    Form::Variable(_, _, old) | Form::If(_, old, _) => *old = number,
                    Form::Assign(_, value) => *value = word,
                }
                "edit"
            }
        }
    }

    fn write(&self) -> (String, HashMap<usize, Written>) {
        let mut text = "main: function () nothing {\n".to_owned();
        let mut places = HashMap::new();
        write_body(&self.body, 1, &mut text, &mut places);
        text.push_str("}\n");
        (text, places)
    }
}

fn write_body(
    body: &[Statement],
    depth: usize,
    text: &mut String,
    places: &mut HashMap<usize, Written>,
) {
    use std::fmt::Write;
    for statement in body {
        let indent = "    ".repeat(depth);
        text.push_str(&indent);
        let start = text.len();
        let kind = match &statement.form {
            Form::Call(callee, argument, number) => {
                write!(text, "{callee}({argument}, {number})").expect("memory");
                NodeKind::Call
            }
            Form::Variable(name, value, number) => {
                write!(text, "{name}: Int = {value} + {number}").expect("memory");
                NodeKind::Variable
            }
            Form::Assign(target, value) => {
                write!(text, "{target} = {value}").expect("memory");
                NodeKind::Assign
            }
            Form::If(left, number, inner) => {
                writeln!(text, "if {left} == {number} {{").expect("memory");
                write_body(inner, depth + 1, text, places);
                write!(text, "{indent}}}").expect("memory");
                NodeKind::If
            }
        };
        let said = text[start..]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let written = Written {
            kind,
            start,
            end: text.len(),
            text: said,
        };
        places.insert(statement.who, written);
        text.push('\n');
    }
}

thread_local! {
    static NEXT_ID: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn reading(text: String) -> Known {
    let mut next = NEXT_ID.get();
    let known = Known::new(text, &mut next);
    NEXT_ID.set(next);
    known
}

fn change(known: &mut Known, text: &str) {
    let mut next = NEXT_ID.get();
    known.update(text, &mut next);
    NEXT_ID.set(next);
}

/// The number of each statement.
fn numbers(known: &Known, places: &HashMap<usize, Written>) -> HashMap<usize, u32> {
    let tree = known.tree();
    let by_place: HashMap<_, _> = (0..tree.nodes.len())
        .map(|node| ((tree.nodes[node].kind, tree.place(node)), known.ids()[node]))
        .collect();
    places
        .iter()
        .map(|(who, at)| (*who, by_place[&(at.kind, (at.start, at.end))]))
        .collect()
}

#[derive(Default, Debug)]
struct Count {
    kept: usize,
    lost: usize,
    mixed: usize,
}

/// Whether both are assignments to one name, at one place. They say too little to be known elsewhere.
fn set_the_same(before: &Written, now: &Written) -> bool {
    let target = |written: &Written| written.text.split(" = ").next().map(str::to_owned);
    let is_assign = before.kind == NodeKind::Assign && now.kind == NodeKind::Assign;
    is_assign && before.start == now.start && target(before) == target(now)
}

/// Changes programs, `steps` times between two readings, and counts what became of the
/// statements that were there before and after.
fn run(steps: usize) -> Count {
    let mut count = Count::default();
    let first = asked("LILAC_SEED", 0) * 1_000_000 + 1;
    for seed in first..first + 400 * asked("LILAC_ROUNDS", 1) {
        let mut program = Program::new(seed * 7919);
        let (text, mut before) = program.write();
        let mut known = reading(text);
        for _ in 0..12 {
            let old_numbers = numbers(&known, &before);
            let old_text = known.text().to_owned();
            let mut kind = "";
            for _ in 0..steps {
                kind = program.change();
            }
            let (text, after) = program.write();
            change(&mut known, &text);
            let new_numbers = numbers(&known, &after);
            let said =
                |what: &str| format!("seed {seed}, {what} by {kind}:\n{old_text}\n->\n{text}");

            let mut seen: Vec<u32> = known.ids().to_vec();
            seen.sort_unstable();
            let all = seen.len();
            seen.dedup();
            assert_eq!(seen.len(), all, "{}", said("a number is there twice"));

            let owner: HashMap<u32, usize> = old_numbers
                .iter()
                .map(|(who, number)| (*number, *who))
                .collect();
            for (who, number) in &new_numbers {
                let now = &after[who];
                let is_old = before.contains_key(who);
                match owner.get(number) {
                    Some(same) if same == who => count.kept += 1,
                    // Of several that say the same nobody can tell which one it was.
                    Some(other) if before[other].text == now.text => {}
                    // One went where another came: nobody can tell whether it was changed.
                    Some(other) if !is_old && !after.contains_key(other) => {}
                    Some(other) if !after.contains_key(other) && before[who].text != now.text => {}
                    // Two that set the same and changed places look as if each had been given the other's value.
                    Some(other) if set_the_same(&before[other], now) => {}
                    Some(other) => {
                        let what = format!("{:?} is {now:?}", before[other]);
                        assert!(steps > 1, "{}", said(&what));
                        count.mixed += 1;
                    }
                    None if is_old => count.lost += 1,
                    None => {}
                }
            }
            before = after;
        }
    }
    count
}

/// What one edit may lose are short lines that say what others say too.
#[test]
fn one_edit_keeps_everything_else() {
    let count = run(1);
    assert_eq!(count.mixed, 0);
    assert!(count.kept > 100_000, "{count:?}");
    assert!(count.lost * 1_000 < count.kept, "{count:?}");
}

/// The programs are small and say the same few words, so eight edits leave little of one.
#[test]
fn several_edits_at_once_keep_most() {
    for (steps, most_lost, most_mixed) in [(2, 10, 1), (4, 20, 2), (8, 40, 10)] {
        let count = run(steps);
        assert!(
            count.lost * 1_000 < count.kept * most_lost,
            "{steps}: {count:?}"
        );
        assert!(
            count.mixed * 10_000 <= count.kept * most_mixed,
            "{steps}: {count:?}"
        );
    }
}

/// The number of the smallest node around `words`, which are in the text once.
fn number_of(known: &Known, words: &str) -> u32 {
    let start = known.text().find(words).expect("it is there");
    assert!(
        known.text()[start + 1..].find(words).is_none(),
        "{words} is there twice"
    );
    let place = (start, start + words.len());
    let tree = known.tree();
    let around = |node: &usize| tree.place(*node).0 <= place.0 && tree.place(*node).1 >= place.1;
    let node = (0..tree.nodes.len()).rev().find(around).expect("the file");
    known.ids()[node]
}

fn is_there(known: &Known, number: u32) -> bool {
    known.ids().contains(&number)
}

/// Each `words` of `before` is the same node as its `now` in `after`, and gone without one.
fn check(before: &str, after: &str, cases: &[(&str, Option<&str>)]) {
    let mut known = reading(before.to_owned());
    let numbers: Vec<u32> = cases
        .iter()
        .map(|(words, _)| number_of(&known, words))
        .collect();
    change(&mut known, after);
    for ((words, now), number) in cases.iter().zip(numbers) {
        match now {
            Some(now) => assert_eq!(number_of(&known, now), number, "{words} in\n{after}"),
            None => assert!(!is_there(&known, number), "{words} in\n{after}"),
        }
    }
}

const LAMP: &str = "Lamp: structure {
    oil: Int

    fill: function (self, more: Int) nothing {
        self.oil += more
        if self.oil > 10 {
            self.oil = 10
        }
    }

    is_empty: function (self) Bool => self.oil == 0
}

main: function () nothing {
    lamp: Lamp { oil = 3 }
    lamp.fill(4)
}
";

#[test]
fn what_is_typed_letter_by_letter_stays_one_node() {
    let mut known = reading(LAMP.to_owned());
    let fill = number_of(&known, "lamp.fill(4)");
    let empty = number_of(&known, "is_empty: function (self) Bool => self.oil == 0");
    let line = "\n    wick: Int = lamp.length(3) + 1";
    let at = LAMP.find("\n    lamp.fill").expect("it is there");
    let mut wick = None;
    for letters in 1..=line.len() {
        change(
            &mut known,
            &format!("{}{}{}", &LAMP[..at], &line[..letters], &LAMP[at..]),
        );
        // For a moment `lamp.fill` is the type of `wick`, and then it is back.
        if !line[..letters].trim_end().ends_with("wick:") {
            let typed = &line[..letters];
            assert_eq!(number_of(&known, "lamp.fill(4)"), fill, "{typed}");
        }
        assert_eq!(
            number_of(&known, "is_empty: function (self) Bool => self.oil == 0"),
            empty
        );
        if line[..letters].ends_with("wick: Int = l") {
            wick = Some(number_of(&known, "wick: Int = l"));
        }
    }
    assert_eq!(Some(number_of(&known, line.trim())), wick);
}

#[test]
fn what_was_undone_or_pasted_is_back() {
    let call = "lamp.fill(4)";
    let mut known = reading(LAMP.to_owned());
    let numbers = known.ids().to_vec();
    change(&mut known, &LAMP.replace("    lamp.fill(4)\n", ""));
    change(&mut known, LAMP);
    assert_eq!(known.ids(), numbers);

    let number = number_of(&known, call);
    let cut = LAMP.replace("    lamp.fill(4)\n", "");
    change(&mut known, &cut);
    assert!(!is_there(&known, number));
    change(&mut known, &cut.replace("oil: Int\n", "oil: Int\n\n    refill: function (lamp: ref Lamp) nothing {\n        lamp.fill(4)\n    }\n"));
    assert_eq!(number_of(&known, call), number);
}

/// Where Hazel's way was found to give nodes to their neighbours.
#[test]
fn one_more_in_a_long_list_moves_nobody() {
    let said = |line: usize| format!("v{line}: Int = f(v, {line})");
    let lines: String = (0..60)
        .flat_map(|line| ["    ".to_owned(), said(line), "\n".to_owned()])
        .collect();
    let text = format!("main: function () nothing {{\n{lines}}}\n");
    for place in [0, 1, 30, 59] {
        let mut known = reading(text.clone());
        let before: Vec<u32> = (0..60).map(|line| number_of(&known, &said(line))).collect();
        let line = format!("    v{place}: Int");
        change(
            &mut known,
            &text.replacen(&line, &format!("    v: Int = 7\n{line}"), 1),
        );
        for (line, number) in before.into_iter().enumerate() {
            assert_eq!(number_of(&known, &said(line)), number);
        }
    }
}

#[test]
fn what_goes_around_a_node_leaves_it() {
    let call = "lamp.fill(4)";
    let wrapped = LAMP.replace(call, "if lamp.is_empty() {\n        lamp.fill(4)\n    }");
    check(LAMP, &wrapped, &[(call, Some(call))]);
    check(
        &wrapped,
        LAMP,
        &[(call, Some(call)), ("lamp.is_empty()", None)],
    );

    let value = "self.oil == 0";
    check(
        LAMP,
        &LAMP.replace(value, "not (self.oil == 0)"),
        &[(value, Some(value))],
    );
    check(
        LAMP,
        &LAMP.replace(value, "self.check(self.oil == 0, 3)"),
        &[(value, Some(value))],
    );
}

/// What is put inside may begin as what is around it does, and by its words be more like that than that is itself.
#[test]
fn what_has_the_same_condition_as_what_is_around_it_is_new() {
    let program = |body: &str| format!("main: function () nothing {{\n{body}\n}}\n");
    let before = "    if count == 2 {
        if wick == 3 {
            fill(4)
        }
        lamp: Int = x + 1
        rest(5)
    }";
    let after = "    if count == 2 {
        if wick == 3 {
            fill(4)
        }
        if count == 2 {
            lamp: Int = x + 1
        }
        rest(5)
    }";
    check(
        &program(before),
        &program(after),
        &[
            (before.trim(), Some(after.trim())),
            ("lamp: Int = x + 1", Some("lamp: Int = x + 1")),
        ],
    );
}

#[test]
fn what_moves_is_found_again() {
    let empty = "    is_empty: function (self) Bool => self.oil == 0\n";
    let first = "    oil: Int\n";
    let moved = LAMP
        .replace(empty, "")
        .replace(first, &format!("{first}\n{empty}"));
    let fill = "self.oil += more";
    check(
        LAMP,
        &moved,
        &[(empty.trim(), Some(empty.trim())), (fill, Some(fill))],
    );

    // To the other end of the file, and changed.
    let changed = "is_empty: function (lamp: readonly Lamp) Bool => lamp.oil < 1";
    let outside = format!("{}\n{changed}\n", LAMP.replace(empty, ""));
    check(
        LAMP,
        &outside,
        &[(empty.trim(), Some(changed)), (fill, Some(fill))],
    );
}

#[test]
fn what_is_gone_is_nobody_else() {
    let gone = LAMP.replace("    lamp.fill(4)\n", "");
    check(
        LAMP,
        &gone,
        &[
            ("lamp.fill(4)", None),
            ("lamp: Lamp { oil = 3 }", Some("lamp: Lamp { oil = 3 }")),
        ],
    );
    // Something else in its place.
    let other = LAMP.replace("    lamp.fill(4)\n", "    loop {\n        rest()\n    }\n");
    check(LAMP, &other, &[("lamp.fill(4)", None)]);
    // The first of two that have most words in common goes.
    let two = "main: function () nothing {\n    show(lamp, 1, 2)\n    show(lamp, 1, 3)\n}\n";
    let one = two.replace("    show(lamp, 1, 2)\n", "");
    check(
        two,
        &one,
        &[
            ("show(lamp, 1, 2)", None),
            ("show(lamp, 1, 3)", Some("show(lamp, 1, 3)")),
        ],
    );
}

/// Real code, with a piece less, twice or as something else.
#[test]
fn an_edit_of_real_code_leaves_what_is_around_it() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let mut dice = Dice(99);
    let (mut all, mut stayed, mut again_there) = (0, 0, 0);
    for file in [
        "Collections/list.lilac",
        "Json/reader.lilac",
        "Terminal/canvas.lilac",
    ] {
        let path = folder.join(file);
        let text = std::fs::read_to_string(&path).expect("a file");
        let mut known = reading(text.replace("\r\n", "\n"));
        for _ in 0..40 {
            let (old_text, old_tree) = (known.text().to_owned(), known.tree().clone());
            let old_ids = known.ids().to_vec();
            let piece = old_tree.pieces[dice.roll(old_tree.pieces.len())];
            let (start, end) = (piece.start as usize, piece.end as usize);
            let came = match dice.roll(3) {
                0 => String::new(),
                1 => format!("{0} {0}", &old_text[start..end]),
                _ => ["x", "{", "}", "(", "\"", "if", "7"][dice.roll(7)].to_owned(),
            };
            let text = format!("{}{came}{}", &old_text[..start], &old_text[end..]);
            change(&mut known, &text);

            let now: HashMap<_, _> = (0..known.ids().len())
                .map(|node| {
                    (
                        (known.tree().nodes[node].kind, known.tree().place(node)),
                        known.ids()[node],
                    )
                })
                .collect();
            let mut same = 0;
            for node in 1..old_ids.len() {
                let (from, to) = old_tree.place(node);
                let place = if to < start {
                    (from, to)
                } else if from > end {
                    (
                        from + text.len() - old_text.len(),
                        to + text.len() - old_text.len(),
                    )
                } else {
                    continue;
                };
                let Some(id) = now.get(&(old_tree.nodes[node].kind, place)) else {
                    continue;
                };
                if *id == old_ids[node] {
                    same += 1;
                } else if let Some(other) = old_ids.iter().position(|old| old == id) {
                    // Another one's, which is only right when both say the same.
                    let (other_from, other_to) = old_tree.place(other);
                    assert_eq!(old_text[from..to], old_text[other_from..other_to]);
                }
            }
            all += old_ids.len();
            stayed += same;

            change(&mut known, &old_text);
            let again = known
                .ids()
                .iter()
                .zip(&old_ids)
                .filter(|(now, old)| now == old);
            again_there += again.count();
        }
    }
    println!("{all} nodes, {stayed} stayed through an edit, {again_there} after its undo");
    // A bracket that is missing makes something else of all that comes after it.
    assert!(stayed * 100 > all * 90);
    assert!(again_there * 1_000 > all * 995);
}
