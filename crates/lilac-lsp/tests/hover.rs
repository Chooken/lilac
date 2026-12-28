use std::time::Duration;

use lsp_server::{Connection, Message, Notification, Request, RequestId};
use lsp_types::{
    DidOpenTextDocumentParams, Hover, HoverContents, PublishDiagnosticsParams, TextDocumentItem,
    Url,
};

fn start_server() -> (Connection, std::thread::JoinHandle<()>) {
    let (server, client) = Connection::memory();
    let handle = std::thread::spawn(move || {
        let _ = lilac_lsp::run(server);
    });
    (client, handle)
}

fn read_response(client: &Connection, id: &RequestId) -> lsp_server::Response {
    loop {
        match client.receiver.recv_timeout(Duration::from_secs(60)) {
            Ok(Message::Response(response)) if &response.id == id => return response,
            Ok(_) => {}
            Err(err) => panic!("no response for {id:?}: {err}"),
        }
    }
}

fn initialize(client: &Connection) {
    let id = RequestId::from(1);
    client
        .sender
        .send(Message::Request(Request {
            id: id.clone(),
            method: "initialize".to_owned(),
            params: serde_json::json!({ "capabilities": {} }),
        }))
        .expect("initialize");
    read_response(client, &id);
    client
        .sender
        .send(Message::Notification(Notification {
            method: "initialized".to_owned(),
            params: serde_json::Value::Null,
        }))
        .expect("initialized");
}

fn shutdown(client: &Connection) {
    let id = RequestId::from(2);
    client
        .sender
        .send(Message::Request(Request {
            id: id.clone(),
            method: "shutdown".to_owned(),
            params: serde_json::Value::Null,
        }))
        .expect("shutdown");
    read_response(client, &id);
    client
        .sender
        .send(Message::Notification(Notification {
            method: "exit".to_owned(),
            params: serde_json::Value::Null,
        }))
        .expect("exit");
}

fn did_open(client: &Connection, uri: &Url, text: &str) {
    let params = DidOpenTextDocumentParams {
        text_document: TextDocumentItem {
            uri: uri.clone(),
            language_id: "lilac".to_owned(),
            version: 1,
            text: text.to_owned(),
        },
    };
    client
        .sender
        .send(Message::Notification(Notification {
            method: "textDocument/didOpen".to_owned(),
            params: serde_json::to_value(params).expect("serialize"),
        }))
        .expect("didOpen");
}

fn publish_for(client: &Connection, uri: &Url) -> PublishDiagnosticsParams {
    loop {
        match client.receiver.recv_timeout(Duration::from_secs(60)) {
            Ok(Message::Notification(notification))
                if notification.method == "textDocument/publishDiagnostics" =>
            {
                let params: PublishDiagnosticsParams =
                    serde_json::from_value(notification.params).expect("decode");
                if &params.uri == uri {
                    return params;
                }
            }
            Ok(_) => {}
            Err(err) => panic!("no diagnostics for {uri}: {err}"),
        }
    }
}

fn hover_at(client: &Connection, uri: &Url, line: u32, character: u32) -> Option<Hover> {
    let id = RequestId::from(50);
    let params = serde_json::json!({
        "textDocument": { "uri": uri.as_str() },
        "position": { "line": line, "character": character },
    });
    client
        .sender
        .send(Message::Request(Request {
            id: id.clone(),
            method: "textDocument/hover".to_owned(),
            params,
        }))
        .expect("hover");
    let response = read_response(client, &id);
    match response.response_result {
        Ok(value) if !value.is_null() => serde_json::from_value(value).ok(),
        _ => None,
    }
}

#[test]
fn hover_on_a_call_shows_the_signature() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let text = "foo: function (value: @bit8) result: @bit32 {\n    result = 0x1\n    return\n}\n\nmain: function () nothing {\n    x: @bit32 = foo(0x1)\n}\n";
    did_open(&client, &uri, text);
    let _ = publish_for(&client, &uri);

    let line = 6; // "    x: @bit32 = foo(0x1)"
    let character = 17; // inside "foo"
    let hover = hover_at(&client, &uri, line, character).expect("hover present");
    let contents = format!("{:?}", hover.contents);
    assert!(contents.contains("foo"), "{contents}");
    assert!(contents.contains("@bit32"), "{contents}");

    shutdown(&client);
    handle.join().expect("server thread");
}

