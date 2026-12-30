//! What code means (`lilac_lsp::meaning`), asked for as a program that shows code does.

mod inside;

use std::collections::HashMap;
use std::path::PathBuf;

use inside::{ask, errors, hear, is_checked, numbers, open, project, say, uri};
use lilac_lsp::workspace::Workspace;
use serde_json::{json, Value};

const MAIN: &str = r#"using Standard
using Standard.Collections
using Standard.Io
using Game

DAYS: Int => 7
started: Int = 0

main: function () nothing {
    lamp: Lamp = Lamp.new(5)
    count: Int = 3
    names: List[String] = List[String].new()
    lamp.pour(count)
    names.add("oil")
    started += 1

    if lamp.is_lit() and count < DAYS {
        print_line($"{lamp.oil} left")
    }
}

total_of: function (values: readonly List[Int], start: Int) total: Int {
    total = start
    at: Int = 0
    loop if at < values.get_count() {
        value: Int = values.read(at)
        if value < 0 {
            break
        }
        total += value
        at += 1
    }
}

wait: function () nothing { run_later() }

pick[T]: function (value: T) T => value
"#;

const GAME: &str = r#"using Standard

/// Gives light until its oil is gone.
Lamp: structure {
    /// What is left to burn.
    oil: Int
    color: Color

    private {
        burnt: Int
    }

    new: function (oil: Int) Lamp => Lamp { oil = oil, color = .Red, burnt = 0 }

    /// Adds `oil` to what is left.
    pour: function (self, oil: Int) nothing {
        self.oil += oil
    }

    is_lit: function (self: readonly Lamp) Bool => self.oil > 0
}

Color: either {
    Red
    Green
    Mixed: Int
}

/// Reads a number.
read_number: function (text: String) number: Int else problem: String {
    number = 0
    if text == "" {
        problem = "nothing there"
        fail
    }
}

run_later: function () nothing {
    @starts_thread(ref job as ref unknown)
}

job: function (argument: ref unknown) nothing {
}
"#;

struct Asked {
    workspace: Workspace,
    folder: PathBuf,
    text: String,
}

/// A project of `main` and [`GAME`], once it is checked and has as many `mistakes`.
fn start(name: &str, main: &str, mistakes: usize) -> Asked {
    let folder = project(name, main);
    std::fs::create_dir_all(folder.join("Game")).expect("creates");
    std::fs::write(folder.join("Game/game.lilac"), GAME).expect("writes");
    let workspace = open(&folder, &json!({ "keepMeaning": true }));
    let found = errors(&hear(&workspace, is_checked));
    assert_eq!(found.len(), mistakes, "{found:?}");
    Asked {
        workspace,
        folder,
        text: main.to_owned(),
    }
}

/// A node of a tree: its number and its bytes.
#[derive(Clone, Debug)]
struct Node {
    id: i64,
    start: usize,
    end: usize,
}

fn nodes(tree: &Value) -> Vec<Node> {
    let mut pieces = Vec::new();
    let mut end = 0;
    for piece in numbers(tree["pieces"].as_str().expect("pieces")).chunks(3) {
        let start = end + piece[0];
        end = start + piece[1];
        pieces.push((start, end));
    }
    let (mut id, mut first) = (0, 0);
    let rows = numbers(tree["nodes"].as_str().expect("nodes"));
    let rows = rows.chunks(5).map(|row| {
        id += row[2];
        first += row[3];
        let at = |piece: i64| pieces[usize::try_from(piece).expect("a piece")];
        let byte = |byte: i64| usize::try_from(byte).expect("a byte");
        Node {
            id,
            start: byte(at(first).0),
            end: byte(at(first + row[4] - 1).1),
        }
    });
    rows.collect()
}

impl Asked {
    fn ask(&self, method: &str, more: &Value) -> Value {
        let mut params = more.clone();
        params["textDocument"] = json!({ "uri": uri(&self.folder.join("main.lilac")) });
        let answer = ask(&self.workspace, method, &params);
        assert!(answer["error"].is_null(), "{answer}");
        answer["result"].clone()
    }

