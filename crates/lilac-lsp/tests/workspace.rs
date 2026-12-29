//! The server inside another program (`lilac_lsp::workspace`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lilac_lsp::workspace::Workspace;
use lsp_types::Url;
use serde_json::{json, Value};

/// How long a slow machine gets for an answer.
const LONG: Duration = Duration::from_secs(120);

/// A project of its own for the test `name`, with `Standard` mounted.
fn project(name: &str, code: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("lilac-workspace-{name}"));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("creates");
    let manifest = "[libraries]\nStandard = { bundled = true }\n";
    std::fs::write(folder.join("lilac.toml"), manifest).expect("writes");
    std::fs::write(folder.join("main.lilac"), code).expect("writes");
    folder
}

fn uri(path: &Path) -> Url {
    Url::from_file_path(path).expect("a uri")
}

fn say(workspace: &Workspace, method: &str, params: &Value) {
    let text = json!({ "jsonrpc": "2.0", "method": method, "params": params }).to_string();
    assert!(workspace.send(&text), "{text}");
}

/// Its messages until one that `is_wanted`, which is the last.
fn hear(workspace: &Workspace, is_wanted: impl Fn(&Value) -> bool) -> Vec<Value> {
    let until = Instant::now() + LONG;
    let mut heard = Vec::new();
    while Instant::now() < until {
        let Some(text) = workspace.receive(Duration::from_secs(1)) else {
            continue;
        };
        let message: Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(message["jsonrpc"], "2.0");
        heard.push(message);
        if is_wanted(&heard[heard.len() - 1]) {
            return heard;
        }
    }
    panic!("it never came: {heard:?}");
}

fn ask(workspace: &Workspace, method: &str, params: &Value) -> Value {
    let text = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params }).to_string();
    assert!(workspace.send(&text), "{text}");
    let mut heard = hear(workspace, |message| message["id"] == 7);
    heard.pop().expect("the answer")
}

fn is_checked(message: &Value) -> bool {
    message["method"] == "lilac/checked" && message["params"]["current"] == true
}

fn open(folder: &Path, options: &Value) -> Workspace {
    let workspace = Workspace::open().expect("a thread");
    let mut options = options.clone();
    options["reportChecks"] = json!(true);
    let libraries = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib");
    options["bundledLibraries"] = json!(libraries.display().to_string());
    let params = json!({
        "capabilities": {},
        "rootUri": uri(folder),
        "initializationOptions": options,
    });
    let answer = ask(&workspace, "initialize", &params);
    assert!(answer["result"]["capabilities"].is_object(), "{answer}");
    say(&workspace, "initialized", &json!({}));
    workspace
}

/// The problems of each check: errors alone, as text.
fn errors(heard: &[Value]) -> Vec<String> {
    heard
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .filter_map(|message| message["params"]["diagnostics"].as_array().cloned())
        .flatten()
        .filter(|found| found["severity"] == 1)
        .map(|found| found["message"].as_str().expect("text").to_owned())
        .collect()
}

#[test]
fn a_project_is_checked_and_asked_about() {
    let code = "main: function () nothing {\n    helper()\n    wrong()\n}\n\nhelper: function () nothing {\n}\n";
    let folder = project("asked", code);
    let workspace = open(&folder, &json!({}));
    let found = errors(&hear(&workspace, is_checked));
    assert!(found.len() == 1 && found[0].contains("wrong"), "{found:?}");

    let file = uri(&folder.join("main.lilac"));
    let at = json!({ "textDocument": { "uri": file }, "position": { "line": 1, "character": 6 } });
    let answer = ask(&workspace, "textDocument/definition", &at);
    assert!(answer.to_string().contains("\"line\":5"), "{answer}");

    let text = code.replace("wrong()", "helper()");
    let document = json!({ "uri": file, "languageId": "lilac", "version": 1, "text": text });
    say(
        &workspace,
        "textDocument/didOpen",
        &json!({ "textDocument": document }),
    );
    assert_eq!(errors(&hear(&workspace, is_checked)), Vec::<String>::new());
}

/// A mistake in the compiler is said, what was known before is still answered, and the next
/// check is as good as any.
#[test]
fn a_mistake_in_the_compiler_leaves_the_last_answers() {
    let code = "main: function () nothing {\n    helper()\n}\n\nhelper: function () nothing {\n}\n";
    let folder = project("mistake", code);
    let workspace = open(&folder, &json!({ "plantedPanic": "poison" }));
    assert_eq!(errors(&hear(&workspace, is_checked)), Vec::<String>::new());

    let file = uri(&folder.join("main.lilac"));
    let edited = |version: i32, more: &str| {
        let text = format!("{code}{more}");
        json!({
            "textDocument": { "uri": file, "version": version, "languageId": "lilac", "text": text },
            "contentChanges": [{ "text": text }],
        })
    };
    say(
        &workspace,
        "textDocument/didOpen",
        &edited(1, "poison: function () nothing {\n}\n"),
    );
    let failed = |heard: Vec<Value>| {
        let text = heard[heard.len() - 1]["params"]["failed"].clone();
        assert!(text.to_string().contains("the planted mistake"), "{text}");
    };
    failed(hear(&workspace, is_checked));

    let at = json!({ "textDocument": { "uri": file }, "position": { "line": 1, "character": 6 } });
    let answer = ask(&workspace, "textDocument/definition", &at);
    assert!(answer.to_string().contains("\"line\":4"), "{answer}");
    assert!(workspace.is_running());

    // It is said again each time.
    let more = "poison: function () nothing {\n}\n\n";
    say(&workspace, "textDocument/didChange", &edited(2, more));
    failed(hear(&workspace, is_checked));

    say(&workspace, "textDocument/didChange", &edited(3, "a: b\n"));
    assert_eq!(errors(&hear(&workspace, is_checked)).len(), 1);
}

