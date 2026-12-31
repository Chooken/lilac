use super::edits::{change, Edit, Place};
use super::invert::Opposite;
use super::text::Code;
use lilac_tree::{NodeKind, Tree};

/// The first node of `code` that says `says`, or begins with it for one that ends in `…`; the one around
/// others that say the same.
fn at(code: &Code, says: &str) -> usize {
    let all = 1..code.tree.nodes.len();
    let mut found = all.filter(|node| match says.strip_suffix('…') {
        Some(begin) => code.of(*node).starts_with(begin),
        None => code.of(*node) == says,
    });
    found
        .next()
        .unwrap_or_else(|| panic!("no `{says}` in:\n{}", code.text))
}

/// `text` after what `edits` gives for it, or why not.
fn after(text: &str, edits: impl Fn(&Code) -> Vec<Edit>) -> String {
    let tree = Tree::read(text);
    let code = Code::new(text, &tree);
    match change(&code, &edits(&code)) {
        Ok(changed) => {
            // What was made is a node of the new text.
            assert!(changed
                .made
                .iter()
                .all(|node| *node < changed.tree.nodes.len()));
            changed.text
        }
        Err(why) => format!("why: {why}"),
    }
}

fn one(text: &str, edit: impl Fn(&Code) -> Edit) -> String {
    after(text, |code| vec![edit(code)])
}

/// The statements `body` as a function's.
fn function(body: &str) -> String {
    format!("go: function () nothing {{\n{body}}}\n")
}

/// What `edit` makes of a function with `body`, and only of its statements.
#[track_caller]
fn check(body: &str, edit: impl Fn(&Code) -> Edit, wanted: &str) {
    let found = one(&function(body), edit);
    let wanted = if wanted.starts_with("why: ") {
        wanted.to_owned()
    } else {
        function(wanted)
    };
    assert_eq!(found, wanted, "\n{found}\n---\n{wanted}");
}

fn replace(old: &'static str, new: &'static str) -> impl Fn(&Code) -> Edit {
    move |code| Edit::Replace(at(code, old), new.to_owned())
}

#[test]
fn a_value_gets_brackets_only_where_it_needs_them() {
    let body = "    a = b * 2 + max(c, d)  // about a\n";
    check(
        body,
        replace("b", "x"),
        "    a = x * 2 + max(c, d)  // about a\n",
    );
    check(
        body,
        replace("b", "x+y"),
        "    a = (x + y) * 2 + max(c, d)  // about a\n",
    );
    check(
        body,
        replace("c", "x+y"),
        "    a = b * 2 + max(x + y, d)  // about a\n",
    );
    check(
        body,
        replace("b * 2", "x + y"),
        "    a = x + y + max(c, d)  // about a\n",
    );
    check(
        body,
        replace("max(c, d)", "x + y"),
        "    a = b * 2 + (x + y)  // about a\n",
    );
    check(
        body,
        replace("max(c, d)", "x*y"),
        "    a = b * 2 + x * y  // about a\n",
    );
    check("    a = -b\n", replace("b", "c + d"), "    a = -(c + d)\n");
    check(
        "    a = b.c\n",
        replace("b", "c + d"),
        "    a = (c + d).c\n",
    );
    check(
        "    a = b as Int\n",
        replace("b", "c + d"),
        "    a = (c + d) as Int\n",
    );
    check(
        "    a = not b\n",
        replace("b", "c and d"),
        "    a = not (c and d)\n",
    );
    check(
        "    a = $\"{b} left\"\n",
        replace("b", "c+1"),
        "    a = $\"{c + 1} left\"\n",
    );
}

