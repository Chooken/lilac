//! Parser: `Vec<Token>` -> untyped [`Program`] with error recovery.
//!
//! Recursive descent over [`Lexer`] output. On an item-level failure the parser
//! emits one `E001` diagnostic, skips to the next item boundary, and keeps
//! going, so a single broken declaration never hides the rest of the file.
//! Every fallible node carries a [`Span`]; `-x` desugars to `@negate(x)` per
//! `SPEC.md` §8 at parse time.

#![forbid(unsafe_code)]

mod braces;
mod expr;
mod items;
mod nodes;
mod stmt;
mod types;

use std::cell::RefCell;

pub use nodes::Loose;

use lilac_ast::{Expr, Item, ItemKind, NodeKind, ParsedNode, Program, Type};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_lex::{Token, TokenKind};
use lilac_span::{FileId, Span};

use crate::braces::Braces;
use crate::nodes::Mistake;
use crate::stmt::starts_stmt;
use crate::types::error_type;

/// How deeply expressions, statements and types may nest; past it is `E001`.
///
/// Every pass recurses over the tree, so this bounds the stack a compile
/// needs (`lilac_driver::COMPILE_STACK_BYTES`). Each link of a chain built
/// left to right nests one level too: an operator of `a + b + c`, an `as`, a
/// `.b` or call of `a.b().c`, and a prefix `-` or `ref`.
pub const MAX_NESTING: usize = 256;

/// Recursive-descent parser over an owned token buffer.
#[allow(clippy::struct_excessive_bools)] // Each is about something else.
pub struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    file: FileId,
    eof: Token,
    had_errors: bool,
    /// Count of recovered construct failures. Blocks snapshot it to tell whether
    /// anything inside them recovered, so an unterminated-block diagnostic is
    /// not emitted on top of an already-reported failure.
    recoveries: usize,
    /// How many there were when the declaration began that is being read.
    item_recoveries: usize,
    /// The braces that are missing; none when as many open as close.
    braces: Option<Braces>,
    /// How many of those before a token were taken: its number, then that.
    taken: (usize, usize),
    /// The tokens before this one were looked at for braces that open or close nothing.
    looked_at: usize,
    /// Whether a group is only looked at ([`Parser::try_group`]).
    is_trying: bool,
    /// Whether an `if` or a `match` waits for the next `{`.
    in_head: bool,
    /// Whether what stands before the body of the declaration being read has a mistake: its nodes are
    /// right, but nobody may go by its types.
    header_is_wrong: bool,
    /// Whether `Ident { ... }` parses as a structure literal (Rust-style
    /// brace restriction: `if`/`loop` heads and `match` scrutinees parse
    /// with this off, so a trailing `{` opens a block; parentheses and
    /// other complete subexpressions reset it on).
    allow_struct_lit: bool,
    /// How deep the node being parsed nests (see [`MAX_NESTING`]).
    depth: usize,
    /// Whether this item already reported passing [`MAX_NESTING`]; one
    /// `E001` covers every place it nests too deeply.
    too_deep_reported: bool,
    /// The header (`name: kind`) of the item that just failed after
    /// reading it: the name, and whether it declared a function. The
    /// recovered [`ItemKind::Error`] keeps both.
    failed_header: Option<(String, bool)>,
    /// The closures read in the function being parsed
    /// ([`lilac_ast::FuncDecl::closures`]).
    closures: Vec<lilac_ast::Closure>,
    /// [`Program::old_words`], some perhaps twice: a type may be read again.
    old_words: Vec<Span>,
    /// [`Program::nodes`], when somebody wants them ([`Parser::with_nodes`]).
    nodes: Option<Vec<ParsedNode>>,
    /// What was reported, when somebody wants the nodes.
    mistakes: RefCell<Vec<Mistake>>,
}

/// A chain being built left to right in a loop (`a + b + c`, `a.b().c`,
/// `- -x`): each link nests the tree one level deeper ([`Parser::link`]).
struct Chain {
    /// The depth before the chain, restored after it.
    base: usize,
    /// Whether the chain passed [`MAX_NESTING`] and is now one `Expr::Error`.
    collapsed: bool,
}

