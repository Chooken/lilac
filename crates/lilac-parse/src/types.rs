//! Types: names with generic arguments, `ref`, arrays and function types.

use std::sync::Arc;

use lilac_ast::{Closure, Expr, FuncDecl, FuncType, NodeKind, Param, Part, Type, TypeShape};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_lex::{Token, TokenKind};
use lilac_span::Span;

use crate::expr::{binary_op, starts_expression};
use crate::{fitted, join_spans, Parser};

impl Parser {
    /// Parses a type, recovering a failure into [`TypeShape::Error`]
    /// (recording [`Parser::had_errors`]) so the enclosing construct survives.
    pub(crate) fn parse_type(&mut self, diags: &mut lilac_error::Diags) -> Type {
        let start = self.pos;
        let start_span = self.peek().span;
        if let Ok(ty) = self.parse_type_inner(diags) {
            return ty;
        }
        let span = if self.pos == start {
            start_span
        } else {
            self.error_span(start)
        };
        self.done(NodeKind::Error, start);
        self.poison_type(span)
    }

    /// Parses a type strictly; the caller decides whether to recover. Used for
    /// the recursive generic-argument positions so a failed inner type does not
    /// produce a cascade of follow-on diagnostics.
    pub(crate) fn parse_type_inner(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Type, ErrorGuaranteed> {
        self.nested(diags, Self::skip_type, error_type, Self::parse_type_body)
    }

    pub(crate) fn parse_type_body(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Type, ErrorGuaranteed> {
        if !starts_type(self.peek().kind) {
            let is_awaited = matches!(
                self.peek().kind,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::Eq | TokenKind::FatArrow
            );
            let starts = |token: &Token| starts_type(token.kind);
            if is_awaited || !self.pass_extra(diags, "a type", starts) {
                return Err(self.expected(diags, self.peek(), "a type"));
            }
        }
        let start = self.pos;
        let first = self.bump();
        let ty = self.parse_type_starting(diags, first)?;
        self.done(NodeKind::Type, start);
        Ok(ty)
    }

    pub(crate) fn parse_type_starting(
        &mut self,
        diags: &mut lilac_error::Diags,
        first: Token,
    ) -> Result<Type, ErrorGuaranteed> {
        let start = first.span;
        if let Some(word) = reference_word(&first, self.peek()) {
            return self.parse_reference_type(diags, start, word);
        }
        if first.kind == TokenKind::KwFunction {
            return self.parse_func_type(diags, start, start, false);
        }
        if first.text == "scoped" && self.peek().kind == TokenKind::KwFunction {
            return self.parse_scoped_func_type(diags, start);
        }
        if first.kind == TokenKind::KwExport {
            return self.parse_export_func_type(diags, start, false);
        }
        let (is_ref, name_token) = match first.kind {
            TokenKind::KwRef => {
                if self.peek().kind == TokenKind::KwRef {
                    let span = self.peek().span;
                    return Err(self.err(
                        diags,
                        span,
                        "double references are invalid unless wrapped inside a structure",
                    ));
                }
                if self.peek().kind == TokenKind::KwFunction {
                    let keyword = self.bump();
                    return self.parse_func_type(
                        diags,
                        join_spans(start, keyword.span),
                        keyword.span,
                        true,
                    );
                }
                if self.peek().kind == TokenKind::KwExport {
                    self.bump();
                    return self.parse_export_func_type(diags, start, true);
                }
                (true, self.parse_type_name(diags)?)
            }
            TokenKind::At | TokenKind::Ident | TokenKind::KwUnknown | TokenKind::KwSelf => {
                (false, self.type_name_from(diags, first)?)
            }
            TokenKind::KwNothing => {
                return Err(self.err(
                    diags,
                    first.span,
                    "`nothing` is not a type; it only marks an empty return slot",
                ));
            }
            _ => {
                return Err(self.expected(diags, &first, "a type"));
            }
        };
        let takes_length = matches!(name_token.text.as_str(), "@array" | "@vector");
        if takes_length && self.peek().kind == TokenKind::LParen {
            let mut ty = self.parse_array_type(diags, &name_token)?;
            ty.is_ref = is_ref;
            ty.span = join_spans(start, ty.span);
            return Ok(ty);
        }
        if name_token.text == "@format_args" && self.peek().kind == TokenKind::LParen {
            self.bump();
            let writer = self.parse_type_inner(diags)?;
            self.part(Part::GenericArgument);
            let close = self.expect(diags, TokenKind::RParen, "`)` to close `@format_args`")?;
            let shape = TypeShape::FormatArgs {
                writer: Box::new(writer),
            };
            let span = join_spans(start, close.span);
            return Ok(plain_type(shape, name_token.span, is_ref, span));
        }
        let mut end = name_token.span;
        let mut generic_args = Vec::new();
        if self.peek().kind == TokenKind::LBracket {
            generic_args = self.parse_generic_args(diags)?;
            end = self.prev_span();
        }
        let shape = if name_token.kind == TokenKind::KwSelf {
            if !generic_args.is_empty() {
                return Err(self.err(
                    diags,
                    join_spans(name_token.span, end),
                    "`self` takes no generic arguments",
                ));
            }
            TypeShape::SelfType
        } else {
            TypeShape::Named {
                name: name_token.text,
                args: generic_args,
            }
        };
        Ok(plain_type(
            shape,
            name_token.span,
            is_ref,
            join_spans(start, end),
        ))
    }

    /// `function (…) …` after the contextual word `scoped` (at `start`).
    fn parse_scoped_func_type(
        &mut self,
        diags: &mut lilac_error::Diags,
        start: Span,
    ) -> Result<Type, ErrorGuaranteed> {
        let keyword = self.bump().span;
        let start = join_spans(start, keyword);
        let mut ty = self.parse_func_type(diags, start, keyword, false)?;
        if let TypeShape::Function(func) = &mut ty.shape {
            func.is_scoped = true;
        }
        Ok(ty)
    }

    /// `readonly T` or `lent T` after the contextual word `word` (at
    /// `start`): a reference the function only reads, or the old
    /// name for a `ref T` (every `ref` parameter lends for the call only). Its type is a value type: not a
    /// `ref`, another `readonly` or `lent`, or a function type.
    fn parse_reference_type(
        &mut self,
        diags: &mut lilac_error::Diags,
        start: Span,
        word: &str,
    ) -> Result<Type, ErrorGuaranteed> {
        if word == "unsafe" {
            return self.parse_unsafe_type(diags, start);
        }
        let next = self.bump();
        let mut ty = self.parse_type_starting(diags, next)?;
        let problem = if ty.is_readonly || ty.is_lent {
            Some(format!(
                "a reference is written once: `{word}` takes a value type"
            ))
        } else if ty.is_ref {
            Some(format!(
                "a `{word}` is already a reference: write `{word} T`, not `{word} ref T`"
            ))
        } else if matches!(ty.shape, TypeShape::Function(_)) {
            Some(format!(
                "a function value is `ref function (…)`; `{word}` takes a value type"
            ))
        } else {
            None
        };
        if let Some(problem) = problem {
            return Err(self.err(diags, join_spans(start, ty.span), &problem));
        }
        ty.is_ref = true;
        if word == "lent" {
            ty.is_lent = true;
            self.old_words.push(start);
        } else {
            ty.is_readonly = true;
        }
        ty.span = join_spans(start, ty.span);
        Ok(ty)
    }

    /// `unsafe ref T` after the contextual word `unsafe` (at `start`): a
    /// stored pointer the compiler does not track. `T` is a value type, not
    /// a function type or `unknown`, which are never tracked anyway.
    fn parse_unsafe_type(
        &mut self,
        diags: &mut lilac_error::Diags,
        start: Span,
    ) -> Result<Type, ErrorGuaranteed> {
        let next = self.bump();
        let mut ty = self.parse_type_starting(diags, next)?;
        let problem = if ty.is_readonly || ty.is_lent || ty.is_unsafe {
            Some("a reference is written once: `unsafe ref` takes a value type")
        } else if matches!(ty.shape, TypeShape::Function(_)) {
            Some("a function reference is never checked: write `ref function (…)`")
        } else if matches!(&ty.shape, TypeShape::Named { name, .. } if name == "unknown") {
            Some("`ref unknown` is never checked: write `ref unknown`")
        } else {
            None
        };
        if let Some(problem) = problem {
            return Err(self.err(diags, join_spans(start, ty.span), problem));
        }
        ty.is_unsafe = true;
        ty.span = join_spans(start, ty.span);
        Ok(ty)
    }

    /// `[T, U]`: generic arguments, from the `[` through the `]`.
    pub(crate) fn parse_generic_args(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Vec<Type>, ErrorGuaranteed> {
        self.expect(diags, TokenKind::LBracket, "`[` to open generic arguments")?;
        let mut args = Vec::new();
        loop {
            args.push(self.parse_generic_arg(diags)?);
            self.part(Part::GenericArgument);
            match self.peek().kind {
                TokenKind::Comma => {
                    self.bump();
                }
                TokenKind::RBracket => {
                    self.bump();
                    return Ok(fitted(args));
                }
                _ => {
                    return Err(self.expected(
                        diags,
                        self.peek(),
                        "`,` or `]` in generic argument list",
                    ));
                }
            }
        }
    }

    /// One generic argument: a type, or a value (`5`, `WIDTH * 2`, `.Rows`).
    fn parse_generic_arg(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Type, ErrorGuaranteed> {
        if !self.value_argument_follows() {
            return self.parse_type_inner(diags);
        }
        let value = self.with_struct_lit(true, |p| p.parse_expr(diags))?;
        let span = value.span();
        let shape = TypeShape::Value(Box::new(value));
        Ok(plain_type(shape, span, false, span))
    }

    /// Whether the generic argument here can only be a value. A name or path
    /// alone may be either, and reads as a type.
    fn value_argument_follows(&self) -> bool {
        match self.peek().kind {
            TokenKind::Ident | TokenKind::At => {}
            // `self` and `unknown` start a type, as `ref` and `function` do.
            TokenKind::KwSelf
            | TokenKind::KwUnknown
            | TokenKind::KwRef
            | TokenKind::KwFunction
            | TokenKind::KwExport
            | TokenKind::KwNothing => return false,
            kind => return starts_expression(kind),
        }
        // `readonly T`, `scoped function (…)`.
        if self.peek().kind == TokenKind::Ident
            && matches!(
                self.peek_at(1).kind,
                TokenKind::Ident | TokenKind::At | TokenKind::KwRef | TokenKind::KwFunction
            )
        {
            return false;
        }

        let is_builtin = self.peek().kind == TokenKind::At;
        let name = self.peek_at(usize::from(is_builtin));
        let mut at = usize::from(is_builtin) + 1;
        while self.peek_at(at).kind == TokenKind::Dot {
            at += 2;
        }
        // `@array(T, 4)` is a type, and `@size_of(T)` a value.
        let takes_operands = matches!(name.text.as_str(), "array" | "vector" | "format_args");
        let opens = match self.peek_at(at).kind {
            TokenKind::LBracket => true,
            TokenKind::LParen => is_builtin && takes_operands,
            _ => false,
        };
        if opens {
            match self.after_group(at) {
                Some(after) => at = after,
                None => return false,
            }
        }
        let after = self.peek_at(at).kind;
        after == TokenKind::Dot
            || after == TokenKind::LParen
            || after == TokenKind::LBrace
            || after == TokenKind::KwAs
            || binary_op(after).is_some()
    }

    /// Parses `(Type, length)` after `name`, `@array` or `@vector`; the
    /// length is an expression.
    pub(crate) fn parse_array_type(
        &mut self,
        diags: &mut lilac_error::Diags,
        name: &Token,
    ) -> Result<Type, ErrorGuaranteed> {
        let kind = &name.text;
        self.expect(diags, TokenKind::LParen, &format!("`(` after `{kind}`"))?;
        let elem = self.parse_type_inner(diags)?;
        self.part(Part::Element);
        self.expect(
            diags,
            TokenKind::Comma,
            &format!("`,` before the `{kind}`'s length"),
        )?;
        let len = self.parse_expr(diags)?;
        self.part(Part::Length);
        let close = self.expect(diags, TokenKind::RParen, &format!("`)` to close `{kind}`"))?;
        let (element, len) = (Box::new(elem), Box::new(len));
        let shape = if kind == "@vector" {
            TypeShape::Vector { element, len }
        } else {
            TypeShape::Array { element, len }
        };
        Ok(Type {
            shape,
            name_span: name.span,
            is_ref: false,
            is_readonly: false,
            is_lent: false,
            is_unsafe: false,
            span: join_spans(name.span, close.span),
        })
    }

    /// Parses `function (params) returns` after `export` (and a `ref`
    /// before it, `is_ref`), from `start`: a C function's type.
    fn parse_export_func_type(
        &mut self,
        diags: &mut lilac_error::Diags,
        start: Span,
        is_ref: bool,
    ) -> Result<Type, ErrorGuaranteed> {
        let keyword = self.expect(diags, TokenKind::KwFunction, "`function` after `export`")?;
        let mut ty =
            self.parse_func_type(diags, join_spans(start, keyword.span), keyword.span, is_ref)?;
        if let TypeShape::Function(func) = &mut ty.shape {
            func.is_export = true;
        }
        Ok(ty)
    }

    /// A function type's outs: `nothing`, one slot, or a parenthesized
    /// list (`(quotient: @bit32, remainder: @bit32)`). As in Go, more than
    /// one out needs the parentheses, so a function type inside a slot
    /// list ends at its out: `(f: ref function (@bit32) @bit32, value:
    /// @bit32)` has two parameters. A declaration may write its outs this
    /// way too (`parse_out_slots`).
    pub(crate) fn parse_type_outs(
        &mut self,
        diags: &mut lilac_error::Diags,
        part: Part,
    ) -> Result<Vec<Param>, ErrorGuaranteed> {
        if self.at_never() {
            // Read as `nothing`, so the rest parses.
            let never = self.bump().span;
            self.report(
                diags,
                Diagnostic::error(codes::E001, "only a declaration's out is `never`")
                    .label(never, true, "")
                    .fix(never, "nothing", "a function type's is `nothing`"),
            );
            return Ok(Vec::new());
        }
        match self.peek().kind {
            TokenKind::KwNothing => {
                self.bump();
                Ok(Vec::new())
            }
            TokenKind::LParen => {
                let open = self.bump();
                let mut outs = Vec::new();
                loop {
                    if self.peek().kind == TokenKind::Eof {
                        return Err(self.unclosed(diags, &open, "out list", self.peek()));
                    }
                    if self.peek().kind == TokenKind::RParen && outs.is_empty() {
                        // Read as `nothing`, so the rest parses.
                        let close = self.bump().span;
                        let list = join_spans(open.span, close);
                        self.report(
                            diags,
                            Diagnostic::error(codes::E001, "an empty out list is `nothing`")
                                .label(list, true, "")
                                .fix(list, "nothing", "write `nothing`"),
                        );
                        return Ok(outs);
                    }
                    outs.push(self.parse_param(diags)?);
                    self.part(part);
                    match self.peek().kind {
                        TokenKind::Comma => {
                            self.bump();
                        }
                        TokenKind::RParen => {
                            self.bump();
                            return Ok(outs);
                        }
                        _ => {
                            return Err(self.expected(
                                diags,
                                self.peek(),
                                "`,` or `)` in a function type's outs",
                            ));
                        }
                    }
                }
            }
            _ => {
                let out = self.parse_param(diags)?;
                self.part(part);
                Ok(vec![out])
            }
        }
    }

    /// Parses `function (params) returns` after the `function` keyword.
    pub(crate) fn parse_func_type(
        &mut self,
        diags: &mut lilac_error::Diags,
        start: Span,
        name_span: Span,
        is_ref: bool,
    ) -> Result<Type, ErrorGuaranteed> {
        let params = self.parse_func_type_params(diags)?;
        // As in a declaration, `function () else nothing` omits the outs.
        let returns = if self.peek().kind == TokenKind::KwElse {
            Vec::new()
        } else {
            self.parse_type_outs(diags, Part::Out)?
        };
        let failures = if self.peek().kind == TokenKind::KwElse {
            self.bump();
            Some(self.parse_type_outs(diags, Part::Failure)?)
        } else {
            None
        };
        let end = self.prev_span();
        let func = FuncType {
            params,
            returns,
            failures,
            is_export: false,
            is_scoped: false,
        };
        let shape = TypeShape::Function(func);
        Ok(plain_type(shape, name_span, is_ref, join_spans(start, end)))
    }

    /// `(params)` after the word `function` of a type or a closure.
    pub(crate) fn parse_func_type_params(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Vec<Param>, ErrorGuaranteed> {
        self.expect(
            diags,
            TokenKind::LParen,
            "`(` to open function type parameters",
        )?;
        let mut params = Vec::new();
        while self.peek().kind != TokenKind::RParen {
            if self.peek().kind == TokenKind::Eof {
                let span = self.peek().span;
                return Err(self.err(diags, span, "unterminated function type; add a closing `)`"));
            }
            params.push(self.parse_param(diags)?);
            self.part(Part::Parameter);
            if self.peek().kind == TokenKind::Comma {
                self.bump();
            } else if self.peek().kind != TokenKind::RParen {
                return Err(self.expected(diags, self.peek(), "`,` or `)` in function type"));
            }
        }
        self.bump();
        Ok(fitted(params))
    }

    /// What follows the word `function` (at `start`) where a value is: a
    /// closure, or a function type, the operand of a reflection test
    /// (`@has_method(T, f, function (ref T) @bit8)`). Only a closure has a
    /// body.
    pub(crate) fn parse_function_value(
        &mut self,
        diags: &mut lilac_error::Diags,
        start: Span,
    ) -> Result<Expr, ErrorGuaranteed> {
        let first = self.pos;
        let params = self.parse_func_type_params(diags)?;
        let has_body = |p: &Self| matches!(p.peek().kind, TokenKind::LBrace | TokenKind::FatArrow);
        if has_body(self) {
            let func = function_type(params, Vec::new(), None);
            return self.parse_closure(diags, start, first, func, false);
        }

        let returns = if self.peek().kind == TokenKind::KwElse {
            Vec::new()
        } else {
            self.parse_type_outs(diags, Part::Out)?
        };
        let failures = if self.peek().kind == TokenKind::KwElse {
            self.bump();
            Some(self.parse_type_outs(diags, Part::Failure)?)
        } else {
            None
        };
        let func = function_type(params, returns, failures);
        if has_body(self) {
            return self.parse_closure(diags, start, first, func, true);
        }
        let span = join_spans(start, self.prev_span());
        let shape = TypeShape::Function(func);
        Ok(Expr::TypeApp(Box::new(plain_type(
            shape, start, false, span,
        ))))
    }

    /// Whether a closure without the word `function` starts here, where an
    /// argument does: a block, or `(…)` with a body or outs after it.
    pub(crate) fn short_closure_follows(&self) -> bool {
        if self.peek().kind == TokenKind::LBrace {
            return true;
        }
        if self.peek().kind != TokenKind::LParen {
            return false;
        }
        if self.peek_at(1).kind == TokenKind::RParen {
            return true;
        }
        let Some(after) = self.after_group(0) else {
            return false;
        };
        let second = self.peek_at(after + 1);
        match self.peek_at(after).kind {
            TokenKind::LBrace | TokenKind::FatArrow | TokenKind::At | TokenKind::KwRef => true,
            // Outs (`(n) result: Int {`), and not a value whose `,` is
            // missing (`(n) other`).
            TokenKind::Ident => matches!(
                second.kind,
                TokenKind::Colon
                    | TokenKind::LBrace
                    | TokenKind::FatArrow
                    | TokenKind::Dot
                    | TokenKind::LBracket
                    | TokenKind::Ident
            ),
            // Several outs (`(n) (low: Int, high: Int) {`), and not a call
            // (`(f)(x)`).
            TokenKind::LParen => self.after_group(after).is_some_and(|body| {
                matches!(
                    self.peek_at(body).kind,
                    TokenKind::LBrace | TokenKind::FatArrow
                )
            }),
            _ => false,
        }
    }

    /// How far ahead the token after the `(…)` that starts `ahead` is, or
    /// none when it holds a `{`, which parameters never do, or is not closed.
    fn after_group(&self, ahead: usize) -> Option<usize> {
        let mut open = 0usize;
        let mut at = ahead;
        loop {
            match self.peek_at(at).kind {
                TokenKind::LParen | TokenKind::LBracket => open += 1,
                TokenKind::RParen | TokenKind::RBracket => open -= 1,
                TokenKind::LBrace | TokenKind::RBrace | TokenKind::Eof => return None,
                _ => {}
            }
            at += 1;
            if open == 0 {
                return Some(at);
            }
        }
    }

    /// A closure without the word `function`: `(a, b) => a + b`,
    /// `(n) result: Int { … }`, or a block alone, which takes nothing.
    pub(crate) fn parse_short_closure(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Expr, ErrorGuaranteed> {
        let mut start = self.peek().span;
        if self.peek().kind == TokenKind::LBrace {
            let func = function_type(Vec::new(), Vec::new(), None);
            return self.parse_closure(diags, start, self.pos, func, false);
        }

        let no_body = |p: &Self, diags: &mut lilac_error::Diags| {
            p.expected(diags, p.peek(), "`=>` or `{` to start the closure's body")
        };
        if let Some(after) = self.after_group(0) {
            start = join_spans(start, self.peek_at(after - 1).span);
            if matches!(
                self.peek_at(after).kind,
                TokenKind::RParen | TokenKind::Comma | TokenKind::Eof
            ) {
                for _ in 0..after {
                    self.step();
                }
                return Err(no_body(self, diags));
            }
        }
        match self.parse_function_value(diags, start)? {
            closure @ Expr::Closure(_) => Ok(closure),
            _ => Err(no_body(self, diags)),
        }
    }

    /// Whether the `(` just read, at `open`, starts a closure without the
    /// word `function` that is no argument, which is reported.
    pub(crate) fn closure_outside_call(
        &mut self,
        diags: &mut lilac_error::Diags,
        open: Span,
    ) -> bool {
        let open_at = self.last_read();
        let behind = std::mem::replace(&mut self.pos, open_at);
        let after = self.after_group(0);
        let is_empty = self.peek_at(1).kind == TokenKind::RParen;
        // A `=>` that begins a line is of an arm whose pattern is missing. An error it is in any case.
        let is_body = |token: &&Token| token.kind != TokenKind::FatArrow || !token.newline_before;
        let body = after.map(|after| self.peek_at(after)).filter(is_body);
        let body = body.map(|token| token.kind);
        self.pos = behind;

        let is_closure =
            body == Some(TokenKind::FatArrow) || (is_empty && body == Some(TokenKind::LBrace));
        if is_closure {
            self.report(
                diags,
                Diagnostic::error(codes::E001, "a closure here starts with `function`")
                    .label(open, true, "only an argument of a call may leave it out")
                    .fix(open, "function (", "write `function` before the `(`"),
            );
        }
        is_closure
    }

    /// The body of `name: function (…) … { … }` in a function, whose type
    /// `ty` was read: a closure, which only lives here, so it borrows.
    pub(crate) fn parse_local_function(
        &mut self,
        diags: &mut lilac_error::Diags,
        ty: &mut Type,
    ) -> Result<Expr, ErrorGuaranteed> {
        let TypeShape::Function(func) = &mut ty.shape else {
            return self.parse_expr(diags);
        };
        func.is_scoped = true;
        let func = func.clone();
        let mut first = self.pos;
        while first > 0 && self.tokens[first - 1].span.lo.0 >= ty.span.lo.0 {
            first -= 1;
        }
        let body = self.pos;
        let closure = self.parse_closure(diags, ty.name_span, first, func, true)?;
        self.done(NodeKind::Closure, body);
        Ok(closure)
    }

    /// A closure's body, after its parameters and outs, `func`; its tokens
    /// start at `first`.
    fn parse_closure(
        &mut self,
        diags: &mut lilac_error::Diags,
        keyword: Span,
        first: usize,
        func: FuncType,
        writes_outs: bool,
    ) -> Result<Expr, ErrorGuaranteed> {
        let body = self.with_struct_lit(true, |p| p.parse_func_body(diags, false))?;
        self.part(Part::Body);
        let span = join_spans(keyword, self.prev_span());
        let is_name = |token: &&Token| matches!(token.kind, TokenKind::Ident | TokenKind::KwSelf);
        let mut names: Vec<String> = self.tokens[first..self.pos]
            .iter()
            .filter(is_name)
            .map(|token| token.text.clone())
            .collect();
        names.sort();
        names.dedup();
        let params: Vec<Param> = func.params.into_iter().map(closure_param).collect();
        self.untyped_params_done(&params, first);
        let decl = FuncDecl {
            generic_params: Vec::new(),
            generic_spans: Vec::new(),
            generic_types: Vec::new(),
            params,
            returns: func.returns,
            failures: func.failures,
            never: false,
            body,
            is_extern: false,
            is_export: false,
            link_name: None,
            variadic: false,
            assembly: None,
            implicit: 0,
            closures: Vec::new(),
        };
        let closure = Closure {
            decl: Arc::new(decl),
            writes_outs,
            names: Arc::new(names),
            keyword,
            span,
        };
        self.closures.push(closure.clone());
        Ok(Expr::Closure(Box::new(closure)))
    }

    pub(crate) fn parse_type_name(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Token, ErrorGuaranteed> {
        let kind = self.peek().kind;
        let is_name = matches!(
            kind,
            TokenKind::At | TokenKind::Ident | TokenKind::KwUnknown | TokenKind::KwSelf
        );
        if !is_name {
            return Err(self.expected(diags, self.peek(), "a type name"));
        }
        let token = self.bump();
        self.type_name_from(diags, token)
    }

    pub(crate) fn type_name_from(
        &mut self,
        diags: &mut lilac_error::Diags,
        token: Token,
    ) -> Result<Token, ErrorGuaranteed> {
        let (mut name, mut span) = match token.kind {
            TokenKind::At => {
                let ident = self.expect(diags, TokenKind::Ident, "type name after `@`")?;
                (
                    format!("@{}", ident.text),
                    join_spans(token.span, ident.span),
                )
            }
            TokenKind::Ident => (token.text, token.span),
            TokenKind::KwUnknown | TokenKind::KwSelf => return Ok(token),
            _ => return Err(self.expected(diags, &token, "a type name")),
        };
        // A path (`A.B.Type`, `@builtin.Os`). A `.` on a new line starts a
        // match arm (`.Tag`), not a segment.
        while self.peek().kind == TokenKind::Dot && !self.peek().newline_before {
            let dot = self.bump();
            if !self.name_follows() {
                // Mid-edit: an empty last segment, which the editor can
                // complete.
                self.nameless(diags, dot.span, "a name after `.`");
                name.push('.');
                span = join_spans(span, dot.span);
                break;
            }
            let segment = self.bump();
            name = format!("{name}.{}", segment.text);
            span = join_spans(span, segment.span);
        }
        Ok(Token::new(
            TokenKind::Ident,
            &name,
            span.lo.0 as usize,
            span.hi.0 as usize,
            self.file,
        ))
    }
}

/// `function (params) returns else failures`.
fn function_type(
    params: Vec<Param>,
    returns: Vec<Param>,
    failures: Option<Vec<Param>>,
) -> FuncType {
    FuncType {
        params,
        returns,
        failures,
        is_export: false,
        is_scoped: false,
    }
}

/// A slot of a function type as a closure's parameter: a lone name is the
/// parameter's, not a type's.
fn closure_param(mut slot: Param) -> Param {
    if !slot.name.is_empty() || slot.ty.is_ref {
        return slot;
    }
    match &slot.ty.shape {
        TypeShape::Named { name, args } if args.is_empty() && !name.contains(['.', '@']) => {
            slot.name.clone_from(name);
            slot.ty.shape = TypeShape::Omitted;
        }
        _ => {}
    }
    slot
}

/// A type with no reference word but, when `is_ref`, `ref`.
pub(crate) fn plain_type(shape: TypeShape, name_span: Span, is_ref: bool, span: Span) -> Type {
    Type {
        shape,
        name_span,
        is_ref,
        is_readonly: false,
        is_lent: false,
        is_unsafe: false,
        span,
    }
}

/// The [`TypeShape::Error`] stand-in (see [`Parser::poison_type`]).
pub(crate) fn error_type(span: Span) -> Type {
    Type {
        shape: TypeShape::Error,
        name_span: span,
        is_ref: false,
        is_readonly: false,
        is_lent: false,
        is_unsafe: false,
        span,
    }
}

/// A plain named type (`Name` / `Name[args]`) built from an expression head.
pub(crate) fn named_type(name: String, name_span: Span, args: Vec<Type>) -> Type {
    Type {
        shape: TypeShape::Named { name, args },
        name_span,
        is_ref: false,
        is_readonly: false,
        is_lent: false,
        is_unsafe: false,
        span: name_span,
    }
}

/// The contextual word `readonly`, `lent` or `unsafe` that `first` is,
/// when it starts a type: a type follows it on the same line (`ref` after
/// `unsafe`), and a type named so is still a name.
fn reference_word(first: &Token, next: &Token) -> Option<&'static str> {
    let word = match first.text.as_str() {
        "readonly" => "readonly",
        "lent" => "lent",
        "unsafe" => "unsafe",
        _ => return None,
    };
    let fits = if word == "unsafe" {
        next.kind == TokenKind::KwRef
    } else {
        matches!(
            next.kind,
            TokenKind::Ident
                | TokenKind::At
                | TokenKind::KwUnknown
                | TokenKind::KwSelf
                | TokenKind::KwRef
                | TokenKind::KwFunction
                | TokenKind::KwExport
        )
    };
    (first.kind == TokenKind::Ident && !next.newline_before && fits).then_some(word)
}

/// Whether a token can start a type (mirrors [`Parser::parse_type_starting`]'s
/// accepted first tokens; `nothing` is included so its targeted diagnostic is
/// preserved).
pub(crate) fn starts_type(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::KwFunction
            | TokenKind::KwExport
            | TokenKind::KwRef
            | TokenKind::At
            | TokenKind::Ident
            | TokenKind::KwUnknown
            | TokenKind::KwSelf
            | TokenKind::KwNothing
    )
}
