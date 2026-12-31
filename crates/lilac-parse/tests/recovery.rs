//! One mistake is one error, and what stands before and behind it is in the tree. `mistakes.rs` does the
//! same with made-up mistakes in every file here; these are the ones to read.

use lilac_ast::{NodeKind, ParsedNode};
use lilac_error::Diags;
use lilac_lex::{Lexer, Token};
use lilac_parse::Parser;
use lilac_span::FileId;

struct Read {
    text: String,
    tokens: Vec<Token>,
    nodes: Vec<ParsedNode>,
    errors: Vec<String>,
}

fn read(text: &str) -> Read {
    let (tokens, errors) = Lexer::lex_all(text, FileId(0));
    let mut diags = Diags::new();
    let program = Parser::new(tokens.clone(), FileId(0))
        .with_nodes()
        .parse_program(&mut diags);
    let errors = errors.iter().chain(diags.diagnostics());
    let line = |at: u32| text[..at as usize].matches('\n').count() + 1;
    Read {
        text: text.to_owned(),
        errors: errors
            .map(|error| format!("{}: {}", line(error.labels[0].span.lo.0), error.msg))
            .collect(),
        tokens,
        nodes: program.nodes,
    }
}

impl Read {
    /// Whether the tree has a `kind` that is `text`, or begins with it when that ends in `…`.
    fn has(&self, kind: NodeKind, text: &str) -> bool {
        let of_kind = self.nodes.iter().filter(|node| node.kind == kind);
        let mut texts = of_kind.map(|node| {
            let first = self.tokens[node.first as usize].span.lo.0 as usize;
            let last = self.tokens[node.end as usize - 1].span.hi.0 as usize;
            &self.text[first..last]
        });
        match text.strip_suffix('…') {
            Some(begin) => texts.any(|text| text.starts_with(begin)),
            None => texts.any(|whole| whole == text),
        }
    }
}

/// `body` in a function, before `z()` and another function. All of it but the mistake is there.
#[track_caller]
fn one_error(body: &str, error: &str, there: &[(NodeKind, &str)]) {
    let text = format!(
        "a: function () nothing {{\n    y()\n{body}\n    z()\n}}\n\nb: function () nothing {{\n    x()\n}}\n"
    );
    let read = read(&text);
    assert_eq!(read.errors, [error], "{text}");
    let around = [
        (NodeKind::Function, "a: function () nothing {…"),
        (NodeKind::Call, "y()"),
        (NodeKind::Call, "z()"),
        (NodeKind::Function, "b: function () nothing {\n    x()\n}"),
    ];
    for (kind, text) in around.iter().chain(there) {
        assert!(
            read.has(*kind, text),
            "no {kind:?} `{text}` in\n{}",
            read.text
        );
    }
}

#[test]
fn a_condition_that_is_missing() {
    let there = [(NodeKind::If, "if…"), (NodeKind::Call, "w()")];
    let error = "3: expected a condition after `if`, found `{`";
    one_error("    if {\n        w()\n    }", error, &there);
    one_error("    loop if {\n        w()\n    }", error, &there);
    one_error(
        "    if a > {\n        w()\n    }",
        "3: expected expression, found `{`",
        &there,
    );
    one_error(
        "    if {\n        w()\n    } else {\n        v()\n    }",
        error,
        &[(NodeKind::Call, "w()"), (NodeKind::Call, "v()")],
    );
    one_error(
        "    match {\n        1 => w()\n    }",
        "3: expected a value after `match`, found `{`",
        &[(NodeKind::Match, "match…"), (NodeKind::Arm, "1 => w()")],
    );
}