impl Parser {
    /// Creates a parser; `file` must be the id the tokens were lexed with.
    #[must_use]
    pub fn new(mut tokens: Vec<Token>, file: FileId) -> Self {
        let braces = braces::find(&mut tokens);
        Self {
            tokens,
            pos: 0,
            file,
            eof: Token::new(
                TokenKind::Eof,
                "",
                u32::MAX as usize,
                u32::MAX as usize,
                file,
            ),
            had_errors: false,
            recoveries: 0,
            item_recoveries: 0,
            braces,
            taken: (0, 0),
            looked_at: 0,
            is_trying: false,
            in_head: false,
            header_is_wrong: false,
            allow_struct_lit: true,
            depth: 0,
            too_deep_reported: false,
            failed_header: None,
            closures: Vec::new(),
            old_words: Vec::new(),
            nodes: None,
            mistakes: RefCell::default(),
        }
    }

    /// Records a recovered construct failure (statement, expression, or type);
    /// sets the failure signal and bumps the recovery counter.
    fn recover(&mut self) {
        self.had_errors = true;
        self.recoveries = self.recoveries.saturating_add(1);
    }

    /// Whether any construct failed to parse (the "a construct failed" signal).
    /// Distinct from [`lilac_error::Diags::has_errors`]: a lex error may parse
    /// cleanly and must not flip this flag.
    #[must_use]
    pub fn had_errors(&self) -> bool {
        self.had_errors
    }

    /// Parses a whole file, recovering past broken items: a failed item becomes an [`ItemKind::Error`] and [`Parser::had_errors`]
    /// records that a construct failed.
    pub fn parse_program(&mut self, diags: &mut lilac_error::Diags) -> Program {
        let mut items = Vec::new();
        self.pass_strays();
        while self.peek().kind != TokenKind::Eof {
            // Of a block that was given up.
            let is_text = matches!(self.peek().kind, TokenKind::FStrMid | TokenKind::FStrEnd);
            if self.missing_brace().is_some() || (is_text && self.had_errors) {
                self.step();
                continue;
            }
            self.item_recoveries = self.recoveries;
            self.too_deep_reported = false;
            items.push(self.parse_item_or_skip(diags, false));
            self.report_strays(diags);
        }
        self.item_recoveries = self.recoveries;
        self.pos = self.pos.max(self.tokens.len().saturating_sub(1));
        self.report_strays(diags);
        if self.braces.is_some() && !self.had_errors {
            let span = self.prev_span();
            self.err(diags, span, "a brace is missing");
            self.recover();
        }
        let span = items
            .first()
            .zip(items.last())
            .map_or_else(Span::dummy, |(first, last)| {
                join_spans(first.span, last.span)
            });
        let mut old_words = std::mem::take(&mut self.old_words);
        old_words.sort_by_key(|word| word.lo);
        old_words.dedup();
        Program {
            items,
            span,
            old_words,
            nodes: self.finish_nodes(),
        }
    }

    /// The next item, or what is there in its place, up to where one may start again.
    fn parse_item_or_skip(&mut self, diags: &mut lilac_error::Diags, in_object: bool) -> Item {
        let (before, place) = (self.pos, self.place());
        let kind = self.peek().kind;
        if !matches!(
            kind,
            TokenKind::KwPrivate | TokenKind::KwIf | TokenKind::KwMatch
        ) && !self.peek().starts_item()
            && !self.lacks_name()
            && self.pass_extra(diags, "declaration name", Token::starts_item)
        {
            return self.error_item(before);
        }
        let recoveries = self.recoveries;
        if let Ok(item) = self.parse_item(diags, in_object) {
            let next = self.peek();
            let is_behind = !next.newline_before
                && !matches!(
                    next.kind,
                    TokenKind::Comma | TokenKind::RBrace | TokenKind::Eof
                );
            if self.recoveries > recoveries && is_behind {
                // The rest of the line of a mistake.
                let first = self.pos;
                self.synchronize(diags, first);
                self.done(NodeKind::Error, first);
            }
            return item;
        }
        self.recover();
        self.synchronize(diags, before);
        if self.place() == place {
            self.step();
        }
        self.done(NodeKind::Error, before);
        self.error_item(before)
    }

