//! Expressions: operators by precedence, postfix chains and primaries.

use lilac_ast::{BinOp, Expr, FStrPart, NodeKind, Part, Stmt, StructField, Type, TypeShape};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_lex::{Token, TokenKind};
use lilac_span::Span;

use crate::stmt::starts_stmt;
use crate::types::named_type;
use crate::{join_spans, Chain, Parser};

impl Parser {
    pub(crate) fn parse_expr(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Expr, ErrorGuaranteed> {
        self.nested(
            diags,
            Self::skip_expr,
            |span| Expr::Error { span },
            |p, diags| p.parse_binary(diags, 0),
        )
    }

    /// Parses a statement/initializer expression with statement-level recovery.
    /// A *present-but-malformed* expression becomes an `Expr::Error` and the
    /// enclosing statement survives; a *missing* expression (the next token
    /// cannot start one) fails so the whole statement becomes `Stmt::Error`.
    pub(crate) fn parse_expr_recover(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Expr, ErrorGuaranteed> {
        let before = self.pos;
        if !starts_expression(self.peek().kind) {
            let starts = |token: &Token| starts_expression(token.kind);
            if !self.pass_extra(diags, "expression", starts) {
                return Err(Self::expected(diags, self.peek(), "expression"));
            }
        }
        if let Ok(expr) = self.parse_expr(diags) {
            return Ok(expr);
        }
        self.recover();
        self.back_to_line(before, self.line_indent(before), |token| {
            starts_stmt(token.kind)
        });
        // What follows on its lines is of it, but for the `else` of a guard.
        let indent = self.line_indent(before);
        let mut depth = 0usize;
        loop {
            let token = self.peek();
            match token.kind {
                TokenKind::Eof | TokenKind::RBrace => break,
                TokenKind::KwElse if depth == 0 && self.is_block_else() => break,
                TokenKind::LBrace => {
                    self.keep_group();
                    continue;
                }
                _ if self.pos > before
                    && token.newline_before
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
        self.done(NodeKind::Error, before);
        let span = if self.pos == before {
            self.peek().span
        } else {
            self.error_span(before)
        };
        Ok(Expr::Error { span })
    }

    /// Whether a `match` arm for a negative number starts here (`-1 => …`):
    /// no expression is followed by `=>`.
    fn negative_arm_follows(&self) -> bool {
        self.peek().kind == TokenKind::Minus
            && self.peek_at(1).kind == TokenKind::Number
            && self.peek_at(2).kind == TokenKind::FatArrow
    }

    /// Parses binary operators and `as` by precedence climbing: operands
    /// bind to operators of at least `min_power` ([`binary_power`]).
    pub(crate) fn parse_binary(
        &mut self,
        diags: &mut lilac_error::Diags,
        min_power: u8,
    ) -> Result<Expr, ErrorGuaranteed> {
        let first = self.pos;
        self.chain(diags, |p, diags, chain| {
            let mut expr = p.parse_unary(diags)?;
            while let Some(power) = binary_power(p.peek().kind) {
                if power < min_power || p.negative_arm_follows() {
                    break;
                }
                let is_cast = p.peek().kind == TokenKind::KwAs;
                p.part(if is_cast { Part::Value } else { Part::Left });
                let op = p.bump();
                let wrapped = if let Some(bin) = binary_op(op.kind) {
                    let rhs = p.parse_binary(diags, power + 1)?;
                    p.part(Part::Right);
                    p.link_done(chain, NodeKind::Binary, first);
                    Expr::BinOp {
                        span: join_spans(expr.span(), rhs.span()),
                        lhs: Box::new(expr),
                        op: bin,
                        rhs: Box::new(rhs),
                    }
                } else {
                    let ty = p.parse_type(diags);
                    p.part(Part::Type);
                    p.link_done(chain, NodeKind::Cast, first);
                    Expr::Cast(Box::new(expr), Box::new(ty), op.span)
                };
                expr = p.link(diags, chain, op.span, wrapped);
            }
            Ok(expr)
        })
    }

    /// Prefix operators: `-x` (`@negate(x)`) and `ref x`.
    pub(crate) fn parse_unary(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Expr, ErrorGuaranteed> {
        self.chain(diags, |p, diags, chain| {
            let mut prefixes = Vec::new();
            while matches!(
                p.peek().kind,
                TokenKind::Minus | TokenKind::KwRef | TokenKind::KwNot
            ) {
                prefixes.push((p.pos, p.bump()));
            }
            let mut expr = p.parse_postfix(diags)?;
            for (first, prefix) in prefixes.into_iter().rev() {
                let span = join_spans(prefix.span, expr.span());
                p.part(Part::Value);
                let kind = match prefix.kind {
                    TokenKind::Minus => NodeKind::Negate,
                    TokenKind::KwNot => NodeKind::Not,
                    _ => NodeKind::Reference,
                };
                p.link_done(chain, kind, first);
                let wrapped = match prefix.kind {
                    TokenKind::Minus => Expr::Call {
                        callee: Box::new(Expr::Ident("@negate".to_owned(), prefix.span)),
                        generic_args: Vec::new(),
                        args: vec![expr],
                        span,
                    },
                    TokenKind::KwNot => Expr::Not {
                        value: Box::new(expr),
                        span,
                    },
                    _ => Expr::RefOf {
                        value: Box::new(expr),
                        span,
                    },
                };
                expr = p.link(diags, chain, prefix.span, wrapped);
            }
            Ok(expr)
        })
    }

    pub(crate) fn parse_postfix(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Expr, ErrorGuaranteed> {
        self.chain(diags, Self::parse_postfix_chain)
    }

    pub(crate) fn parse_postfix_chain(
        &mut self,
        diags: &mut lilac_error::Diags,
        chain: &mut Chain,
    ) -> Result<Expr, ErrorGuaranteed> {
        let first = self.pos;
        let mut expr = self.parse_primary(diags)?;
        loop {
            match self.peek().kind {
                // A `.` on a new line starts the next match arm (`.Tag`), not
                // a member access.
                TokenKind::Dot if !self.peek().newline_before => {
                    self.part(Part::Owner);
                    let dot = self.bump();
                    // A `.` with no name after it (mid-edit) accesses an
                    // empty name, so the rest still parses and the editor
                    // can complete it.
                    let is_name = |token: &Token| token.kind == TokenKind::Ident;
                    let is_extra = matches!(
                        self.peek().kind,
                        TokenKind::Dot | TokenKind::Arrow | TokenKind::FatArrow | TokenKind::Colon
                    );
                    if is_extra {
                        self.pass_extra(diags, "member name after `.`", is_name);
                    }
                    let field = if self.name_follows() {
                        self.bump_name()
                    } else {
                        self.nameless(diags, dot.span, "member name after `.`");
                        Token::new(
                            TokenKind::Ident,
                            "",
                            dot.span.hi.0 as usize,
                            dot.span.hi.0 as usize,
                            self.file,
                        )
                    };
                    self.link_done(chain, NodeKind::Member, first);
                    let span = join_spans(expr.span(), field.span);
                    let member = Expr::Member {
                        obj: Box::new(expr),
                        field: field.text,
                        span,
                    };
                    expr = self.link(diags, chain, field.span, member);
                }
                TokenKind::LParen => {
                    let at = self.peek().span;
                    self.part(Part::Callee);
                    let call = self.finish_call(diags, expr, Vec::new())?;
                    self.link_done(chain, NodeKind::Call, first);
                    expr = self.link(diags, chain, at, call);
                }
                TokenKind::LBrace => {
                    // Struct suffix on a type (`Type { ... }`, `Name[T] { ... }`);
                    // a bare `{` after anything else, or anywhere struct
                    // literals are disabled (`if`/`loop`/`match` heads), ends
                    // the expression. Like rustc, case never decides.
                    if !self.allow_struct_lit {
                        break;
                    }
                    let ty = match &expr {
                        Expr::TypeApp(ty) => (**ty).clone(),
                        _ => match path_of(&expr) {
                            Some((name, span)) => named_type(name, span, Vec::new()),
                            None => break,
                        },
                    };
                    let at = self.peek().span;
                    self.part(Part::Type);
                    let literal = self.parse_struct_lit(diags, ty)?;
                    self.link_done(chain, NodeKind::Build, first);
                    expr = self.link(diags, chain, at, literal);
                }
                TokenKind::LBracket => {
                    let open = self.peek().span;
                    self.part(Part::Callee);
                    let generic_args = self.parse_generic_args(diags)?;
                    if self.peek().kind == TokenKind::LParen {
                        let at = self.peek().span;
                        let call = self.finish_call(diags, expr, generic_args)?;
                        self.link_done(chain, NodeKind::Call, first);
                        expr = self.link(diags, chain, at, call);
                        continue;
                    }
                    // `Name[args]` not followed by a call is a type in value
                    // position: a static receiver (`Box[T].make()`), a struct
                    // literal head (`Box[T] { ... }`) or a generic function's
                    // instance (`ref id[T]`). Past anything but a path it can
                    // only be an instance (`ref Box[T].convert[U]`).
                    self.link_done(chain, NodeKind::Instance, first);
                    let Some((name, name_span)) = path_of(&expr) else {
                        let span = join_spans(expr.span(), self.prev_span());
                        let instance = Expr::Instance {
                            callee: Box::new(expr),
                            generic_args,
                            span,
                        };
                        expr = self.link(diags, chain, open, instance);
                        continue;
                    };
                    let mut ty = named_type(name, name_span, generic_args);
                    ty.span = join_spans(name_span, self.prev_span());
                    expr = Expr::TypeApp(Box::new(ty));
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    pub(crate) fn finish_call(
        &mut self,
        diags: &mut lilac_error::Diags,
        callee: Expr,
        generic_args: Vec<Type>,
    ) -> Result<Expr, ErrorGuaranteed> {
        let callee_span = callee.span();
        let indent = self.line_indent(self.pos);
        let recoveries = self.recoveries;
        let opened = self.pos;
        let starts = |token: &Token| starts_stmt(token.kind);
        let open = self.expect(diags, TokenKind::LParen, "`(` to open call arguments")?;
        let mut args = Vec::new();
        while self.peek().kind != TokenKind::RParen {
            if self.peek().kind == TokenKind::Eof {
                return Err(Self::unclosed(diags, &open, "call", self.peek()));
            }
            let before = self.pos;
            if let Ok(arg) = self.with_struct_lit(true, |p| p.parse_argument(diags)) {
                args.push(arg);
                self.part(Part::Argument);
                if self.peek().kind == TokenKind::Comma {
                    self.bump();
                } else if self.peek().kind != TokenKind::RParen {
                    // An argument that couldn't be read is mostly why.
                    if self.recoveries == recoveries {
                        Self::expected(diags, self.peek(), "`,` or `)` in call arguments");
                    }
                    self.recover();
                    self.back_to_line(opened, indent, starts);
                    if starts_expression(self.peek().kind) && !self.is_past(indent) {
                        // Only the `,` is missing.
                        continue;
                    }
                    let first = self.pos;
                    self.synchronize_args(indent);
                    self.done(NodeKind::Error, first);
                    self.part(Part::Argument);
                    if self.peek().kind != TokenKind::Comma {
                        break;
                    }
                    self.bump();
                }
            } else {
                self.recover();
                self.back_to_line(opened, indent, starts);
                let span = if self.pos <= before {
                    self.peek().span
                } else {
                    self.error_span(before)
                };
                args.push(Expr::Error { span });
                self.synchronize_args(indent);
                self.done(NodeKind::Error, before);
                self.part(Part::Argument);
                // The failed argument already reported the malformed tail;
                // continue only when a separator is actually present, never
                // emit a follow-on `,`/`)` diagnostic.
                if self.peek().kind != TokenKind::Comma {
                    break;
                }
                self.bump();
            }
        }
        // Only consume an actual `)`. Recovery may have stopped at the
        // enclosing block's `}` (or a stray `]`): consuming it as the call's
        // close would corrupt every following item. Synthesize the close span
        // instead and leave the delimiter for the enclosing parser.
        let close_span = if self.peek().kind == TokenKind::RParen {
            self.bump().span
        } else {
            self.prev_span()
        };
        Ok(Expr::Call {
            span: join_spans(callee_span, close_span),
            callee: Box::new(callee),
            generic_args,
            args,
        })
    }

    /// Parses one argument of a call: a value, or a closure without the word
    /// `function`, which may only stand here (elsewhere `(ready) { … }` is a
    /// condition and its block).
    fn parse_argument(&mut self, diags: &mut lilac_error::Diags) -> Result<Expr, ErrorGuaranteed> {
        if !self.short_closure_follows() {
            return self.parse_expr(diags);
        }
        let first = self.pos;
        let closure = self.nested(
            diags,
            Self::skip_expr,
            |span| Expr::Error { span },
            Self::parse_short_closure,
        )?;
        self.expr_done(&closure, first);
        Ok(closure)
    }

    pub(crate) fn parse_primary(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Expr, ErrorGuaranteed> {
        let first = self.pos;
        let is_group = self.peek().kind == TokenKind::LParen;
        let expr = self.parse_primary_body(diags)?;
        if is_group && !matches!(expr, Expr::Closure(_)) {
            self.done(NodeKind::Group, first);
        } else {
            self.expr_done(&expr, first);
        }
        Ok(expr)
    }

    fn parse_primary_body(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Expr, ErrorGuaranteed> {
        // What can't be one may be what somebody else waits for, such as a `}`.
        if !starts_expression(self.peek().kind) {
            let is_awaited = matches!(
                self.peek().kind,
                TokenKind::RParen
                    | TokenKind::RBracket
                    | TokenKind::Arrow
                    | TokenKind::FatArrow
                    | TokenKind::Eq
            );
            let starts = |token: &Token| starts_expression(token.kind);
            if is_awaited || !self.pass_extra(diags, "expression", starts) {
                return Err(Self::expected(diags, self.peek(), "expression"));
            }
        }
        let token = self.bump();
        match token.kind {
            TokenKind::Ident => Ok(Expr::Ident(token.text, token.span)),
            TokenKind::Number => Ok(Expr::Number(token.text, token.span)),
            TokenKind::StringLit => Ok(Expr::Str(token.bytes, token.span)),
            TokenKind::CharLit => Ok(Expr::Char(
                token.text.chars().next().unwrap_or('\u{FFFD}'),
                token.span,
            )),
            TokenKind::At => {
                let ident = self.expect(diags, TokenKind::Ident, "name after `@`")?;
                let span = join_spans(token.span, ident.span);
                let name = format!("@{}", ident.text);
                let takes_length = matches!(name.as_str(), "@array" | "@vector");
                if takes_length && self.peek().kind == TokenKind::LParen {
                    return self.parse_array_value(diags, &name, span);
                }
                Ok(Expr::Ident(name, span))
            }
            TokenKind::LParen => {
                if self.closure_outside_call(diags, token.span) {
                    self.pos -= 1;
                    return self.parse_function_value(diags, token.span);
                }
                let expr = self.with_struct_lit(true, |p| p.parse_expr(diags))?;
                self.part(Part::Value);
                self.expect(diags, TokenKind::RParen, "`)` to close group")?;
                Ok(expr)
            }
            TokenKind::KwIf => self.parse_if_value(diags, token.span),
            TokenKind::KwMatch => self.parse_match_value(diags, token.span),
            TokenKind::FStrStart => self.parse_fstring(diags, token.span),
            TokenKind::KwSelf => Ok(Expr::Ident("self".to_owned(), token.span)),
            // A function type as an operand: a reflection test's stated
            // type (`@has_method(T, f, function (ref T) @bit8)`).
            TokenKind::KwFunction => self.parse_function_value(diags, token.span),
            // A `.` with no name after it (mid-edit) is a tag with an
            // empty name, so the rest still parses and the editor can
            // complete it.
            TokenKind::Dot => {
                if !self.name_follows() {
                    self.nameless(diags, token.span, "tag name after `.`");
                    return Ok(Expr::Tag(String::new(), token.span));
                }
                let tag = self.bump_name();
                let span = join_spans(token.span, tag.span);
                Ok(Expr::Tag(tag.text, span))
            }
            _ => Err(Self::expected(diags, &token, "expression")),
        }
    }

    /// Parses the value `@array(T, N) {}` or `@vector(T, N) {}` after its
    /// `name`.
    pub(crate) fn parse_array_value(
        &mut self,
        diags: &mut lilac_error::Diags,
        name: &str,
        span: Span,
    ) -> Result<Expr, ErrorGuaranteed> {
        let token = Token::new(
            TokenKind::Ident,
            name,
            span.lo.0 as usize,
            span.hi.0 as usize,
            self.file,
        );
        // `@` and the name were read.
        let first = self.pos - 2;
        let ty = self.parse_array_type(diags, &token)?;
        self.done(NodeKind::Type, first);
        self.part(Part::Type);
        if self.peek().kind != TokenKind::LBrace {
            return Err(Self::err(
                diags,
                ty.span,
                &format!("a value of this type is written `{name}(T, N) {{}}`"),
            ));
        }
        self.parse_struct_lit(diags, ty)
    }

    /// Parses `{ field = value, ... }` or `{ value, ... }` after the literal's
    /// type.
    pub(crate) fn parse_struct_lit(
        &mut self,
        diags: &mut lilac_error::Diags,
        ty: Type,
    ) -> Result<Expr, ErrorGuaranteed> {
        let recoveries = self.recoveries;
        let begin = LiteralBegin {
            at: self.pos,
            taken: self.taken,
            nodes: self.nodes.as_ref().map_or(0, Vec::len),
            recoveries,
        };
        let names_field = self.peek_at(0).kind == TokenKind::Ident
            && matches!(self.peek_at(1).kind, TokenKind::Eq | TokenKind::Comma);
        if self.missing_brace().is_some() && !names_field {
            // Whatever it opens, it is no literal.
            let behind = self.tokens.get(self.pos).unwrap_or(&self.eof);
            return Err(Self::expected(diags, behind, "`{`"));
        }
        let open = self.expect(diags, TokenKind::LBrace, "`{` to open the literal")?;
        let names_a_field = self.peek().kind == TokenKind::Ident
            && matches!(self.peek_at(1).kind, TokenKind::Eq | TokenKind::Colon);
        let is_empty = matches!(self.peek().kind, TokenKind::RBrace | TokenKind::Eof);
        if !names_a_field && !is_empty {
            return self.parse_listed(diags, ty, &open, &begin);
        }
        self.parse_fields(diags, ty, &open, &begin)
    }

    /// Parses `field = value, ... }`, after the literal's `open` brace.
    fn parse_fields(
        &mut self,
        diags: &mut lilac_error::Diags,
        ty: Type,
        open: &Token,
        begin: &LiteralBegin,
    ) -> Result<Expr, ErrorGuaranteed> {
        let mut fields = Vec::new();
        while self.peek().kind != TokenKind::RBrace {
            if self.peek().kind == TokenKind::Eof {
                return Err(Self::unclosed(
                    diags,
                    open,
                    "structure literal",
                    self.peek(),
                ));
            }
            let first = self.pos;
            if self.peek().kind != TokenKind::Ident {
                self.not_a_block(diags, begin)?;
                Self::expected(diags, self.peek(), "field name");
                self.skip_field(first);
                continue;
            }
            let name = self.bump();
            self.name_done(first);
            if self.peek().kind != TokenKind::Eq {
                self.not_a_block(diags, begin)?;
            }
            let colon = (self.peek().kind == TokenKind::Colon).then(|| self.bump().span);
            if colon.is_none() && !self.take_equals(diags, "`=` after field name") {
                self.skip_field(first);
                continue;
            }
            let value = self.with_struct_lit(true, |p| p.parse_expr(diags));
            if let Some(colon) = colon {
                let field = &name.text;
                // In `x: Int = 3` the `:` does declare a type.
                let is_sure = value.is_ok() && self.peek().kind != TokenKind::Eq;
                let equals = if name.span.hi == colon.lo { " =" } else { "=" };
                diags.emit(
                    Diagnostic::error(codes::E001, "a field's value is written with `=`")
                        .label(colon, true, "`:` declares a type")
                        .fix_if(
                            is_sure,
                            colon,
                            equals,
                            format!("write `{field} = ...` to set the field `{field}`"),
                        ),
                );
            }
            let Ok(value) = value else {
                self.skip_field(first);
                continue;
            };
            self.part(Part::Value);
            self.done(NodeKind::FieldValue, first);
            fields.push(StructField {
                name: name.text,
                span: join_spans(name.span, value.span()),
                value,
            });
            if self.peek().kind == TokenKind::Comma {
                self.bump();
            }
        }
        let close = self.close(diags, open, begin.recoveries, "structure literal");
        let span = join_spans(ty.span, close.span);
        Ok(Expr::StructLit {
            ty: Box::new(ty),
            fields,
            span,
        })
    }

    /// Parses `value, ... }`: a literal of values with no names, after its
    /// `open` brace.
    fn parse_listed(
        &mut self,
        diags: &mut lilac_error::Diags,
        ty: Type,
        open: &Token,
        begin: &LiteralBegin,
    ) -> Result<Expr, ErrorGuaranteed> {
        let mut values = Vec::new();
        while self.peek().kind != TokenKind::RBrace {
            if self.peek().kind == TokenKind::Eof {
                return Err(Self::unclosed(diags, open, "list of values", self.peek()));
            }
            let first = self.pos;
            if !starts_expression(self.peek().kind) {
                self.not_a_block(diags, begin)?;
                if self.are_fields(begin) {
                    return self.parse_fields(diags, ty, open, begin);
                }
            }
            if self.peek().kind == TokenKind::KwIf && self.peek().newline_before {
                self.not_a_block(diags, begin)?;
            }
            let Ok(value) = self.with_struct_lit(true, |p| p.parse_expr(diags)) else {
                if self.are_fields(begin) {
                    self.skip_field(self.pos);
                    return self.parse_fields(diags, ty, open, begin);
                }
                self.skip_part(first);
                continue;
            };
            values.push(value);
            match self.peek().kind {
                TokenKind::Comma => {
                    self.bump();
                }
                TokenKind::RBrace | TokenKind::Eof => {}
                _ => {
                    self.not_a_block(diags, begin)?;
                    if self.are_fields(begin) {
                        return self.parse_fields(diags, ty, open, begin);
                    }
                    Self::expected(diags, self.peek(), "`,` or `}` after a value");
                    self.skip_part(self.pos);
                }
            }
        }
        let close = self.close(diags, open, begin.recoveries, "list of values");
        let span = join_spans(ty.span, close.span);
        Ok(Expr::Listed {
            ty: Box::new(ty),
            values,
            span,
        })
    }

    /// Takes the `=` before a value. When only that is missing, it is an error, and the value is read.
    pub(crate) fn take_equals(&mut self, diags: &mut lilac_error::Diags, what: &str) -> bool {
        if self.expect(diags, TokenKind::Eq, what).is_ok() {
            return true;
        }
        if self.peek().kind == TokenKind::EqEq {
            self.recover();
            self.step();
            return true;
        }
        // Or something is before it that nobody waits for.
        let line = (self.pos..self.tokens.len()).take_while(|at| {
            let token = &self.tokens[*at];
            let is_end = matches!(
                token.kind,
                TokenKind::LBrace | TokenKind::RBrace | TokenKind::Comma | TokenKind::Eof
            );
            !is_end && (*at == self.pos || !token.newline_before)
        });
        let mut line = line.filter(|at| self.tokens[*at].kind == TokenKind::Eq);
        let equals = line.next().filter(|_| !self.peek().newline_before);
        if let Some(equals) = equals {
            let first = self.pos;
            self.recover();
            self.pos = equals;
            self.done(NodeKind::Error, first);
            self.step();
            return true;
        }
        let next = self.peek();
        let is_there = starts_expression(next.kind) && !next.newline_before;
        if is_there {
            self.recover();
        }
        is_there
    }

    /// Before the first error in a literal: when what is in its braces are plainly statements, they are a
    /// block, and what stands before them was no type. Then the parser is back at the `{`.
    fn not_a_block(
        &mut self,
        diags: &mut lilac_error::Diags,
        begin: &LiteralBegin,
    ) -> Result<(), ErrorGuaranteed> {
        if self.recoveries != begin.recoveries || self.is_trying {
            return Ok(());
        }
        let here = (self.pos, self.taken);
        (self.pos, self.taken) = (begin.at, begin.taken);
        let is_block = self.try_group(&[|p, diags| {
            let is_plain = p
                .parse_block(diags)
                .is_ok_and(|block| block.stmts.iter().any(is_plainly_stmt));
            if !is_plain {
                Self::err(diags, Span::dummy(), "no block");
            }
        }]);
        if !is_block {
            (self.pos, self.taken) = here;
            return Ok(());
        }
        (self.pos, self.taken) = (begin.at, begin.taken);
        if let Some(nodes) = &mut self.nodes {
            nodes.truncate(begin.nodes);
        }
        Err(diags.emit(
            Diagnostic::error(
                codes::E001,
                "a structure's values are read here, and these are statements",
            )
            .label(self.peek().span, true, String::new())
            .help("a block stands behind `if`, `loop`, `loop if` or `else`"),
        ))
    }

    /// Before the first error in a literal of values: whether it has fields, the first of which is wrong.
    /// Then the parser is back at the first.
    fn are_fields(&mut self, begin: &LiteralBegin) -> bool {
        if self.recoveries != begin.recoveries {
            return false;
        }
        let mut depth = 0usize;
        let mut is_behind = false;
        for ahead in 0.. {
            let token = self.peek_at(ahead);
            if is_behind || (depth == 0 && ahead > 0 && token.newline_before) {
                let is_field =
                    token.kind == TokenKind::Ident && self.peek_at(ahead + 1).kind == TokenKind::Eq;
                if is_field {
                    (self.pos, self.taken) = (begin.at, begin.taken);
                    self.step();
                    if let Some(nodes) = &mut self.nodes {
                        nodes.truncate(begin.nodes);
                    }
                }
                return is_field;
            }
            match token.kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace if depth > 0 => {
                    depth -= 1;
                }
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace | TokenKind::Eof => {
                    break;
                }
                TokenKind::Comma => is_behind = depth == 0,
                _ => {}
            }
        }
        false
    }

    /// [`Parser::skip_part`] in a literal with fields: up to where one begins.
    fn skip_field(&mut self, first: usize) {
        self.skip_part(first);
        loop {
            let (token, next) = (self.peek(), self.peek_at(1));
            let begins = token.newline_before
                || (token.kind == TokenKind::Ident
                    && matches!(next.kind, TokenKind::Eq | TokenKind::Colon));
            if begins || matches!(token.kind, TokenKind::RBrace | TokenKind::Eof) {
                break;
            }
            self.skip_part(self.pos);
        }
    }

    /// Skips what is wrong with one of the values in a literal's braces, which began at `first`: up to the
    /// `,` behind it, which it takes, or the next line.
    fn skip_part(&mut self, first: usize) {
        self.recover();
        let place = self.place();
        let mut depth = 0usize;
        loop {
            let token = self.peek();
            match token.kind {
                TokenKind::Eof | TokenKind::RBrace => break,
                TokenKind::LBrace => self.keep_group(),
                _ if depth == 0 && self.pos > first && token.newline_before => break,
                TokenKind::Comma if depth == 0 => {
                    self.step();
                    break;
                }
                TokenKind::LParen | TokenKind::LBracket => {
                    depth += 1;
                    self.step();
                }
                TokenKind::RParen | TokenKind::RBracket => {
                    depth = depth.saturating_sub(1);
                    self.step();
                }
                _ => self.step(),
            }
        }
        if self.place() == place && self.pos == first && self.peek().kind != TokenKind::RBrace {
            self.step();
        }
        self.done(NodeKind::Error, first);
    }

    pub(crate) fn parse_if_value(
        &mut self,
        diags: &mut lilac_error::Diags,
        keyword_span: Span,
    ) -> Result<Expr, ErrorGuaranteed> {
        let recoveries = self.recoveries;
        let first = self.pos;
        let cond = match self.with_struct_lit(false, |p| p.parse_expr(diags)) {
            Ok(cond) => cond,
            Err(failed) => {
                // With a `then` on the line, the rest of it is right.
                self.recover();
                self.skip_on_line(first, &[TokenKind::KwThen]);
                if self.peek().kind != TokenKind::KwThen {
                    return Err(failed);
                }
                Expr::Error {
                    span: self.error_span(first.min(self.pos.saturating_sub(1))),
                }
            }
        };
        self.part(Part::Condition);
        let captures = self.parse_captures(diags, Part::Capture)?;
        if self.peek().kind == TokenKind::LBrace {
            return Err(Self::err(
                diags,
                self.peek().span,
                "block `if` is a statement; an `if` value is written `if c then x else y`",
            ));
        }
        // An `if` value still being typed (mid-edit) keeps what it has,
        // the missing parts `Expr::Error`s, so its condition and `then`
        // are checked (and complete). A part that already recovered
        // (`if a.`) was reported.
        let missing = |p: &mut Self, diags: &mut lilac_error::Diags, what: &str| {
            if p.recoveries == recoveries {
                Self::expected(diags, p.peek(), what);
                p.recover();
            }
            Expr::Error {
                span: p.prev_span(),
            }
        };
        let mut else_captures = Vec::new();
        let (then, els) = if self.peek().kind == TokenKind::KwThen {
            self.bump();
            let then = self.parse_expr(diags)?;
            self.part(Part::Body);
            let els = if self.peek().kind == TokenKind::KwElse {
                self.bump();
                else_captures = self.parse_captures(diags, Part::ElseCapture)?;
                if !else_captures.is_empty() {
                    self.expect(diags, TokenKind::FatArrow, "`=>` after `else` captures")?;
                }
                let els = self.parse_expr(diags)?;
                self.part(Part::Else);
                els
            } else {
                missing(self, diags, "`else` in `if` value")
            };
            (then, els)
        } else {
            let then = missing(self, diags, "`then` in `if` value");
            let els = Expr::Error { span: then.span() };
            (then, els)
        };
        let span = join_spans(keyword_span, els.span());
        Ok(Expr::IfValue {
            cond: Box::new(cond),
            captures,
            then: Box::new(then),
            else_captures,
            els: Box::new(els),
            span,
        })
    }

    pub(crate) fn parse_fstring(
        &mut self,
        diags: &mut lilac_error::Diags,
        start_span: Span,
    ) -> Result<Expr, ErrorGuaranteed> {
        let mut parts = Vec::new();
        let recoveries = self.recoveries;
        loop {
            match self.peek().kind {
                TokenKind::FStrMid => {
                    let chunk = self.bump();
                    parts.push(FStrPart::Lit {
                        bytes: chunk.bytes,
                        span: chunk.span,
                    });
                }
                TokenKind::LBrace => {
                    let first = self.pos;
                    let recoveries = self.recoveries;
                    let open = self.bump();
                    let value = self.pos;
                    let expr = self
                        .with_struct_lit(true, |p| p.parse_expr(diags))
                        .unwrap_or_else(|_| {
                            self.recover();
                            Expr::Error {
                                span: self.peek().span,
                            }
                        });
                    self.part(Part::Value);
                    if self.recoveries > recoveries {
                        self.skip_hole(value);
                    }
                    if matches!(self.peek().kind, TokenKind::Colon | TokenKind::Comma) {
                        self.format_spec(diags);
                    }
                    let is_missing = self.missing_brace().is_some();
                    if is_missing || self.peek().kind != TokenKind::RBrace {
                        // The lexer said it already of a string whose end is missing.
                        let behind = self.tokens.get(self.pos).unwrap_or(&self.eof);
                        if self.recoveries == recoveries && !behind.unclosed {
                            Self::expected(diags, behind, "`}` to close f-string hole");
                        }
                        self.recover();
                        if is_missing {
                            self.step();
                        }
                        self.skip_hole(self.pos);
                    }
                    let close = if !is_missing && self.peek().kind == TokenKind::RBrace {
                        self.bump()
                    } else {
                        self.peek().clone()
                    };
                    self.done(NodeKind::Hole, first);
                    parts.push(FStrPart::Hole {
                        expr,
                        span: join_spans(open.span, close.span),
                    });
                }
                TokenKind::FStrEnd => {
                    let end = self.bump();
                    return Ok(Expr::FString {
                        parts,
                        span: join_spans(start_span, end.span),
                    });
                }
                TokenKind::Eof => {
                    let span = self.peek().span;
                    return Err(Self::err(diags, span, "unterminated f-string"));
                }
                // Behind a hole that nobody closed.
                _ if self.recoveries > recoveries => {
                    return Ok(Expr::FString {
                        parts,
                        span: join_spans(start_span, self.prev_span()),
                    });
                }
                _ => {
                    return Err(Self::expected(
                        diags,
                        self.peek(),
                        "f-string chunk, `{hole}`, or closing `\"`",
                    ));
                }
            }
        }
    }
}

/// How tightly an infix token binds in [`Parser::parse_binary`]; higher
/// binds tighter, and every level is left-associative (`a - b - c` is
/// `(a - b) - c`). `as` binds tightest.
pub(crate) fn binary_power(kind: TokenKind) -> Option<u8> {
    match kind {
        TokenKind::KwOr => Some(1),
        TokenKind::KwAnd => Some(2),
        TokenKind::EqEq | TokenKind::BangEq => Some(3),
        TokenKind::Lt | TokenKind::Gt | TokenKind::LtEq | TokenKind::GtEq => Some(4),
        TokenKind::Plus | TokenKind::Minus => Some(5),
        TokenKind::Star | TokenKind::Slash | TokenKind::Percent => Some(6),
        TokenKind::KwAs => Some(7),
        _ => None,
    }
}

/// The binary operator an infix token spells (`as` is none).
pub(crate) fn binary_op(kind: TokenKind) -> Option<BinOp> {
    match kind {
        TokenKind::KwOr => Some(BinOp::Or),
        TokenKind::KwAnd => Some(BinOp::And),
        TokenKind::EqEq => Some(BinOp::EqEq),
        TokenKind::BangEq => Some(BinOp::NotEq),
        TokenKind::Lt => Some(BinOp::Lt),
        TokenKind::Gt => Some(BinOp::Gt),
        TokenKind::LtEq => Some(BinOp::LtEq),
        TokenKind::GtEq => Some(BinOp::GtEq),
        TokenKind::Plus => Some(BinOp::Add),
        TokenKind::Minus => Some(BinOp::Sub),
        TokenKind::Star => Some(BinOp::Mul),
        TokenKind::Slash => Some(BinOp::Div),
        TokenKind::Percent => Some(BinOp::Mod),
        _ => None,
    }
}

/// The dotted name a plain-name chain spells (`A.B.Type`), with its span.
pub(crate) fn path_of(expr: &Expr) -> Option<(String, Span)> {
    match expr {
        Expr::Ident(name, span) => Some((name.clone(), *span)),
        Expr::Member { obj, field, span } => {
            let (path, _) = path_of(obj)?;
            Some((format!("{path}.{field}"), *span))
        }
        _ => None,
    }
}

/// A named type in value position: `Name` or `Name[args]` (for `Type(args)`).
pub(crate) fn type_expr(ty: &Type) -> Expr {
    match &ty.shape {
        TypeShape::Named { name, args } if args.is_empty() => {
            Expr::Ident(name.clone(), ty.name_span)
        }
        _ => Expr::TypeApp(Box::new(ty.clone())),
    }
}

/// Whether a token can start an expression (the union of the primary forms and
/// the unary minus), used to tell a *present-but-malformed* initializer from a
/// *missing* one.
pub(crate) fn starts_expression(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Ident
            | TokenKind::Number
            | TokenKind::StringLit
            | TokenKind::CharLit
            | TokenKind::LParen
            | TokenKind::Minus
            | TokenKind::FStrStart
            | TokenKind::At
            | TokenKind::KwRef
            | TokenKind::KwNot
            | TokenKind::KwIf
            | TokenKind::KwMatch
            | TokenKind::KwSelf
            | TokenKind::KwFunction
            | TokenKind::Dot
    )
}

impl Parser {
    /// Skips the rest of an f-string's hole, whose value began at `first`, up to its `}`.
    fn skip_hole(&mut self, first: usize) {
        let mut open = 0usize;
        loop {
            match self.peek().kind {
                TokenKind::LBrace | TokenKind::FStrStart => open += 1,
                // The line is over, so the hole is.
                _ if self.pos > first && self.peek().newline_before => break,
                TokenKind::RBrace | TokenKind::FStrEnd if open > 0 => open -= 1,
                TokenKind::RBrace | TokenKind::FStrEnd | TokenKind::FStrMid | TokenKind::Eof
                    if open == 0 =>
                {
                    break;
                }
                TokenKind::Eof => break,
                _ => {}
            }
            self.step();
        }
        self.done(NodeKind::Error, first);
    }

    /// A `:` or `,` after a hole's value: format specs are not syntax, so
    /// it is `E001`, and the rest of the hole is skipped up to its `}`.
    fn format_spec(&mut self, diags: &mut lilac_error::Diags) {
        let start = self.peek().span;
        let mut open = 0usize;
        loop {
            match self.peek().kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => open += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace if open > 0 => {
                    open -= 1;
                }
                TokenKind::RBrace | TokenKind::FStrEnd | TokenKind::Eof => break,
                _ => {}
            }
            self.bump();
        }
        let span = join_spans(start, self.prev_span());
        diags.emit(
            Diagnostic::error(codes::E001, "an f-string hole takes no format spec")
                .label(span, true, "not part of the hole")
                .help(
                    "format a variation through a value with its own `@format`: \
                     `{count.hex()}`, `{pad_left($\"{name}\", 10)}`",
                ),
        );
    }
}

/// Where a literal's `{` is, and what there was then.
struct LiteralBegin {
    at: usize,
    taken: (usize, usize),
    nodes: usize,
    recoveries: usize,
}

/// Whether `stmt` can't have been meant as a value of a literal.
fn is_plainly_stmt(stmt: &Stmt) -> bool {
    !matches!(
        stmt,
        Stmt::Let { .. } | Stmt::MultiLet { .. } | Stmt::Assign { .. } | Stmt::Error { .. }
    ) && !matches!(stmt, Stmt::ExprStmt(value) if !matches!(value, Expr::Call { .. }))
}
