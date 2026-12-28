//! Faded hints: unused names and unreachable statements, published as
//! `Hint` + `Unnecessary` beside the compiler's diagnostics.

use std::time::Duration;

use lsp_server::{Connection, Message, Notification, Request, RequestId};
use lsp_types::{
    DiagnosticSeverity, DiagnosticTag, DidOpenTextDocumentParams, PublishDiagnosticsParams,
    TextDocumentItem, Url,
};

fn start_server() -> (Connection, std::thread::JoinHandle<()>) {
    let (server, client) = Connection::memory();
    let handle = std::thread::spawn(move || {
        let _ = lilac_lsp::run(server);
    });
    (client, handle)
}

fn request(client: &Connection, id: i32, method: &str, params: serde_json::Value) {
    let id = RequestId::from(id);
    client
        .sender
        .send(Message::Request(Request {
            id: id.clone(),
            method: method.to_owned(),
            params,
        }))
        .expect("request");
    loop {
        match client.receiver.recv_timeout(Duration::from_secs(60)) {
            Ok(Message::Response(response)) if response.id == id => return,
            Ok(_) => {}
            Err(err) => panic!("no response for {id:?}: {err}"),
        }
    }
}

fn notify(client: &Connection, method: &str, params: serde_json::Value) {
    client
        .sender
        .send(Message::Notification(Notification {
            method: method.to_owned(),
            params,
        }))
        .expect("notify");
}

/// Starts a server (on `root` when given), opens `uri` with `text`, and
/// returns what it publishes for it, then shuts it down.
fn published(root: Option<&Url>, uri: &Url, text: &str) -> PublishDiagnosticsParams {
    let (client, handle) = start_server();
    let params = match root {
        Some(root) => serde_json::json!({ "capabilities": {}, "rootUri": root.as_str() }),
        None => serde_json::json!({ "capabilities": {} }),
    };
    request(&client, 1, "initialize", params);
    notify(&client, "initialized", serde_json::Value::Null);
    let open = DidOpenTextDocumentParams {
        text_document: TextDocumentItem {
            uri: uri.clone(),
            language_id: "lilac".to_owned(),
            version: 1,
            text: text.to_owned(),
        },
    };
    notify(
        &client,
        "textDocument/didOpen",
        serde_json::to_value(open).expect("params"),
    );
    let published = loop {
        match client.receiver.recv_timeout(Duration::from_secs(10)) {
            Ok(Message::Notification(notification))
                if notification.method == "textDocument/publishDiagnostics" =>
            {
                let params: PublishDiagnosticsParams =
                    serde_json::from_value(notification.params).expect("params");
                if params.uri == *uri {
                    break params;
                }
            }
            Ok(_) => {}
            Err(err) => panic!("no diagnostics: {err}"),
        }
    };
    request(&client, 2, "shutdown", serde_json::Value::Null);
    notify(&client, "exit", serde_json::Value::Null);
    handle.join().expect("server");
    published
}

/// The hints in `published` as `(line, message)`, after checking each is
/// a faded hint.
fn hints(published: &PublishDiagnosticsParams) -> Vec<(u32, String)> {
    published
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Some(DiagnosticSeverity::HINT))
        .map(|diagnostic| {
            assert_eq!(
                diagnostic.tags.as_deref(),
                Some(&[DiagnosticTag::UNNECESSARY][..])
            );
            (diagnostic.range.start.line, diagnostic.message.clone())
        })
        .collect()
}

const PROGRAM: &str = "\
private {
    unused_helper: function () nothing {
    }
    used_helper: function (unused_param: @bit32, _ignored: @bit32) r: @bit32 {
        r = 0x1
    }
}

Counter: structure {
    count: @bit32
    @on_drop: function (self) nothing {
    }
}

main: function () nothing {
    unused: @bit32 = 0x1
    used: @bit32 = 0x2
    used = used_helper(used, 0x3)
    used == 0x2
    return
    later: @bit32 = 0x4
    @trap()
}
";

#[test]
fn unused_names_and_unreachable_statements_are_faded() {
    let uri = Url::parse("file:///c:/hints/main.lilac").expect("uri");
    let published = published(None, &uri, PROGRAM);
    assert_eq!(
        hints(&published),
        vec![
            (1, "`unused_helper` is never used".to_owned()),
            (3, "parameter `unused_param` is never used".to_owned()),
            (15, "local `unused` is never used".to_owned()),
            (18, "this value is never used".to_owned()),
            (20, "unreachable code".to_owned()),
        ],
        "{:?}",
        published.diagnostics
    );
    assert_eq!(
        published.diagnostics.len(),
        5,
        "{:?}",
        published.diagnostics
    );
}

