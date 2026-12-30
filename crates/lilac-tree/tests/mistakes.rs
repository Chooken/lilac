//! Which nodes have a mistake of their own ([`lilac_tree::Node::has_mistake`]).

use lilac_tree::{Loose, Tree};

/// The code of each node with a mistake, on one line.
fn marked(tree: &Tree, text: &str) -> Vec<String> {
    let nodes = tree.nodes.iter().enumerate();
    let marked = nodes.filter(|(_, node)| node.has_mistake);
    marked
        .map(|(at, node)| {
            let (start, end) = tree.place(at);
            let code: Vec<&str> = text[start..end].split_whitespace().collect();
            format!("{:?}: {}", node.kind, code.join(" "))
        })
        .collect()
}

#[test]
fn a_statement_with_a_mistake_says_so() {
    for (code, expected) in [
        ("if {\n        a()\n    }", "If: if { a() }"),
        ("if f() -> { }", "If: if f() -> { }"),
        ("loop if { }", "If: if { }"),
        ("x(1", "Call: x(1"),
        ("x(1 2)", "Call: x(1 2)"),
        ("y = f(a, , b)", "Call: f(a, , b)"),
        ("f({ a( })", "Call: a("),
        (
            "match {\n        1 => a()\n    }",
            "Match: match { 1 => a() }",
        ),
        ("match a {", "Arms: {"),
        ("match a {\n        1 =>\n    }", "Arm: 1 =>"),
        ("match a {\n        1 b()\n    }", "Error: b()"),
        ("if a {\n        b()\n", "Block: { b()"),
        ("x =", "Error: x ="),
        ("x: = 3", "Slot: x:"),
        ("x: Int = a.\n    c()", "Member: a."),
        ("x = a as", "Cast: a as"),
        ("x = 1 +", "Error: 1 +"),
        ("x = if a then 1", "IfValue: if a then 1"),
        ("x = Lamp { oil: 1 }", "FieldValue: oil: 1"),
        ("return 3", "Error: return 3"),
        (") x()", "Error: )"),
        // What the lexer finds.
        ("x = \"abc", "Text: \"abc"),
        ("x = 'ab'", "Character: 'ab'"),
        ("x = \"\\q\" + 1", "Text: \"\\q\""),
        // It shows itself only on the next line.
        ("program(\n    y = 2", "Call: program("),
    ] {
        let text = format!("f: function () nothing {{\n    {code}\n}}\n");
        assert_eq!(marked(&Tree::read(&text), &text), [expected], "{code}");
        let tree = Tree::read_loose(code, Loose::Statements);
        assert!(!marked(&tree, code).is_empty(), "{code}");
    }
}

/// A mark on the declaration, or on something before its body, is one in its head.
#[test]
fn a_declaration_says_whether_its_head_or_its_body_has_the_mistake() {
    for (text, expected) in [
        (
            "f: function ( nothing {\n    a()\n}",
            &["Function: f: function ( nothing { a() }"][..],
        ),
        (
            "f: function ( nothing {\n",
            &["Function: f: function ( nothing {", "Block: {"],
        ),
        ("f: function () nothing {\n    a()\n", &["Block: { a()"]),
        ("f: function (a: ) nothing {\n}", &["Slot: a:"]),
        (
            "f: function () nothing a()\n}",
            &["Function: f: function () nothing a()"],
        ),
        (
            "f function () nothing {\n}",
            &["Function: f function () nothing { }"],
        ),
        ("f: function () nothing", &["Error: f: function () nothing"]),
        ("f: function () Int =>", &["Error: f: function () Int =>"]),
        (
            "S structure {\n    a: Int\n}",
            &["Structure: S structure { a: Int }"],
        ),
        ("S: structure {\n    a: Int", &["Members: { a: Int"]),
        ("S: structure {\n    a Int\n}", &["Error: a Int"]),
        ("S:", &["Error: S:"]),
        ("using A.", &["Error: using A."]),
        // In nothing but the file.
        ("}", &["File: }"]),
        (
            "f: function () nothing {\n}\n#\n",
            &["File: f: function () nothing { } #"],
        ),
    ] {
        assert_eq!(marked(&Tree::read(text), text), expected, "{text}");
    }
}

/// The parser reads these, and what is wrong with them the checker says, or nobody.
#[test]
fn what_the_parser_can_read_has_no_mistake() {
    for code in ["x = 1 2", "for i in 3 {\n    }", "1 = 2", "a() b()"] {
        let text = format!("f: function () nothing {{\n    {code}\n}}\n");
        assert!(marked(&Tree::read(&text), &text).is_empty(), "{code}");
    }
}

#[test]
fn a_character_that_no_code_has_is_in_no_node_beside_it() {
    let text = "x = 3 # 4";
    let tree = Tree::read_loose(text, Loose::Statements);
    let numbers = tree.nodes.iter().enumerate();
    let numbers = numbers.filter(|(_, node)| node.kind == lilac_tree::NodeKind::Number);
    let numbers: Vec<_> = numbers.map(|(at, _)| tree.place(at)).collect();
    assert_eq!(numbers, [(4, 5), (8, 9)]);
}