    /// When all that is wrong is one token that nobody waits for, right before one that `starts` what is
    /// expected here (`what`), it is reported and passed over.
    fn pass_extra(
        &mut self,
        diags: &mut lilac_error::Diags,
        what: &str,
        starts: fn(&Token) -> bool,
    ) -> bool {
        let (token, next) = (self.peek(), self.peek_at(1));
        let is_awaited = matches!(
            token.kind,
            TokenKind::LBrace
                | TokenKind::RBrace
                | TokenKind::Eof
                | TokenKind::KwElse
                | TokenKind::KwThen
                | TokenKind::Comma
                | TokenKind::FStrMid
                | TokenKind::FStrEnd
        );
        // What begins a line is not of the one before it.
        let is_next_line = token.newline_before && starts_stmt(token.kind);
        if is_awaited
            || is_next_line
            || !starts(next)
            || next.newline_before
            || self.missing_brace().is_some()
        {
            return false;
        }
        self.expected(diags, token, what);
        self.recover();
        let first = self.pos;
        self.step();
        self.done(NodeKind::Error, first);
        true
    }

    /// An [`ItemKind::Error`] item spanning the tokens consumed for a failed
    /// item, from `start` through the current position.
    fn error_item(&mut self, start: usize) -> Item {
        let (name, function) = self.failed_header.take().unwrap_or_default();
        Item {
            doc: None,
            name,
            kind: ItemKind::Error { function },
            span: self.error_span(start),
        }
    }

    /// The span from token `start` through the last consumed token, used as an
    /// error node's span.
    fn error_span(&self, start: usize) -> Span {
        let first = self.tokens.get(start).map(|token| token.span);
        let last = self
            .pos
            .checked_sub(1)
            .and_then(|end| self.tokens.get(end))
            .map(|token| token.span);
        match (first, last) {
            (Some(first), Some(last)) => join_spans(first, last),
            _ => Span::dummy(),
        }
    }

    /// The empty-name poison [`Type`]: the sentinel for a type that failed to
    /// parse (a user type name is never empty). Records the failure.
    fn poison_type(&mut self, span: Span) -> Type {
        self.recover();
        error_type(span)
    }

    /// Enters one more level of nesting, or returns `false` when that would
    /// pass [`MAX_NESTING`], reporting `E001` at `span` (once per item).
    fn descend(&mut self, diags: &mut lilac_error::Diags, span: Span) -> bool {
        if self.depth >= MAX_NESTING {
            self.recover();
            if std::mem::replace(&mut self.too_deep_reported, true) {
                return false;
            }
            self.report(
                diags,
                Diagnostic::error(
                    codes::E001,
                    format!("nested too deeply; the limit is {MAX_NESTING} levels"),
                )
                .label(span, true, String::new())
                .help("move part of it into a variable or a function"),
            );
            return false;
        }
        self.depth += 1;
        true
    }

    /// Parses one more level of nesting with `parse`. Past [`MAX_NESTING`] it
    /// reports `E001`, skips the construct with `skip` and returns `poison`
    /// over the skipped tokens instead, so the tree stays shallow and the
    /// rest of the file still parses.
    fn nested<T>(
        &mut self,
        diags: &mut lilac_error::Diags,
        skip: fn(&mut Self),
        poison: fn(Span) -> T,
        parse: impl FnOnce(&mut Self, &mut lilac_error::Diags) -> Result<T, ErrorGuaranteed>,
    ) -> Result<T, ErrorGuaranteed> {
        let start = self.pos;
        let span = self.peek().span;
        if !self.descend(diags, span) {
            skip(self);
            self.done(NodeKind::Error, start);
            let span = if self.pos == start {
                span
            } else {
                self.error_span(start)
            };
            return Ok(poison(span));
        }
        let result = parse(self, diags);
        self.depth -= 1;
        result
    }

    /// Runs `parse`, which builds a chain one [`Parser::link`] at a time, and
    /// restores the depth after it.
    fn chain<T>(
        &mut self,
        diags: &mut lilac_error::Diags,
        parse: impl FnOnce(&mut Self, &mut lilac_error::Diags, &mut Chain) -> T,
    ) -> T {
        let mut chain = Chain {
            base: self.depth,
            collapsed: false,
        };
        let result = parse(self, diags, &mut chain);
        self.depth = chain.base;
        result
    }

