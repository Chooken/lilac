//! What goes on a line of its own, and where a blank line goes.

use lilac_ast::NodeKind;
use lilac_lex::TokenKind;

use crate::page::{Kind, Page, Piece, Role};

/// A bracket pair around one part this short is never on several lines.
const SHORT_PART: usize = 32;

/// How many statements may be in a row before a blank line is looked for among them.
const LONG_RUN: usize = 7;

/// How many more lines a statement has that is set apart from those around it.
const TALL: usize = 4;

pub fn arrange(page: &mut Page) {
    split_bodies(page);
    join_heads(page);
    add_field_commas(page);
    close_short(page);
    open_half_broken(page);
    drop_line_commas(page);
    page.sweep();
    space_out(page);
}

/// One statement on a line, and what a body holds on lines of its own.
fn split_bodies(page: &mut Page) {
    for at in 1..page.pieces.len() {
        if page.pieces[at].is_start || page.pieces[at - 1].is_comment() {
            at_least(page, at, 1);
        }
        let close = page.pieces[at].close;
        if page.pieces[at].role.is_some() && close == at + 1 {
            // `{} else {` would hide that there are two ways.
            let next = page.pieces.get(close + 1);
            let leads_on = next.is_some_and(|next| next.is(TokenKind::KwElse));
            let is_open = page.pieces[at].opens_body() && leads_on;
            page.pieces[close].lines = u8::from(is_open);
        } else if page.pieces[at].opens_body() {
            if !page.pieces[at + 1].is_comment() {
                at_least(page, at + 1, 1);
            }
            at_least(page, close, 1);
        }
    }
}

/// The `{` of a body ends the line of what it belongs to, and an `else` follows its `}`.
fn join_heads(page: &mut Page) {
    let mut closers: Vec<usize> = page
        .pieces
        .iter()
        .filter(|piece| piece.opens_body())
        .map(|piece| piece.close)
        .collect();
    closers.sort_unstable();
    for at in 1..page.pieces.len() {
        let piece = &page.pieces[at];
        let opens = piece.opens_body() && !piece.is_start;
        let follows = piece.is(TokenKind::KwElse) && closers.binary_search(&(at - 1)).is_ok();
        if (opens || follows) && !page.pieces[at - 1].is_comment() {
            page.pieces[at].lines = 0;
        }
    }
}

/// Between `field = value`s on one line there is a comma.
fn add_field_commas(page: &mut Page) {
    let mut missing = Vec::new();
    for (open, close) in groups(page) {
        if !names_fields(page, open) {
            continue;
        }
        let depths = page.depths(open + 1, close);
        for at in open + 3..close {
            let is_field = depths[at - open - 1] == 0
                && page.pieces[at].is(TokenKind::Ident)
                && page.pieces[at + 1].is(TokenKind::Eq);
            if is_field && page.pieces[at].lines == 0 && page.pieces[at - 1].ends_value() {
                missing.push(at);
            }
        }
    }
    missing.sort_unstable();
    page.add_commas(&missing);
}

fn at_least(page: &mut Page, at: usize, lines: u8) {
    let piece = &mut page.pieces[at];
    piece.lines = piece.lines.max(lines);
}

/// The brackets that hold a value's parts: every pair but bodies.
fn groups(page: &Page) -> Vec<(usize, usize)> {
    let pieces = page.pieces.iter().enumerate();
    pieces
        .filter(|(_, piece)| matches!(piece.role, Some(Role::Group | Role::Literal)))
        .map(|(at, piece)| (at, piece.close))
        .collect()
}

fn has_comment(page: &Page, start: usize, end: usize) -> bool {
    page.pieces[start..end].iter().any(Piece::is_comment)
}

/// Puts a bracket pair around one short part back on one line.
fn close_short(page: &mut Page) {
    for (open, close) in groups(page) {
        let is_broken = page.pieces[open + 1].lines > 0;
        let is_signature = open > 0 && page.pieces[open - 1].is(TokenKind::KwFunction);
        if is_broken
            && close > open + 1
            && !is_signature
            && is_short(page, open + 1, close)
            && !has_comment(page, open + 1, close)
        {
            page.pieces[open + 1].lines = 0;
            page.pieces[close].lines = 0;
        }
    }
}

/// Whether `start..end`, what a bracket pair holds, is one short part.
pub fn is_short(page: &Page, start: usize, end: usize) -> bool {
    let is_broken = page.pieces[start..end]
        .iter()
        .skip(1)
        .any(|piece| piece.lines > 0);
    !page.has_parts(start, end) && !is_broken && page.width(start, end, 0) < SHORT_PART
}

