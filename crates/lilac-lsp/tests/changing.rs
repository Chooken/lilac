//! Changes of the code (`lilac_lsp::changing`), asked for as a program that shows code does.

mod inside;

use std::collections::BTreeMap;
use std::path::PathBuf;

use inside::{ask, errors, hear, is_checked, nodes, open, open_as, project, say, uri};
use lilac_lsp::workspace::Workspace;
use serde_json::{json, Value};

const LAMP: &str = r#"using Standard

/// Gives light until its oil is gone, which [Lamp.pour] puts off.
Lamp: structure {
    oil: Int

    new: function (oil: Int) Lamp => Lamp { oil = oil }

    /// Adds to [oil].
    pour: function (self, more: Int) nothing {
        self.oil += more // no more than fits
    }

    is_lit: function (self: readonly Lamp) Bool => self.oil > 0
}

read_number: function (text: readonly String) number: Int else problem: String {
    number = 0
    if text == "" {
        problem = "nothing there"
        fail
    }
}
"#;

/// A project of `main.lilac` and `Game/lamp.lilac`.
struct Project {
    workspace: Workspace,
    folder: PathBuf,
    /// What each file holds.
    texts: BTreeMap<&'static str, String>,
    version: i32,
}

const MAIN_FILE: &str = "main.lilac";
const LAMP_FILE: &str = "Game/lamp.lilac";

impl Project {
    fn start(name: &str, main: &str) -> Self {
        let folder = project(&format!("changing-{name}"), main);
        std::fs::create_dir_all(folder.join("Game")).expect("creates");
        std::fs::write(folder.join(LAMP_FILE), LAMP).expect("writes");
        let workspace = open(&folder, &json!({ "keepMeaning": true }));
        let found = errors(&hear(&workspace, is_checked));
        assert!(found.is_empty(), "{found:?}");
        Self {
            workspace,
            folder,
            texts: BTreeMap::from([(MAIN_FILE, main.to_owned()), (LAMP_FILE, LAMP.to_owned())]),
            version: 0,
        }
    }

    fn ask(&self, method: &str, file: &str, more: &Value) -> Value {
        let mut params = more.clone();
        params["textDocument"] = json!({ "uri": uri(&self.folder.join(file)) });
        let answer = ask(&self.workspace, method, &params);
        assert!(answer["error"].is_null(), "{answer}");
        answer["result"].clone()
    }

    /// The largest node of `file` that says `code`, where `around` says it.
    fn node(&self, file: &str, around: &str, code: &str) -> i64 {
        let text = &self.texts[file];
        let from = text.find(around).unwrap_or_else(|| panic!("no {around}"));
        let start = from + around.find(code).expect("it is in it");
        let end = start + code.len();
        let found = nodes(&self.ask("lilac/tree", file, &json!({})));
        let found = found
            .iter()
            .find(|node| (node.start, node.end) == (start, end));
        found.unwrap_or_else(|| panic!("no node for {code}")).id
    }