#[test]
fn hover_on_whitespace_is_null() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let text = "main: function () nothing {\n}\n";
    did_open(&client, &uri, text);
    let _ = publish_for(&client, &uri);

    assert!(hover_at(&client, &uri, 1, 0).is_none());

    shutdown(&client);
    handle.join().expect("server thread");
}

#[test]
fn hover_survives_a_syntax_error() {
    // A syntax error in one item must not clear the index: the valid `foo`
    // declaration still backs the signature hover at its call site.
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let text = "broken: function ( {\n}\nfoo: function (value: @bit8) result: @bit32 {\n    result = 0x1\n    return\n}\nmain: function () nothing {\n    x: @bit32 = foo(0x1)\n}\n";
    did_open(&client, &uri, text);
    let _ = publish_for(&client, &uri);

    let line = 7; // "    x: @bit32 = foo(0x1)"
    let character = 17; // inside "foo"
    let hover = hover_at(&client, &uri, line, character).expect("hover present");
    let contents = format!("{:?}", hover.contents);
    assert!(contents.contains("foo"), "{contents}");
    assert!(contents.contains("@bit32"), "{contents}");

    shutdown(&client);
    handle.join().expect("server thread");
}

#[test]
fn hover_on_a_const_use_shows_its_type() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let text = "pi: @bit32 = 0x2A\nmain: function () nothing {\n    x: @bit32 = pi\n}\n";
    did_open(&client, &uri, text);
    let _ = publish_for(&client, &uri);

    let line = 2; // "    x: @bit32 = pi"
    let character = 17; // inside "pi"
    let hover = hover_at(&client, &uri, line, character).expect("hover present");
    let contents = format!("{:?}", hover.contents);
    assert!(contents.contains("pi"), "{contents}");
    assert!(contents.contains("@bit32"), "{contents}");

    shutdown(&client);
    handle.join().expect("server thread");
}

/// A file nested past the parser's limit gets its one `E001`, and the
/// server goes on answering for the rest of it.
#[test]
fn hover_survives_deep_nesting() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let n = 1000;
    let text = format!(
        "deep: function () nothing {{\n    x: @bit32 = {}0x1{}\n}}\nfoo: function (value: @bit8) result: @bit32 {{\n    result = 0x1\n    return\n}}\nmain: function () nothing {{\n    x: @bit32 = foo(0x1)\n}}\n",
        "(".repeat(n),
        ")".repeat(n)
    );
    did_open(&client, &uri, &text);
    let published = publish_for(&client, &uri);
    let messages: Vec<&str> = published
        .diagnostics
        .iter()
        .filter(|d| d.severity == Some(lsp_types::DiagnosticSeverity::ERROR))
        .map(|d| d.message.as_str())
        .collect();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].contains("nested too deeply"), "{messages:?}");

    let line = 8; // "    x: @bit32 = foo(0x1)"
    let character = 17; // inside "foo"
    let hover = hover_at(&client, &uri, line, character).expect("hover present");
    assert!(format!("{:?}", hover.contents).contains("foo"));

    shutdown(&client);
    handle.join().expect("server thread");
}

const DOCUMENTED: &str = "\
/// Two of a kind.
Pair[T]: structure {
    first: T
    /// The other one.
    second: T
    /// The first of the two.
    get: function (self) value: T {
        // not part of any hover
        value = self.first
    }
}
/// How far to go.
limit: @bit8 => @i_add_8(0x10, 0x2)
Row[T, N: @bit32]: structure { next: function () row: Row[T, N] { row = Row[T, N] {} } }
magnitude: extern \"abs\" function (value: @bit32) result: @bit32
main: function () nothing {
    pair: Pair[@bit8] = Pair[@bit8] {
        first = limit
        second = 0x1
    }
    x: @bit8 = pair.get()
    y: @bit32 = magnitude(0x1)
    z: @bit8 = pair.second
    row: Row[@bit8, 0x5] = Row[@bit8, 0x5].next()
}
";