    fn edit(&mut self, version: i32, text: &str) {
        let document = json!({
            "uri": uri(&self.folder.join("main.lilac")),
            "version": version, "languageId": "lilac", "text": text,
        });
        let (method, params) = if version == 1 {
            ("textDocument/didOpen", json!({ "textDocument": document }))
        } else {
            let changes = json!([{ "text": text }]);
            let params = json!({ "textDocument": document, "contentChanges": changes });
            ("textDocument/didChange", params)
        };
        say(&self.workspace, method, &params);
        text.clone_into(&mut self.text);
    }

    /// The largest node that says `code`, where `around` says it.
    fn node(&self, around: &str, code: &str) -> i64 {
        let from = self
            .text
            .find(around)
            .unwrap_or_else(|| panic!("no {around}"));
        let start = from + around.find(code).expect("it is in it");
        let tree = self.ask("lilac/tree", &json!({}));
        let end = start + code.len();
        let found = nodes(&tree);
        let found = found
            .iter()
            .find(|node| (node.start, node.end) == (start, end));
        found.unwrap_or_else(|| panic!("no node for {code}")).id
    }

    fn fits(&self, around: &str, code: &str) -> Vec<(String, String)> {
        let node = self.node(around, code);
        let reply = self.ask("lilac/fits", &json!({ "nodes": [node], "most": 1000 }));
        let fits = reply["fits"].as_array();
        let fits = fits.unwrap_or_else(|| panic!("{reply}")).iter();
        let text = |value: &Value| value.as_str().expect("a text").to_owned();
        fits.map(|fit| (text(&fit["code"]), text(&fit["fit"])))
            .collect()
    }
}

/// What is known of a node: its type, what it means, or why neither.
struct Meaning {
    reply: Value,
    rows: HashMap<i64, Vec<usize>>,
}

impl Meaning {
    fn of(asked: &Asked) -> Self {
        let reply = asked.ask("lilac/meaning", &json!({}));
        let own = nodes(&reply["tree"]);
        let mut at = 0;
        let written = numbers(reply["nodes"].as_str().unwrap_or_else(|| panic!("{reply}")));
        let rows = written.chunks(5).map(|row| {
            at += usize::try_from(row[0]).expect("further");
            let row = row[1..]
                .iter()
                .map(|row| usize::try_from(*row).expect("a row"));
            (own[at].id, row.collect())
        });
        let rows = rows.collect();
        Self { reply, rows }
    }

    fn get(&self, node: i64, column: usize, table: &str) -> Option<&Value> {
        let row = self.rows.get(&node)?[column].checked_sub(1)?;
        Some(&self.reply[table][row])
    }

    fn type_of(&self, node: i64) -> &str {
        let ty = self.get(node, 0, "types");
        ty.map_or("", |ty| ty["text"].as_str().expect("a text"))
    }

    fn why(&self, node: i64) -> &str {
        let why = self.get(node, 3, "reasons");
        why.map_or("", |why| why.as_str().expect("a text"))
    }

    fn target(&self, node: i64) -> &Value {
        self.get(node, 2, "declarations").unwrap_or(&Value::Null)
    }
}