    /// The texts of the files with the change `reply`.
    fn texts_with(&self, reply: &Value) -> BTreeMap<&'static str, String> {
        let mut texts = self.texts.clone();
        let files = reply["files"].as_array();
        for file in files.unwrap_or_else(|| panic!("{reply}")) {
            let path = file["uri"].as_str().expect("a uri");
            let name = if path.ends_with(LAMP_FILE) {
                LAMP_FILE
            } else {
                MAIN_FILE
            };
            let text = lilac_lsp::changing::put_back(&texts[name], file).expect("it fits");
            assert_eq!(file["after"], lilac_lsp::changing::stamp(&text));
            texts.insert(name, text);
        }
        texts
    }

    /// Makes the change `reply`, as an editor does, and gives the problems then.
    fn take(&mut self, reply: &Value) -> Vec<String> {
        let texts = self.texts_with(reply);
        self.version += 1;
        for (name, text) in &texts {
            let document = json!({
                "uri": uri(&self.folder.join(name)), "version": self.version,
                "languageId": "lilac", "text": text,
            });
            if self.version == 1 {
                say(
                    &self.workspace,
                    "textDocument/didOpen",
                    &json!({ "textDocument": document }),
                );
            } else {
                let changes = json!([{ "text": text }]);
                let params = json!({ "textDocument": document, "contentChanges": changes });
                say(&self.workspace, "textDocument/didChange", &params);
            }
        }
        self.texts = texts;
        errors(&hear(&self.workspace, is_checked))
    }

    /// `main.lilac` with one edit, or why there is none.
    fn with_edit(&self, edit: &Value) -> Result<String, String> {
        let reply = self.ask("lilac/change", MAIN_FILE, &json!({ "edits": [edit] }));
        self.main_or_why(&reply)
    }

    fn main_or_why(&self, reply: &Value) -> Result<String, String> {
        if let Some(why) = reply["why"].as_str() {
            return Err(why.to_owned());
        }
        Ok(self.texts_with(reply)[MAIN_FILE].clone())
    }

    fn extract(&self, what: &str, nodes: &[i64], name: &str) -> Value {
        let params = json!({ "as": what, "nodes": nodes, "name": name });
        self.ask("lilac/extract", MAIN_FILE, &params)
    }

    /// The problems that the change `reply` would bring.
    fn problems(&self, reply: &Value) -> Vec<String> {
        let params = json!({ "files": reply["files"] });
        let answer = self.ask("lilac/accepts", MAIN_FILE, &params);
        let problems = answer["problems"].as_array();
        let problems = problems.unwrap_or_else(|| panic!("{answer}")).iter();
        problems
            .map(|found| found["message"].as_str().expect("a text").to_owned())
            .collect()
    }
}

const MAIN: &str = r"using Standard
using Game

main: function () nothing {
    lamp: Lamp = Lamp.new(5) // the first one
    count: Int = 3
    lamp.pour(count)

    if lamp.is_lit() {
        count += 1
    }
}
";

#[test]
fn a_change_leaves_the_rest_and_names_what_it_made() {
    let mut project = Project::start("change", MAIN);
    let count = project.node(MAIN_FILE, "pour(count)", "count");
    let lamp = project.node(MAIN_FILE, "lamp.is_lit()", "lamp.is_lit()");
    let edit = json!([{ "do": "replace", "node": count, "code": "count*2" }]);
    let reply = project.ask("lilac/change", MAIN_FILE, &json!({ "edits": edit }));
    let made = reply["made"][0].as_i64().expect("what was made");
    let main = MAIN.replace("pour(count)", "pour(count * 2)");
    assert_eq!(project.texts_with(&reply)[MAIN_FILE], main);

    assert_eq!(project.take(&reply), [""; 0]);
    assert_eq!(
        made,
        project.node(MAIN_FILE, "pour(count * 2)", "count * 2")
    );
    assert_eq!(
        lamp,
        project.node(MAIN_FILE, "lamp.is_lit()", "lamp.is_lit()")
    );

    // It was made for another text now.
    let answer = project.ask(
        "lilac/accepts",
        MAIN_FILE,
        &json!({ "files": reply["files"] }),
    );
    assert_eq!(answer["why"], lilac_lsp::changing::IS_OLD);
}

#[test]
fn new_code_brings_its_using() {
    let project = Project::start("using", MAIN);
    let step = project.node(MAIN_FILE, "lamp.pour(count)", "lamp.pour(count)");
    let insert = |code: &str| {
        let edit = json!({ "do": "insert", "place": "after", "node": step, "code": code });
        project.with_edit(&edit).expect("it can be done")
    };
    let main = insert("print_line(\"poured\")");
    assert!(
        main.starts_with("using Standard\nusing Game\nusing Standard.Io\n\nmain:"),
        "{main}"
    );
    let main = insert("names: List[Int] = List[Int].new()");
    assert!(main.contains("\nusing Standard.Collections\n"), "{main}");
    // A local's name and one that nobody has need none.
    let main = insert("count += nobody_has_this");
    assert!(
        main.starts_with("using Standard\nusing Game\n\nmain:"),
        "{main}"
    );
}

