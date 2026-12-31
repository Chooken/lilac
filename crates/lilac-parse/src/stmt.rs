//! Blocks and statements.

use lilac_ast::{
    BinOp, Block, Expr, LetBinding, MatchArm, MatchArmBody, MatchPattern, NodeKind, Param, Part,
    PatternLiteral, Stmt, Type, TypeShape,
};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_lex::{Token, TokenKind};
use lilac_span::Span;

use crate::expr::{starts_expression, type_expr};
use crate::{fitted, join_spans, Parser};

impl Parser {
    pub(crate) fn parse_block(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Block, ErrorGuaranteed> {
        self.nested(
            diags,
            Self::skip_group,
            |span| Block {
                stmts: Vec::new(),
                span,
            },
            Self::parse_block_body,
        )
    }

    pub(crate) fn parse_block_body(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Block, ErrorGuaranteed> {
        let first = self.pos;
        let open = self.expect(diags, TokenKind::LBrace, "`{` to open block")?;
        let recoveries_at_entry = self.recoveries;
        let in_head = std::mem::replace(&mut self.in_head, false);
        let mut stmts = Vec::new();
        loop {
            if self.peek().kind == TokenKind::RBrace {
                break;
            }
            if self.peek().kind == TokenKind::Eof {
                // If anything inside this block recovered from a failure, the
                // error already covers the malformed tail (the failure may even
                // have consumed the closing `}`); do not cascade an
                // unterminated-block diagnostic on top of it. This covers a
                // recovered statement, a surviving statement with a poisoned
                // type, and a recovered `Expr::Error` alike.
                if self.recoveries > recoveries_at_entry {
                    break;
                }
                self.in_head = in_head;
                return Err(self.unclosed(diags, &open, "block", self.peek()));
            }
            stmts.push(self.parse_stmt_or_skip(diags));
        }
        self.in_head = in_head;
        if self.peek().kind == TokenKind::RBrace {
            self.close(diags, &open, recoveries_at_entry, "block");
        }
        self.done(NodeKind::Block, first);
        Ok(Block {
            stmts: fitted(stmts),
            span: join_spans(open.span, self.prev_span()),
        })
    }

    /// The next statement, or what is there in its place, up to where one may start again.
    fn parse_stmt_or_skip(&mut self, diags: &mut lilac_error::Diags) -> Stmt {
        let (before, place) = (self.pos, self.place());
        let (kind, span) = (self.peek().kind, self.peek().span);
        if matches!(kind, TokenKind::FStrMid | TokenKind::FStrEnd) && self.had_errors {
            // The rest of a text whose hole went wrong.
            self.step();
            self.done(NodeKind::Error, before);
            return Stmt::Error { span };
        }
        if kind == TokenKind::KwElse && self.missing_brace().is_none() {
            // Of an `if` that went wrong, or of none.
            if self.is_block_else() {
                if self.recoveries == self.item_recoveries {
                    self.expected(diags, self.peek(), "expression");
                }
                self.recover();
                self.step();
                self.done(NodeKind::Error, before);
                return Stmt::Error { span };
            }
        }
        let starts = |token: &Token| starts_stmt(token.kind);
        if kind == TokenKind::Comma && self.peek().newline_before && starts(self.peek_at(1)) {
            // Before a statement that is right.
            if self.recoveries == self.item_recoveries {
                self.expected(diags, self.peek(), "expression");
            }
            self.recover();
            self.step();
            self.done(NodeKind::Error, before);
            return Stmt::Error { span };
        }
        if !starts_stmt(kind) && self.pass_extra(diags, "expression", starts) {
            return Stmt::Error { span };
        }
        let recoveries = self.recoveries;
        if let Ok(stmt) = self.parse_stmt(diags) {
            let next = self.peek();
            let is_behind = !next.newline_before
                && !matches!(
                    next.kind,
                    TokenKind::RBrace | TokenKind::KwElse | TokenKind::Eof
                );
            if self.recoveries > recoveries && is_behind {
                // The rest of the line of a mistake.
                let first = self.pos;
                self.synchronize_stmt(first);
                self.done(NodeKind::Error, first);
            }
            return stmt;
        }
        self.recover();
        self.synchronize_stmt(before);
        if self.place() == place && !matches!(self.peek().kind, TokenKind::RBrace | TokenKind::Eof)
        {
            self.step();
        }
        self.done(NodeKind::Error, before);
        let span = if self.pos == before {
            self.peek().span
        } else {
            self.error_span(before)
        };
        Stmt::Error { span }
    }

    /// The condition of an `if`, or the value of a `match`, up to the `{` behind it. When it can't be read
    /// or isn't there, it is an error, and what is in the braces is read all the same.
    pub(crate) fn parse_head(&mut self, diags: &mut lilac_error::Diags, what: &str) -> Expr {
        let before = self.pos;
        let span = self.peek().span;
        let read = if starts_expression(self.peek().kind) {
            let outer = std::mem::replace(&mut self.in_head, true);
            let head = self.with_struct_lit(false, |p| p.parse_expr(diags));
            self.in_head = outer;
            head.ok()
        } else {
            self.expected(diags, self.peek(), what);
            None
        };
        if let Some(head) = read {
            return head;
        }
        self.recover();
        self.skip_on_line(before, &[]);
        Expr::Error {
            span: if self.pos == before {
                span
            } else {
                self.error_span(before)
            },
        }
    }

    pub(crate) fn parse_stmt(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Stmt, ErrorGuaranteed> {
        let first = self.pos;
        let stmt = self.nested(
            diags,
            Self::skip_stmt,
            |span| Stmt::Error { span },
            Self::parse_stmt_body,
        )?;
        self.stmt_done(&stmt, first);
        Ok(stmt)
    }

    pub(crate) fn parse_stmt_body(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Stmt, ErrorGuaranteed> {
        match self.peek().kind {
            TokenKind::KwReturn => {
                let keyword = self.bump();
                if !self.peek().newline_before && starts_expression(self.peek().kind) {
                    return Err(self.report(
                        diags,
                        Diagnostic::error(codes::E001, "`return` takes no value")
                            .label(self.peek().span, true, String::new())
                            .help(
                                "name the function's out and set it: \
                                 `double: function (n: Int) result: Int { result = n * 2 }`",
                            )
                            .help(
                                "or make the value the whole body: \
                                 `double: function (n: Int) Int => n * 2`",
                            ),
                    ));
                }
                Ok(Stmt::Return { span: keyword.span })
            }
            TokenKind::KwFail => {
                let keyword = self.bump();
                if !self.peek().newline_before && starts_expression(self.peek().kind) {
                    return Err(self.err(
                        diags,
                        self.peek().span,
                        "`fail` takes no arguments; assign the failure outs instead",
                    ));
                }
                Ok(Stmt::Fail { span: keyword.span })
            }
            TokenKind::KwBreak => {
                let keyword = self.bump();
                Ok(Stmt::Break { span: keyword.span })
            }
            TokenKind::KwContinue => {
                let keyword = self.bump();
                Ok(Stmt::Continue { span: keyword.span })
            }
            TokenKind::KwIf => self.parse_if_stmt(diags),
            TokenKind::KwLoop => self.parse_loop_stmt(diags),
            TokenKind::KwMatch => self.parse_match_stmt(diags),
            TokenKind::LBrace => Ok(Stmt::Block(self.parse_block(diags)?)),
            _ => self.parse_let_or_expr_stmt(diags),
        }
    }

    /// `if cond [-> captures] { ... } [else [-> captures] <stmt>]`; an
    /// `else` with captures takes a block.
    pub(crate) fn parse_if_stmt(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Stmt, ErrorGuaranteed> {
        let keyword = self.bump();
        let recoveries = self.recoveries;
        let first = self.pos;
        let cond = self.parse_head(diags, "a condition after `if`");
        self.part(Part::Condition);
        let captures = self
            .parse_captures(diags, Part::Capture)
            .unwrap_or_else(|_| {
                self.recover();
                Vec::new()
            });
        if self.peek().kind != TokenKind::LBrace {
            // An `if` still waiting for its block (mid-edit): keep it with
            // an empty one, so its condition is checked (and completes).
            // A condition that already recovered (`if a.`) was reported.
            if self.recoveries == recoveries {
                self.expected(diags, self.peek(), "`{` after `if` condition");
                self.recover();
            }
            self.skip_on_line(first, &[]);
        }
        if self.peek().kind != TokenKind::LBrace {
            let end = self.prev_span();
            return Ok(Stmt::If {
                cond,
                captures,
                then: Block {
                    stmts: Vec::new(),
                    span: end,
                },
                else_captures: Vec::new(),
                els: None,
                span: join_spans(keyword.span, end),
            });
        }
        let then = self.parse_block(diags)?;
        self.part(Part::Body);
        let mut else_captures = Vec::new();
        if !self.peek().newline_before {
            self.pass_extra(diags, "`else` or the next line", |token| {
                token.kind == TokenKind::KwElse
            });
        }
        let els = if self.peek().kind == TokenKind::KwElse {
            self.bump();
            if !starts_stmt(self.peek().kind) && self.peek().kind != TokenKind::Arrow {
                self.pass_extra(diags, "`{` or `if` after `else`", |token| {
                    matches!(token.kind, TokenKind::KwIf | TokenKind::LBrace)
                });
            }
            else_captures = self.parse_captures(diags, Part::ElseCapture)?;
            let els = if else_captures.is_empty() {
                Some(Box::new(self.parse_stmt_or_skip(diags)))
            } else {
                Some(Box::new(Stmt::Block(self.parse_capture_block(diags)?)))
            };
            self.part(Part::Else);
            els
        } else {
            None
        };
        let end = els.as_ref().map_or(then.span, |stmt| stmt.span());
        Ok(Stmt::If {
            cond,
            captures,
            then,
            else_captures,
            els,
            span: join_spans(keyword.span, end),
        })
    }

    /// `-> a: A, b: B` (none when no `->` follows): out bindings by
    /// position.
    pub(crate) fn parse_captures(
        &mut self,
        diags: &mut lilac_error::Diags,
        part: Part,
    ) -> Result<Vec<Param>, ErrorGuaranteed> {
        let mut captures = Vec::new();
        if self.peek().kind != TokenKind::Arrow {
            return Ok(captures);
        }
        self.bump();
        loop {
            let first = self.pos;
            let name = self.expect(diags, TokenKind::Ident, "capture name")?;
            self.name_done(first);
            self.expect(diags, TokenKind::Colon, "`:` after capture name")?;
            let ty = self.parse_type(diags);
            self.part(Part::Type);
            self.done(NodeKind::Slot, first);
            self.part(part);
            captures.push(Param {
                name: name.text,
                span: join_spans(name.span, ty.span),
                ty,
            });
            if self.peek().kind != TokenKind::Comma {
                return Ok(captures);
            }
            self.bump();
        }
    }

    /// The `{ ... }` after `else -> captures`.
    fn parse_capture_block(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Block, ErrorGuaranteed> {
        if self.peek().kind != TokenKind::LBrace {
            return Err(self.expected(diags, self.peek(), "`{` after `else` captures"));
        }
        self.parse_block(diags)
    }

    /// The `else [-> captures] { ... }` or `else fail` of a guard, after `bindings` (or
    /// the `target` it assigns) and the call `value`.
    fn parse_guard(
        &mut self,
        diags: &mut lilac_error::Diags,
        bindings: Vec<LetBinding>,
        target: Option<Expr>,
        value: Expr,
        start: Span,
    ) -> Result<Stmt, ErrorGuaranteed> {
        self.part(Part::Value);
        self.bump();
        let first = self.pos;
        let passes_on = self.peek().kind == TokenKind::KwFail;
        let (captures, els) = if passes_on {
            let span = self.bump().span;
            self.done(NodeKind::Fail, first);
            let stmts = vec![Stmt::Fail { span }];
            (Vec::new(), Block { stmts, span })
        } else {
            let captures = self.parse_captures(diags, Part::Capture)?;
            (captures, self.parse_capture_block(diags)?)
        };
        self.part(Part::Else);
        let span = join_spans(start, els.span);
        Ok(Stmt::Guard {
            bindings,
            target,
            value,
            captures,
            passes_on,
            els,
            span,
        })
    }

    /// `loop <stmt>`: `loop { ... }`, `loop if c { ... }`, ...
    pub(crate) fn parse_loop_stmt(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Stmt, ErrorGuaranteed> {
        let keyword = self.bump();
        let body = self.parse_stmt(diags)?;
        self.part(Part::Body);
        let span = join_spans(keyword.span, body.span());
        Ok(Stmt::Loop {
            body: Box::new(body),
            span,
        })
    }

    pub(crate) fn parse_match_stmt(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Stmt, ErrorGuaranteed> {
        let keyword = self.bump();
        let scrutinee = self.parse_head(diags, "a value after `match`");
        self.part(Part::Value);
        let arms = self.parse_arms(diags)?;
        self.part(Part::Body);
        let els = if self.peek().kind == TokenKind::KwElse {
            self.bump();
            let els = self.parse_block(diags)?;
            self.part(Part::Else);
            Some(els)
        } else {
            None
        };
        let end = els
            .as_ref()
            .map_or_else(|| self.prev_span(), |block| block.span);
        Ok(Stmt::Match {
            scrutinee,
            arms,
            els,
            span: join_spans(keyword.span, end),
        })
    }

    /// The `{ … }` of a `match`.
    pub(crate) fn parse_arms(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Vec<MatchArm>, ErrorGuaranteed> {
        let first = self.pos;
        let recoveries = self.recoveries;
        let open = self.expect(diags, TokenKind::LBrace, "`{` to open match arms")?;
        let mut arms = Vec::new();
        while self.peek().kind != TokenKind::RBrace {
            if self.peek().kind == TokenKind::Eof {
                return Err(self.unclosed(diags, &open, "match", self.peek()));
            }
            arms.push(self.parse_match_arm(diags));
        }
        self.close(diags, &open, recoveries, "match");
        self.done(NodeKind::Arms, first);
        Ok(fitted(arms))
    }

    /// Skips a pattern that can't be read, which began at `first`. It is the tag without a name that a lone
    /// `.` is too.
    pub(crate) fn skip_pattern(&mut self, first: usize) -> (MatchPattern, Span) {
        self.recover();
        self.skip_on_line(first, &[TokenKind::FatArrow]);
        let span = if self.pos == first {
            self.peek().span
        } else {
            self.error_span(first)
        };
        let pattern = MatchPattern::Tag {
            qualifier: None,
            name: String::new(),
            span,
        };
        (pattern, span)
    }

    /// One arm. A mistake in front of its body costs only that: the body is read.
    fn parse_match_arm(&mut self, diags: &mut lilac_error::Diags) -> MatchArm {
        let (first, place) = (self.pos, self.place());
        let recoveries = self.recoveries;
        let (pattern, start) = self
            .parse_match_pattern(diags)
            .unwrap_or_else(|_| self.skip_pattern(first));
        let capture = if self.peek().kind == TokenKind::Arrow {
            self.bump();
            let read = if self.peek().kind == TokenKind::Ident {
                self.parse_param(diags)
            } else {
                Err(self.expected(diags, self.peek(), "capture name"))
            };
            self.part(Part::Capture);
            if read.is_err() {
                self.recover();
            }
            read.ok()
        } else {
            None
        };
        if !matches!(self.peek().kind, TokenKind::FatArrow | TokenKind::LBrace) {
            // An arm still being typed has no body, and the rest of the `match` still parses.
            if self.recoveries == recoveries {
                self.expected(diags, self.peek(), "`=>` or `{` for match arm body");
                self.recover();
            }
            self.skip_on_line(first, &[TokenKind::FatArrow]);
        }
        let is_inline = self.peek().kind == TokenKind::FatArrow;
        if is_inline {
            self.bump();
        }
        let body = if self.peek().kind == TokenKind::LBrace {
            self.parse_block(diags).ok().map(MatchArmBody::Block)
        } else if is_inline {
            let stmt = self.parse_stmt_or_skip(diags);
            Some(MatchArmBody::Inline(Box::new(stmt)))
        } else {
            None
        };
        let body = body.unwrap_or_else(|| {
            self.had_errors = true;
            MatchArmBody::Block(Block {
                stmts: Vec::new(),
                span: self.prev_span(),
            })
        });
        self.part(Part::Body);
        if self.place() == place {
            self.step();
        }
        self.done(NodeKind::Arm, first);
        MatchArm {
            pattern,
            capture,
            span: join_spans(start, self.prev_span()),
            body,
        }
    }

    /// A match arm's pattern (`.Tag`, `Enum.Tag` or a literal) and the span
    /// it starts at.
    pub(crate) fn parse_match_pattern(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<(MatchPattern, Span), ErrorGuaranteed> {
        let first = self.pos;
        let pattern = self.parse_pattern_body(diags)?;
        self.done(NodeKind::Pattern, first);
        self.part(Part::Pattern);
        Ok(pattern)
    }

    fn parse_pattern_body(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<(MatchPattern, Span), ErrorGuaranteed> {
        Ok(match self.peek().kind {
            TokenKind::Dot => {
                let dot = self.bump();
                // A `.` with no name (mid-edit) is an empty tag.
                let (name, span) = if self.name_follows() {
                    let tag = self.bump_name();
                    (tag.text, join_spans(dot.span, tag.span))
                } else {
                    self.nameless(diags, dot.span, "match tag after `.`");
                    (String::new(), dot.span)
                };
                (
                    MatchPattern::Tag {
                        qualifier: None,
                        name,
                        span,
                    },
                    dot.span,
                )
            }
            TokenKind::Ident | TokenKind::At => {
                let mut qualifier = self.parse_type_inner(diags)?;
                let start = qualifier.span;
                let swallowed = if self.peek().kind == TokenKind::Dot {
                    None
                } else {
                    split_tag(&mut qualifier)
                };
                let tag = if let Some(tag) = swallowed {
                    self.shorten_type(self.read_before(self.last_read()));
                    self.name_done(self.last_read());
                    tag
                } else {
                    self.expect(
                        diags,
                        TokenKind::Dot,
                        "`.` after the either name in a pattern",
                    )?;
                    let tag = self.expect(diags, TokenKind::Ident, "match tag after `.`")?;
                    self.name_done(self.last_read());
                    tag.text
                };
                (
                    MatchPattern::Tag {
                        qualifier: Some(qualifier),
                        name: tag,
                        span: join_spans(start, self.prev_span()),
                    },
                    start,
                )
            }
            TokenKind::Minus if self.peek_at(1).kind == TokenKind::Number => {
                let minus = self.bump();
                let number = self.bump();
                let span = join_spans(minus.span, number.span);
                (
                    MatchPattern::Literal {
                        literal: PatternLiteral::Negative(number.text),
                        span,
                    },
                    span,
                )
            }
            TokenKind::Number | TokenKind::StringLit | TokenKind::CharLit => {
                let lit = self.bump();
                let literal = match lit.kind {
                    TokenKind::Number => PatternLiteral::Number(lit.text),
                    TokenKind::StringLit => PatternLiteral::Str(lit.bytes),
                    _ => PatternLiteral::Char(lit.text.chars().next().unwrap_or('\u{FFFD}')),
                };
                (
                    MatchPattern::Literal {
                        literal,
                        span: lit.span,
                    },
                    lit.span,
                )
            }
            _ => {
                return Err(self.expected(
                    diags,
                    self.peek(),
                    "`.Tag`, `Either.Tag`, or a literal pattern for match arm",
                ));
            }
        })
    }

    pub(crate) fn parse_match_value(
        &mut self,
        diags: &mut lilac_error::Diags,
        keyword_span: Span,
    ) -> Result<Expr, ErrorGuaranteed> {
        let scrutinee = self.parse_head(diags, "a value after `match`");
        self.part(Part::Value);
        let arms = self.parse_arms(diags)?;
        let mut span = join_spans(keyword_span, self.prev_span());
        self.part(Part::Body);
        let mut els = None;
        if self.peek().kind == TokenKind::KwElse {
            self.bump();
            let value = self.parse_expr(diags)?;
            self.part(Part::Else);
            span = join_spans(span, value.span());
            els = Some(Box::new(value));
        }
        Ok(Expr::MatchValue {
            scrutinee: Box::new(scrutinee),
            arms,
            els,
            span,
        })
    }

    pub(crate) fn parse_let_or_expr_stmt(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Stmt, ErrorGuaranteed> {
        if self.peek().kind == TokenKind::Ident && self.peek_at(1).kind == TokenKind::Colon {
            return self.parse_let(diags);
        }
        let target = self.parse_expr_recover(diags)?;
        if self.peek().kind == TokenKind::Eq {
            self.part(Part::Target);
            self.bump();
            let value = self.parse_expr_recover(diags)?;
            self.part(Part::Value);
            let start = target.span();
            if self.peek().kind == TokenKind::KwElse {
                return self.parse_guard(diags, Vec::new(), Some(target), value, start);
            }
            let span = join_spans(start, value.span());
            return Ok(Stmt::Assign {
                target,
                value,
                span,
            });
        }
        if let Some(op) = compound_op(self.peek().kind) {
            self.part(Part::Target);
            let op_span = self.bump().span;
            let value = self.parse_expr_recover(diags)?;
            self.part(Part::Value);
            let span = join_spans(target.span(), value.span());
            return Ok(Stmt::CompoundAssign {
                target,
                op,
                op_span,
                value,
                span,
            });
        }
        if self.peek().kind == TokenKind::KwElse {
            let start = target.span();
            return self.parse_guard(diags, Vec::new(), None, target, start);
        }
        Ok(Stmt::ExprStmt(target))
    }

    /// `name: Type = value`, with one name or several, and its shorthands.
    fn parse_let(&mut self, diags: &mut lilac_error::Diags) -> Result<Stmt, ErrorGuaranteed> {
        let first = self.pos;
        let name = self.bump_name();
        self.bump();
        let ty = self.parse_type(diags);
        self.part(Part::Type);
        self.done(NodeKind::Slot, first);
        let mut poisoned = ty.is_error();
        let mut bindings = vec![LetBinding {
            name: name.text,
            span: join_spans(name.span, ty.span),
            ty,
            fixed: false,
        }];
        while self.peek().kind == TokenKind::Comma {
            if poisoned {
                break;
            }
            self.bump();
            let first = self.pos;
            let next = self.expect(diags, TokenKind::Ident, "binding name")?;
            self.name_done(first);
            self.expect(diags, TokenKind::Colon, "`:` after binding name")?;
            let next_ty = self.parse_type(diags);
            self.part(Part::Type);
            self.done(NodeKind::Slot, first);
            poisoned = next_ty.is_error();
            bindings.push(LetBinding {
                name: next.text,
                span: join_spans(next.span, next_ty.span),
                ty: next_ty,
                fixed: false,
            });
        }
        if poisoned {
            // A poison type already reported the syntax error. Continue
            // only when a real `=` and a present initializer follow, so the
            // binding survives tolerantly; never run a follow-on
            // expectation that would cascade a second diagnostic at the
            // same span.
            if self.peek().kind == TokenKind::Eq && starts_expression(self.peek_at(1).kind) {
                self.bump();
                let value = self.parse_expr_recover(diags)?;
                return self.finish_let(diags, bindings, value);
            }
            return Err(diags.already_reported());
        }
        if let [only] = bindings.as_mut_slice() {
            // `name: function (…) … { … }`: a function of this one, which
            // may use its variables.
            let opens = matches!(self.peek().kind, TokenKind::FatArrow | TokenKind::LBrace);
            if opens && only.ty.takes_any_function() {
                let value = self.parse_local_function(diags, &mut only.ty)?;
                only.fixed = true;
                return self.finish_let(diags, bindings, value);
            }
        }
        if self.peek().kind == TokenKind::FatArrow {
            // `name: Type => value`: set once.
            self.bump();
            let value = self.parse_expr_recover(diags)?;
            for binding in &mut bindings {
                binding.fixed = true;
            }
            return self.finish_let(diags, bindings, value);
        }
        let value = if bindings.len() == 1 && self.at_decl_shorthand() {
            self.parse_decl_shorthand(diags, &mut bindings[0].ty)?
        } else if bindings.len() == 1
            && self.peek().kind != TokenKind::Eq
            && ends_with_empty_segment(&bindings[0].ty)
        {
            // `name: Type.` mid-edit (the `.` is reported): keep the
            // declaration, so its type's path completes.
            Expr::Error {
                span: bindings[0].ty.span,
            }
        } else {
            if !self.take_equals(diags, "`=` after variable type") {
                return Err(diags.already_reported());
            }
            self.parse_expr_recover(diags)?
        };
        self.finish_let(diags, bindings, value)
    }

    /// `bindings = value` as a `let`, a multi-`let`, or a guard when `else`
    /// follows.
    fn finish_let(
        &mut self,
        diags: &mut lilac_error::Diags,
        mut bindings: Vec<LetBinding>,
        value: Expr,
    ) -> Result<Stmt, ErrorGuaranteed> {
        self.part(Part::Value);
        let start = bindings[0].span;
        if self.peek().kind == TokenKind::KwElse {
            return self.parse_guard(diags, bindings, None, value, start);
        }
        let span = join_spans(start, value.span());
        if bindings.len() == 1 {
            let only = bindings.remove(0);
            return Ok(Stmt::Let {
                name: only.name,
                ty: Box::new(only.ty),
                fixed: only.fixed,
                value,
                span,
            });
        }
        Ok(Stmt::MultiLet {
            bindings,
            value,
            span,
        })
    }

    /// Whether a declaration shorthand follows `name: Type`: `{`, `(`, or
    /// the `.` of `Box[T].new(args)` on the same line.
    pub(crate) fn at_decl_shorthand(&self) -> bool {
        let next = self.peek();
        match next.kind {
            TokenKind::LBrace | TokenKind::LParen => true,
            TokenKind::Dot => !next.newline_before,
            _ => false,
        }
    }

    /// The declaration shorthands after `name: Type`: `{ fields }` is
    /// `= Type { fields }`, and `.function(args)` is
    /// `= Type.function(args)` (an [`Expr::Construct`]). A dotted type
    /// name read before `(` loses its last segment to the function, which
    /// takes the name's generic arguments (`Type.make[T](args)`); a type
    /// with generic arguments is followed by its own `.function`
    /// (`Box[T].new(args)`). `Type(args)` with no function stays a call
    /// of the type, which typeck rejects.
    pub(crate) fn parse_decl_shorthand(
        &mut self,
        diags: &mut lilac_error::Diags,
        ty: &mut Type,
    ) -> Result<Expr, ErrorGuaranteed> {
        if ty.is_ref || matches!(ty.shape, TypeShape::Function(_) | TypeShape::Error) {
            let found = self.peek();
            let msg = format!(
                "expected `=` after variable type, found {}",
                found.describe()
            );
            return Err(self.report(
                diags,
                Diagnostic::error(codes::E001, msg)
                    .label(found.span, true, String::new())
                    .help("`Type { ... }` and `Type.function(...)` shorthands need a named type"),
            ));
        }
        let first = self.pos;
        match self.peek().kind {
            TokenKind::LBrace => {
                let literal = self.parse_struct_lit(diags, ty.clone())?;
                self.done(NodeKind::Build, first);
                Ok(literal)
            }
            TokenKind::Dot => {
                let dot = self.bump();
                let (function, function_span) = if self.name_follows() {
                    let name = self.bump_name();
                    (name.text, name.span)
                } else {
                    // Mid-edit: an empty name, which the editor completes
                    // with the type's static functions.
                    self.nameless(diags, dot.span, "a static function name after `.`");
                    (
                        String::new(),
                        Span::new(dot.span.hi.0, dot.span.hi.0, dot.span.file),
                    )
                };
                self.done(NodeKind::Tag, first);
                self.part(Part::Callee);
                let generic_args = if self.peek().kind == TokenKind::LBracket {
                    self.parse_generic_args(diags)?
                } else {
                    Vec::new()
                };
                let construct =
                    self.finish_construct(diags, ty, function, function_span, generic_args)?;
                self.done(NodeKind::Call, first);
                Ok(construct)
            }
            _ => {
                if let Some((function, function_span, generic_args)) = split_function(ty) {
                    let first = self.split_tag_off(function_span);
                    let construct =
                        self.finish_construct(diags, ty, function, function_span, generic_args)?;
                    self.done(NodeKind::Call, first);
                    return Ok(construct);
                }
                let callee = type_expr(ty);
                let call = self.finish_call(diags, callee, Vec::new())?;
                self.done(NodeKind::Call, first);
                Ok(call)
            }
        }
    }

    /// `(args)` after `Type.function` in the declaration shorthand.
    fn finish_construct(
        &mut self,
        diags: &mut lilac_error::Diags,
        ty: &Type,
        function: String,
        function_span: Span,
        generic_args: Vec<Type>,
    ) -> Result<Expr, ErrorGuaranteed> {
        let member_span = join_spans(ty.span, function_span);
        if function.is_empty() && self.peek().kind != TokenKind::LParen {
            // Mid-edit (`Box[T].`; the `.` is reported): no call yet.
            return Ok(Expr::Construct {
                function,
                member_span,
                generic_args,
                args: Vec::new(),
                span: member_span,
            });
        }
        let callee = Expr::Ident(function.clone(), member_span);
        let Expr::Call { args, span, .. } = self.finish_call(diags, callee, Vec::new())? else {
            unreachable!("`finish_call` builds a call");
        };
        Ok(Expr::Construct {
            function,
            member_span,
            generic_args,
            args,
            span,
        })
    }
}

/// Whether a type's dotted name ends in a `.` with no name (`Type.`).
fn ends_with_empty_segment(ty: &Type) -> bool {
    matches!(&ty.shape, TypeShape::Named { name, .. } if name.ends_with('.'))
}

/// Splits the function off a dotted type name read before `(` in the
/// declaration shorthand (`A.Type.make[T]`), leaving `A.Type`; the
/// function takes the generic arguments. `None` for an undotted name.
fn split_function(ty: &mut Type) -> Option<(String, Span, Vec<Type>)> {
    let TypeShape::Named { name, args } = &mut ty.shape else {
        return None;
    };
    let (path, function) = name.rsplit_once('.')?;
    let function = function.to_owned();
    let path_len = u32::try_from(path.len()).unwrap_or(u32::MAX);
    let lo = ty.name_span.lo.0;
    let function_span = Span::new(
        ty.name_span
            .hi
            .0
            .saturating_sub(u32::try_from(function.len()).unwrap_or(u32::MAX)),
        ty.name_span.hi.0,
        ty.name_span.file,
    );
    name.truncate(path.len());
    let generic_args = std::mem::take(args);
    ty.name_span = Span::new(lo, lo.saturating_add(path_len), ty.name_span.file);
    ty.span = ty.name_span;
    Some((function, function_span, generic_args))
}

/// Splits the tag off a dotted qualifier that swallowed it (`A.Enum.Tag`),
/// leaving `A.Enum`.
fn split_tag(qualifier: &mut Type) -> Option<String> {
    if qualifier.is_ref {
        return None;
    }
    let TypeShape::Named { name, args } = &mut qualifier.shape else {
        return None;
    };
    if !args.is_empty() {
        return None;
    }
    let (path, tag) = name.rsplit_once('.')?;
    let tag = tag.to_owned();
    let len = u32::try_from(path.len()).unwrap_or(u32::MAX);
    name.truncate(path.len());
    qualifier.name_span = Span::new(
        qualifier.name_span.lo.0,
        qualifier.name_span.lo.0.saturating_add(len),
        qualifier.name_span.file,
    );
    qualifier.span = qualifier.name_span;
    Some(tag)
}

/// Whether a token can start a statement (a block-recovery boundary): every
/// token that can begin an expression-statement, plus the non-expression
/// statement keywords.
pub(crate) fn starts_stmt(kind: TokenKind) -> bool {
    starts_expression(kind)
        || matches!(
            kind,
            TokenKind::KwLoop
                | TokenKind::KwReturn
                | TokenKind::KwFail
                | TokenKind::KwBreak
                | TokenKind::KwContinue
        )
}

/// The operator a compound assignment token (`+=`, ...) applies.
fn compound_op(kind: TokenKind) -> Option<BinOp> {
    match kind {
        TokenKind::PlusEq => Some(BinOp::Add),
        TokenKind::MinusEq => Some(BinOp::Sub),
        TokenKind::StarEq => Some(BinOp::Mul),
        TokenKind::SlashEq => Some(BinOp::Div),
        TokenKind::PercentEq => Some(BinOp::Mod),
        _ => None,
    }
}