/// A call or a signature that is on several lines already gets each part on its own.
/// One whose rows hold several parts each, such as a table's, is left so.
fn open_half_broken(page: &mut Page) {
    for (open, close) in groups(page) {
        if page.pieces[open].is(TokenKind::LBracket) || close == open + 1 {
            continue;
        }
        let depths = page.depths(open + 1, close);
        let is_broken =
            (open + 1..close).any(|at| page.pieces[at].lines > 0 && depths[at - open - 1] == 0);
        let is_open = page.pieces[open + 1].lines > 0 && page.pieces[close].lines > 0;
        if is_broken
            && !is_open
            && page.has_parts(open + 1, close)
            && !has_comment(page, open + 1, close)
        {
            open_group(page, open);
        }
    }
}

/// Puts each part of the bracket pair at `open` on its own line.
pub fn open_group(page: &mut Page, open: usize) {
    let close = page.pieces[open].close;
    at_least(page, open + 1, 1);
    at_least(page, close, 1);

    let names_fields = names_fields(page, open);
    let depths = page.depths(open + 1, close);
    for at in open + 1..close {
        if depths[at - open - 1] != 0 {
            continue;
        }
        if page.pieces[at].is(TokenKind::Comma) && at + 1 < close {
            at_least(page, at + 1, 1);
            page.pieces[at].is_gone = names_fields;
        } else if names_fields && page.pieces[at].is(TokenKind::Eq) && at > open + 2 {
            at_least(page, at - 1, 1);
        }
    }
}

/// Whether the bracket at `open` holds `field = value`s, which need no commas when each
/// has a line. Values without names do.
fn names_fields(page: &Page, open: usize) -> bool {
    page.pieces[open].role == Some(Role::Literal)
        && page
            .pieces
            .get(open + 2)
            .is_some_and(|piece| piece.is(TokenKind::Eq))
}

/// Takes out the commas at the end of a line that only the end of the line needs.
fn drop_line_commas(page: &mut Page) {
    for (open, close) in groups(page) {
        if close == open + 1 {
            continue;
        }
        let names_fields = names_fields(page, open);
        let depths = page.depths(open + 1, close);
        for at in open + 1..close {
            let is_last = at + 1 == close;
            let ends_line = names_fields && page.pieces[at + 1].lines > 0;
            let is_comma = page.pieces[at].is(TokenKind::Comma) && depths[at - open - 1] == 0;
            if is_comma && (is_last || ends_line) {
                page.pieces[at].is_gone = true;
            }
        }
    }
}

/// A statement, a declaration, a variant or an arm.
struct Part {
    start: usize,
    end: usize,
    /// What holds it: none for the file.
    holder: Option<NodeKind>,
}

/// Every part, in the order they start.
fn parts(page: &Page) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    // The open brackets: what each is, and the part in it that has not ended.
    let mut open: Vec<(Option<Role>, Option<usize>)> = vec![(None, None)];
    for at in 0..page.pieces.len() {
        let piece = &page.pieces[at];
        if piece.is_closer() {
            if let Some((_, Some(last))) = open.pop() {
                parts[last].end = at;
            }
        } else if piece.is_start {
            let end = above(page, at);
            let level = open.last_mut().expect("the file's level");
            if let Some(last) = level.1 {
                parts[last].end = end;
            }
            level.1 = Some(parts.len());
            let holder = match level.0 {
                Some(Role::Body(body)) => Some(body),
                _ => None,
            };
            parts.push(Part {
                start: at,
                end: page.pieces.len(),
                holder,
            });
        }
        if piece.role.is_some() {
            open.push((piece.role, None));
        }
    }
    parts
}

/// The first of the comments that sit right on `at`, or `at`.
fn above(page: &Page, mut at: usize) -> usize {
    while at > 0
        && page.pieces[at].lines < 2
        && page.pieces[at - 1].is_comment()
        && (page.pieces[at - 1].lines > 0 || at == 1)
    {
        at -= 1;
    }
    at
}

/// Puts blank lines around blocks and between functions, and none just inside a bracket.
fn space_out(page: &mut Page) {
    let parts = parts(page);
    for (index, part) in parts.iter().enumerate() {
        let mut before = parts[..index].iter().rev();
        let before = before.find(|before| before.end == above(page, part.start));
        match part.holder {
            Some(NodeKind::Block) => set_apart_statement(page, part, before),
            Some(NodeKind::Arms) => {}
            _ => set_apart_item(page, part),
        }
    }
    part_long_runs(page, &parts);

    for at in 0..page.pieces.len() {
        if page.pieces[at].role.is_some() {
            let close = page.pieces[at].close;
            for inside in [at + 1, close] {
                let lines = page.pieces[inside].lines;
                page.pieces[inside].lines = lines.min(1);
            }
        }
    }
}

fn blank_before(page: &mut Page, at: usize) {
    let top = above(page, at);
    if top > 0 && page.pieces[top - 1].role.is_none() {
        page.pieces[top].lines = 2;
    }
}

fn blank_after(page: &mut Page, end: usize) {
    if end < page.pieces.len() && !page.pieces[end].is_closer() {
        page.pieces[end].lines = 2;
    }
}

