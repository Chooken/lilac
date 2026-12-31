//! Which braces are missing, when a file has more of one kind than of the other.
//!
//! A program that parses has as many `{` as `}`, so this never looks at one. In any other, how far in
//! the lines begin says where a block ends that nobody closed, and where one begins that nobody
//! opened. The parser then meets a brace there as if it had been written ([`Parser::peek`]), so a
//! missing one costs no more than the block it belongs to.
//!
//! Swift closes a block by the indentation of a `}` too, once its `{` is missing, and
//! bridge parsing (Nilsson-Nyman, Ekman, Hedin 2008) finds scopes by their layout before it parses.

use lilac_error::{codes, Diagnostic, Diags};
use lilac_lex::{Token, TokenKind};
use lilac_span::hash::HashMap;
use lilac_span::Span;

use crate::stmt::starts_stmt;
use crate::Parser;

/// The braces that are missing just before a token.
pub(crate) struct Missing {
    /// How many blocks end here.
    closes: usize,
    /// Whether one begins here, after those.
    opens: bool,
    close: Token,
    open: Token,
}

/// See the module: what is missing before each token, by its number.
pub(crate) type Braces = HashMap<usize, Missing>;

/// A `{` whose `}` wasn't there yet.
struct Open {
    at: usize,
    /// What is further out than this isn't in the statement that it belongs to.
    base: u8,
    /// How far in its lines begin. `None` when that says nothing.
    inside: Option<u8>,
}

/// The braces that `tokens` lacks, or `None` when it has as many of both. A `}` too many becomes a
/// [`TokenKind::StrayBrace`].
pub(crate) fn find(tokens: &mut [Token]) -> Option<Braces> {
    let mut depth = 0i64;
    for token in tokens.iter() {
        match token.kind {
            TokenKind::LBrace => depth += 1,
            TokenKind::RBrace => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            break;
        }
    }
    if depth == 0 {
        return None;
    }

    let mut found = Finder::default();
    for at in 0..tokens.len() {
        found.token(tokens, at);
    }
    let end = tokens.iter().position(|token| token.kind == TokenKind::Eof);
    let end = end.unwrap_or(tokens.len());
    while let Some(open) = found.open.pop() {
        found.never_closed(tokens, &open, end);
    }

    found.strays.sort_unstable();
    for at in found.strays {
        tokens[at].kind = TokenKind::StrayBrace;
        // What it stands before begins the line instead.
        let (begins_line, indent) = (tokens[at].newline_before, tokens[at].indent);
        if let Some(next) = tokens.get_mut(at + 1) {
            if begins_line && !next.newline_before {
                next.newline_before = true;
                next.indent = indent;
            }
        }
    }
    // The parser never stands at a brace that it passes over.
    let next = |mut at: usize| {
        while tokens
            .get(at)
            .is_some_and(|token| token.kind == TokenKind::StrayBrace)
        {
            at += 1;
        }
        at
    };
    let mut braces = Braces::default();
    let brace = |at: usize| {
        let before = at
            .checked_sub(1)
            .map_or(0, |before| tokens[before].span.hi.0);
        let file = tokens[0].span.file;
        let token = |kind, text: &str| Token {
            newline_before: true,
            span: Span::new(before, before, file),
            ..Token::new(kind, text, 0, 0, file)
        };
        Missing {
            closes: 0,
            opens: false,
            close: token(TokenKind::RBrace, "}"),
            open: token(TokenKind::LBrace, "{"),
        }
    };
    for at in found.closes.into_iter().map(next) {
        braces.entry(at).or_insert_with(|| brace(at)).closes += 1;
    }
    for at in found.opens.into_iter().map(next) {
        braces.entry(at).or_insert_with(|| brace(at)).opens = true;
    }
    Some(braces)
}

#[derive(Default)]
struct Finder {
    open: Vec<Open>,
    /// The first token of each line, and how far in it is.
    lines: Vec<(usize, u8)>,
    /// A `}` that was already looked at.
    closed: usize,
    closes: Vec<usize>,
    opens: Vec<usize>,
    strays: Vec<usize>,
}