fn hover_markdown(client: &Connection, uri: &Url, needle: &str, into: u32) -> String {
    let byte = DOCUMENTED.rfind(needle).expect("needle");
    let before = &DOCUMENTED[..byte];
    let line = u32::try_from(before.matches('\n').count()).expect("line");
    let column = byte - before.rfind('\n').map_or(0, |newline| newline + 1);
    let column = u32::try_from(column).expect("column") + into;
    let hover = hover_at(client, uri, line, column).expect("hover");
    let HoverContents::Markup(markup) = hover.contents else {
        panic!("markup: {hover:?}");
    };
    markup.value
}

/// A hover is the declaration as Lilac writes it, built from the syntax
/// tree (no comment or layout of the source), then its doc.
#[test]
fn hovers_render_declarations_with_their_docs() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    did_open(&client, &uri, DOCUMENTED);
    let _ = publish_for(&client, &uri);

    let get = hover_markdown(&client, &uri, "get()", 0);
    assert_eq!(
        get,
        "```lilac\nPair[T].get: function (self) value: T\n```\n\n---\n\nThe first of the two."
    );
    let pair = hover_markdown(&client, &uri, "Pair[@bit8] {", 0);
    assert_eq!(
        pair,
        "```lilac\nPair[T]: structure {\n    first: T\n    second: T\n}\n```\n\n---\n\nTwo of a kind."
    );
    let next = hover_markdown(&client, &uri, "next()", 0);
    assert_eq!(
        next,
        "```lilac\nRow[T, N: @bit32].next: function () row: Row[T, N]\n```"
    );
    let second = hover_markdown(&client, &uri, "second\n", 0);
    assert_eq!(
        second,
        "```lilac\nsecond: T\n```\nin `Pair[T]`\n\n---\n\nThe other one."
    );
    let limit = hover_markdown(&client, &uri, "limit\n", 0);
    assert_eq!(
        limit,
        "```lilac\nlimit: @bit8 => @i_add_8(0x10, 0x2)\n```\n\n---\n\nHow far to go."
    );
    let magnitude = hover_markdown(&client, &uri, "magnitude(0x1)", 0);
    assert_eq!(
        magnitude,
        "```lilac\nmagnitude: extern \"abs\" function (value: @bit32) result: @bit32\n```"
    );

    shutdown(&client);
    handle.join().expect("server thread");
}

/// A member constant renders after its type, whatever the type's
/// arguments, on a use and on its declaration, with its doc.
#[test]
fn hover_on_a_member_constant_names_its_type() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let text = "\
Gen[T]: structure {
    /// How many there are.
    SIZE: @bit8 => 0x4
    item: T
}
main: function () nothing {
    x: @bit8 = Gen[@bit8].SIZE
}
";
    did_open(&client, &uri, text);
    let _ = publish_for(&client, &uri);

    let expected = "```lilac\nGen.SIZE: @bit8 => 0x4\n```\n\n---\n\nHow many there are.";
    for (line, character) in [(6, 27), (2, 5)] {
        let hover = hover_at(&client, &uri, line, character).expect("hover present");
        let HoverContents::Markup(markup) = hover.contents else {
            panic!("markup: {hover:?}");
        };
        assert_eq!(markup.value, expected);
    }

    shutdown(&client);
    handle.join().expect("server thread");
}

/// An either's hover shows its tag type and the numbers its variants
/// state; a variant's shows its own.
#[test]
fn hover_shows_tag_types_and_numbers() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let text = "\
Event: either(@bit32) {
    QUIT = 0x100
    KEY_UP
    LOW = -0x1
}
main: function () nothing {
    e: Event = Event.QUIT
}
";
    did_open(&client, &uri, text);
    let _ = publish_for(&client, &uri);

    let markdown = |line, character| {
        let hover = hover_at(&client, &uri, line, character).expect("hover present");
        let HoverContents::Markup(markup) = hover.contents else {
            panic!("markup: {hover:?}");
        };
        markup.value
    };
    assert_eq!(
        markdown(6, 8),
        "```lilac\nEvent: either(@bit32) {\n    QUIT = 0x100\n    KEY_UP\n    LOW = -0x1\n}\n```"
    );
    let quit = markdown(6, 22);
    assert!(quit.starts_with("```lilac\nQUIT = 0x100\n```"), "{quit}");

    shutdown(&client);
    handle.join().expect("server thread");
}