/// Whether the part has a body with something in it.
fn has_body(page: &Page, part: &Part) -> bool {
    (part.start..part.end).any(|at| page.pieces[at].opens_body() && page.pieces[at].close > at + 1)
}

/// How many times the part goes on to another line.
fn line_breaks(page: &Page, part: &Part) -> usize {
    let pieces = page.pieces[part.start..part.end].iter();
    pieces.filter(|piece| piece.lines > 0).count()
}

/// The name a statement declares (`count` of `count: Int = 0`).
fn declared<'a>(page: &'a Page, part: &Part) -> Option<&'a str> {
    let name = &page.pieces[part.start];
    let is_declaration =
        part.start + 1 < part.end && page.pieces[part.start + 1].is(TokenKind::Colon);
    (is_declaration && name.is(TokenKind::Ident)).then_some(name.text.as_str())
}

/// Blank lines around a statement with a body, or a tall one. What it counts or works
/// on stays with it, when that is declared on the line above.
fn set_apart_statement(page: &mut Page, part: &Part, before: Option<&Part>) {
    let head = &page.pieces[part.start];
    let is_loop = head.is(TokenKind::KwLoop);
    let leads = is_loop || head.is(TokenKind::KwIf) || head.is(TokenKind::KwMatch);
    let has_body = has_body(page, part);
    let is_tall = !leads && line_breaks(page, part) > TALL + 1;

    let uses = |page: &Page, end: usize| {
        let name = before.and_then(|before| declared(page, before));
        name.is_some_and(|name| {
            let pieces = page.pieces[part.start..end].iter();
            pieces.into_iter().any(|piece| piece.text == name)
        })
    };
    if has_body && leads {
        let body = (part.start..part.end).find(|at| page.pieces[*at].opens_body());
        match before {
            Some(before) if is_loop && uses(page, body.unwrap_or(part.end)) => {
                let top = above(page, part.start);
                page.pieces[top].lines = 1;
                blank_before(page, before.start);
            }
            _ => blank_before(page, part.start),
        }
    } else if is_tall {
        let is_together = page.pieces[part.start].lines < 2
            && before.is_some_and(|before| line_breaks(page, before) == 1)
            && uses(page, part.end);
        if !is_together {
            blank_before(page, part.start);
        }
    }
    if has_body || is_tall {
        blank_after(page, part.end);
    }
}

/// Blank lines around a declaration with a body, and above a function with a doc.
fn set_apart_item(page: &mut Page, part: &Part) {
    let has_body = has_body(page, part);
    let top = above(page, part.start);
    let has_doc = top < part.start && page.pieces[top].is_doc();
    if has_body || (has_doc && is_function(page, part)) {
        blank_before(page, part.start);
    }
    if has_body {
        blank_after(page, part.end);
    }
}

fn is_function(page: &Page, part: &Part) -> bool {
    let head = &page.pieces[part.start..part.end.min(part.start + 6)];
    let has = |kind| head.iter().any(|piece| piece.is(kind));
    has(TokenKind::KwFunction) && !has(TokenKind::KwRef)
}

/// Puts blank lines in a long run of statements: where it turns from naming values to
/// using them, and above a comment.
fn part_long_runs(page: &mut Page, parts: &[Part]) {
    let mut run: Vec<&Part> = Vec::new();
    let mut last_end = None;
    let statements = parts
        .iter()
        .filter(|part| part.holder == Some(NodeKind::Block));
    for part in statements {
        let top = above(page, part.start);
        let is_simple = !(part.start..part.end).any(|at| page.pieces[at].opens_body());
        if page.pieces[top].lines == 2 || last_end != Some(top) || !is_simple {
            part_run(page, &std::mem::take(&mut run));
        }
        if is_simple {
            run.push(part);
        }
        last_end = Some(part.end);
    }
    part_run(page, &run);
}

fn part_run(page: &mut Page, run: &[&Part]) {
    if run.len() <= LONG_RUN {
        return;
    }
    let names: Vec<bool> = run
        .iter()
        .map(|part| part.start + 1 < part.end && page.pieces[part.start + 1].is(TokenKind::Colon))
        .collect();
    let mut since = 0;
    for at in 1..run.len() {
        let is_turn = names[at] != names[at - 1];
        let is_settled = at - since >= 3 && at + 2 <= run.len() && names[at] == names[at + 1];
        let top = above(page, run[at].start);
        let has_comment = top != run[at].start;
        if (is_turn && is_settled) || (has_comment && at - since >= 2) {
            page.pieces[top].lines = 2;
            since = at;
        }
    }
}

/// Whether a value may start a line of its own after the piece at `at`.
pub fn gives_value(page: &Page, at: usize) -> bool {
    matches!(
        page.pieces[at].kind,
        Kind::Token(TokenKind::Eq | TokenKind::FatArrow)
    )
}