#[test]
fn a_rename_reaches_every_file_and_the_documentation() {
    let mut project = Project::start("rename", MAIN);
    let pour = project.node(MAIN_FILE, "lamp.pour", "lamp.pour");
    let rename = |project: &Project, node: i64, name: &str| {
        project.ask(
            "lilac/rename",
            MAIN_FILE,
            &json!({ "nodes": [node], "name": name }),
        )
    };
    let reply = rename(&project, pour, "fill");
    assert_eq!(project.problems(&reply), [""; 0]);
    let texts = project.texts_with(&reply);
    assert_eq!(texts[MAIN_FILE], MAIN.replace("pour", "fill"));
    assert_eq!(texts[LAMP_FILE], LAMP.replace("pour", "fill"));
    assert_eq!(project.take(&reply), [""; 0]);

    let why = |node: i64, name: &str| {
        let reply = rename(&project, node, name);
        reply["why"]
            .as_str()
            .unwrap_or_else(|| panic!("{reply}"))
            .to_owned()
    };
    let lamp = project.node(MAIN_FILE, "lamp.fill", "lamp");
    let own = project.node(MAIN_FILE, "lamp.fill", "lamp.fill");
    assert_eq!(
        why(lamp, "count"),
        "It can't be called `count`: there is a `count` already"
    );
    assert_eq!(
        why(own, "oil"),
        "It can't be called `oil`: there is a `oil` already"
    );
    assert_eq!(
        why(lamp, "loop"),
        "It can't be called `loop`: `loop` can't be a name"
    );
    assert_eq!(
        why(lamp, "a b"),
        "It can't be called `a b`: `a b` can't be a name"
    );
}

#[test]
fn a_rename_never_hides_another_name() {
    let main = "using Standard\n\nlimit: Int => 3\n\nmain: function () nothing {\n    most: Int = 1\n    if most < limit {\n        most += 1\n    }\n}\n";
    let project = Project::start("hides", main);
    let why = |node: i64, name: &str| {
        let params = json!({ "nodes": [node], "name": name });
        let reply = project.ask("lilac/rename", MAIN_FILE, &params);
        reply["why"].as_str().map(str::to_owned)
    };
    let most = project.node(MAIN_FILE, "most += 1", "most");
    let limit = project.node(MAIN_FILE, "< limit", "limit");
    assert!(why(most, "limit").is_some());
    assert!(why(limit, "most").is_some());
    assert_eq!(why(limit, "highest"), None);
}

#[test]
fn statements_become_a_function() {
    let main = r"using Standard
using Game

main: function () nothing {
    lamp: Lamp = Lamp.new(5)
    count: Int = 3
    // Twice what there is.
    double: Int = count * 2
    lamp.pour(double)
    count += double
    lamp.pour(count)
}
";
    let mut project = Project::start("function", main);
    let first = project.node(
        MAIN_FILE,
        "double: Int = count * 2",
        "double: Int = count * 2",
    );
    let last = project.node(MAIN_FILE, "lamp.pour(double)", "lamp.pour(double)");
    let reply = project.extract("function", &[first, last], "fill");
    let expected = r"using Standard
using Game

main: function () nothing {
    lamp: Lamp = Lamp.new(5)
    count: Int = 3
    double: Int = fill(ref lamp, count)
    count += double
    lamp.pour(count)
}

fill: function (lamp: ref Lamp, count: Int) double: Int {
    // Twice what there is.
    double = count * 2
    lamp.pour(double)
}
";
    assert_eq!(project.main_or_why(&reply).as_deref(), Ok(expected));
    assert_eq!(project.take(&reply), [""; 0]);
}

#[test]
fn a_part_of_a_method_stays_one() {
    let main = r"using Standard

Jug: structure {
    water: Int

    fill: function (self, more: Int) nothing {
        if more > 0 {
            self.water += more
        }
        self.water += 1
    }
}

main: function () nothing {
    jug: Jug = Jug { water = 1 }
    jug.fill(2)
}
";
    let mut project = Project::start("method", main);
    let code = "if more > 0 {\n            self.water += more\n        }";
    let step = project.node(MAIN_FILE, code, code);
    let reply = project.extract("function", &[step], "pour");
    let main = project.main_or_why(&reply).expect("it can be done");
    assert!(main.contains("        self.pour(more)\n        self.water += 1\n    }\n\n    pour: function (self, more: Int) nothing {\n        if more > 0 {\n            self.water += more\n        }\n    }\n}\n"), "{main}");
    assert_eq!(project.take(&reply), [""; 0]);
}