/// A `tagless either`'s hover says so, and its payloads hover as fields.
#[test]
fn hover_shows_tagless_eithers() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let text = "\
Word: tagless either {
    whole: @bit32
    low: @bit16
}
main: function () nothing {
    w: Word = Word.whole(0x1)
    l: @bit16 = w.low
}
";
    did_open(&client, &uri, text);
    let _ = publish_for(&client, &uri);

    let markdown = |line, character| {
        let hover = hover_at(&client, &uri, line, character).expect("hover present");
        let HoverContents::Markup(markup) = hover.contents else {
            panic!("markup: {hover:?}");
        };
        markup.value
    };
    assert_eq!(
        markdown(5, 7),
        "```lilac\nWord: tagless either {\n    whole: @bit32\n    low: @bit16\n}\n```"
    );
    let low = markdown(6, 18);
    assert!(low.starts_with("```lilac\nlow: @bit16\n```"), "{low}");

    shutdown(&client);
    handle.join().expect("server thread");
}

/// A doc's links to declarations (`[Stack.push]`, ``[`top`]``, a member
/// of the doc's own type by its bare name) aim at the declaration's line,
/// a link that names nothing and Markdown's own links stay as written, and
/// a fence with no language is a `lilac` one.
#[test]
fn hover_docs_link_declarations_and_default_fences() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let text = "\
/// A pile. Add with [Stack.push], read with [`top`],
/// see [nowhere] or [the site](https://example.com).
///
/// ```
/// s: Stack = Stack { count: 0x0 }
/// ```
Stack: structure {
    count: @bit32
    push: function (self) nothing {
    }
    top: function (self) value: @bit32 {
        value = self.count
    }
}
main: function () nothing {
    s: Stack = Stack { count: 0x0 }
}
";
    did_open(&client, &uri, text);
    let _ = publish_for(&client, &uri);
    let hover = hover_at(&client, &uri, 15, 8).expect("hover present");
    let HoverContents::Markup(markup) = hover.contents else {
        panic!("markup: {hover:?}");
    };
    let doc = markup.value.split("---\n\n").nth(1).expect("doc");
    assert_eq!(
        doc,
        "A pile. Add with [Stack.push](file:///c:/main.lilac#L9,5), read with \
         [`top`](file:///c:/main.lilac#L11,5),\nsee [nowhere] or \
         [the site](https://example.com).\n\n```lilac\ns: Stack = Stack { count: 0x0 }\n```"
    );
    shutdown(&client);
    handle.join().expect("server thread");
}

/// An `assembly` function hovers as it is declared.
#[test]
fn hover_shows_an_assembly_function() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let text = "add_one: assembly function (value: @bit32) result: @bit32 {\n    \"leal 1(%rcx), %eax\"\n    \"ret\"\n}\n\nmain: function () nothing {\n    x: @bit32 = add_one(0x1)\n}\n";
    did_open(&client, &uri, text);
    let _ = publish_for(&client, &uri);
    // `add_one` in `    x: @bit32 = add_one(0x1)`, line 6.
    let hover = hover_at(&client, &uri, 6, 16).expect("hover");
    let HoverContents::Markup(markup) = hover.contents else {
        panic!("markup: {hover:?}");
    };
    let hover = markup.value;
    assert!(
        hover.contains("add_one: assembly function (value: @bit32) result: @bit32"),
        "{hover}"
    );
    shutdown(&client);
    handle.join().expect("server thread");
}

/// A function's hover says what its body does to its parameters, as
/// `E099` sees it.
#[test]
fn hover_shows_what_a_function_does_to_its_parameters() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let text = "Slot: either {\n    Empty\n    Full: @bit32\n}\n\n\
                Pair: structure {\n    slot: Slot\n    count: @bit32\n}\n\n\
                clear: function (pair: ref Pair) nothing {\n    pair.slot = .Empty\n}\n\n\
                count_of: function (pair: ref Pair) count: ref @bit32 {\n    count = ref pair.count\n}\n\n\
                main: function () nothing {\n}\n";
    did_open(&client, &uri, text);
    publish_for(&client, &uri);
    let shown = |line: u32| {
        let hover = hover_at(&client, &uri, line, 1).expect("hover");
        let HoverContents::Markup(markup) = hover.contents else {
            panic!("markup: {hover:?}");
        };
        markup.value
    };
    let clear = shown(10);
    assert!(clear.contains("may replace what `pair` holds"), "{clear}");
    let count = shown(14);
    assert!(
        count.contains("hands back a reference into `pair`") && !count.contains("may replace"),
        "{count}"
    );
    shutdown(&client);
    handle.join().expect("server thread");
}