#[test]
fn values_have_types_and_names_have_declarations() {
    let asked = start("meaning-types", MAIN, 0);
    let meaning = Meaning::of(&asked);
    assert_eq!(meaning.reply["current"], true);

    let types = [
        ("lamp: Lamp = Lamp.new(5)", "Lamp.new(5)", "Lamp"),
        ("Lamp.new(5)", "5", "Int"),
        ("List[String].new()", "List[String].new()", "List[String]"),
        (
            "lamp.is_lit() and count < DAYS",
            "lamp.is_lit() and count < DAYS",
            "Bool",
        ),
        ("count < DAYS", "DAYS", "Int"),
        ("{lamp.oil} left", "lamp.oil", "Int"),
        ("at < values.get_count()", "values", "List[Int]"),
        ("total += value", "value", "Int"),
    ];
    for (around, code, ty) in types {
        let node = asked.node(around, code);
        assert_eq!(meaning.type_of(node), ty, "{code}: {}", meaning.why(node));
    }

    // In a generic function a parameter is what it is.
    assert_eq!(meaning.type_of(asked.node("T => value", "value")), "T");

    let pour = meaning.target(asked.node("lamp.pour(count)", "lamp.pour(count)"));
    assert_eq!(pour["name"], "pour");
    assert_eq!(
        (&pour["owner"], &pour["namespace"]),
        (&json!("Lamp"), &json!("Game"))
    );
    assert_eq!(pour["documentation"], "Adds `oil` to what is left.");
    assert!(pour["uri"]
        .as_str()
        .expect("a file")
        .ends_with("game.lilac"));
    assert_eq!(pour["parameters"][0]["self"], true);
    assert_eq!(pour["parameters"][0]["changes"], true);
    assert_eq!(pour["parameters"][1]["name"], "oil");
    assert_eq!(pour["parameters"][1]["changes"], false);
    assert_eq!(
        (&pour["failure"], &pour["never"]),
        (&Value::Null, &json!(false))
    );
    assert_eq!(pour["startsThread"], false);

    let later = meaning.target(asked.node("{ run_later() }", "run_later()"));
    assert_eq!(later["startsThread"], true);
    // Through another function too.
    let wait = meaning.target(asked.node(
        "wait: function () nothing { run_later() }",
        "wait: function () nothing { run_later() }",
    ));
    assert_eq!(wait["startsThread"], true);

    let count = meaning.target(asked.node("lamp.pour(count)", "count"));
    assert_eq!(
        (&count["kind"], &count["declaration"]),
        (&json!("local"), &json!("count: Int"))
    );
    let declared = asked.node("count: Int = 3", "count: Int");
    assert_eq!(count["node"], declared);
}

#[test]
fn what_is_not_known_has_a_reason() {
    let code = MAIN.replace(
        "lamp.pour(count)",
        "lamp.empty(count)\n    left: Int = lamp.oyl + 1",
    );
    let asked = start("meaning-reasons", &code, 2);
    let meaning = Meaning::of(&asked);
    let node = asked.node("lamp.oyl + 1", "lamp.oyl");
    assert_eq!(meaning.type_of(node), "");
    assert_eq!(meaning.why(node), "no field `oyl` on `Game.Lamp`");
    // The rest of the same line is known all the same.
    assert_eq!(meaning.type_of(asked.node("lamp.oyl + 1", "1")), "");
    assert_eq!(
        meaning.type_of(asked.node("lamp.empty(count)", "count")),
        "Int"
    );

    let asked = start("meaning-unread", &MAIN.replace("at += 1", "at + + 1"), 1);
    let meaning = Meaning::of(&asked);
    assert_eq!(meaning.type_of(asked.node("count: Int = 3", "3")), "Int");
}

/// Whoever asks between an edit and its check hears of the text that was checked, and that
/// it was that.
#[test]
fn an_answer_says_which_text_it_is_about() {
    let mut asked = start("meaning-older", MAIN, 0);
    let count = asked.node("lamp.pour(count)", "count");

    asked.edit(
        1,
        &MAIN.replace(
            "    lamp.pour(count)",
            "    far: Bool = count > 9\n\n    lamp.pour(count)",
        ),
    );
    let fresh = asked.node("far: Bool = count > 9", "count > 9");
    let meaning = Meaning::of(&asked);
    assert_eq!(meaning.reply["current"], false);
    assert_eq!(meaning.reply["tree"]["text"], MAIN);
    assert_eq!(meaning.type_of(count), "Int");
    assert_eq!(meaning.type_of(fresh), "");
    let reply = asked.ask("lilac/fits", &json!({ "nodes": [fresh] }));
    assert_eq!(reply["why"], "The last check was before this was written");
    assert_eq!(reply["current"], false);

    hear(&asked.workspace, is_checked);
    let meaning = Meaning::of(&asked);
    assert_eq!(meaning.reply["current"], true);
    assert_eq!(meaning.type_of(fresh), "Bool");
    assert_eq!(meaning.type_of(count), "Int");
}