#[test]
fn what_is_no_value_says_why() {
    let body = "    a = b * 2\n";
    let found = one(&function(body), replace("b", "c +"));
    assert!(
        found.starts_with("why: That can't stand there: expected"),
        "{found}"
    );
    check(
        body,
        replace("b", " "),
        "why: There is nothing to put there",
    );
    let found = one(&function("    a(b)\n"), replace("b", "c, d"));
    assert!(found.starts_with("why: "), "{found}");
    let field = |code: &Code| Edit::Replace(at(code, "a = 1"), "a=[2".to_owned());
    let found = one(&function("    v = T { a = 1 }\n"), field);
    assert!(found.starts_with("why: "), "{found}");
    let found = one(&function("    a = b\n"), replace("b", "c\n    d = 3"));
    assert!(found.starts_with("why: "), "{found}");
    // What ends what is around it.
    let found = one(&function("    a(b)\n"), replace("b", "c) + (d"));
    assert!(found.starts_with("why: "), "{found}");
}

#[test]
fn a_file_with_mistakes_can_be_changed() {
    let body = "    a = b *\n    c = d\n";
    check(body, replace("d", "e"), "    a = b *\n    c = e\n");
}

#[test]
fn types_and_names_are_replaced() {
    let body = "    a: List[Int] = b\n";
    check(
        body,
        replace("Int", "List[ Text ]"),
        "    a: List[List[Text]] = b\n",
    );
    check(body, replace("a", "other"), "    other: List[Int] = b\n");
    check(body, replace("a", "a b"), "why: `a b` can't be a name");
}

#[test]
fn statements_are_laid_out_between_their_neighbours() {
    let body = "    // One.\n    a = 1\n    b = 2  // two\n\n    c = 3\n";
    let insert = |place: fn(usize) -> Place, by: &'static str, new: &'static str| {
        move |code: &Code| Edit::Insert(place(at(code, by)), new.to_owned())
    };
    check(
        body,
        insert(Place::After, "a = 1", "x=1"),
        "    // One.\n    a = 1\n    x = 1\n    b = 2  // two\n\n    c = 3\n",
    );
    check(
        body,
        insert(Place::Before, "a = 1", "x = 1"),
        "    x = 1\n    // One.\n    a = 1\n    b = 2  // two\n\n    c = 3\n",
    );
    check(
        body,
        insert(Place::After, "b = 2", "if x { y() }"),
        "    // One.\n    a = 1\n    b = 2  // two\n\n    if x {\n        y()\n    }\n\n    c = 3\n",
    );
    check(
        body,
        insert(Place::Before, "b = 2", "// Why.\nif x {\ny()\n}"),
        "    // One.\n    a = 1\n\n    // Why.\n    if x {\n        y()\n    }\n\n    b = 2  // two\n\n    c = 3\n",
    );
    check(
        body,
        insert(Place::Last, "{…", "x = 1\ny = 2"),
        "    // One.\n    a = 1\n    b = 2  // two\n\n    c = 3\n    x = 1\n    y = 2\n",
    );
    check(
        body,
        insert(Place::First, "{…", "x = 1"),
        "    x = 1\n    // One.\n    a = 1\n    b = 2  // two\n\n    c = 3\n",
    );
    let found = one(&function(body), insert(Place::After, "a = 1", "x = "));
    assert!(
        found.starts_with("why: That can't stand there: "),
        "{found}"
    );
    let found = one(
        &function(body),
        insert(Place::After, "a = 1", "x = 1\n}\n{"),
    );
    assert!(found.starts_with("why: "), "{found}");
}

#[test]
fn an_empty_body_opens() {
    let into = |new: &'static str| {
        move |code: &Code| Edit::Insert(Place::First(at(code, "if a…")), new.to_owned())
    };
    let filled = "    if a {\n        b()\n    }\n";
    check("    if a {}\n", into("b()"), filled);
    check("    if a {\n    }\n", into("b()"), filled);
    check(
        "    if a {\n        // Later.\n    }\n",
        into("b()"),
        "    if a {\n        // Later.\n        b()\n    }\n",
    );
    check(
        "    if a { c() }\n",
        into("b()"),
        "    if a {\n        b()\n        c()\n    }\n",
    );
    let last = |code: &Code| Edit::Insert(Place::Last(at(code, "if a…")), "b()".to_owned());
    check(
        "    if a { c() }\n",
        last,
        "    if a {\n        c()\n        b()\n    }\n",
    );
}