#[test]
fn a_value_gets_a_name() {
    let mut project = Project::start("variable", MAIN);
    let value = project.node(MAIN_FILE, "pour(count)", "count");
    let reply = project.extract("variable", &[value], "drops");
    let main = project.main_or_why(&reply).expect("it can be done");
    assert!(
        main.contains("    count: Int = 3\n    drops: Int = count\n    lamp.pour(drops)\n"),
        "{main}"
    );
    let lit = project.node(MAIN_FILE, "if lamp.is_lit()", "lamp.is_lit()");
    let reply = project.extract("variable", &[lit], "is_bright");
    let main = project.main_or_why(&reply).expect("it can be done");
    assert!(
        main.contains("\n    is_bright: Bool = lamp.is_lit()\n\n    if is_bright {\n"),
        "{main}"
    );
    assert_eq!(project.take(&reply), [""; 0]);
}

#[test]
fn a_value_keeps_its_place_among_the_calls() {
    let main = r"using Standard

next: function (count: ref Int) value: Int {
    count += 1
    value = count
}

sum: function (left: Int, right: Int) Int => left + right

main: function () nothing {
    count: Int = 0
    other: Int = 0
    total: Int = sum(next(ref count), count + 1)
    total = sum(sum(1, 2), other + 2)
}
";
    let project = Project::start("order", main);
    let named = |around: &str, code: &str| {
        let node = project.node(MAIN_FILE, around, code);
        project.main_or_why(&project.extract("variable", &[node], "more"))
    };
    let why = named("count + 1)", "count + 1").expect_err("it changes before");
    assert_eq!(
        why,
        "`next(ref count)` happens before it. Give that a name first"
    );
    let main = named("other + 2", "other + 2").expect("nothing changes it");
    assert!(
        main.contains("    more: Int = other + 2\n    total = sum(sum(1, 2), more)\n"),
        "{main}"
    );
    let first = named("next(ref count)", "next(ref count)").expect("it is first");
    assert!(
        first.contains("    more: Int = next(ref count)\n"),
        "{first}"
    );
}

#[test]
fn what_can_not_be_taken_out_says_why() {
    let main = r"using Standard

main: function () nothing {
    count: Int = 0
    loop if count < 9 {
        count += 1
        if count == 5 {
            break
        }
    }
    if count > 1 and count * 2 < 7 {
        return
    }
    count = 2
}
";
    let project = Project::start("refused", main);
    let why = |what: &str, code: &str, name: &str| {
        let node = project.node(MAIN_FILE, code, code);
        let reply = project.extract(what, &[node], name);
        reply["why"]
            .as_str()
            .unwrap_or_else(|| panic!("{reply}"))
            .to_owned()
    };
    let leaves = "if count == 5 {\n            break\n        }";
    assert!(why("function", leaves, "part").contains("leaves a loop"));
    let returns = "if count > 1 and count * 2 < 7 {\n        return\n    }";
    assert!(why("function", returns, "part").contains("leaves the function"));
    assert!(why("function", "count = 2", "main").contains("there is a `main` already"));
    assert!(why("variable", "count < 9", "more").contains("in every round"));
    assert!(why("variable", "count * 2 < 7", "more").contains("only worked out sometimes"));
}