    /// Takes `expr`, the chain's newest link, one level deeper. Past
    /// [`MAX_NESTING`] the chain collapses into one `Expr::Error`, reported
    /// once at `at`, and later links fold into it without nesting.
    fn link(
        &mut self,
        diags: &mut lilac_error::Diags,
        chain: &mut Chain,
        at: Span,
        expr: Expr,
    ) -> Expr {
        if !chain.collapsed {
            if self.descend(diags, at) {
                return expr;
            }
            chain.collapsed = true;
            self.depth = chain.base;
        }
        Expr::Error { span: expr.span() }
    }

    /// Skips a bracketed group (`(…)`, `[…]` or `{…}`) whole, when the next
    /// token opens one.
    fn skip_group(&mut self) {
        let mut open = 0usize;
        loop {
            match self.peek().kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => open += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace if open > 0 => {
                    open -= 1;
                }
                TokenKind::Eof => break,
                _ if open > 0 => {}
                _ => break,
            }
            self.step();
            if open == 0 {
                break;
            }
        }
    }

    /// Skips an expression whole: up to a `,` or closing bracket at bracket
    /// depth zero, a later line, or a `{` that opens the block after an
    /// `if`, `loop` or `match` head.
    fn skip_expr(&mut self) {
        self.skip_to_end(!self.allow_struct_lit);
    }

    /// Skips a type whole, like [`Parser::skip_expr`]; a type never holds a
    /// `{`, so one always ends it.
    fn skip_type(&mut self) {
        self.skip_to_end(true);
    }

    /// Skips to a `,` or closing bracket at bracket depth zero, the first
    /// token of a later line, or (when `brace_ends`) a `{` at depth zero.
    fn skip_to_end(&mut self, brace_ends: bool) {
        let start = self.pos;
        let mut open = 0usize;
        loop {
            let token = self.peek();
            if open == 0 {
                let ends = match token.kind {
                    TokenKind::Eof
                    | TokenKind::Comma
                    | TokenKind::RParen
                    | TokenKind::RBracket
                    | TokenKind::RBrace => true,
                    TokenKind::LBrace => brace_ends,
                    _ => self.pos > start && token.newline_before,
                };
                if ends {
                    break;
                }
            }
            match token.kind {
                TokenKind::Eof => break,
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => open += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => open -= 1,
                _ => {}
            }
            self.step();
        }
    }

    /// Skips a statement whole: up to the first token of a later line at
    /// bracket depth zero (except an `else`, which continues it), or the
    /// enclosing block's `}`.
    fn skip_stmt(&mut self) {
        let start = self.pos;
        let mut open = 0usize;
        loop {
            let token = self.peek();
            if open == 0
                && self.pos > start
                && token.newline_before
                && token.kind != TokenKind::KwElse
            {
                break;
            }
            match token.kind {
                TokenKind::Eof => break,
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => open += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    if open == 0 {
                        break;
                    }
                    open -= 1;
                }
                _ => {}
            }
            self.step();
        }
    }

    fn peek(&self) -> &Token {
        if let Some(brace) = self.missing_brace() {
            return brace;
        }
        self.tokens.get(self.pos).unwrap_or(&self.eof)
    }

    fn peek_at(&self, ahead: usize) -> &Token {
        if self.braces.is_some() {
            let behind = self.tokens.get(self.pos..).unwrap_or_default().iter();
            let mut behind = behind.filter(|token| token.kind != TokenKind::StrayBrace);
            return behind.nth(ahead).unwrap_or(&self.eof);
        }
        self.tokens.get(self.pos + ahead).unwrap_or(&self.eof)
    }

    fn bump(&mut self) -> Token {
        let token = self.peek().clone();
        if self.missing_brace().is_some() || self.pos < self.tokens.len() {
            self.step();
        }
        token
    }

    fn err(&self, diags: &mut lilac_error::Diags, span: Span, msg: &str) -> ErrorGuaranteed {
        let problem = Diagnostic::error(codes::E001, msg).label(span, true, String::new());
        self.report(diags, problem)
    }

    /// Reports `problem`, and notes for the nodes where it is.
    fn report(&self, diags: &mut lilac_error::Diags, problem: Diagnostic) -> ErrorGuaranteed {
        let count = diags.diagnostics().len();
        let reported = diags.emit(problem);
        // One that is there already isn't reported again.
        if let Some(problem) = diags.diagnostics().get(count) {
            self.note_mistake(problem);
        }
        reported
    }

    /// Runs `f` with structure literals allowed or disallowed, restoring the
    /// previous setting after (mirrors rustc's `with_res` for restrictions).
    fn with_struct_lit<T>(&mut self, allowed: bool, f: impl FnOnce(&mut Self) -> T) -> T {
        let previous = std::mem::replace(&mut self.allow_struct_lit, allowed);
        let result = f(self);
        self.allow_struct_lit = previous;
        result
    }

    fn expect(
        &mut self,
        diags: &mut lilac_error::Diags,
        kind: TokenKind,
        what: &str,
    ) -> Result<Token, ErrorGuaranteed> {
        if self.peek().kind == kind {
            if self.missing_brace().is_some() && self.recoveries == self.item_recoveries {
                let behind = self.tokens.get(self.pos).unwrap_or(&self.eof);
                self.expected(diags, behind, what);
                self.recover();
            }
            Ok(self.bump())
        } else {
            Err(self.expected(diags, self.peek(), what))
        }
    }

    /// An `open` delimiter the file ends inside: reported at `open`, with the
    /// end of file as a secondary label.
    fn unclosed(
        &self,
        diags: &mut lilac_error::Diags,
        open: &Token,
        what: &str,
        eof: &Token,
    ) -> ErrorGuaranteed {
        let close = if open.kind == TokenKind::LParen {
            ")"
        } else {
            "}"
        };
        self.report(
            diags,
            Diagnostic::error(
                codes::E001,
                format!("unterminated {what}; add a closing `{close}`"),
            )
            .label(
                open.span,
                true,
                format!("this `{}` is never closed", open.text),
            )
            .label(
                eof.span,
                false,
                if eof.kind == TokenKind::Eof {
                    "the file ends here"
                } else {
                    "it should end before this"
                },
            ),
        )
    }

    /// Whether a name follows the `.` on its line (a tag's, a member's or
    /// a path segment's), so a `.` ending a line does not take the next
    /// line's first name.
    fn name_follows(&self) -> bool {
        let next = self.peek();
        next.kind == TokenKind::Ident && !next.newline_before
    }

    /// A `.` at `dot` with no name after it (mid-edit): "expected {what},
    /// found {token}", at the `.`, so the error lies inside what holds the
    /// name. The caller goes on with an empty name.
    fn nameless(&mut self, diags: &mut lilac_error::Diags, dot: Span, what: &str) {
        let msg = format!("expected {what}, found {}", self.peek().describe());
        self.err(diags, dot, &msg);
        self.recover();
    }

    /// "expected {what}, found {token}", at `found`.
    fn expected(
        &self,
        diags: &mut lilac_error::Diags,
        found: &Token,
        what: &str,
    ) -> ErrorGuaranteed {
        let msg = format!("expected {what}, found {}", found.describe());
        self.err(diags, found.span, &msg)
    }

    /// Skips the rest of an item that can't be read, which began at `before`: up to the first line that may
    /// start another one, or the `}` around it. A body is read all the same, so what is in it is in the tree.
    fn synchronize(&mut self, diags: &mut lilac_error::Diags, before: usize) {
        self.back_to_line(before, self.line_indent(before), Token::starts_item);
        loop {
            let token = self.peek();
            match token.kind {
                TokenKind::Eof | TokenKind::RBrace => break,
                TokenKind::LBrace => self.skip_body(diags, before),
                kind if self.pos > before
                    && token.newline_before
                    && (token.starts_item()
                        || matches!(
                            kind,
                            TokenKind::KwPrivate | TokenKind::KwIf | TokenKind::KwMatch
                        )) =>
                {
                    break;
                }
                _ => self.step(),
            }
        }
    }

    /// Reads the `{ … }` of an item that began at `before` and can't be read.
    fn skip_body(&mut self, diags: &mut lilac_error::Diags, before: usize) {
        let head = &self.tokens[before..self.pos.max(before)];
        let has = |kind: TokenKind| head.iter().any(|token| token.kind == kind);
        let place = self.place();
        // What it is part of has its error, so what comes of it here is of no use.
        if has(TokenKind::KwStructure) {
            let _ = self.parse_object_members(diags);
        } else if has(TokenKind::KwEither) {
            let _ = self.parse_enum_body(diags);
        } else if has(TokenKind::KwFunction) {
            let _ = self.with_closures(|p| p.parse_block(diags));
        }
        let reads: [Reading; 2] = [
            |p, diags| {
                let _ = p.parse_object_members(diags);
            },
            |p, diags| {
                let _ = p.parse_enum_body(diags);
            },
        ];
        if self.place() == place && !self.try_group(&reads) {
            self.keep_group();
        }
    }

    /// Skips the rest of a statement that can't be read, which began at `before`: up to the first line
    /// behind it that may start another one, or the `}` around it.
    fn synchronize_stmt(&mut self, before: usize) {
        let indent = self.line_indent(before);
        self.back_to_line(before, indent, |token| starts_stmt(token.kind));
        // Lines further in, inside of a `(…)`, are of it.
        let mut depth = 0usize;
        loop {
            let token = self.peek();
            match token.kind {
                TokenKind::Eof | TokenKind::RBrace => break,
                TokenKind::LBrace => {
                    self.keep_group();
                    continue;
                }
                TokenKind::KwElse if self.pos > before && depth == 0 && self.is_block_else() => {
                    break
                }
                kind if self.pos > before
                    && token.newline_before
                    && starts_stmt(kind)
                    && (depth == 0 || token.indent <= indent) =>
                {
                    break;
                }
                TokenKind::LParen | TokenKind::LBracket => depth += 1,
                TokenKind::RParen | TokenKind::RBracket => depth = depth.saturating_sub(1),
                _ => {}
            }
            self.step();
        }
    }

    /// Whether the `else` here is one of a statement, not of a value.
    pub(crate) fn is_block_else(&self) -> bool {
        matches!(
            self.peek_at(1).kind,
            TokenKind::LBrace | TokenKind::KwIf | TokenKind::KwFail | TokenKind::Arrow
        )
    }

    /// Goes back to the first line behind `before` that is no further in than `indent` and begins with what
    /// `starts` says: a mistake before it only showed itself there.
    fn back_to_line(&mut self, before: usize, indent: u8, starts: fn(&Token) -> bool) {
        let end = self.pos.min(self.tokens.len().saturating_sub(1));
        let line = (before + 1..end).find(|at| {
            let token = &self.tokens[*at];
            token.newline_before && token.indent <= indent
        });
        let Some(line) = line.filter(|at| starts(&self.tokens[*at])) else {
            return;
        };
        if self
            .braces
            .as_ref()
            .is_some_and(|braces| braces.contains_key(&line))
        {
            return;
        }
        self.pos = line;
        let begin = self.tokens[line].span.lo;
        self.closures.retain(|closure| closure.span.lo < begin);
        self.old_words.retain(|word| word.lo < begin);
        self.keep_nodes_before(line);
    }

    /// Skips a `{ … }` whose place says nothing any more. When all of it reads as statements or as
    /// arms, it is kept as that in the tree.
    fn keep_group(&mut self) {
        let reads: [Reading; 2] = [
            |p, diags| {
                let _ = p.parse_block(diags);
            },
            |p, diags| {
                let _ = p.parse_arms(diags);
            },
        ];
        if !self.try_group(&reads) {
            self.skip_group();
        }
    }

    /// Reads a `{ … }` the first way of `reads` that finds no mistake in it, and whether there was one.
    fn try_group(&mut self, reads: &[Reading]) -> bool {
        if self.is_trying {
            return false;
        }
        let nodes = self.nodes.as_ref().map_or(0, Vec::len);
        let mistakes = self.mistakes.get_mut().len();
        let (closures, old_words) = (self.closures.len(), self.old_words.len());
        let state = (self.pos, self.taken, self.recoveries, self.had_errors);
        let (depth, reported) = (self.depth, self.too_deep_reported);
        let header_is_wrong = self.header_is_wrong;
        self.is_trying = true;
        for read in reads {
            let mut diags = lilac_error::Diags::new();
            read(self, &mut diags);
            self.closures.truncate(closures);
            self.depth = depth;
            self.too_deep_reported = reported;
            self.header_is_wrong = header_is_wrong;
            if diags.diagnostics().is_empty() {
                self.is_trying = false;
                return true;
            }
            (self.pos, self.taken, self.recoveries, self.had_errors) = state;
            self.old_words.truncate(old_words);
            self.mistakes.get_mut().truncate(mistakes);
            self.keep_nodes(nodes);
        }
        self.is_trying = false;
        false
    }

    /// How far in the line of the token at `at` begins.
    fn line_indent(&self, at: usize) -> u8 {
        let behind = self.tokens.iter().take(at + 1).rev();
        let mut first = behind.filter(|token| token.newline_before);
        first.next().map_or(0, |token| token.indent)
    }

    /// Whether the next token is on a line no further in than `indent`, so behind what began on such a line.
    fn is_past(&self, indent: u8) -> bool {
        let token = self.peek();
        token.newline_before && token.indent <= indent
    }

    /// Skips to the next `,` or `)` of a call that began on a line `indent` far in (leaving it), or to
    /// the line where it must have ended.
    fn synchronize_args(&mut self, indent: u8) {
        let mut depth = 0usize;
        loop {
            if self.is_past(indent) && self.peek().kind != TokenKind::RParen {
                break;
            }
            match self.peek().kind {
                TokenKind::Eof | TokenKind::KwElse | TokenKind::KwThen => break,
                TokenKind::LBrace if self.in_head => break,
                TokenKind::LBrace => self.keep_group(),
                TokenKind::LParen | TokenKind::LBracket => {
                    depth += 1;
                    self.step();
                }
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    if depth == 0 || self.peek().kind == TokenKind::RBrace {
                        break;
                    }
                    depth -= 1;
                    self.step();
                }
                TokenKind::Comma if depth == 0 => break,
                // The `)` before it is missing, when there is none behind it.
                TokenKind::Eq
                | TokenKind::PlusEq
                | TokenKind::MinusEq
                | TokenKind::StarEq
                | TokenKind::SlashEq
                | TokenKind::PercentEq
                    if depth == 0 && !self.closes_on_line() =>
                {
                    break;
                }
                _ => self.step(),
            }
        }
    }

    /// Whether a `)` on this line closes what was opened before here.
    fn closes_on_line(&self) -> bool {
        let mut depth = 0usize;
        for ahead in 0.. {
            let token = self.peek_at(ahead);
            if token.kind == TokenKind::Eof || (ahead > 0 && token.newline_before) {
                break;
            }
            match token.kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen if depth == 0 => return true,
                TokenKind::RParen => depth -= 1,
                _ => {}
            }
        }
        false
    }

    /// Skips the rest of the line that began at `before`, up to a token of one of `kinds`, a brace or the
    /// next line, and notes what was skipped as an error.
    fn skip_on_line(&mut self, before: usize, kinds: &[TokenKind]) {
        let first = self.pos;
        loop {
            let token = self.peek();
            let ends = matches!(
                token.kind,
                TokenKind::Eof | TokenKind::LBrace | TokenKind::RBrace
            );
            if ends || kinds.contains(&token.kind) || (self.pos > before && token.newline_before) {
                break;
            }
            self.step();
        }
        self.done(NodeKind::Error, first);
    }

    fn prev_span(&self) -> Span {
        self.tokens
            .get(self.pos.saturating_sub(1))
            .map_or_else(Span::dummy, |token| token.span)
    }
}

impl Default for Parser {
    fn default() -> Self {
        Self::new(Vec::new(), FileId(u32::MAX))
    }
}

/// Joins two spans from the same file into their hull.
fn join_spans(first: Span, last: Span) -> Span {
    if first.is_dummy() {
        return last;
    }
    if last.is_dummy() {
        return first;
    }
    Span {
        lo: first.lo.min(last.lo),
        hi: first.hi.max(last.hi),
        file: first.file,
    }
}

/// `list` with no room to spare. The first thing put into a list makes room for four, and most lists of a
/// tree have one or two.
fn fitted<T>(mut list: Vec<T>) -> Vec<T> {
    list.shrink_to_fit();
    list
}

#[cfg(test)]
mod tests;

/// A way to read a `{ … }` ([`Parser::try_group`]).
type Reading = fn(&mut Parser, &mut lilac_error::Diags);