#[test]
fn values_and_members_are_listed() {
    let asked = start("meaning-values", MAIN, 0);
    let node = asked.node("total += value", "total += value");
    let reply = asked.ask("lilac/values", &json!({ "nodes": [node] }));
    let values = reply["values"].as_array().expect("values");
    let found: Vec<(&str, bool)> = values
        .iter()
        .map(|value| {
            let is_changeable = value["changeable"].as_bool().expect("yes or no");
            (value["name"].as_str().expect("a name"), is_changeable)
        })
        .collect();
    let own = [
        ("value", true),
        ("at", true),
        ("total", true),
        ("start", true),
        ("values", false),
        ("DAYS", false),
        ("started", true),
    ];
    assert_eq!(found[..own.len()], own);

    // By what another answer calls the type, or as people do.
    let full = reply["types"].as_array().expect("types").iter();
    let mut full = full.filter(|ty| ty["text"] == "List[Int]");
    let full = full.next().expect("the type of `values`")["full"].clone();
    for name in [full, json!("List[Int]")] {
        let reply = asked.ask("lilac/membersOf", &json!({ "type": name }));
        let members = reply["members"].as_array().expect("members");
        let read = members.iter().find(|member| member["name"] == "read");
        let ty = read.expect("a list has it")["type"]
            .as_u64()
            .expect("a type");
        let ty = &reply["types"][usize::try_from(ty).expect("a row")];
        assert_eq!(
            (&ty["text"], &ty["readonly"]),
            (&json!("Int"), &json!(true))
        );
    }

    let reply = asked.ask("lilac/membersOf", &json!({ "type": "Lamp" }));
    let members = reply["members"].as_array().expect("members").iter();
    let names: Vec<&str> = members
        .map(|member| member["name"].as_str().expect("one"))
        .collect();
    // What is private to its file isn't among them.
    assert_eq!(names, ["oil", "color", "new", "pour", "is_lit"]);
}

#[test]
fn what_fits_is_ordered() {
    let asked = start("meaning-fits", MAIN, 0);
    let has = |fits: &[(String, String)], code: &str, how: &str| {
        let found = fits.iter().position(|(own, _)| own == code);
        let found = found.unwrap_or_else(|| panic!("no {code}: {fits:?}"));
        assert_eq!(fits[found].1, how, "{code}");
        found
    };

    let fits = asked.fits("lamp.pour(count)", "count");
    let (count, oil) = (has(&fits, "count", "same"), has(&fits, "lamp.oil", "same"));
    let (days, names) = (
        has(&fits, "DAYS", "same"),
        has(&fits, "names.get_count()", "same"),
    );
    assert!(count < 3 && oil < 6 && days < names, "{fits:?}");
    // What comes later isn't there yet, and what has another type isn't there at all.
    let is_there = |code: &str| fits.iter().any(|(own, _)| own == code);
    assert!(!is_there("total") && !is_there("lamp") && !is_there("names"));
    // One that can fail has to be asked in its own way.
    assert!(!is_there("read_number({})"));

    let fits = asked.fits("lamp: Lamp = Lamp.new(5)", "Lamp.new(5)");
    has(&fits, ".new({})", "same");
    assert_eq!(fits[0].0, ".new({})", "{fits:?}");

    // A condition, both sides of an operator, and any value in a text.
    let fits = asked.fits("if lamp.is_lit() and", "lamp.is_lit()");
    assert!(has(&fits, "lamp.is_lit()", "same") < 8, "{fits:?}");
    has(&fits, "true", "same");
    let fits = asked.fits("count < DAYS", "DAYS");
    has(&fits, "lamp.oil", "same");
    let fits = asked.fits("{lamp.oil} left", "lamp.oil");
    has(&fits, "names", "same");
    has(&fits, "count", "same");

    let code = MAIN.replace("    count: Int = 3", "    count: Int = 3\n    color: Color = .Red\n    far: Float = 1.5\n    size: Int8 = 1 as Int8");
    let asked = start("meaning-fits-more", &code, 0);
    let fits = asked.fits("color: Color = .Red", ".Red");
    let variants: Vec<&str> = fits.iter().take(4).map(|(code, _)| &**code).collect();
    assert!(
        variants.contains(&".Red") && variants.contains(&".Mixed({})"),
        "{fits:?}"
    );
    let fits = asked.fits("far: Float = 1.5", "1.5");
    has(&fits, "count as Float64", "cast");
}