impl Finder {
    fn token(&mut self, tokens: &[Token], at: usize) {
        let token = &tokens[at];
        let begins_line = at == 0 || token.newline_before;
        if token.kind == TokenKind::Eof || (at > 0 && at == self.closed) {
            return;
        }
        if begins_line {
            self.lines.push((at, token.indent));
        }
        match token.kind {
            TokenKind::RBrace if begins_line => self.close(tokens, at, token.indent),
            // A block over several lines doesn't end in the middle of one.
            TokenKind::RBrace => loop {
                match self.open.pop() {
                    Some(open) if open.inside.is_none() => {
                        if !opens_nothing(tokens, open.at, true) {
                            break;
                        }
                        self.strays.push(open.at);
                    }
                    open => {
                        self.open.extend(open);
                        self.strays.push(at);
                        break;
                    }
                }
            },
            _ => {
                let is_shut = tokens
                    .get(at + 1)
                    .is_some_and(|next| next.kind == TokenKind::RBrace && !next.newline_before);
                if begins_line && !(token.kind == TokenKind::LBrace && is_shut) {
                    self.end_deeper(tokens, at, token.indent);
                }
                if token.kind == TokenKind::LBrace && begins_line && is_shut {
                    self.strays.push(at);
                    // What it stands before closes what is open here.
                    self.close(tokens, at + 1, token.indent);
                    self.closed = at + 1;
                } else if token.kind == TokenKind::LBrace {
                    let base = self.open.last();
                    let base = base.map_or(0, |open| open.inside.unwrap_or(open.base));
                    let inside = tokens.get(at + 1).filter(|next| {
                        next.newline_before
                            && next.indent > base
                            && !matches!(next.kind, TokenKind::RBrace | TokenKind::Eof)
                    });
                    self.open.push(Open {
                        at,
                        base,
                        inside: inside.map(|next| next.indent),
                    });
                }
            }
        }
    }

    /// The line at `at` is further out than what some blocks have in them.
    fn end_deeper(&mut self, tokens: &[Token], at: usize, indent: u8) {
        while let Some(open) = self.open.last() {
            if indent >= open.inside.unwrap_or(open.base) {
                break;
            }
            if let Some(open) = self.open.pop() {
                self.never_closed(tokens, &open, at);
            }
        }
    }

    /// A line begins with a `}`.
    fn close(&mut self, tokens: &[Token], at: usize, indent: u8) {
        while let Some(open) = self.open.last() {
            if open.inside.is_some_and(|inside| indent >= inside) {
                break;
            }
            let ends_it = indent >= open.base;
            let Some(open) = self.open.pop() else { break };
            if ends_it {
                return;
            }
            self.never_closed(tokens, &open, at);
        }

        // Nothing here ends so far in: what it closes began behind the last line that is no further in.
        let lines = self.lines.iter().rev().skip(1);
        let deeper = lines.take_while(|(_, line)| *line > indent);
        match deeper.last() {
            Some((begin, _)) => self.opens.push(*begin),
            None => self.strays.push(at),
        }
    }

    /// `open` ends before the line at `end`. When its own lines say nothing, it ends with what it is in on
    /// its line: a `(…)`, an f-string, or the line itself.
    fn never_closed(&mut self, tokens: &[Token], open: &Open, end: usize) {
        if open.inside.is_some() {
            self.closes.push(end);
            return;
        }
        let next = tokens.get(open.at + 1);
        // Arms are on lines of their own, and so is what a block has in it that begins a line.
        let is_on_line = next.is_some_and(|next| !next.newline_before);
        let is_dot = next.is_some_and(|next| next.kind == TokenKind::Dot);
        let is_alone = is_on_line && (tokens[open.at].newline_before || is_dot);
        if is_alone || opens_nothing(tokens, open.at, false) {
            self.strays.push(open.at);
            return;
        }
        let mut depth = 0usize;
        let behind = tokens[..end].iter().enumerate().skip(open.at + 1);
        let ends = behind.into_iter().find(|(_, token)| {
            match token.kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen
                | TokenKind::RBracket
                | TokenKind::RBrace
                | TokenKind::FStrMid
                | TokenKind::FStrEnd
                    if depth == 0 =>
                {
                    return true;
                }
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => depth -= 1,
                _ => {}
            }
            token.newline_before || token.unclosed
        });
        self.closes.push(ends.map_or(end, |(at, _)| at));
    }
}

