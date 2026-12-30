//! What the tests of the server inside another program share.
#![allow(dead_code)] // Each uses some of it.

pub mod whole;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lilac_lsp::workspace::Workspace;
use lsp_types::Url;
use serde_json::{json, Value};

/// How long a slow machine gets for an answer.
pub const LONG: Duration = Duration::from_secs(120);

/// A project of its own for the test `name`, with `Standard` mounted.
pub fn project(name: &str, code: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("lilac-workspace-{name}"));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).expect("creates");
    let manifest = "[libraries]\nStandard = { bundled = true }\n";
    std::fs::write(folder.join("lilac.toml"), manifest).expect("writes");
    std::fs::write(folder.join("main.lilac"), code).expect("writes");
    folder
}

pub fn uri(path: &Path) -> Url {
    Url::from_file_path(path).expect("a uri")
}

pub fn say(workspace: &Workspace, method: &str, params: &Value) {
    let text = json!({ "jsonrpc": "2.0", "method": method, "params": params }).to_string();
    assert!(workspace.send(&text), "{text}");
}

/// Its messages until one that `is_wanted`, which is the last.
pub fn hear(workspace: &Workspace, is_wanted: impl Fn(&Value) -> bool) -> Vec<Value> {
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

pub fn ask(workspace: &Workspace, method: &str, params: &Value) -> Value {
    let text = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params }).to_string();
    assert!(workspace.send(&text), "{text}");
    let mut heard = hear(workspace, |message| message["id"] == 7);
    heard.pop().expect("the answer")
}

pub fn is_checked(message: &Value) -> bool {
    message["method"] == "lilac/checked" && message["params"]["current"] == true
}

pub fn open(folder: &Path, options: &Value) -> Workspace {
    open_as(folder, &json!({}), options)
}

/// The same for a client that says it can do `capabilities`.
pub fn open_as(folder: &Path, capabilities: &Value, options: &Value) -> Workspace {
    let workspace = Workspace::open().expect("a thread");
    let mut options = options.clone();
    options["reportChecks"] = json!(true);
    let libraries = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib");
    options["bundledLibraries"] = json!(libraries.display().to_string());
    let params = json!({
        "capabilities": capabilities,
        "rootUri": uri(folder),
        "initializationOptions": options,
    });
    let answer = ask(&workspace, "initialize", &params);
    assert!(answer["result"]["capabilities"].is_object(), "{answer}");
    say(&workspace, "initialized", &json!({}));
    workspace
}

/// The problems of each check: errors alone, as text.
pub fn errors(heard: &[Value]) -> Vec<String> {
    heard
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .filter_map(|message| message["params"]["diagnostics"].as_array().cloned())
        .flatten()
        .filter(|found| found["severity"] == 1)
        .map(|found| found["message"].as_str().expect("text").to_owned())
        .collect()
}

/// The numbers of a text as source maps write them.
pub fn numbers(text: &str) -> Vec<i64> {
    let digits = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut found, mut number, mut shift) = (Vec::new(), 0, 0);
    for letter in text.chars() {
        let digit = i64::try_from(digits.find(letter).expect("a digit")).expect("small");
        number |= (digit & 31) << shift;
        shift += 5;
        if digit < 32 {
            let half = number >> 1;
            found.push(if number & 1 == 1 { -half } else { half });
            (number, shift) = (0, 0);
        }
    }
    found
}

/// A node of a tree: its number and its bytes.
#[derive(Clone, Debug)]
pub struct Node {
    pub id: i64,
    pub start: usize,
    pub end: usize,
}

pub fn nodes(tree: &Value) -> Vec<Node> {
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