/// The other way around, for something that is being dragged.
#[test]
fn a_type_has_places() {
    let asked = start("meaning-slots", MAIN, 0);
    let reply = asked.ask("lilac/slots", &json!({ "type": "Int" }));
    let slots = reply["slots"].as_array().expect("slots").iter();
    let slots: HashMap<i64, i64> = slots
        .map(|slot| {
            (
                slot[0].as_i64().expect("a node"),
                slot[1].as_i64().expect("how"),
            )
        })
        .collect();
    assert_eq!(
        slots.get(&asked.node("lamp.pour(count)", "count")),
        Some(&0)
    );
    assert_eq!(
        slots.get(&asked.node("{lamp.oil} left", "lamp.oil")),
        Some(&0)
    );
    assert_eq!(
        slots.get(&asked.node("names.add(\"oil\")", "\"oil\"")),
        None
    );
    assert_eq!(
        slots.get(&asked.node("if lamp.is_lit() and", "lamp.is_lit()")),
        None
    );
}

fn uses(asked: &Asked, node: i64) -> Vec<(u64, String, String)> {
    let reply = asked.ask("lilac/uses", &json!({ "nodes": [node] }));
    let uses = reply["uses"]
        .as_array()
        .unwrap_or_else(|| panic!("{reply}"));
    let by = |row: &Value| {
        let row = row.as_u64().and_then(|row| usize::try_from(row).ok());
        let name = row.map(|row| reply["declarations"][row]["name"].as_str().expect("one"));
        name.unwrap_or("").to_owned()
    };
    uses.iter()
        .map(|found| {
            let line = found["range"]["start"]["line"].as_u64().expect("a line");
            let how = found["how"].as_str().expect("how").to_owned();
            (line + 1, how, by(&found["by"]))
        })
        .collect()
}

#[test]
fn uses_say_who_changes_it() {
    let asked = start("meaning-uses", MAIN, 0);
    let line = |text: &str| {
        let at = MAIN.find(text).expect("it is there");
        MAIN[..at].matches('\n').count() as u64 + 1
    };
    let row = |text: &str, how: &str, by: &str| (line(text), how.to_owned(), by.to_owned());

    let lamp = asked.node("lamp.pour(count)", "lamp");
    let expected = [
        row("lamp: Lamp =", "declared", ""),
        row("lamp.pour(count)", "changed", "pour"),
        row("lamp.is_lit()", "read", ""),
        row("lamp.oil} left", "read", ""),
    ];
    assert_eq!(uses(&asked, lamp), expected);

    let started = asked.node("started += 1", "started");
    let expected = [
        row("started: Int = 0", "declared", ""),
        row("started += 1", "changed", ""),
    ];
    assert_eq!(uses(&asked, started), expected);
}

#[test]
fn a_change_through_a_reference_is_found() {
    let code = "using Standard\nusing Standard.Collections\nusing Standard.Io\nmain: function () nothing {\n    values: List[Int] = List[Int] { 1, 2 }\n    first: ref Int = ref values.get(0)\n    first = 5\n    values.get(1) = 7\n    print_line($\"{values.read(0)}\")\n}\n";
    let asked = start("meaning-indirect", code, 0);
    let found = uses(&asked, asked.node("values.get(1) = 7", "values"));
    let how: Vec<(u64, &str)> = found.iter().map(|(line, how, _)| (*line, &**how)).collect();
    // Line 7 names only `first`.
    let expected = [
        (5, "declared"),
        (6, "read"),
        (8, "changed"),
        (9, "read"),
        (7, "changed"),
    ];
    assert_eq!(how, expected);
}