/// Whether the `{` at `at`, which nobody closed, is one too many: nothing stands before or behind it
/// that a block or a literal has there.
fn opens_nothing(tokens: &[Token], at: usize, is_closed: bool) -> bool {
    let before = at.checked_sub(1).map(|before| tokens[before].kind);
    let can_follow = matches!(
        before,
        None | Some(
            TokenKind::Ident
                | TokenKind::Number
                | TokenKind::StringLit
                | TokenKind::CharLit
                | TokenKind::FStrStart
                | TokenKind::FStrMid
                | TokenKind::FStrEnd
                | TokenKind::RParen
                | TokenKind::RBracket
                | TokenKind::RBrace
                | TokenKind::FatArrow
                | TokenKind::KwElse
                | TokenKind::KwLoop
                | TokenKind::KwPrivate
                | TokenKind::KwNothing
                | TokenKind::KwStructure
                | TokenKind::KwEither
                | TokenKind::KwSelf
                | TokenKind::KwUnknown
                | TokenKind::KwIf
                | TokenKind::KwMatch
        )
    );
    let behind = tokens.get(at + 1);
    let can_begin = behind.is_none_or(|next| {
        next.newline_before
            || starts_stmt(next.kind)
            || matches!(next.kind, TokenKind::RBrace | TokenKind::Eof)
    });
    // An argument may be a block, but where nobody closed it, it is likelier that somebody opened one too many.
    let is_argument = matches!(
        before,
        Some(TokenKind::LParen | TokenKind::Comma | TokenKind::LBrace)
    );
    !(can_follow || (is_argument && is_closed)) || !can_begin
}

impl Parser {
    /// The brace that is missing before the next token, if there is one that wasn't taken yet.
    pub(crate) fn missing_brace(&self) -> Option<&Token> {
        let missing = self.braces.as_ref()?.get(&self.pos)?;
        let taken = self.taken_here();
        if taken < missing.closes {
            return Some(&missing.close);
        }
        (missing.opens && taken == missing.closes).then_some(&missing.open)
    }

    /// [`Parser::peek_at`] in a file with missing or extra braces: the first are there, the others not.
    pub(crate) fn peek_past_braces<'a>(
        &'a self,
        braces: &'a Braces,
        mut ahead: usize,
    ) -> &'a Token {
        let mut already = self.taken_here();
        for at in self.pos..=self.tokens.len() {
            if let Some(missing) = braces.get(&at) {
                let closes = missing.closes.saturating_sub(already);
                if ahead < closes {
                    return &missing.close;
                }
                ahead -= closes;
                if missing.opens && already <= missing.closes {
                    if ahead == 0 {
                        return &missing.open;
                    }
                    ahead -= 1;
                }
            }
            already = 0;
            match self.tokens.get(at) {
                Some(token) if token.kind == TokenKind::StrayBrace => {}
                Some(token) if ahead == 0 => return token,
                _ => ahead = ahead.saturating_sub(1),
            }
        }
        &self.eof
    }

    /// How many of the missing braces here were taken.
    pub(crate) fn taken_here(&self) -> usize {
        if self.taken.0 == self.pos {
            self.taken.1
        } else {
            0
        }
    }

    /// Goes past the next token, be it there or missing.
    pub(crate) fn step(&mut self) {
        if self.missing_brace().is_some() {
            self.taken = (self.pos, self.taken_here() + 1);
        } else {
            self.pos += 1;
            self.pass_strays();
        }
    }

    /// Where the parser is, to see whether it went on.
    pub(crate) fn place(&self) -> (usize, usize) {
        (self.pos, self.taken_here())
    }

    /// Takes the `}` of `open`, which stands before `what`. One that is missing is an error, but not when
    /// something in there was one: `recoveries` is how many there were at `open`.
    pub(crate) fn close(
        &mut self,
        diags: &mut Diags,
        open: &Token,
        recoveries: usize,
        what: &str,
    ) -> Token {
        let is_missing = self.missing_brace().is_some();
        if is_missing && self.recoveries == recoveries {
            let behind = self.tokens.get(self.pos).unwrap_or(&self.eof).clone();
            self.unclosed(diags, open, what, &behind);
            self.recover();
        }
        self.bump()
    }

    /// Says which braces were passed over because they open or close nothing. Each is an error, but not in a
    /// declaration with another one, which is mostly why.
    pub(crate) fn report_strays(&mut self, diags: &mut Diags) {
        let end = self.pos.min(self.tokens.len());
        let begin = std::mem::replace(&mut self.looked_at, end).min(end);
        if self.braces.is_none() {
            return;
        }
        for at in begin..end {
            let token = &self.tokens[at];
            if token.kind != TokenKind::StrayBrace || self.recoveries != self.item_recoveries {
                continue;
            }
            let message = if token.text == "{" {
                "this `{` is never closed"
            } else {
                "this `}` closes nothing"
            };
            let label = (token.span, true, String::new());
            self.report(
                diags,
                Diagnostic::error(codes::E001, message).label(label.0, label.1, label.2),
            );
            self.recover();
        }
    }

    /// Passes over braces that open or close nothing.
    pub(crate) fn pass_strays(&mut self) {
        let is_stray = |token: &Token| token.kind == TokenKind::StrayBrace;
        while self.braces.is_some() && self.tokens.get(self.pos).is_some_and(is_stray) {
            self.pos += 1;
        }
    }
}
