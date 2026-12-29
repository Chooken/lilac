//! Whether two texts are the same program.

use lilac_lex::TokenKind;

use crate::page::{Kind, Page, Source};
use crate::Problem;

/// Fails unless `after` has the tokens of `before` (but for commas), its comments, and
/// its syntax tree with every place in it: line breaks mean something in
/// a few places, and a doc belongs to what is under it.
pub fn same_program(before: &Source, after: &Source) -> Result<(), Problem> {
    let tokens = |source: &Source| {
        let pieces = Page::new(source).pieces.into_iter();
        pieces
            .filter(|piece| !piece.is_comment() && !piece.is(TokenKind::Comma))
            .map(|piece| piece.text)
            .collect::<Vec<_>>()
    };
    if tokens(before) != tokens(after) {
        return Err(Problem::Changed("its code would not be the same"));
    }

    let comments = |source: &Source| {
        let pieces = Page::new(source).pieces.into_iter();
        let mut texts: Vec<String> = pieces
            .filter(|piece| piece.kind == Kind::Comment)
            .map(|piece| piece.text)
            .collect();
        // One may move above its line, past none of the others but those in between.
        texts.sort();
        texts
    };
    if comments(before) != comments(after) {
        return Err(Problem::Changed("its comments would not be the same"));
    }

    if tree(before) != tree(after) {
        return Err(Problem::Changed("it would mean something else"));
    }
    Ok(())
}

/// The syntax tree as text, with each place as the number of tokens before it.
fn tree(source: &Source) -> String {
    const PLACE: &str = "BytePos(";

    let tokens = source.tokens.iter();
    let starts: Vec<u32> = tokens
        .filter(|token| token.kind != TokenKind::Comma)
        .map(|token| token.span.lo.0)
        .collect();
    let written = format!("{:?}", source.program.items);
    let mut tree = String::with_capacity(written.len());
    let mut rest = written.as_str();
    while let Some(found) = rest.find(PLACE) {
        let (text, place) = rest.split_at(found + PLACE.len());
        tree.push_str(text);
        let digits = place.bytes().take_while(u8::is_ascii_digit).count();
        match place[..digits].parse::<u32>() {
            Ok(at) => {
                let count = starts.partition_point(|start| *start < at);
                tree.push_str(&count.to_string());
            }
            Err(_) => tree.push_str(&place[..digits]),
        }
        rest = &place[digits..];
    }
    tree.push_str(rest);
    tree
}

#[cfg(test)]
mod tests {
    use super::same_program;
    use crate::page::read;
    use crate::Problem;

    /// Why `after` is not `before`, or nothing.
    fn difference(before: &str, after: &str) -> Option<&'static str> {
        let file = lilac_span::FileId(0);
        let read = |text| read(text, file).expect("it parses");
        match same_program(&read(before), &read(after)) {
            Ok(()) => None,
            Err(Problem::Changed(why)) => Some(why),
            Err(problem) => panic!("{problem:?}"),
        }
    }

    #[test]
    fn layout_is_no_difference() {
        let after = "a: P => P {\n    // Two.\n    x = 1\n    y = 2\n}\n";
        assert_eq!(
            difference("a: P => P { x = 1, y = 2 } // Two.", after),
            None
        );
    }

    #[test]
    fn everything_else_is() {
        let code = Some("its code would not be the same");
        assert_eq!(difference("a: P => 1 + 2", "a: P => 1 - 2"), code);
        assert_eq!(difference("a: P => \"x  y\"", "a: P => \"x y\""), code);
        assert_eq!(difference("a: P => (1)", "a: P => 1"), code);
        let comments = Some("its comments would not be the same");
        assert_eq!(difference("a: P => 1 // One.", "a: P => 1"), comments);
        assert_eq!(
            difference("// One.\na: P => 1", "/// One.\na: P => 1"),
            comments
        );
    }

    #[test]
    fn what_a_line_break_means_is_seen() {
        let meaning = Some("it would mean something else");
        // A doc goes with what is under it.
        let before = "/// One.\na: P => 1\nb: P => 1";
        assert_eq!(
            difference(before, "a: P => 1\n/// One.\nb: P => 1"),
            meaning
        );
        // `return` takes no value, so what is on the next line is a statement.
        let before = "f: function () P {\n    a = b\n    .c()\n}";
        assert_eq!(
            difference(before, "f: function () P {\n    a = b.c()\n}"),
            meaning
        );
        // And a comma may be all that is between two parts.
        let before = "f: function () P {\n    g(a, -b)\n}";
        assert_eq!(
            difference(before, "f: function () P {\n    g(a -b)\n}"),
            meaning
        );
    }
}