#[test]
fn a_mistake_in_an_arm_stays_in_it() {
    let there = [
        (NodeKind::Match, "match 1 {…"),
        (NodeKind::Arm, "0 => w()"),
        (NodeKind::Arm, "3 => v()"),
    ];
    for (arm, error) in [
        ("1 -> 2", "expected capture name, found `2`"),
        ("1 -> 2 => u()", "expected capture name, found `2`"),
        (
            "1, 2 => u()",
            "expected `=>` or `{` for match arm body, found `,`",
        ),
        (
            "1 -> a: Int, b: Int => u()",
            "expected `=>` or `{` for match arm body, found `,`",
        ),
        (
            "nothing => u()",
            "expected `.Tag`, `Either.Tag`, or a literal pattern for match arm, found `nothing`",
        ),
        ("1", "expected `=>` or `{` for match arm body, found `3`"),
    ] {
        let line = if arm == "1" { 6 } else { 5 };
        let body =
            format!("    match 1 {{\n        0 => w()\n        {arm}\n        3 => v()\n    }}");
        one_error(&body, &format!("{line}: {error}"), &there);
        if arm.ends_with("u()") {
            one_error(
                &body,
                &format!("{line}: {error}"),
                &[(NodeKind::Call, "u()")],
            );
        }
    }
}

#[test]
fn a_brace_that_is_missing_costs_its_block() {
    one_error(
        "    if c {\n        w()\n",
        "3: unterminated block; add a closing `}`",
        &[(NodeKind::If, "if c {…"), (NodeKind::Call, "w()")],
    );
    one_error(
        "    if c\n        w()\n    }",
        "4: expected `{` to open block, found `w`",
        &[(NodeKind::If, "if c…"), (NodeKind::Call, "w()")],
    );
    one_error("    w(})", "3: this `}` closes nothing", &[]);
    one_error(
        "    }\n    w()",
        "3: this `}` closes nothing",
        &[(NodeKind::Call, "w()")],
    );
    one_error("    w({)", "3: this `{` is never closed", &[]);
}

/// The function that nobody closed ends where the next one begins, in a structure too.
#[test]
fn a_function_that_is_not_closed_ends_before_the_next() {
    let read = read(
        "S: structure {\n    n: Int\n\n    a: function (self) nothing {\n        if true {\n            y()\n        z()\n\n    b: function (self) nothing {\n        x()\n    }\n}\n\nc: function () nothing {}\n",
    );
    // Both of its braces are missing, and the inner one says it.
    assert_eq!(read.errors, ["5: unterminated block; add a closing `}`"]);
    for (kind, text) in [
        (NodeKind::Structure, "S: structure {…"),
        (NodeKind::Field, "n: Int"),
        (NodeKind::Function, "a: function…"),
        (NodeKind::Call, "y()"),
        (NodeKind::Call, "z()"),
        (
            NodeKind::Function,
            "b: function (self) nothing {\n        x()\n    }",
        ),
        (NodeKind::Function, "c: function () nothing {}"),
    ] {
        assert!(read.has(kind, text), "no {kind:?} `{text}`");
    }
}

#[test]
fn a_header_with_a_mistake_keeps_its_body() {
    for (header, error) in [
        (
            "f function (n: Int) nothing",
            "1: expected `:` after declaration name, found `function`",
        ),
        (
            "f: function n: Int) nothing",
            "1: expected `(` to open parameter list, found `n`",
        ),
        (
            "f: function (n: Int nothing",
            "1: expected `,` or `)` in parameter list, found `nothing`",
        ),
        (
            "f: function (n Int) nothing",
            "1: expected `,` or `)` in parameter list, found `Int`",
        ),
    ] {
        let read = read(&format!(
            "{header} {{\n    w()\n}}\n\ng: function () nothing {{}}\n"
        ));
        assert_eq!(read.errors, [error], "{header}");
        assert!(read.has(NodeKind::Function, "f…"), "{header}");
        assert!(read.has(NodeKind::Call, "w()"), "{header}");
        assert!(
            read.has(NodeKind::Function, "g: function () nothing {}"),
            "{header}"
        );
    }
}