#[test]
fn the_compiler_is_asked_before_a_change() {
    let project = Project::start("accepts", MAIN);
    let count = project.node(MAIN_FILE, "pour(count)", "count");
    let problems = |code: &str| {
        let edit = json!([{ "do": "replace", "node": count, "code": code }]);
        let reply = project.ask("lilac/change", MAIN_FILE, &json!({ "edits": edit }));
        project.problems(&reply)
    };
    assert_eq!(problems("count + 1"), [""; 0]);
    assert_eq!(problems("lamp.is_lit()").len(), 1);
    assert_eq!(problems("nobody").len(), 1);

    // A declaration: who uses it is looked at too.
    let oil = project.node(LAMP_FILE, "oil: Int\n", "oil: Int");
    let edit = json!([{ "do": "replace", "node": oil, "code": "oil: Bool" }]);
    let reply = project.ask("lilac/change", LAMP_FILE, &json!({ "edits": edit }));
    assert!(!project.problems(&reply).is_empty());
    let edit = json!([{ "do": "insert", "place": "after", "node": oil, "code": "color: Int" }]);
    let reply = project.ask("lilac/change", LAMP_FILE, &json!({ "edits": edit }));
    assert!(
        !project.problems(&reply).is_empty(),
        "a field without a value"
    );
}

/// `not` before a call that can fail is no code.
#[test]
fn asking_whether_a_call_works_has_no_opposite() {
    let main = r#"using Standard
using Game

main: function () nothing {
    count: Int = 0
    if read_number("5") {
        count = 1
    } else {
        count = 2
    }
    if Lamp.new(1).is_lit() {
        count = 3
    } else {
        count = 4
    }
}
"#;
    let project = Project::start("failing", main);
    let turn = |around: &str| {
        let start = main.find(around).expect("it is there");
        let end = main[start..].find("\n    }\n").expect("its end") + 6;
        let code = &main[start..start + end];
        let node = project.node(MAIN_FILE, code, code);
        let edit = json!([{ "do": "invert", "node": node }]);
        project.ask("lilac/change", MAIN_FILE, &json!({ "edits": edit }))
    };
    let works = turn("if read_number");
    let why = works["why"].as_str().unwrap_or_default();
    assert!(why.contains("whether a call works"), "{works}");
    assert_eq!(project.problems(&turn("if Lamp.new")), [""; 0]);
}

/// A comparison becomes its opposite, unless its type has no operator for that.
#[test]
fn a_comparison_has_an_opposite_where_its_type_has() {
    let main = r"using Standard

Rank: structure {
    place: Int

    @less_than: function (a: Rank, b: Rank) Bool => a.place < b.place
}

lowest[T]: function (a: T, b: T) lower: T {
    lower = b
    if @has_hook(@less_than, function (T, T) Bool) {
        if a < b {
            lower = a
        } else {
            lower = b
        }
    }
}

main: function () nothing {
    count: Int = 0
    speed: Float = 1.5
    first: Rank = Rank { place = 1 }
    second: Rank = Rank { place = 2 }
    if first < second {
        count = 1
    } else {
        count = 2
    }
    if speed > 1.0 {
        count = 3
    } else {
        count = 4
    }
}
";
    let project = Project::start("opposites", main);
    let turned = |head: &str| {
        let start = main.find(head).expect("it is there");
        let line = main[..start].rfind('\n').map_or(0, |line| line + 1);
        let last = format!("\n{}}}\n", &main[line..start]);
        let end = start + main[start..].find(&last).expect("its end") + last.len() - 1;
        let node = project.node(MAIN_FILE, &main[start..end], &main[start..end]);
        let edit = json!([{ "do": "invert", "node": node }]);
        let reply = project.ask("lilac/change", MAIN_FILE, &json!({ "edits": edit }));
        assert_eq!(project.problems(&reply), [""; 0]);
        project.texts_with(&reply)[MAIN_FILE].clone()
    };
    assert!(turned("if speed").contains("if speed <= 1.0 {"));
    assert!(turned("if first").contains("if not (first < second) {"));
    assert!(turned("if a <").contains("if not (a < b) {"));
}

/// A function that starts a thread and then changes what it uses.
#[test]
fn a_change_may_not_let_threads_meet() {
    let main = r"using Standard
using Standard.Threads

score: Int = 0

Job: structure {
    seen: Int

    run: function (self) nothing {
        self.seen = score
    }
}

main: function () nothing {
    score = 1
    thread: Thread[Job] = Thread[Job].start(Job { seen = 0 })
    thread.join()
}
";
    let project = Project::start("threads", main);
    let add = |before: &str, code: &str| {
        let node = project.node(MAIN_FILE, before, before);
        let edit = json!([{ "do": "insert", "place": "before", "node": node, "code": code }]);
        let reply = project.ask("lilac/change", MAIN_FILE, &json!({ "edits": edit }));
        project.problems(&reply)
    };
    assert_eq!(add("score = 1", "score = 2"), [""; 0]);
    let problems = add("thread.join()", "score = 2");
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("`score` changes while a thread may be using it"));
}

