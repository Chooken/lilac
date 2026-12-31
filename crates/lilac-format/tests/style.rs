//! What the style is: each case is a text and the text it becomes.

use lilac_format::{is_generated, Problem};
use lilac_span::FileId;

fn format(text: &str) -> Result<String, Problem> {
    lilac_format::format(text, FileId(0))
}

fn check(before: &str, after: &str) {
    let result = format(before).expect("it can be laid out");
    assert_eq!(result, after, "\nfrom:\n{before}\ngot:\n{result}");
    assert_eq!(
        format(&result).expect("again"),
        after,
        "it changes when laid out again"
    );
}

fn stays(text: &str) {
    check(text, text);
}

#[test]
fn bodies_and_statements_have_lines_of_their_own() {
    check(
        "main: function () nothing { if a { return } b() c() }",
        "main: function () nothing {
    if a {
        return
    }

    b()
    c()
}
",
    );
    check(
        "empty: function () nothing {\n}\n",
        "empty: function () nothing {}\n",
    );
    check(
        "f: function () nothing {\n    if a {} else { }\n}\n",
        "f: function () nothing {\n    if a {\n    } else {}\n}\n",
    );
}

#[test]
fn a_brace_ends_the_line_of_its_head() {
    check(
        "f: function () nothing
{
    if a
    {
        b()
    }
    else
    {
        c()
    }
}
",
        "f: function () nothing {
    if a {
        b()
    } else {
        c()
    }
}
",
    );
}

#[test]
fn blank_lines_go_round_blocks_and_not_inside_brackets() {
    check(
        "f: function () nothing {

    first()
    if a {

        b()

    }
    last()

}
g: function () nothing {
    h()
}



h: function () nothing {}
",
        "f: function () nothing {
    first()

    if a {
        b()
    }

    last()
}

g: function () nothing {
    h()
}

h: function () nothing {}
",
    );
}

#[test]
fn a_counter_stays_with_its_loop() {
    check(
        "f: function () nothing {
    first()
    index: Int = 0

    loop if index < 3 {
        index += 1
    }
}
",
        "f: function () nothing {
    first()

    index: Int = 0
    loop if index < 3 {
        index += 1
    }
}
",
    );
}

#[test]
fn spaces_are_one_or_none() {
    check(
        "x :Int=- 1+2 * -y\nf:function(a:ref Int,b : Int)nothing=>g( a ,b )[ 0 ].c . d\n",
        "x: Int = -1 + 2 * -y\nf: function (a: ref Int, b: Int) nothing => g(a, b)[0].c.d\n",
    );
    check("x: Int => - (a)\n", "x: Int => -(a)\n");
}

#[test]
fn a_long_call_has_a_line_for_each_part() {
    check(
        "f: function () nothing {
    arrange_all_of_everything(first_argument_of_many, second_argument_of_many, third_argument_of_many, 4)
    short(a,
        b)
}
",
        "f: function () nothing {
    arrange_all_of_everything(
        first_argument_of_many,
        second_argument_of_many,
        third_argument_of_many,
        4
    )

    short(
        a,
        b
    )
}
",
    );
}

#[test]
fn a_long_condition_breaks_at_its_words() {
    check(
        "f: function () nothing {
    if the_first_condition_is_true(index) and the_second_condition_is_true(index) or the_third(index) {
        g()
    }
}
",
        "f: function () nothing {
    if the_first_condition_is_true(index)
            and the_second_condition_is_true(index)
            or the_third(index) {
        g()
    }
}
",
    );
}

#[test]
fn a_long_value_goes_under_its_arrow() {
    check(
        "is_ready: function (self: readonly Machine) Bool => self.is_started and not self.is_waiting_for_more()
",
        "is_ready: function (self: readonly Machine) Bool =>
    self.is_started and not self.is_waiting_for_more()
",
    );
}

#[test]
fn fields_have_commas_on_one_line_only() {
    check(
        "a: P => P { x = 1 y = 2 }
b: P => P {
    x = 1,
    y = 2,
}
c: List[Int] => List[Int] {
    1,
    2,
}
",
        "a: P => P { x = 1, y = 2 }
b: P => P {
    x = 1
    y = 2
}
c: List[Int] => List[Int] {
    1,
    2
}
",
    );
}

#[test]
fn comments_docs_and_text_stay() {
    check(
        "f: function () nothing {
    print($\"{a // why
        + b}\")
}
",
        "f: function () nothing {
    print($\"{a // why
        + b}\")
}
",
    );
    stays(
        "// What the file is.

/// A doc,  with  spaces.
///     code
///
///no space, and two at the end  
Point: structure {
    x: Int // across
    y: Int // down

    // Not a doc.
    /// Where it starts.
    ZERO: Point => Point { x = 0, y = 0 }
}

f: function () nothing {
    // First.
    print($\"{  a  }  b {f( 1 )}\")

    // Last.
}
// The end.
",
    );
}

#[test]
fn a_comment_that_makes_its_line_too_long_goes_above() {
    check(
        "f: function () nothing {
    value: Int = the_first_function(one) + the_second(two) // why this is what is needed here, at length
}
",
        "f: function () nothing {
    // why this is what is needed here, at length
    value: Int = the_first_function(one) + the_second(two)
}
",
    );
}

#[test]
fn line_endings_and_a_byte_order_mark_stay() {
    check(
        "\u{feff}/// One.\r\nx: Int=1\r\n",
        "\u{feff}/// One.\r\nx: Int = 1\r\n",
    );
    check("", "");
    check("\n\n", "");
    check("// only this", "// only this\n");
}

#[test]
fn what_does_not_parse_is_an_error() {
    let text = "\u{feff}// é\r\nf: function () nothing {\r\n    x = = 1\r\n}\r\n";
    let Err(Problem::Unparsed(errors)) = format(text) else {
        panic!("it is not a program");
    };
    let at = errors[0].labels[0].span.lo.0 as usize;
    assert_eq!(at, text.find("= 1").expect("the mistake"), "{errors:?}");
}

#[test]
fn a_generated_file_says_so_first() {
    assert!(is_generated(
        "// Generated by a script: edit that.\nx: Int = 1\n"
    ));
    assert!(is_generated("\u{feff}// Generated by a script.\n"));
    assert!(!is_generated("\n// Generated by a script.\n"));
    assert!(!is_generated("/// Generated by hand.\n"));
}