#[test]
fn members_and_functions_are_put_in() {
    let text = "using Standard\n\nLamp: structure {\n    oil: Int\n\n    burn: function (self) nothing {\n    }\n}\n";
    let found = one(text, |code| {
        Edit::Insert(
            Place::After(at(code, "oil: Int")),
            "/// How bright.\nglow: Int".to_owned(),
        )
    });
    assert_eq!(
        found,
        text.replace(
            "    oil: Int\n",
            "    oil: Int\n    /// How bright.\n    glow: Int\n"
        )
    );

    let found = one(text, |code| {
        Edit::Insert(
            Place::Last(at(code, "Lamp…")),
            "fill: function (self) nothing { self.oil = 3 }".to_owned(),
        )
    });
    assert_eq!(
        found,
        text.replace(
            "    }\n}\n",
            "    }\n\n    fill: function (self) nothing {\n        self.oil = 3\n    }\n}\n"
        )
    );

    let main = "main: function () nothing {}";
    let found = one(text, |_| Edit::Insert(Place::Last(0), main.to_owned()));
    assert_eq!(found, format!("{text}\n{main}\n"));
}

#[test]
fn parts_of_a_list_come_and_go() {
    let by = |place: fn(usize) -> Place, by: &'static str| {
        move |code: &Code| Edit::Insert(place(at(code, by)), "x".to_owned())
    };
    check("    f(a, b)\n", by(Place::After, "a"), "    f(a, x, b)\n");
    check("    f(a, b)\n", by(Place::After, "b"), "    f(a, b, x)\n");
    check("    f(a, b)\n", by(Place::Before, "a"), "    f(x, a, b)\n");
    check("    f(a, b)\n", by(Place::Before, "b"), "    f(a, x, b)\n");
    check("    f()\n", by(Place::First, "f()"), "    f(x)\n");
    check("    f(a)\n", by(Place::Last, "f(a)"), "    f(a, x)\n");
    check(
        "    f(\n        a,\n        b\n    )\n",
        by(Place::After, "b"),
        "    f(\n        a,\n        b,\n        x\n    )\n",
    );
    check(
        "    f(\n        a,\n        b\n    )\n",
        by(Place::Before, "a"),
        "    f(\n        x,\n        a,\n        b\n    )\n",
    );
    let field = |code: &Code| Edit::Insert(Place::After(at(code, "a = 1")), "x=2".to_owned());
    check(
        "    v = T { a = 1 }\n",
        field,
        "    v = T { a = 1, x = 2 }\n",
    );
    check(
        "    v = T {\n        a = 1\n        b = 2\n    }\n",
        field,
        "    v = T {\n        a = 1\n        x = 2\n        b = 2\n    }\n",
    );

    let remove = |says: &'static str| move |code: &Code| Edit::Remove(at(code, says));
    check("    f(a, b)\n", remove("a"), "    f(b)\n");
    check("    f(a, b)\n", remove("b"), "    f(a)\n");
    check("    f(a)\n", remove("a"), "    f()\n");
    check(
        "    c = a + b\n",
        remove("a"),
        "why: Something has to stand here, so put something else in its place",
    );
}

#[test]
fn a_statement_goes_with_what_is_said_about_it() {
    let body = "    a = 1\n\n    // Two.\n    // Really.\n    b = 2  // here\n\n    c = 3\n";
    let remove = |says: &'static str| move |code: &Code| Edit::Remove(at(code, says));
    check(body, remove("b = 2"), "    a = 1\n\n    c = 3\n");
    check(
        body,
        remove("a = 1"),
        "    // Two.\n    // Really.\n    b = 2  // here\n\n    c = 3\n",
    );
    check(
        body,
        remove("c = 3"),
        "    a = 1\n\n    // Two.\n    // Really.\n    b = 2  // here\n",
    );
    check(
        "    if a {\n        b()\n    }\n",
        remove("b()"),
        "    if a {}\n",
    );
    check(
        "    if a {\n        b()\n    } else {\n        c()\n    }\n",
        |code| Edit::Remove(at(code, "{\n        c()\n    }")),
        "    if a {\n        b()\n    }\n",
    );
}

