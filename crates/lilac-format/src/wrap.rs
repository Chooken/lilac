//! Breaks the lines that are too long.

use lilac_lex::TokenKind;

use crate::arrange::{gives_value, is_short, open_group};
use crate::page::{operator_level, Kind, Line, Page, Role, INDENT};
use crate::LINE_LIMIT;

/// A bracket pair narrower than this is not worth opening when the whole value fits on a
/// line of its own.
const NARROW: usize = 30;

/// Where a line is best broken at an operator, of the limit.
const OPERATOR_PLACE: f64 = 0.6;

pub fn wrap(page: &mut Page) {
    loop {
        let mut has_changed = false;
        for line in page.lines() {
            let first = &page.pieces[line.start];
            let is_long = page.width(line.start, line.end, line.indent) > LINE_LIMIT;
            if !is_long || first.is_stuck || first.is_comment() {
                continue;
            }
            if break_line(page, line) {
                has_changed = true;
            } else {
                page.pieces[line.start].is_stuck = true;
            }
        }
        page.sweep();
        if !has_changed {
            return;
        }
    }
}

/// Finds one better place to break a long line. `false` when there is none.
fn break_line(page: &mut Page, line: Line) -> bool {
    let long = Long::new(page, line);

    if page.pieces[line.end - 1].is_comment() {
        return raise_comment(page, line);
    }
    if let Some(breaks) = long.at_condition() {
        return break_before(page, &breaks);
    }
    if let Some(at) = long.after_arrow() {
        return break_before(page, &[at]);
    }

    let best = long.best_group();
    let value = long.value().filter(|at| long.value_fits(*at));
    if let Some(at) = value {
        if best.as_ref().is_none_or(|best| best.width < NARROW) {
            return break_before(page, &[at]);
        }
    }
    let opens = best.as_ref().is_some_and(|best| best.fits);
    if let Some(at) = long.guard().filter(|_| !opens) {
        return break_before(page, &[at]);
    }
    if let Some(best) = best.as_ref().filter(|best| best.fits) {
        open_group(page, best.open);
        return true;
    }
    let choices = long.joints(&[TokenKind::KwAnd, TokenKind::KwOr]);
    if !choices.is_empty() {
        return break_before(page, &choices);
    }
    if let Some(best) = best {
        open_group(page, best.open);
        return true;
    }
    match long.at_operator() {
        Some(at) => break_before(page, &[at]),
        None => false,
    }
}

fn break_before(page: &mut Page, places: &[usize]) -> bool {
    for at in places {
        page.pieces[*at].lines = 1;
    }
    true
}

/// Puts the comment at the end of the line above it. One written `///` stays: on its own
/// line it would be a doc, as would one that comes between a doc and what that is for.
fn raise_comment(page: &mut Page, line: Line) -> bool {
    let last = line.end - 1;
    let is_under_doc = line.start > 0 && page.pieces[line.start - 1].is_doc();
    if last == line.start || page.pieces[last].is_doc() || is_under_doc {
        return false;
    }
    page.pieces[last].lines = page.pieces[line.start].lines.max(1);
    page.pieces[line.start].lines = 1;
    page.move_back(last, line.start);
    true
}

/// A bracket pair that could be opened.
struct Group {
    open: usize,
    /// How wide it is now.
    width: usize,
    /// Whether what is before it and what is after it then fit.
    fits: bool,
}

/// A line that is too long.
struct Long<'a> {
    page: &'a Page,
    line: Line,
    depths: Vec<i32>,
}

impl<'a> Long<'a> {
    fn new(page: &'a Page, line: Line) -> Self {
        let depths = page.depths(line.start, line.end);
        Self { page, line, depths }
    }

    fn is(&self, at: usize, kind: TokenKind) -> bool {
        at < self.line.end && self.page.pieces[at].is(kind)
    }

    fn depth(&self, at: usize) -> i32 {
        self.depths[at - self.line.start]
    }

    /// Where the words `kinds` join the parts of the line itself, not those of
    /// something in brackets.
    fn joints(&self, kinds: &[TokenKind]) -> Vec<usize> {
        (self.line.start + 1..self.line.end)
            .filter(|at| self.depth(*at) <= 0 && kinds.iter().any(|kind| self.is(*at, *kind)))
            .collect()
    }

    /// The breaks of a condition: a value's ways each on a line, or a head's `and`s and
    /// `or`s.
    fn at_condition(&self) -> Option<Vec<usize>> {
        let first = self.line.start;
        let leads = self.is(first, TokenKind::KwIf) || self.is(first, TokenKind::KwLoop);
        let thens = self.joints(&[TokenKind::KwThen]);
        let value = self.joints(&[TokenKind::KwIf]).first().copied();
        let value = value.filter(|at| gives_value(self.page, at - 1));
        if let Some(then) = thens.first() {
            let mut elses = self.joints(&[TokenKind::KwElse]);
            elses.retain(|at| at + 1 < self.line.end && !self.is(at + 1, TokenKind::LBrace));
            if !elses.is_empty() {
                elses.extend(value);
                return Some(elses);
            }
            return Some(vec![value.unwrap_or(*then)]);
        }
        let choices = self.joints(&[TokenKind::KwAnd, TokenKind::KwOr]);
        (leads && !choices.is_empty()).then_some(choices)
    }