#[test]
fn a_literal_with_a_mistake_keeps_the_rest() {
    one_error(
        "    p: Point = Point {\n        x 1\n        y = w()\n    }",
        "4: expected `=` after field name, found `1`",
        &[(NodeKind::Variable, "p: Point…"), (NodeKind::Call, "w()")],
    );
    one_error(
        "    w($\"{a\", b)",
        "3: unterminated string in an f-string's hole; close it with `\"`, or the hole with `}`",
        &[],
    );
    one_error(
        "    loop i < count {\n        i += 1\n        w()\n    }",
        "3: a structure's values are read here, and these are statements",
        &[(NodeKind::Call, "w()")],
    );
}

/// The `=>` of an arm without a pattern doesn't make a closure of what the arm before it ends in.
#[test]
fn a_missing_pattern_behind_parentheses() {
    one_error(
        "    match a {\n        1 => (b)\n        => w()\n        3 => v()\n    }",
        "5: expected `.Tag`, `Either.Tag`, or a literal pattern for match arm, found `=>`",
        &[
            (NodeKind::Arm, "1 => (b)"),
            (NodeKind::Arm, "=> w()"),
            (NodeKind::Arm, "3 => v()"),
        ],
    );
}

/// A `}` too many may stand right behind a `(` that the parser goes back to.
#[test]
fn an_extra_brace_behind_a_parenthesis() {
    let closure = [
        "2: a closure here starts with `function`",
        "2: this `}` closes nothing",
    ];
    for (line, errors) in [
        ("a: Int = (}1) + 2", &["2: this `}` closes nothing"][..]),
        ("a: Int = (})", &["2: expected expression, found `)`"]),
        ("a: Int = (}) => 1", &closure),
        ("a: Int = (}n) => n", &closure),
    ] {
        let read = read(&format!(
            "f: function () nothing {{\n    {line}\n    z()\n}}\n"
        ));
        assert_eq!(read.errors, errors, "{line}");
        assert!(read.has(NodeKind::Variable, line), "{line}");
        assert!(read.has(NodeKind::Call, "z()"), "{line}");
    }
}

/// What is around a wrong declaration is right, and what is after it is not taken for a part of it.
#[test]
fn a_wrong_member_is_the_only_wrong_one() {
    let read = read(
        "E: either {\n    A\n    f: function (self nothing {\n        w()\n    }\n    g: function (self) nothing {}\n}\n",
    );
    assert_eq!(
        read.errors,
        ["3: expected `,` or `)` in parameter list, found `nothing`"]
    );
    for (kind, text) in [
        (NodeKind::Either, "E: either {…"),
        (NodeKind::Variant, "A"),
        (NodeKind::Function, "f: function…"),
        (NodeKind::Call, "w()"),
        (NodeKind::Function, "g: function (self) nothing {}"),
    ] {
        assert!(read.has(kind, text), "no {kind:?} `{text}`");
    }
}

/// The same mistakes in a `match` over declarations.
#[test]
fn a_mistake_in_an_arm_of_declarations_stays_in_it() {
    for (arm, found) in [
        (".A, 2", "`,`"),
        (".A -> 2", "`->`"),
        (".A -> a: Int, b: Int", "`->`"),
    ] {
        let read = read(&format!(
            "match os {{\n    {arm} {{\n        X: Int => 1\n    }}\n    .B => Y: Int => 2\n}} else {{\n    Z: Int => 3\n}}\n\nb: function () nothing {{}}\n"
        ));
        let error = format!("2: expected `=>` or `{{` for match arm items, found {found}");
        assert_eq!(read.errors, [error], "{arm}");
        for (kind, text) in [
            (NodeKind::Match, "match os {…"),
            (NodeKind::Constant, "X: Int => 1"),
            (NodeKind::Arm, ".B => Y: Int => 2"),
            (NodeKind::Constant, "Z: Int => 3"),
            (NodeKind::Function, "b: function () nothing {}"),
        ] {
            assert!(read.has(kind, text), "no {kind:?} `{text}` with {arm}");
        }
    }
}