#[test]
fn moved_statements_keep_their_words() {
    let body = "    // One.\n    a = 1\n\n    b  = 2  // two\n    if c {\n        d = 4\n    }\n";
    let moved = |says: &'static str, place: fn(usize) -> Place, by: &'static str| {
        move |code: &Code| Edit::Move(at(code, says), place(at(code, by)))
    };
    // Neighbours change places, and the gap between them stays.
    let turned = "    b  = 2  // two\n\n    // One.\n    a = 1\n    if c {\n        d = 4\n    }\n";
    check(body, moved("a = 1", Place::After, "b  = 2"), turned);
    check(body, moved("b  = 2", Place::Before, "a = 1"), turned);
    check(body, moved("a = 1", Place::Before, "b  = 2"), body);
    check(
        body,
        moved("b  = 2", Place::First, "if c…"),
        "    // One.\n    a = 1\n\n    if c {\n        b  = 2  // two\n        d = 4\n    }\n",
    );
    check(
        body,
        moved("d = 4", Place::After, "a = 1"),
        "    // One.\n    a = 1\n    d = 4\n\n    b  = 2  // two\n    if c {}\n",
    );
    check(
        body,
        moved("if c…", Place::After, "d = 4"),
        "why: It can't go into itself",
    );
    check(
        "    f(a, b, c)\n",
        moved("a", Place::After, "c"),
        "    f(b, c, a)\n",
    );
    check(
        "    f(a, b, c)\n",
        moved("a", Place::After, "b"),
        "    f(b, a, c)\n",
    );
}

#[test]
fn code_is_put_into_other_code() {
    let wrap = |says: &'static str, new: &'static str| {
        move |code: &Code| Edit::Wrap(at(code, says), at(code, says), new.to_owned())
    };
    check(
        "    a = b + c\n",
        wrap("b + c", "max({}, 0)"),
        "    a = max(b + c, 0)\n",
    );
    check(
        "    a = b + c\n",
        wrap("b + c", "{} * 2"),
        "    a = (b + c) * 2\n",
    );
    check(
        "    a = b * c\n",
        wrap("b", "{} + 1"),
        "    a = (b + 1) * c\n",
    );
    check(
        "    a = (b + c) * d\n",
        wrap("(b + c)", "{} - 1"),
        "    a = ((b + c) - 1) * d\n",
    );
    check(
        "    a = b\n",
        wrap("b", "f()"),
        "why: It says nowhere where the code goes: `{}` is the place",
    );

    let body = "    // One.\n    a =  1\n\n    b = 2\n    c = 3\n";
    let both = |code: &Code| {
        Edit::Wrap(
            at(code, "a =  1"),
            at(code, "b = 2"),
            "if x {\n{}\n}".to_owned(),
        )
    };
    check(
        body,
        both,
        "    if x {\n        // One.\n        a =  1\n\n        b = 2\n    }\n    c = 3\n",
    );
}

#[test]
fn what_stands_before_the_braces_is_replaced_alone() {
    let head = |says: &'static str, new: &'static str| {
        move |code: &Code| Edit::ReplaceHead(at(code, says), new.to_owned())
    };
    let body = "    if a {\n        b()  // b\n    } else {\n        c()\n    }\n";
    check(
        body,
        head("if a…", "if a>1"),
        &body.replace("if a", "if a > 1"),
    );
    let found = one(&function(body), head("if a…", "loop"));
    assert!(found.starts_with("why: "), "{found}");
    let found = one(&function(body), head("if a…", "if (a"));
    assert!(found.starts_with("why: "), "{found}");
    let text = "go: function () nothing {\n    a()\n}\n";
    let found = one(text, head("go…", "go: function (a: Int) nothing"));
    assert_eq!(
        found,
        text.replace("()  nothing", "")
            .replace("() nothing", "(a: Int) nothing")
    );
}

