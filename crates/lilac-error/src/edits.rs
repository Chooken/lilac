//! Changing a file's text by its fixes ([`Suggestion`]s): which go together,
//! and the text they make.

use lilac_span::Span;

use crate::Suggestion;

/// One fix as it is made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    /// What it replaces.
    pub span: Span,
    /// The text it puts there.
    pub text: String,
    /// Which fix it is, of those given to [`together`].
    pub fix: usize,
}

/// The edits that can be made at once to `text`, sorted by place: each of `fixes`
/// in turn, unless one before it changes the same text. What is asked for
/// twice, such as one `using` for two names, is there once.
#[must_use]
pub fn together<'a>(text: &str, fixes: impl IntoIterator<Item = &'a Suggestion>) -> Vec<Edit> {
    let mut edits: Vec<Edit> = Vec::new();
    for (index, fix) in fixes.into_iter().enumerate() {
        let Some(span) = place(text, fix) else {
            continue;
        };
        let edit = Edit {
            span,
            text: fix.replacement.clone(),
            fix: index,
        };
        if !edits.iter().any(|earlier| clashes(earlier, &edit)) {
            edits.push(edit);
        }
    }
    edits.sort_by(|a, b| (a.span.lo, a.span.hi, &a.text).cmp(&(b.span.lo, b.span.hi, &b.text)));

    // Of several `using`s added at one place, only the last has the blank line.
    for index in 1..edits.len() {
        let (earlier, later) = edits.split_at_mut(index);
        let (edit, next) = (&mut earlier[index - 1], &later[0]);
        if edit.span == next.span && edit.text.ends_with("\n\n") {
            edit.text.pop();
        }
    }
    for edit in &mut edits {
        if edit.text.contains('\n') && ends_lines_with_crlf(text, edit.span.lo.0 as usize) {
            edit.text = edit.text.replace('\n', "\r\n");
        }
    }
    edits
}

/// `text` with `edits`, which [`together`] gave.
#[must_use]
pub fn apply(text: &str, edits: &[Edit]) -> String {
    let mut made = String::with_capacity(text.len());
    let mut from = 0;
    for edit in edits {
        made.push_str(&text[from..edit.span.lo.0 as usize]);
        made.push_str(&edit.text);
        from = edit.span.hi.0 as usize;
    }
    made.push_str(&text[from..]);
    made
}

/// Where the byte `at` of the text `edits` made was before them. In what one of
/// them wrote, it is the start of what that replaced.
#[must_use]
pub fn before(edits: &[Edit], at: usize) -> usize {
    let (mut old, mut new) = (0, 0);
    for edit in edits {
        let (lo, hi) = (edit.span.lo.0 as usize, edit.span.hi.0 as usize);
        let start = new + (lo - old);
        if at < start {
            break;
        }
        if at < start + edit.text.len() {
            return lo;
        }
        (old, new) = (hi, start + edit.text.len());
    }
    old + (at - new)
}

/// Where in `text` to make `fix`: its span, but lines of its own keep clear of the
/// comments beside them. A new line goes after the comment that ends the line it
/// is on, and lines put before a declaration go above the comment on it. `None`
/// for a span that is not in `text`.
fn place(text: &str, fix: &Suggestion) -> Option<Span> {
    let (lo, hi) = (fix.span.lo.0 as usize, fix.span.hi.0 as usize);
    text.get(lo..hi)?;
    if lo != hi {
        return Some(fix.span);
    }

    let mut at = lo;
    if fix.replacement.starts_with('\n') {
        let line = text[lo..].lines().next().unwrap_or_default();
        if line.trim_start().starts_with("//") {
            at += line.len();
        }
    } else if fix.replacement.ends_with('\n') {
        at = above_comment(text, lo);
    }
    let at = u32::try_from(at).ok()?;
    Some(Span::new(at, at, fix.span.file))
}

/// The start of the comment lines right above the line that starts at `at`, or `at`.
fn above_comment(text: &str, mut at: usize) -> usize {
    let first = lilac_span::line_starts(text)[0];
    while at > first && text[..at].ends_with('\n') {
        let start = text[..at - 1].rfind('\n').map_or(first, |found| found + 1);
        if !text[start..at].trim_start().starts_with("//") {
            break;
        }
        at = start;
    }
    at
}

/// Whether the line `at` is on ends in `\r\n`, or the one before it when it is the
/// last.
fn ends_lines_with_crlf(text: &str, at: usize) -> bool {
    let newline = text[at..].find('\n').map(|found| at + found);
    let newline = newline.or_else(|| text[..at].rfind('\n'));
    newline.is_some_and(|newline| text[..newline].ends_with('\r'))
}