/// A generic's hover says what it asks of its types, where it says so itself
/// with a test and a `@compile_error`.
#[test]
fn hover_shows_what_a_generic_asks_of_its_types() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let text = "can_copy[T]: function () @bit8 => @is_copyable(T)\n\n\
                keep[T]: function (value: ref T) nothing {\n    \
                if not can_copy[T]() {\n        \
                @compile_error(\"`keep` needs a type that copies\")\n    }\n}\n\n\
                main: function () nothing {\n}\n";
    did_open(&client, &uri, text);
    publish_for(&client, &uri);
    let hover = hover_at(&client, &uri, 2, 1).expect("hover");
    let HoverContents::Markup(markup) = hover.contents else {
        panic!("markup: {hover:?}");
    };
    assert!(
        markup
            .value
            .contains("compiles only where `can_copy[T]()`: `keep` needs a type that copies"),
        "{}",
        markup.value
    );
    shutdown(&client);
    handle.join().expect("server thread");
}

/// `as` hovers with the hook it runs, a `@conversion` or a `@cast`, and that
/// hook's doc, and goes to its definition.
#[test]
fn as_hovers_with_the_conversion_it_runs() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let text = "\
Metres: structure {
    value: @bit16
}
Feet: structure {
    value: @bit8

    /// Keeps the low bits.
    @cast: function (from: Metres) Feet => Feet { value = 0x0 }
}
main: function () nothing {
    height: Metres = Metres { value = 0x1 }
    shown: Feet = height as Feet
    plain: @bit8 = 0x1 as @bit8
}
";
    did_open(&client, &uri, text);
    let _ = publish_for(&client, &uri);

    let hover = hover_at(&client, &uri, 11, 26).expect("hover on `as`");
    let HoverContents::Markup(markup) = hover.contents else {
        panic!("markup: {hover:?}");
    };
    assert!(
        markup.value.contains("@cast: function (from: Metres)"),
        "{}",
        markup.value
    );
    assert!(
        markup.value.contains("Keeps the low bits."),
        "{}",
        markup.value
    );
    assert!(hover_at(&client, &uri, 12, 24).is_none());

    shutdown(&client);
    handle.join().expect("server thread");
}

/// A closure's `function`, or the `(…)` it starts with, hovers with what it does with the variables around
/// it.
#[test]
fn hover_on_a_closure_says_what_it_uses() {
    let (client, handle) = start_server();
    initialize(&client);
    let uri = Url::parse("file:///c:/main.lilac").expect("uri");
    let text = "\
run: function (work: scoped function (@bit8) @bit8) nothing { work(0x1) }
keep: function (work: function (@bit8) @bit8) nothing { work(0x1) }
main: function () nothing {
    last: @bit8 = 0x0
    step: @bit8 = 0x2
    run(function (n) next: @bit8 { next = @i_add_8(n, step) last = next })
    keep(function (n) => @i_add_8(n, step))
    run(function (n) => n)
    run(( n ) => @i_add_8(n, step))
}
";
    did_open(&client, &uri, text);
    let _ = publish_for(&client, &uri);
    let at = |line: u32| {
        let hover = hover_at(&client, &uri, line, 9).expect("hover");
        let HoverContents::Markup(markup) = hover.contents else {
            panic!("markup: {hover:?}");
        };
        markup.value.replace("```lilac\nclosure\n```\n\n", "")
    };
    assert_eq!(at(5), "Reads `step`.\n\nChanges `last`.");
    assert_eq!(at(6), "Has its own copy of `step`.");
    assert_eq!(at(7), "Uses nothing around it.");
    assert_eq!(at(8), "Reads `step`.");

    shutdown(&client);
    handle.join().expect("server thread");
}