#[test]
fn comments_are_set_and_taken_away() {
    let note =
        |text: &'static str| move |code: &Code| Edit::Comment(at(code, "b = 2"), text.to_owned());
    let body = "    a = 1\n    b = 2\n";
    let noted = "    a = 1\n    // Because.\n    b = 2\n";
    check(body, note("Because."), noted);
    check(noted, note("So."), &noted.replace("Because", "So"));
    check(noted, note(""), body);
    let long = "word ".repeat(30);
    let found = one(&function(body), |code| {
        Edit::Comment(at(code, "b = 2"), long.clone())
    });
    assert!(found.lines().all(|line| line.len() <= 100) && found.matches("// word").count() == 2);

    let text = "// Mine.\n/// Old.\n/// More.\ngo: function () nothing {}\n";
    let found = one(text, |code| {
        Edit::Document(at(code, "go…"), "New.\n\n- one".to_owned())
    });
    assert_eq!(
        found,
        "// Mine.\n/// New.\n///\n/// - one\ngo: function () nothing {}\n"
    );
    let found = one(text, |code| {
        Edit::Comment(at(code, "go…"), "Yours.".to_owned())
    });
    assert_eq!(found, text.replace("Mine", "Yours"));
}

#[test]
fn an_if_turns_around() {
    let turn = |code: &Code| Edit::Invert(at(code, "if …"), Opposite::Sign);
    let body = "    if a == b {\n        c()\n    } else {\n        // Not.\n        d()\n    }\n";
    let turned =
        "    if a != b {\n        // Not.\n        d()\n    } else {\n        c()\n    }\n";
    check(body, turn, turned);
    check(turned, turn, body);
    check(
        "    x = if a then b else c\n",
        turn,
        "    x = if not a then c else b\n",
    );
    check(
        "    x = if not a then b else c\n",
        turn,
        "    x = if a then c else b\n",
    );
    check(
        "    x = if a and b then c else d\n",
        turn,
        "    x = if not (a and b) then d else c\n",
    );
    check(
        "    if a {\n        b()\n    }\n",
        turn,
        "why: It has no `else`",
    );
    for (own, other) in [("<", ">="), (">", "<="), ("==", "!=")] {
        let one = format!("    x = if a + 1 {own} b then c else d\n");
        let turned = format!("    x = if a + 1 {other} b then d else c\n");
        check(&one, turn, &turned);
        check(&turned, turn, &one);
        let around = |text: &str| text.replace("a + 1", "(a + 1").replace("b then", "b) then");
        check(&around(&one), turn, &around(&turned));
    }
    let with_not = |code: &Code| Edit::Invert(at(code, "if …"), Opposite::Not);
    check(
        "    x = if a < b then c else d\n",
        with_not,
        "    x = if not (a < b) then d else c\n",
    );
}

#[test]
fn several_edits_are_one_change() {
    let body = "    a = b * 2\n    c = d\n";
    let moved = after(&function(body), |code| {
        vec![
            Edit::Replace(at(code, "d"), "b".to_owned()),
            Edit::Replace(at(code, "b"), "0".to_owned()),
        ]
    });
    assert_eq!(moved, function("    a = 0 * 2\n    c = b\n"));
    let twice = after(&function(body), |code| {
        vec![
            Edit::Replace(at(code, "b"), "x".to_owned()),
            Edit::Replace(at(code, "b * 2"), "y".to_owned()),
        ]
    });
    assert_eq!(twice, "why: Two of these changes are in the same place");
    // Two behind one statement come in their order.
    let two = after(&function(body), |code| {
        let place = Place::After(at(code, "a = b * 2"));
        vec![
            Edit::Insert(place, "x = 1".to_owned()),
            Edit::Insert(place, "y = 2".to_owned()),
        ]
    });
    assert_eq!(
        two,
        function("    a = b * 2\n    x = 1\n    y = 2\n    c = d\n")
    );
}