#[test]
fn what_is_no_message_is_refused() {
    let workspace = Workspace::open().expect("a thread");
    assert!(!workspace.send(""));
    assert!(!workspace.send("{\"id\":"));
    assert!(!workspace.send("[]"));
    assert!(workspace.receive(Duration::ZERO).is_none());
    assert!(workspace.is_running());
    // A wrong beginning ends it, as it ends `lilac-lsp`.
    assert!(workspace.send("{\"method\":\"exit\"}"));
    assert!(workspace.receive(LONG).is_none());
    workspace.close();
    assert!(!workspace.is_running());
}

/// A check without end stops, for a newer one and for the end.
#[test]
fn a_check_is_cancelled() {
    let code = "main: function () nothing {\n}\n";
    let folder = project(
        "endless",
        &format!("{code}forever: function () nothing {{\n}}\n"),
    );
    let workspace = open(&folder, &json!({ "plantedEndless": "forever" }));
    assert!(workspace.receive(Duration::from_secs(1)).is_none());
    workspace.close();

    let workspace = open(&folder, &json!({ "plantedEndless": "forever" }));
    assert!(workspace.receive(Duration::from_secs(1)).is_none());
    let file = uri(&folder.join("main.lilac"));
    let document = json!({ "uri": file, "languageId": "lilac", "version": 1, "text": code });
    say(
        &workspace,
        "textDocument/didOpen",
        &json!({ "textDocument": document }),
    );
    hear(&workspace, is_checked);
}

/// Whatever it is at: before it began, in the middle of a check, and with questions
/// waiting.
#[test]
fn closing_is_quick_and_wakes_who_waits() {
    drop(Workspace::open().expect("a thread"));

    let folder = project("closing", "main: function () nothing {\n}\n");
    for wait in [0, 220, 260, 300, 400] {
        let workspace = open(&folder, &json!({}));
        std::thread::sleep(Duration::from_millis(wait));
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| while workspace.receive(LONG).is_some() {});
            for _ in 0..200 {
                let symbols =
                    json!({ "id": 1, "method": "workspace/symbol", "params": { "query": "" } });
                assert!(workspace.send(&symbols.to_string()));
            }
            let from = Instant::now();
            workspace.close();
            assert!(from.elapsed() < Duration::from_secs(5), "{wait}");
            waiting.join().expect("it wakes up");
        });
        assert!(!workspace.send("{\"method\":\"a\"}"));
    }
}

#[test]
fn a_tree_is_that_of_the_text_of_now() {
    let folder = project(
        "tree",
        "main: function () nothing {\n    one()\n    two()\n}\n",
    );
    let workspace = open(&folder, &json!({}));
    let file = uri(&folder.join("main.lilac"));
    let about = json!({ "textDocument": { "uri": file } });

    // It waits for no check, and not for the file to be open.
    let first = ask(&workspace, "lilac/tree", &about)["result"].clone();
    assert!(first["text"].as_str().expect("text").contains("one()"));

    // With a space more, every node keeps its number, and with two pieces less some are gone.
    let text = "main:  function () nothing {\n    one()\n    two()\n}\n";
    let document = json!({ "uri": file, "languageId": "lilac", "version": 1, "text": text });
    let opened = json!({ "textDocument": document });
    say(&workspace, "textDocument/didOpen", &opened);
    let second = ask(&workspace, "lilac/tree", &about)["result"].clone();
    assert_eq!(second["text"], text);
    assert_eq!(first["nodes"], second["nodes"]);
    assert_ne!(first["pieces"], second["pieces"]);
    assert_eq!(first["workspace"], second["workspace"]);

    // Deeper than any thread's own stack goes.
    let deep = format!("main: function () nothing {{ {} }}", "(".repeat(100_000));
    let changed = json!({
        "textDocument": { "uri": file, "version": 2 },
        "contentChanges": [{ "text": deep }],
    });
    say(&workspace, "textDocument/didChange", &changed);
    let third = ask(&workspace, "lilac/tree", &about)["result"].clone();
    assert_eq!(third["text"], deep);

    let gone = json!({ "textDocument": { "uri": uri(&folder.join("gone.lilac")) } });
    assert!(ask(&workspace, "lilac/tree", &gone)["result"].is_null());
    workspace.close();
}

#[test]
fn what_a_namespace_offers_has_its_documentation() {
    let code = "main: function () nothing {\n}\n\n/// Lights it.\n/// Card: Light\nlight: function (by: @bit8) nothing {\n}\n\nprivate {\n    hidden: function () nothing {\n    }\n}\n";
    let folder = project("items", code);
    let workspace = open(&folder, &json!({}));
    hear(&workspace, is_checked);
    let answer = ask(&workspace, "lilac/items", &json!({ "namespace": "" }));
    let items = answer["result"].as_array().expect("a list");
    let named = |name: &str| items.iter().find(|item| item["label"] == name);
    let light = named("light").expect("it is public");
    assert!(light.to_string().contains("Card: Light"), "{light}");
    assert!(named("hidden").is_none(), "{answer}");
    let answer = ask(
        &workspace,
        "lilac/items",
        &json!({ "namespace": "No.Such" }),
    );
    assert!(
        answer["result"].as_array().is_none_or(Vec::is_empty),
        "{answer}"
    );
    workspace.close();
}
