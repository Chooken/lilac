//! Changes that come from the compiler and not from an edit of the tree: what corrects a problem
//! (`lilac/corrections`), and a file laid out as `lilac fmt` does (`lilac/layout`).

use lilac_span::FileId;
use lilac_tree::Tree;
use lsp_types::{Diagnostic, TextEdit, Url};
use serde_json::{json, Value};

use super::{Changed, Cut, FileChange};
use crate::actions::fix_title;
use crate::convert::LineIndex;

/// The corrections that `problem`, which was published on `uri`, carries
/// ([`crate::convert`]), each a change by itself. `text_of` has the text of a file.
pub fn corrections(
    problem: &Diagnostic,
    uri: &Url,
    text_of: impl Fn(&Url) -> Option<String>,
) -> Vec<Value> {
    let fixes = problem
        .data
        .as_ref()
        .and_then(|data| data["fixes"].as_array());

    let correction = |fix: &Value| {
        let edit: TextEdit = serde_json::from_value(fix["edit"].clone()).ok()?;
        let own = fix["uri"].as_str().and_then(|uri| Url::parse(uri).ok());
        let uri = own.unwrap_or_else(|| uri.clone());
        let text = text_of(&uri)?;
        let lines = LineIndex::new(&text);
        let start = lines.offset(edit.range.start)?;
        let end = lines.offset(edit.range.end)?;
        let change = changed(uri, &text, vec![Cut::new(start, end, &edit.new_text)]);
        Some(json!({
            "title": fix_title(&edit),
            "sure": fix["sure"],
            "files": [change.written()],
        }))
    };
    fixes.into_iter().flatten().filter_map(correction).collect()
}

/// The change that lays `text` out as `lilac fmt` does. Without places when it is laid out so
/// already.
pub fn layout(uri: Url, text: &str) -> Result<FileChange, String> {
    if lilac_format::is_generated(text) {
        return Err("A program writes this file, so its layout is that program's".to_owned());
    }
    let laid_out = lilac_format::format(text, FileId(0))
        .map_err(|_| "It can't be laid out while there is a mistake in how it is written")?;
    Ok(changed(uri, text, layout_cuts(text, &laid_out)))
}

fn changed(uri: Url, before: &str, cuts: Vec<Cut>) -> FileChange {
    let text = with_cuts(before, &cuts);
    FileChange {
        uri,
        before: before.to_owned(),
        changed: Changed {
            tree: Tree::read(&text),
            text,
            made: Vec::new(),
            put: Vec::new(),
        },
        cuts,
    }
}

/// The places where `text` and the same code `laid_out` differ. Only spaces, line ends and commas
/// do, so a cursor in between stays at its letter.
pub(crate) fn layout_cuts(text: &str, laid_out: &str) -> Vec<Cut> {
    let whole = || {
        let change = crate::documents::Edit::between(text, laid_out, 0);
        let new = &laid_out[change.start..change.start + change.len];
        vec![Cut::new(change.start, change.end, new)]
    };
    match spaces_and_commas(text, laid_out) {
        Some(cuts) if with_cuts(text, &cuts) == laid_out => cuts,
        _ => whole(),
    }
}

/// `None` when something else differs, such as a comment.
fn spaces_and_commas(text: &str, laid_out: &str) -> Option<Vec<Cut>> {
    let (old, new) = (text.as_bytes(), laid_out.as_bytes());
    let spaces = |text: &[u8], from: usize| {
        let rest = text[from..].iter();
        rest.take_while(|byte| byte.is_ascii_whitespace()).count()
    };
    let mut cuts: Vec<Cut> = Vec::new();
    let mut cut = |start: usize, end: usize, put: &str| match cuts.last_mut() {
        Some(last) if last.end == start => {
            last.end = end;
            last.text.push_str(put);
        }
        _ => cuts.push(Cut::new(start, end, put)),
    };

    let (mut at, mut at_new) = (0, 0);
    loop {
        let (count, count_new) = (spaces(old, at), spaces(new, at_new));
        // Equal bytes may be in the middle of a letter, where no text can be taken.
        if old[at..at + count] != new[at_new..at_new + count_new] {
            cut(at, at + count, &laid_out[at_new..at_new + count_new]);
        }
        at += count;
        at_new += count_new;

        match (old.get(at), new.get(at_new)) {
            (None, None) => return Some(cuts),
            (one, other) if one == other => {
                at += 1;
                at_new += 1;
            }
            (Some(b','), _) => {
                cut(at, at + 1, "");
                at += 1;
            }
            (_, Some(b',')) => {
                cut(at, at, ",");
                at_new += 1;
            }
            _ => return None,
        }
    }
}

fn with_cuts(text: &str, cuts: &[Cut]) -> String {
    let mut changed = String::with_capacity(text.len());
    let mut copied = 0;
    for cut in cuts {
        changed.push_str(&text[copied..cut.start]);
        changed.push_str(&cut.text);
        copied = cut.end;
    }
    changed.push_str(&text[copied..]);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_touches_only_spaces_and_commas() {
        let cases = [
            ("a\n", "a\n", vec![]),
            ("a  =1\n", "a = 1\n", vec![(1, 3, " "), (4, 4, " ")]),
            ("f(a, b,)", "f(a, b)", vec![(6, 7, "")]),
            (
                "[a,\n b]",
                "[\n a,\n b,\n]",
                vec![(1, 1, "\n "), (6, 6, ",\n")],
            ),
            ("\"\u{e9} ,\"  b", "\"\u{e9} ,\" b", vec![(6, 8, " ")]),
            // Something else differs, so it is one place.
            ("a //b\nc", "a // b\nc", vec![(4, 4, " ")]),
        ];
        for (text, laid_out, wanted) in cases {
            let cuts = layout_cuts(text, laid_out);
            assert_eq!(with_cuts(text, &cuts), laid_out);
            let found: Vec<_> = cuts
                .iter()
                .filter(|cut| cut.start != cut.end || !cut.text.is_empty())
                .map(|cut| (cut.start, cut.end, cut.text.as_str()))
                .collect();
            assert_eq!(found, wanted, "{text:?}");
        }
    }
}