#[test]
fn an_unused_alias_is_faded() {
    let dir = std::env::temp_dir().join("lilac-lsp-hints-alias");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("geometry")).expect("mkdir");
    std::fs::write(
        dir.join("geometry").join("geo.lilac"),
        "area: function () r: @bit32 {\n    r = 0x1\n}\n",
    )
    .expect("write");
    let text = "using geometry as Geo\nusing geometry as Used\n\
                main: function () nothing {\n    x: @bit32 = Used.area()\n    y: @bit32 = x\n}\n";
    let main = dir.join("main.lilac");
    std::fs::write(&main, text).expect("write");
    let root = Url::from_directory_path(&dir).expect("root");
    let uri = Url::from_file_path(&main).expect("uri");
    let published = published(Some(&root), &uri, text);
    assert_eq!(
        hints(&published),
        vec![
            (0, "alias `Geo` is never used".to_owned()),
            (4, "local `y` is never used".to_owned()),
        ],
        "{:?}",
        published.diagnostics
    );
}

/// A scope with an error gets no hints: what the checker skipped after
/// the error may be what uses its names.
#[test]
fn a_scope_with_an_error_gets_no_hints() {
    let uri = Url::parse("file:///c:/hints/broken.lilac").expect("uri");
    let text = "main: function () nothing {\n    a: @bit32 = 0x1\n    b: @bit32 = missing\n}\n";
    let published = published(None, &uri, text);
    assert_eq!(hints(&published), Vec::new(), "{:?}", published.diagnostics);
    assert_eq!(
        published.diagnostics.len(),
        1,
        "{:?}",
        published.diagnostics
    );
}

#[test]
fn fail_ends_a_block_and_captures_are_locals() {
    let uri = Url::parse("file:///c:/hints/fail.lilac").expect("uri");
    let text = "halve: function (n: @bit32) half: @bit32 else odd: @bit32 {\n    \
                if n == 0x9 {\n        odd = n\n        fail\n        n = 0x0\n    }\n    \
                half = n\n}\n\
                main: function () nothing {\n    \
                if halve(0x2) -> half: @bit32 {\n    } else -> odd: @bit32 {\n    }\n}\n";
    let published = published(None, &uri, text);
    assert_eq!(
        hints(&published),
        vec![
            (4, "unreachable code".to_owned()),
            (9, "local `half` is never used".to_owned()),
            (10, "local `odd` is never used".to_owned()),
        ],
        "{:?}",
        published.diagnostics
    );
}

#[test]
fn a_doc_link_that_names_nothing_is_faded() {
    let uri = Url::parse("file:///c:/hints/docs.lilac").expect("uri");
    let text = "\
/// Like [main], not [Missing.thing] or [`List[T]`].
///  Nor `[in.code]`, but [gone].
main: function () nothing {
}
";
    let published = published(None, &uri, text);
    let ranges: Vec<_> = published
        .diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.range, diagnostic.message.clone()))
        .collect();
    let at = |line, start, end| {
        lsp_types::Range::new(
            lsp_types::Position::new(line, start),
            lsp_types::Position::new(line, end),
        )
    };
    assert_eq!(
        ranges,
        vec![
            (at(0, 21, 36), "`Missing.thing` names nothing".to_owned()),
            (at(1, 26, 32), "`gone` names nothing".to_owned()),
        ]
    );
}

/// `lent T`, the old name for a `ref T` parameter, still checks, and its
/// hint carries the fix.
#[test]
fn the_old_word_lent_offers_ref() {
    let uri = Url::parse("file:///c:/hints/main.lilac").expect("uri");
    let text = "add_one: function (n: lent @bit32) nothing {\n    n = 0x1\n}\n\n\
                main: function () nothing {\n    n: @bit32 = 0x0\n    add_one(ref n)\n}\n";
    let published = published(None, &uri, text);
    let [diagnostic] = published.diagnostics.as_slice() else {
        panic!("one hint: {:?}", published.diagnostics);
    };
    assert_eq!(
        hints(&published),
        [(
            0,
            "`lent` is the old name for `ref`: a `ref` parameter lends for the call".to_owned()
        )]
    );
    let edit = &diagnostic.data.as_ref().expect("a fix")["fixes"][0]["edit"];
    assert_eq!(edit["newText"], "ref");
    assert_eq!(edit["range"]["start"]["character"], 22);
    assert_eq!(edit["range"]["end"]["character"], 26);
}