/// Before the program is right, nobody knows what a function does with what it gets.
#[test]
fn in_a_program_with_mistakes_a_change_is_a_maybe() {
    let code = MAIN.replace("names.add(\"oil\")", "names.add(oil)");
    let asked = start("meaning-maybe", &code, 1);
    let lamp = asked.node("lamp.pour(count)", "lamp");
    let reply = asked.ask("lilac/uses", &json!({ "nodes": [lamp] }));
    assert_eq!(reply["sure"], false);
    let found = uses(&asked, lamp);
    assert_eq!((&*found[1].1, &*found[1].2), ("lent", "pour"));
    // What is `readonly` can't change it.
    assert_eq!(found[2].1, "read");
}

#[test]
fn statements_say_what_they_take_and_give() {
    let asked = start("meaning-flow", MAIN, 0);
    let first = asked.node(
        "value: Int = values.read(at)",
        "value: Int = values.read(at)",
    );
    let last = asked.node("at += 1", "at += 1");
    let reply = asked.ask("lilac/flow", &json!({ "nodes": [first, last] }));
    let names = |list: &str, what: &str| -> Vec<String> {
        let all = reply[list]
            .as_array()
            .unwrap_or_else(|| panic!("{reply}"))
            .iter();
        let all = all.filter(|row| what.is_empty() || row[what] == true);
        all.map(|row| row["name"].as_str().expect("a name").to_owned())
            .collect()
    };
    assert_eq!(names("takes", ""), ["values", "total", "at"]);
    assert_eq!(names("takes", "changed"), ["total", "at"]);
    // `at` because of the next round, `total` because the function gives it.
    assert_eq!(names("takes", "after"), ["values", "total", "at"]);
    assert_eq!(names("gives", ""), [""; 0]);
    assert_eq!(
        (&reply["breaks"], &reply["returns"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(
        (&reply["goesOn"], &reply["sure"]),
        (&json!(true), &json!(true))
    );

    let first = asked.node("lamp: Lamp = Lamp.new(5)", "lamp: Lamp = Lamp.new(5)");
    let last = asked.node("count: Int = 3", "count: Int = 3");
    let reply = asked.ask("lilac/flow", &json!({ "nodes": [first, last] }));
    let gives = reply["gives"].as_array().expect("gives").iter();
    let gives: Vec<&str> = gives
        .map(|row| row["name"].as_str().expect("a name"))
        .collect();
    assert_eq!(gives, ["lamp", "count"]);
    assert_eq!(reply["takes"], json!([]));

    let far = asked.node("at: Int = 0", "at: Int = 0");
    let reply = asked.ask("lilac/flow", &json!({ "nodes": [first, far] }));
    assert_eq!(reply["why"], "These aren't statements one after the other");
}

/// A text that a program was built from has the same nodes, wherever they are now.
#[test]
fn a_tree_of_an_older_text_has_the_same_nodes() {
    let mut asked = start("meaning-built", MAIN, 0);
    let before = asked.node("started += 1", "started += 1");
    let more = MAIN.replace(
        "main: function",
        "more: function () nothing {\n}\n\nmain: function",
    );
    asked.edit(1, &more);
    let now = asked.node("started += 1", "started += 1");
    let built = nodes(&asked.ask("lilac/tree", &json!({ "text": MAIN })));
    let start = MAIN.find("started += 1").expect("there");
    let found = built
        .iter()
        .find(|node| node.start == start)
        .expect("a node");
    assert_eq!((found.id, now), (before, before));
}

/// Without having asked for it, a server keeps nothing and says so.
#[test]
fn it_has_to_be_asked_for() {
    let folder = project("meaning-off", MAIN);
    std::fs::create_dir_all(folder.join("Game")).expect("creates");
    std::fs::write(folder.join("Game/game.lilac"), GAME).expect("writes");
    let workspace = open(&folder, &json!({}));
    hear(&workspace, is_checked);
    let about = json!({ "textDocument": { "uri": uri(&folder.join("main.lilac")) } });
    let answer = ask(&workspace, "lilac/meaning", &about);
    assert_eq!(answer["result"]["why"], "`keepMeaning` was not asked for");
}