/// Whether two edits cannot both be made. Two that each write whole lines at
/// one place can, in any order.
fn clashes(a: &Edit, b: &Edit) -> bool {
    let (first, second) = if a.span.lo <= b.span.lo {
        (a, b)
    } else {
        (b, a)
    };
    if first.span.lo == second.span.lo {
        let is_line = |edit: &Edit| {
            edit.span.is_empty() && (edit.text.starts_with('\n') || edit.text.ends_with('\n'))
        };
        let is_same = first.span == second.span && first.text == second.text;
        return is_same || !(is_line(first) && is_line(second));
    }
    second.span.lo < first.span.hi
}

#[cfg(test)]
mod tests {
    use lilac_span::FileId;

    use super::*;

    fn fix(lo: u32, hi: u32, replacement: &str) -> Suggestion {
        Suggestion {
            span: Span::new(lo, hi, FileId(0)),
            replacement: replacement.to_owned(),
            is_sure: true,
        }
    }

    fn fixed(text: &str, fixes: &[Suggestion]) -> String {
        apply(text, &together(text, fixes))
    }

    #[test]
    fn fixes_apply_in_order_of_place() {
        let fixes = [fix(5, 5, "ref "), fix(2, 2, "ref ")];
        assert_eq!(fixed("f(a, b)", &fixes), "f(ref a, ref b)");
        assert_eq!(
            fixed("f(a)", &[fix(0, 1, "go"), fix(2, 2, "ref ")]),
            "go(ref a)"
        );
    }

    #[test]
    fn the_first_of_two_that_overlap_wins() {
        let fixes = [
            fix(1, 4, "X"),
            fix(3, 5, "Y"),
            fix(2, 2, "Z"),
            fix(1, 1, "W"),
        ];
        assert_eq!(fixed("abcdef", &fixes), "aXef");
        assert_eq!(
            fixed("abcdef", &[fix(1, 1, "W"), fix(1, 1, "V")]),
            "aWbcdef"
        );
        assert_eq!(fixed("abcdef", &[fix(1, 2, "X"), fix(2, 3, "Y")]), "aXYdef");
    }

    #[test]
    fn a_using_two_names_need_is_added_once() {
        let fixes = [
            fix(7, 7, "\nusing C"),
            fix(7, 7, "\nusing B"),
            fix(7, 7, "\nusing C"),
        ];
        assert_eq!(fixed("using A\nx", &fixes), "using A\nusing B\nusing C\nx");
        let fixes = [
            fix(0, 0, "using C\n\n"),
            fix(0, 0, "using B\n\n"),
            fix(0, 0, "using C\n\n"),
        ];
        assert_eq!(fixed("x", &fixes), "using B\nusing C\n\nx");
        assert_eq!(fixed("x\r\n", &fixes), "using B\r\nusing C\r\n\r\nx\r\n");
    }

    #[test]
    fn a_new_line_leaves_the_comment_where_it_is() {
        let text = "using A // for x\ny";
        assert_eq!(
            fixed(text, &[fix(7, 7, "\nusing B")]),
            "using A // for x\nusing B\ny"
        );
    }

    #[test]
    fn new_lines_go_above_the_comment_on_a_declaration() {
        let using = |at| [fix(at, at, "using B\n\n")];
        assert_eq!(
            fixed("// Notes.\n\n// An x.\n// More.\nx", &using(29)),
            "// Notes.\n\nusing B\n\n// An x.\n// More.\nx"
        );
        assert_eq!(
            fixed("\u{FEFF}// An x.\nx", &using(12)),
            "\u{FEFF}using B\n\n// An x.\nx"
        );
    }

    #[test]
    fn new_lines_end_as_the_file_s_do() {
        let using = [fix(7, 7, "\nusing B")];
        assert_eq!(fixed("using A\r\nx", &using), "using A\r\nusing B\r\nx");
        assert_eq!(
            fixed("using A // a\r\nx", &using),
            "using A // a\r\nusing B\r\nx"
        );
        assert_eq!(fixed("x\nusing A", &[fix(9, 9, "\nB")]), "x\nusing A\nB");
        let last = fixed("x\r\nusing A", &[fix(10, 10, "\nB")]);
        assert_eq!(last, "x\r\nusing A\r\nB");
        // A file that mixes them: as the line it goes on.
        assert_eq!(fixed("using A\nx\r\n", &using), "using A\nusing B\nx\r\n");
    }

    #[test]
    fn a_place_outside_the_text_is_left_out() {
        assert_eq!(fixed("é", &[fix(1, 1, "x"), fix(5, 6, "y")]), "é");
    }

    #[test]
    fn places_go_back_to_the_text_before() {
        let text = "abcdef";
        let fixes = together(text, &[fix(1, 1, "++"), fix(3, 5, "-")]);
        let made = apply(text, &fixes);
        assert_eq!(made, "a++bc-f");
        let places: Vec<usize> = (0..=made.len()).map(|at| before(&fixes, at)).collect();
        assert_eq!(places, [0, 1, 1, 1, 2, 3, 5, 6]);
    }
}