/// `body` without all that `gone` say.
#[track_caller]
fn check_without(body: &str, gone: &[&str], wanted: &str) {
    let found = after(&function(body), |code| {
        gone.iter()
            .map(|says| Edit::Remove(at(code, says)))
            .collect()
    });
    assert_eq!(found, function(wanted), "\n{found}");
}

#[test]
fn neighbours_go_together() {
    let body = "    b()\n\n    c()\n\n    d()\n\n    e()\n";
    check_without(body, &["c()", "d()"], "    b()\n\n    e()\n");
    check_without(body, &["d()", "c()"], "    b()\n\n    e()\n");
    check_without(body, &["d()", "e()"], "    b()\n\n    c()\n");
    check_without(body, &["b()", "c()"], "    d()\n\n    e()\n");
    check_without(body, &["b()", "d()"], "    c()\n\n    e()\n");
    check_without(body, &["c()", "d()", "e()"], "    b()\n");
    let close = "    b()\n    c()\n    d()\n\n    e()\n";
    check_without(close, &["c()", "d()"], "    b()\n\n    e()\n");
    let noted = "    b()\n\n    // Of c.\n    c()  // Too.\n\n    // Of nobody.\n\n    d()\n";
    check_without(noted, &["c()", "d()"], "    b()\n\n    // Of nobody.\n");
    let all = after(&function(body), |code| {
        ["b()", "c()", "d()", "e()"]
            .map(|says| Edit::Remove(at(code, says)))
            .into()
    });
    assert_eq!(all, "go: function () nothing {}\n");

    let call = "    f(a, b, c)\n";
    check_without(call, &["b", "c"], "    f(a)\n");
    check_without(call, &["a", "b"], "    f(c)\n");
    check_without(call, &["a", "c"], "    f(b)\n");
    check_without(call, &["a", "b", "c"], "    f()\n");
}

#[test]
fn neighbours_go_somewhere_together() {
    let body = "    if a {\n        b()\n    }\n\n    c()\n\n    d()\n";
    let found = after(&function(body), |code| {
        let place = Place::After(at(code, "b()"));
        vec![
            Edit::Move(at(code, "c()"), place),
            Edit::Move(at(code, "d()"), place),
        ]
    });
    let wanted = "    if a {\n        b()\n        c()\n        d()\n    }\n";
    assert_eq!(found, function(wanted), "\n{found}");
    // One goes away and the one behind it is changed.
    let found = after(&function(body), |code| {
        vec![
            Edit::Remove(at(code, "c()")),
            Edit::Replace(at(code, "d()"), "e()".to_owned()),
            Edit::Insert(Place::After(at(code, "d()")), "g()".to_owned()),
        ]
    });
    let wanted = "    if a {\n        b()\n    }\n\n    e()\n    g()\n";
    assert_eq!(found, function(wanted), "\n{found}");
}

#[test]
fn what_shares_a_line_stays_as_it_is() {
    let insert = |place: fn(usize) -> Place, says: &'static str| {
        move |code: &Code| Edit::Insert(place(at(code, says)), "z()".to_owned())
    };
    // Half written, so its brace is where one types.
    let text = "a: function () nothing {\n    b( 1 )\n\n    if x } else {\n    c( 1 )\n}\n";
    let found = one(text, insert(Place::Before, "b( 1 )"));
    assert_eq!(found, text.replace("    b( 1 )\n", "    z()\n    b( 1 )\n"));
    let found = one(text, insert(Place::After, "b( 1 )"));
    assert_eq!(found, text.replace("    b( 1 )\n", "    b( 1 )\n    z()\n"));
    let found = one(text, insert(Place::After, "if x"));
    assert_eq!(found, text.replace("if x }", "if x\n    z()\n}"));

    let text = "a: function () nothing { b( 1 )\n    c( 2 )\n\n    d( 3 ) }\n";
    let found = one(text, insert(Place::Before, "b( 1 )"));
    assert_eq!(found, text.replace("{ b", "{\n    z()\n    b"));
    let found = one(text, insert(Place::After, "b( 1 )"));
    assert_eq!(found, text.replace("    c", "    z()\n    c"));
    let found = one(text, insert(Place::After, "d( 3 )"));
    assert_eq!(found, text.replace("3 ) }", "3 )\n    z()\n}"));
    let found = one(text, insert(Place::Before, "d( 3 )"));
    assert_eq!(found, text.replace("    d", "    z()\n    d"));
}