/// What VS Code offers for a selection, without keeping what the code means.
#[test]
fn an_editor_offers_changes_and_works_out_the_one_that_is_picked() {
    let main = r"using Standard

main: function () nothing {
    count: Int = 3
    double: Int = count * 2
    count += double
    if count > 5 {
        count = 0
    } else {
        count = 1
    }
    loop if count < 9 {
        count += 1
    }
}
";
    let folder = project("changing-offers", main);
    let edits = json!({ "resolveSupport": { "properties": ["edit"] } });
    let capabilities = json!({ "textDocument": { "codeAction": edits } });
    let workspace = open_as(&folder, &capabilities, &json!({}));
    let address = uri(&folder.join(MAIN_FILE));
    let document = json!({ "uri": address, "version": 1, "languageId": "lilac", "text": main });
    say(
        &workspace,
        "textDocument/didOpen",
        &json!({ "textDocument": document }),
    );
    hear(&workspace, is_checked);

    let place = |at: usize| {
        let before = &main[..at];
        let column = at - before.rfind('\n').map_or(0, |line| line + 1);
        json!({ "line": before.matches('\n').count(), "character": column })
    };
    let offers = |code: &str| -> Vec<Value> {
        let start = main.find(code).expect("it is in it");
        let range = json!({ "start": place(start), "end": place(start + code.len()) });
        let params = json!({
            "textDocument": { "uri": address }, "range": range, "context": { "diagnostics": [] },
        });
        let answer = ask(&workspace, "textDocument/codeAction", &params);
        answer["result"].as_array().expect("a list").clone()
    };
    let titles = |offers: &[Value]| -> Vec<String> {
        let titles = offers
            .iter()
            .map(|offer| offer["title"].as_str().expect("a title"));
        titles.map(str::to_owned).collect()
    };
    let edited = |offer: &Value| -> String {
        let edits: Vec<lsp_types::TextEdit> =
            serde_json::from_value(offer["edit"]["changes"][address.as_str()].clone())
                .expect("edits");
        let lines = lilac_lsp::convert::LineIndex::new(main);
        let mut text = main.to_owned();
        for edit in edits.iter().rev() {
            let (start, end) = (lines.offset(edit.range.start), lines.offset(edit.range.end));
            text.replace_range(
                start.expect("a place")..end.expect("a place"),
                &edit.new_text,
            );
        }
        text
    };

    let found = offers("\n    double: Int = count * 2\n    count += double\n");
    assert_eq!(titles(&found), ["Make a function of this"]);
    assert!(found[0]["edit"].is_null(), "that costs a check");
    let answer = ask(&workspace, "codeAction/resolve", &found[0]);
    let text = edited(&answer["result"]);
    assert!(
        text.contains("    count: Int = 3\n    new_function(ref count)\n"),
        "{text}"
    );
    assert!(
        text.contains("new_function: function (count: ref Int) nothing {\n    double: Int"),
        "{text}"
    );

    let found = offers("count * 2");
    assert_eq!(titles(&found), ["Give this a name"]);
    let answer = ask(&workspace, "codeAction/resolve", &found[0]);
    let text = edited(&answer["result"]);
    assert!(
        text.contains("    new_value: Int = count * 2\n    double: Int = new_value\n"),
        "{text}"
    );
    let answer = ask(&workspace, "codeAction/resolve", &offers("count < 9")[0]);
    assert!(answer["error"]["message"]
        .as_str()
        .is_some_and(|why| why.contains("every round")));

    let found = offers("if count > 5");
    assert_eq!(titles(&found), ["Turn this `if` around"]);
    let text = edited(&found[0]);
    let turned = "    if count <= 5 {\n        count = 1\n    } else {\n        count = 0\n    }\n";
    assert!(text.contains(turned), "{text}");
    assert!(offers("count: Int").is_empty());
}