    /// The value after a function's or a constant's `=>`, when it fits on the next line.
    fn after_arrow(&self) -> Option<usize> {
        let Line { start, end, indent } = self.line;
        let arrow =
            (start..end).find(|at| self.is(*at, TokenKind::FatArrow) && self.depth(*at) == 0)?;
        let is_worth_it = arrow > start + 3 && arrow + 1 < end;
        let is_literal = self
            .page
            .pieces
            .get(arrow + 1)
            .is_some_and(|next| next.role.is_some());
        let head = self.page.width(start, arrow + 1, indent);
        let fits = is_worth_it
            && !is_literal
            && matches!(self.page.pieces[start].kind, Kind::Token(_))
            && head <= LINE_LIMIT
            && self.page.width(arrow + 1, end, indent + INDENT) <= LINE_LIMIT;
        fits.then_some(arrow + 1)
    }

    /// Where the value of `name: Type = value` or `place = value` starts.
    fn value(&self) -> Option<usize> {
        let mut places = self.line.start..self.line.end - 1;
        let equals = places.find(|at| self.is(*at, TokenKind::Eq) && self.depth(*at) == 0)?;
        Some(equals + 1)
    }

    /// Whether the value at `at` fits on a line of its own.
    fn value_fits(&self, at: usize) -> bool {
        let Line { end, indent, .. } = self.line;
        self.page.pieces[at].role.is_none()
            && !self.page.pieces[end - 1].opens_body()
            && self.page.width(at, end, indent + INDENT) <= LINE_LIMIT
    }

    /// The `else` of a call that can fail, whose block follows.
    fn guard(&self) -> Option<usize> {
        let Line { start, end, indent } = self.line;
        let elses = self.joints(&[TokenKind::KwElse]);
        let at = elses
            .into_iter()
            .find(|at| !self.is(at - 1, TokenKind::RBrace))?;
        let fits = self.page.width(start, at, indent) <= LINE_LIMIT;
        (self.page.pieces[end - 1].opens_body() && fits).then_some(at)
    }

    /// The bracket pairs in `start..end` that close there, the outermost only.
    fn groups(&self, start: usize, end: usize) -> Vec<(usize, usize)> {
        let mut found = Vec::new();
        let mut at = start;
        while at < end {
            let piece = &self.page.pieces[at];
            if piece.role.is_some() && piece.close < end {
                if piece.close > at + 1 {
                    found.push((at, piece.close));
                }
                at = piece.close;
            }
            at += 1;
        }
        found
    }

    /// Goes into `f(X { … })`: when a call's only argument ends in a bracket, that one
    /// opens.
    fn innermost(&self, mut open: usize, mut close: usize) -> (usize, usize) {
        while !self.page.has_parts(open + 1, close) {
            let inner = self.groups(open + 1, close).last().copied();
            let ends = |inner: &(usize, usize)| {
                inner.1 + 1 == close && !self.is(inner.0, TokenKind::LBracket)
            };
            let Some(inner) = inner.filter(ends) else {
                break;
            };
            (open, close) = inner;
        }
        (open, close)
    }

    /// The bracket pair that is best opened: one that makes the rest fit, a call's, the
    /// last, the widest.
    fn best_group(&self) -> Option<Group> {
        let Line { start, end, indent } = self.line;
        let mut best: Option<((bool, bool, bool, usize), Group)> = None;
        for (open, close) in self.groups(start, end) {
            if self.is(open, TokenKind::LBracket) {
                continue;
            }
            let (open, close) = self.innermost(open, close);
            let before = open.checked_sub(1).filter(|at| *at >= start);
            let is_signature = before.is_some_and(|at| self.is(at, TokenKind::KwFunction));
            if is_short(self.page, open + 1, close) && !is_signature {
                continue;
            }

            let is_literal = self.page.pieces[open].role == Some(Role::Literal);
            let is_whole = !self.page.has_parts(open + 1, close);
            if is_whole && !is_literal && self.value().is_some_and(|at| self.value_fits(at)) {
                continue;
            }

            let fits = self.page.width(start, open + 1, indent) <= LINE_LIMIT
                && self.page.width(close, end, indent) <= LINE_LIMIT;
            let is_call = before.is_some_and(|at| is_literal || self.names_call(at));
            let is_last = close + 1 == end
                || self.is(close + 1, TokenKind::KwElse)
                || self.is(close + 1, TokenKind::LBrace)
                || self.is(close + 1, TokenKind::RParen);
            let width = self.page.width(open, close + 1, 0);
            let rank = (fits, is_call, is_last, width);
            if best.as_ref().is_none_or(|(highest, _)| rank > *highest) {
                best = Some((rank, Group { open, width, fits }));
            }
        }
        best.map(|(_, group)| group)
    }

    /// Whether the piece at `at`, before a `(`, is what it calls.
    fn names_call(&self, at: usize) -> bool {
        match self.page.pieces[at].kind {
            Kind::Token(kind) => {
                kind == TokenKind::Ident
                    || kind == TokenKind::RBracket
                    || lilac_lex::keyword(&self.page.pieces[at].text).is_some()
            }
            _ => false,
        }
    }

    /// The operator to break at: the loosest there are, near the middle.
    fn at_operator(&self) -> Option<usize> {
        let Line { start, end, indent } = self.line;
        let level_of = |at: usize| match self.page.pieces[at].kind {
            Kind::Token(kind) if self.depth(at) == 0 => {
                operator_level(kind).filter(|_| self.page.pieces[at - 1].ends_value())
            }
            _ => None,
        };
        let loosest = (start + 2..end).filter_map(level_of).min()?;
        #[expect(clippy::cast_precision_loss, reason = "a line's width is small")]
        let far = |at: &usize| {
            let width = self.page.width(start, *at, indent) as f64;
            (width - LINE_LIMIT as f64 * OPERATOR_PLACE).abs()
        };
        let places = (start + 2..end).filter(|at| level_of(*at) == Some(loosest));
        places.min_by(|a, b| far(a).total_cmp(&far(b)))
    }
}