/// Of a line that several things are on, only the statement moves.
#[test]
fn what_shares_a_line_moves_alone() {
    let go = |place: fn(usize) -> Place, says: &'static str, to: &'static str| {
        move |code: &Code| Edit::Move(at(code, says), place(at(code, to)))
    };
    let text = "a: function () nothing {\n    b()\n\n    // Of x.\n    if x } else {\n    c()\n}\n";
    let found = one(text, go(Place::Before, "if x", "b()"));
    let wanted =
        "a: function () nothing {\n    // Of x.\n    if x\n    b()\n} else {\n    c()\n}\n";
    assert_eq!(found, wanted);
    assert_eq!(one(text, go(Place::After, "if x", "b()")), text);

    let text = "    if a {\n        b( 1 )\n        c( 1 ) } else {\n        d()\n    }\n    e()\n";
    let to = |place, to, wanted: &str| check(text, go(place, "c( 1 )", to), wanted);
    let end = "    } else {\n        d()\n";
    to(
        Place::After,
        "e()",
        &format!("    if a {{\n        b( 1 )\n{end}    }}\n    e()\n    c( 1 )\n"),
    );
    to(
        Place::After,
        "d()",
        &format!("    if a {{\n        b( 1 )\n{end}        c( 1 )\n    }}\n    e()\n"),
    );
    to(
        Place::Before,
        "b( 1 )",
        &format!("    if a {{\n        c( 1 )\n        b( 1 )\n{end}    }}\n    e()\n"),
    );
    let without = format!("    if a {{\n        b( 1 )\n{end}    }}\n    e()\n");
    check(text, |code| Edit::Remove(at(code, "c( 1 )")), &without);

    let text = "    if a { b( 1 )  // Of b.\n\n        c()\n    }\n    d()\n";
    check(
        text,
        go(Place::After, "b( 1 )", "d()"),
        "    if a {\n        c()\n    }\n    d()\n    b( 1 )  // Of b.\n",
    );
    let text = "    // Of b.\n    b( 1 ) c( 1 ) d( 1 )\n    e()\n";
    check(
        text,
        go(Place::After, "b( 1 )", "e()"),
        "    c( 1 ) d( 1 )\n    e()\n    // Of b.\n    b( 1 )\n",
    );
    check(
        text,
        go(Place::After, "d( 1 )", "e()"),
        "    // Of b.\n    b( 1 ) c( 1 )\n    e()\n    d( 1 )\n",
    );
    // Both at the end of it.
    let text = "    if a {\n        b()\n        c()\n        d() }\n";
    check_without(text, &["c()", "d()"], "    if a {\n        b()\n    }\n");
}

#[test]
fn the_files_own_ways_stay() {
    let text = "go: function () nothing {\r\n\tif a {\r\n\t\tb()\r\n\t}\r\n}\r\n";
    let found = one(text, |code| {
        Edit::Insert(Place::After(at(code, "b()")), "if c {\nd()\n}".to_owned())
    });
    assert_eq!(
        found,
        text.replace(
            "\t\tb()\r\n",
            "\t\tb()\r\n\r\n\t\tif c {\r\n\t\t\td()\r\n\t\t}\r\n"
        )
    );
    let bare = "go: function () nothing {}";
    let found = one(bare, |_| {
        Edit::Insert(Place::Last(0), "A: Int => 1".to_owned())
    });
    assert_eq!(found, "go: function () nothing {}\nA: Int => 1\n");
    assert_eq!(Tree::read(&found).nodes[1].kind, NodeKind::Function);
}