/// An `else break` that ends a `loop if` chain does nothing, and its hint
/// removes it. One of an `if` inside a loop is needed, and so is a comment.
#[test]
fn an_else_break_after_loop_if_is_faded() {
    let uri = Url::parse("file:///c:/hints/main.lilac").expect("uri");
    let text = "\
main: function () nothing {
    n: @bit32 = 0x0
    loop if @i_less_than_u_32(n, 0x3) {
        n = @i_add_32(n, 0x1)
    } else break
    loop if @i_less_than_u_32(n, 0x4) {
        n = @i_add_32(n, 0x1)
    } else if @i_less_than_u_32(n, 0x5) {
        n = @i_add_32(n, 0x2)
    } else {
        break
    }
    loop {
        if @i_less_than_u_32(n, 0x9) {
            n = @i_add_32(n, 0x1)
        } else break
    }
    loop if @i_less_than_u_32(n, 0xA) {
        n = @i_add_32(n, 0x1)
    } else {
        // done
        break
    }
}
";
    let published = published(None, &uri, text);
    let message = "`loop if` ends when its condition is false, so this is not needed".to_owned();
    assert_eq!(hints(&published), [(4, message.clone()), (9, message)]);

    let edit = &published.diagnostics[0].data.as_ref().expect("a fix")["fixes"][0]["edit"];
    assert_eq!(edit["newText"], "");
    assert_eq!(edit["range"]["start"]["character"], 5);
    assert_eq!(edit["range"]["end"]["character"], 16);
}

/// A declaration that says its type twice, where once will do.
#[test]
fn a_type_said_twice_is_faded() {
    let uri = Url::parse("file:///c:/twice.lilac").expect("uri");
    let text = "\
Pair: structure {
    a: @bit8
    of: function (a: @bit8) pair: Pair { pair = Pair { a = a } }
    size: function () size: Size { size = Size { n = 0x1 } }
    open: function () pair: Pair else nothing { pair = Pair { a = 0x1 } }
    get: function (self) a: @bit8 { a = self.a }
}
Size: structure { n: @bit8 }
Couple: alias Pair
@conversion: function (from: Size) to: Pair { to = Pair { a = from.n } }
other: function () pair: Pair { pair = Pair { a = 0x2 } }
use: function (_pair: Pair) nothing { }
main: function () nothing {
    a: Pair = Pair.of(0x1)
    b: Pair = .of(0x1)
    c: Pair = Pair { a = 0x1 }
    d: Pair = Pair.open() else { return }
    e: Pair.of(0x1)
    f: Pair { a = 0x1 }
    g: Pair = Pair.size()
    h: Pair = Couple.of(0x1)
    i: Pair = other()
    j: Pair => Pair.of(0x1)
    k: Pair = a
    use(a) use(b) use(c) use(d) use(e) use(f) use(g) use(h) use(i) use(j) use(k)
}
";
    let text = text.replace(") use", ")\n    use");
    let published = published(None, &uri, &text);
    let message = "the type is already said, so this is not needed".to_owned();
    let wanted = [13, 14, 15, 16].map(|line| (line, message.clone()));
    assert_eq!(hints(&published), wanted, "{:#?}", published.diagnostics);

    // What is left is the short declaration.
    let lines: Vec<&str> = text.lines().collect();
    let left = published.diagnostics.iter().map(|hint| {
        let edit = &hint.data.as_ref().expect("a fix")["fixes"][0]["edit"];
        assert_eq!(edit["newText"], "");
        let line = lines[hint.range.start.line as usize];
        let (from, to) = (hint.range.start.character, hint.range.end.character);
        format!("{}{}", &line[..from as usize], &line[to as usize..])
    });
    let left: Vec<String> = left.collect();
    assert_eq!(
        left,
        [
            "    a: Pair.of(0x1)",
            "    b: Pair.of(0x1)",
            "    c: Pair { a = 0x1 }",
            "    d: Pair.open() else { return }",
        ]
    );
}
