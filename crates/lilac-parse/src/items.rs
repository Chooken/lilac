//! Items: functions, objects, enums, constants, `using` and `private`
//! blocks, and function signatures.

use std::sync::Arc;

use lilac_ast::{
    ArmTest, AssemblyLine, Closure, Conditional, EnumVariant, Expr, FuncBody, FuncDecl, Item,
    ItemArm, ItemKind, MatchPattern, NodeKind, Param, Part, Type,
};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_lex::{Token, TokenKind};
use lilac_span::Span;

use crate::expr::starts_expression;
use crate::types::starts_type;
use crate::{fitted, join_spans, Parser};

/// What a declaration writes in brackets (`[T, N: Int]`), in order.
#[derive(Default)]
pub(crate) struct GenericParams {
    names: Vec<String>,
    spans: Vec<Span>,
    /// The type of the value each takes; none for one that takes a type.
    types: Vec<Option<Type>>,
}

impl Parser {
    pub(crate) fn parse_item(
        &mut self,
        diags: &mut lilac_error::Diags,
        in_object: bool,
    ) -> Result<Item, ErrorGuaranteed> {
        let first = self.pos;
        let before = std::mem::replace(&mut self.item_recoveries, self.recoveries);
        let is_wrong = std::mem::replace(&mut self.header_is_wrong, false);
        let item = self.parse_item_body(diags, in_object);
        self.item_recoveries = before;
        let is_wrong = std::mem::replace(&mut self.header_is_wrong, is_wrong);
        let item = item?;
        self.item_done(&item, first);
        if is_wrong {
            let is_function = matches!(item.kind, ItemKind::Func(_));
            self.failed_header = Some((item.name, is_function));
            return Ok(self.error_item(first));
        }
        Ok(item)
    }

    fn parse_item_body(
        &mut self,
        diags: &mut lilac_error::Diags,
        in_object: bool,
    ) -> Result<Item, ErrorGuaranteed> {
        if self.peek().kind == TokenKind::KwUsing {
            return self.parse_using(diags);
        }
        if self.peek().kind == TokenKind::KwPrivate {
            return self.parse_private_block(diags, in_object);
        }
        if matches!(self.peek().kind, TokenKind::KwIf | TokenKind::KwMatch) {
            if in_object && self.peek().kind == TokenKind::KwMatch {
                return Err(self.err(
                    diags,
                    self.peek().span,
                    "a `match` over items is top-level only: a type has only an `if` around a hook",
                ));
            }
            return self.parse_conditional_item(diags, in_object);
        }
        if self.at_test() {
            if in_object {
                return Err(self.err(
                    diags,
                    self.peek().span,
                    "a `test` is declared only at the top level of a file",
                ));
            }
            let doc = self.peek().doc.clone();
            let mut item = self.parse_test(diags)?;
            item.doc = doc;
            return Ok(item);
        }
        self.failed_header = None;
        let doc = self.peek().doc.clone();
        let mut item = self.parse_declaration(diags, in_object)?;
        item.doc = doc;
        Ok(item)
    }

    /// Whether a test starts here: `test` is a keyword only before a
    /// string, so it stays an ordinary name (`test: function …`).
    pub(crate) fn at_test(&self) -> bool {
        let token = self.peek();
        token.kind == TokenKind::Ident
            && token.text == "test"
            && self.peek_at(1).kind == TokenKind::StringLit
    }

    /// `test "name" { … }` (the doc comment is the caller's).
    fn parse_test(&mut self, diags: &mut lilac_error::Diags) -> Result<Item, ErrorGuaranteed> {
        let keyword = self.bump();
        let literal = self.bump();
        self.done(NodeKind::Text, self.last_read());
        self.part(Part::Name);
        let name = match String::from_utf8(literal.bytes) {
            Ok(name) if !name.trim().is_empty() && !name.contains(char::is_control) => name,
            _ => {
                return Err(self.report(
                    diags,
                    Diagnostic::error(
                        codes::E001,
                        "a test's name is text on one line: not empty, no control characters",
                    )
                    .label(literal.span, true, String::new()),
                ));
            }
        };
        let (body, closures) = self.with_closures(|p| p.parse_block(diags));
        let body = body?;
        self.part(Part::Body);
        Ok(Item {
            doc: None,
            span: join_spans(keyword.span, body.span),
            name,
            kind: ItemKind::Test {
                name_span: literal.span,
                body,
                closures,
            },
        })
    }

    /// `name: …`, an item, member or field (the doc comment is the caller's).
    fn parse_declaration(
        &mut self,
        diags: &mut lilac_error::Diags,
        in_object: bool,
    ) -> Result<Item, ErrorGuaranteed> {
        let (name, name_span) = self.parse_item_name(diags)?;
        let generics = self.parse_generic_params(diags)?;
        if let Err(failed) = self.expect(diags, TokenKind::Colon, "`:` after declaration name") {
            // Only it is missing before a word that says what is declared.
            let next = self.peek();
            let is_kind = matches!(
                next.kind,
                TokenKind::KwFunction
                    | TokenKind::KwStructure
                    | TokenKind::KwEither
                    | TokenKind::KwAlias
                    | TokenKind::KwExtern
                    | TokenKind::KwExport
            );
            if !is_kind || next.newline_before {
                return Err(failed);
            }
            self.wrong_header();
        }
        let is_kind = |token: &Token| {
            starts_type(token.kind)
                || matches!(
                    token.kind,
                    TokenKind::KwStructure
                        | TokenKind::KwEither
                        | TokenKind::KwAlias
                        | TokenKind::KwExtern
                )
        };
        if !is_kind(self.peek()) && !matches!(self.peek().kind, TokenKind::Eq | TokenKind::FatArrow)
        {
            self.pass_extra(diags, "a type", is_kind);
        }
        if matches!(self.peek().kind, TokenKind::LBrace | TokenKind::RBrace) {
            self.failed_header = Some((name, false));
            return Err(self.expected(diags, self.peek(), "a type"));
        }
        let mut kind_token = self.bump();
        let thread_local = self
            .marks_thread_local(&kind_token)
            .then(|| std::mem::replace(&mut kind_token, self.bump()).span);
        let function = matches!(
            kind_token.kind,
            TokenKind::KwFunction | TokenKind::KwExtern | TokenKind::KwExport
        );
        let mut item = self.parse_declaration_body(
            diags,
            in_object,
            name.clone(),
            name_span,
            generics.names,
            kind_token,
        );
        if let Some(marker) = thread_local {
            item = item.and_then(|item| self.as_thread_local(diags, item, marker));
        }
        match &mut item {
            Ok(Item {
                kind:
                    ItemKind::Object {
                        generic_spans,
                        generic_types,
                        ..
                    }
                    | ItemKind::Enum {
                        generic_spans,
                        generic_types,
                        ..
                    }
                    | ItemKind::Alias {
                        generic_spans,
                        generic_types,
                        ..
                    },
                ..
            }) => {
                *generic_spans = generics.spans;
                *generic_types = generics.types;
            }
            Ok(Item {
                kind: ItemKind::Func(decl),
                ..
            }) => {
                let decl = Arc::make_mut(decl);
                decl.generic_spans = generics.spans;
                decl.generic_types = generics.types;
                // A hook is found by its types, so it takes none it has to
                // find out, and C knows no such parameter.
                if !name.starts_with('@') && !decl.is_extern && !decl.is_export {
                    decl.add_implicit();
                }
            }
            Ok(_) => {}
            Err(_) => self.failed_header = Some((name.clone(), function)),
        }
        item
    }

    /// Whether `word` is the marker `thread_local`: only before a type (or a
    /// declaration, which is an error) on its line, so it stays a valid name
    /// everywhere else.
    fn marks_thread_local(&self, word: &Token) -> bool {
        word.kind == TokenKind::Ident
            && word.text == "thread_local"
            && !self.peek().newline_before
            && matches!(
                self.peek().kind,
                TokenKind::Ident
                    | TokenKind::At
                    | TokenKind::KwRef
                    | TokenKind::KwStructure
                    | TokenKind::KwFunction
                    | TokenKind::KwEither
                    | TokenKind::KwAlias
                    | TokenKind::KwExtern
                    | TokenKind::KwExport
            )
    }

    /// `item`, declared with `thread_local` at `marker`: a global variable,
    /// `E001` for anything else.
    fn as_thread_local(
        &self,
        diags: &mut lilac_error::Diags,
        mut item: Item,
        marker: Span,
    ) -> Result<Item, ErrorGuaranteed> {
        if let ItemKind::Global { thread_local, .. } = &mut item.kind {
            *thread_local = true;
            return Ok(item);
        }
        Err(self.report(
            diags,
            Diagnostic::error(codes::E001, "only a global variable can be `thread_local`")
                .label(marker, true, "this declares no global variable")
                .help("each thread's own value starts from a constant: `name: thread_local Type = constant`, at the top level"),
        ))
    }

    /// What follows a declaration's `name: kind`.
    fn parse_declaration_body(
        &mut self,
        diags: &mut lilac_error::Diags,
        in_object: bool,
        name: String,
        name_span: Span,
        generic_params: Vec<String>,
        mut kind_token: Token,
    ) -> Result<Item, ErrorGuaranteed> {
        // `exclusive scoped structure`: like `scoped` below, `exclusive` is
        // a marker only here. Before a bare `structure` it is an error.
        let is_word =
            |token: &Token, word: &str| token.kind == TokenKind::Ident && token.text == word;
        let exclusive = is_word(&kind_token, "exclusive")
            && (is_word(self.peek(), "scoped") || self.peek().kind == TokenKind::KwStructure);
        if exclusive {
            let word = std::mem::replace(&mut kind_token, self.bump());
            if kind_token.kind == TokenKind::KwStructure {
                self.report(
                    diags,
                    Diagnostic::error(codes::E001, "only a scoped structure can be `exclusive`")
                        .label(word.span, true, "an ordinary structure borrows nothing")
                        .suggest(word.span, "exclusive scoped"),
                );
            }
        }
        // `scoped structure`: `scoped` is a marker only before `structure`,
        // so it stays a valid name everywhere else.
        let scoped = kind_token.kind == TokenKind::Ident
            && kind_token.text == "scoped"
            && self.peek().kind == TokenKind::KwStructure;
        // `tagless either`, the same way before `either`.
        let tagless = kind_token.kind == TokenKind::Ident
            && kind_token.text == "tagless"
            && self.peek().kind == TokenKind::KwEither;
        if scoped || tagless {
            kind_token = self.bump();
        }
        if tagless {
            return self.parse_either(diags, name, name_span, generic_params, true);
        }
        if let Some(kind) = self.old_type_keyword(&kind_token) {
            let keyword = if kind == TokenKind::KwStructure {
                "structure"
            } else {
                "either"
            };
            self.report(
                diags,
                Diagnostic::error(
                    codes::E001,
                    format!(
                        "`{}` is not a keyword; a type is declared with `{keyword}`",
                        kind_token.text
                    ),
                )
                .label(kind_token.span, true, String::new())
                .fix(kind_token.span, keyword, format!("write `{keyword}`")),
            );
            self.recover();
            // The body still parses, so the rest of the file does too.
            kind_token.kind = kind;
        }
        let kind = match kind_token.kind {
            // `assembly function`: `assembly` is a word only before `function`.
            TokenKind::Ident
                if kind_token.text == "assembly" && self.peek().kind == TokenKind::KwFunction =>
            {
                self.bump();
                let decl = self.parse_func_rest(diags, Form::Assembly, generic_params)?;
                ItemKind::Func(Arc::new(decl))
            }
            TokenKind::KwFunction => {
                let decl = self.parse_func_rest(diags, Form::Code, generic_params)?;
                ItemKind::Func(Arc::new(decl))
            }
            TokenKind::KwExtern | TokenKind::KwExport => {
                self.parse_extern_rest(diags, &kind_token, generic_params)?
            }
            TokenKind::KwAlias => self.parse_alias_rest(diags, &name, name_span, generic_params)?,
            TokenKind::KwStructure => {
                let members = self.parse_object_members(diags)?;
                return Ok(Item {
                    doc: None,
                    span: join_spans(name_span, self.prev_span()),
                    name,
                    kind: ItemKind::Object {
                        members,
                        scoped,
                        exclusive,
                        generic_params,
                        generic_spans: Vec::new(),
                        generic_types: Vec::new(),
                    },
                });
            }
            _ => {
                return self.parse_item_tail(
                    diags,
                    name,
                    name_span,
                    generic_params,
                    kind_token,
                    in_object,
                )
            }
        };
        Ok(Item {
            doc: None,
            span: join_spans(name_span, self.prev_span()),
            name,
            kind,
        })
    }

    /// The rest of an `extern` or `export` declaration, after its keyword
    /// (`kind_token`): an optional link name, then `function` and the rest.
    fn parse_extern_rest(
        &mut self,
        diags: &mut lilac_error::Diags,
        kind_token: &Token,
        generic_params: Vec<String>,
    ) -> Result<ItemKind, ErrorGuaranteed> {
        let is_export = kind_token.kind == TokenKind::KwExport;
        let keyword = if is_export { "export" } else { "extern" };
        let link_name = if self.peek().kind == TokenKind::StringLit {
            let token = self.bump();
            match String::from_utf8(token.bytes) {
                Ok(name) if !name.is_empty() && !name.contains('\0') => Some(name),
                _ => {
                    return Err(self.err(
                        diags,
                        token.span,
                        &format!("an `{keyword}` link name must be non-empty UTF-8 with no NUL"),
                    ))
                }
            }
        } else {
            None
        };
        let after = format!("`function` after `{keyword}`");
        self.expect(diags, TokenKind::KwFunction, &after)?;
        let form = if is_export { Form::Code } else { Form::Extern };
        let mut decl = self.parse_func_rest(diags, form, generic_params)?;
        decl.is_export = is_export;
        decl.link_name = link_name;
        Ok(ItemKind::Func(Arc::new(decl)))
    }

    /// The keyword `token` meant if it is `object` or `enum` (the keywords
    /// before `structure` and `either`) opening a body.
    fn old_type_keyword(&self, token: &Token) -> Option<TokenKind> {
        if token.kind != TokenKind::Ident || self.peek().kind != TokenKind::LBrace {
            return None;
        }
        match token.text.as_str() {
            "object" => Some(TokenKind::KwStructure),
            "enum" => Some(TokenKind::KwEither),
            _ => None,
        }
    }

    /// The type after `name: alias`. An alias is not a
    /// hook (but `@condition`, which names the type of conditions), and
    /// names a type rather than a reference: `ref` goes where the alias is
    /// used.
    fn parse_alias_rest(
        &mut self,
        diags: &mut lilac_error::Diags,
        name: &str,
        name_span: Span,
        generic_params: Vec<String>,
    ) -> Result<ItemKind, ErrorGuaranteed> {
        // The type is read first, so the next item parses after an error.
        let ty = self.parse_type(diags);
        self.part(Part::Type);
        if name.starts_with('@') && name != "@condition" {
            return Err(self.err(diags, name_span, "a hook is a function, not an alias"));
        }
        if name.starts_with('@') && !generic_params.is_empty() {
            return Err(self.err(
                diags,
                name_span,
                "the type of conditions is one type, so `@condition` takes no generic parameters",
            ));
        }
        if ty.is_ref {
            return Err(self.err(
                diags,
                ty.span,
                "an alias names a type, not a reference; write `ref` where the alias is used",
            ));
        }
        Ok(ItemKind::Alias {
            ty,
            generic_params,
            generic_spans: Vec::new(),
            generic_types: Vec::new(),
        })
    }

    /// What follows `name: either` (or `name: tagless either`): the tag
    /// type `(T)`, then the body. A tagless either has no tag, so a tag
    /// type or a tag number on one is an error (the body still parses).
    fn parse_either(
        &mut self,
        diags: &mut lilac_error::Diags,
        name: String,
        name_span: Span,
        generic_params: Vec<String>,
        tagless: bool,
    ) -> Result<Item, ErrorGuaranteed> {
        // `either(@bit32) { … }`: the tag's type.
        let tag_type = if self.peek().kind == TokenKind::LParen {
            let open = self.bump();
            let ty = self.parse_type(diags);
            self.part(Part::Type);
            self.expect(diags, TokenKind::RParen, "`)` after the tag type")?;
            if tagless {
                self.report(
                    diags,
                    Diagnostic::error(codes::E001, "a `tagless either` has no tag type")
                        .label(
                            join_spans(open.span, self.prev_span()),
                            true,
                            "no tag to type",
                        )
                        .help("remove the `(…)`, or remove `tagless` to keep a tag"),
                );
                None
            } else {
                Some(ty)
            }
        } else {
            None
        };
        let (mut variants, members) = self.parse_enum_body(diags)?;
        if tagless {
            for variant in &mut variants {
                if let Some(tag) = variant.tag.take() {
                    self.report(
                        diags,
                        Diagnostic::error(codes::E001, "a `tagless either` has no tag numbers")
                            .label(tag.span(), true, "no tag to number")
                            .help("remove the `= …`, or remove `tagless` to keep a tag"),
                    );
                }
            }
        }
        Ok(Item {
            doc: None,
            span: join_spans(name_span, self.prev_span()),
            name,
            kind: ItemKind::Enum {
                variants,
                members,
                tag_type,
                tagless,
                generic_params,
                generic_spans: Vec::new(),
                generic_types: Vec::new(),
            },
        })
    }

    pub(crate) fn parse_item_tail(
        &mut self,
        diags: &mut lilac_error::Diags,
        name: String,
        name_span: Span,
        generic_params: Vec<String>,
        kind_token: Token,
        in_object: bool,
    ) -> Result<Item, ErrorGuaranteed> {
        if kind_token.kind == TokenKind::KwEither {
            self.parse_either(diags, name, name_span, generic_params, false)
        } else {
            let first = self.last_read();
            let mut ty = self.parse_type_starting(diags, kind_token)?;
            self.done(NodeKind::Type, first);
            self.part(Part::Type);
            if self.peek().kind == TokenKind::FatArrow {
                self.bump();
                let value = self.parse_expr(diags)?;
                self.part(Part::Value);
                return self.const_item(diags, name, name_span, &generic_params, ty, value, true);
            }
            if self.peek().kind == TokenKind::Eq {
                let eq = self.bump();
                let value = self.parse_expr(diags)?;
                self.part(Part::Value);
                if in_object {
                    return Err(self.report(
                        diags,
                        Diagnostic::error(codes::E001, "a type's body declares no globals")
                            .label(eq.span, true, "`=` declares a global only at the top level")
                            .help(format!(
                                "write `{name}: Type => value` for a constant, or move the global to the top level"
                            )),
                    ));
                }
                return self.const_item(diags, name, name_span, &generic_params, ty, value, false);
            }
            if !in_object && self.at_decl_shorthand() {
                let value = self.parse_decl_shorthand(diags, &mut ty)?;
                self.part(Part::Value);
                return self.const_item(diags, name, name_span, &generic_params, ty, value, false);
            }
            if !in_object {
                // `name: Type` at the top level: a zeroed global.
                if !generic_params.is_empty() {
                    return Err(self.err(
                        diags,
                        name_span,
                        "only `structure`, `function`, and `either` declarations take generic parameters",
                    ));
                }
                return Ok(Item {
                    doc: None,
                    span: join_spans(name_span, ty.span),
                    name,
                    kind: ItemKind::Global {
                        ty,
                        value: None,
                        thread_local: false,
                    },
                });
            }
            if !generic_params.is_empty() {
                return Err(self.err(diags, name_span, "fields take no generic parameters"));
            }
            Ok(Item {
                doc: None,
                span: join_spans(name_span, ty.span),
                name,
                kind: ItemKind::Field { ty },
            })
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn const_item(
        &self,
        diags: &mut lilac_error::Diags,
        name: String,
        name_span: Span,
        generic_params: &[String],
        ty: Type,
        value: Expr,
        is_inline: bool,
    ) -> Result<Item, ErrorGuaranteed> {
        if !generic_params.is_empty() {
            return Err(self.err(
                diags,
                name_span,
                "only `structure`, `function`, and `either` declarations take generic parameters",
            ));
        }
        let span = join_spans(name_span, value.span());
        let kind = if is_inline {
            ItemKind::Const {
                ty,
                value: Arc::new(value),
            }
        } else {
            ItemKind::Global {
                ty,
                value: Some(Arc::new(value)),
                thread_local: false,
            }
        };
        Ok(Item {
            span,
            name,
            kind,
            doc: None,
        })
    }

    /// Whether a declaration begins here with its `:`. When a name and another `:` are behind that, it is
    /// one too many.
    pub(crate) fn lacks_name(&self) -> bool {
        if self.peek().kind != TokenKind::Colon {
            return false;
        }
        let kind = self.peek_at(1).kind;
        let is_declared = starts_type(kind)
            || matches!(
                kind,
                TokenKind::KwStructure
                    | TokenKind::KwEither
                    | TokenKind::KwAlias
                    | TokenKind::KwExtern
            );
        let mut behind = if kind == TokenKind::At { 2 } else { 1 };
        behind += usize::from(self.peek_at(behind).kind == TokenKind::Ident);
        let mut depth = 0usize;
        loop {
            match self.peek_at(behind).kind {
                TokenKind::LBracket => depth += 1,
                TokenKind::RBracket if depth > 0 => depth -= 1,
                TokenKind::Eof => break,
                _ if depth == 0 => break,
                _ => {}
            }
            behind += 1;
        }
        is_declared && self.peek_at(behind).kind != TokenKind::Colon
    }

    pub(crate) fn parse_item_name(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<(String, Span), ErrorGuaranteed> {
        if self.peek().kind == TokenKind::At {
            let at = self.bump();
            let ident = self.expect(diags, TokenKind::Ident, "hook name after `@`")?;
            self.name_done(self.read_before(self.last_read()));
            let name = format!("@{}", ident.text);
            return Ok((name, join_spans(at.span, ident.span)));
        }
        if self.lacks_name() {
            self.name_is_missing(diags, "declaration name");
            return Ok((String::new(), self.peek().span));
        }
        let ident = self.expect(diags, TokenKind::Ident, "declaration name")?;
        self.name_done(self.last_read());
        let span = ident.span;
        Ok((ident.text, span))
    }

    /// `[T, N: Int]`: generic parameters, or none. `T` takes a type, and `N` a
    /// value of the type after it.
    pub(crate) fn parse_generic_params(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<GenericParams, ErrorGuaranteed> {
        let mut params = GenericParams::default();
        if self.peek().kind != TokenKind::LBracket {
            return Ok(params);
        }
        self.bump();
        loop {
            let first = self.pos;
            let ident = self.expect(diags, TokenKind::Ident, "generic parameter name")?;
            self.name_done(first);
            params.names.push(ident.text);
            params.spans.push(ident.span);
            let ty = if self.peek().kind == TokenKind::Colon {
                self.bump();
                let ty = self.parse_type_inner(diags)?;
                self.part(Part::Type);
                Some(ty)
            } else {
                None
            };
            params.types.push(ty);
            self.done(NodeKind::Generic, first);
            self.part(Part::GenericParameter);

            match self.peek().kind {
                TokenKind::Comma => {
                    self.bump();
                }
                TokenKind::RBracket => {
                    self.bump();
                    return Ok(params);
                }
                _ => {
                    return Err(self.expected(
                        diags,
                        self.peek(),
                        "`,` or `]` in generic parameter list",
                    ));
                }
            }
        }
    }

    pub(crate) fn parse_using(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Item, ErrorGuaranteed> {
        let using = self.bump();
        let path_start = self.pos;
        let relative = self.peek().kind == TokenKind::Star;
        if relative {
            self.bump();
            self.expect(diags, TokenKind::Dot, "`.` after `*` in a relative `using`")?;
        }
        let first = self.expect(diags, TokenKind::Ident, "folder name after `using`")?;
        let mut path = first.text;
        let mut end = first.span;
        let mut segments = vec![first.span];
        while self.peek().kind == TokenKind::Dot {
            self.bump();
            let segment = self.expect(diags, TokenKind::Ident, "folder name after `.`")?;
            path.push('.');
            path.push_str(&segment.text);
            end = segment.span;
            segments.push(segment.span);
        }
        self.name_done(path_start);
        let alias = if self.peek().kind == TokenKind::KwAs {
            self.bump();
            let name = self.expect(diags, TokenKind::Ident, "alias name after `as`")?;
            self.done(NodeKind::Name, self.last_read());
            self.part(Part::Alias);
            end = name.span;
            Some((name.text, name.span))
        } else {
            None
        };
        Ok(Item {
            doc: None,
            span: join_spans(using.span, end),
            name: path.clone(),
            kind: ItemKind::Using {
                path,
                relative,
                alias,
                segments,
            },
        })
    }

    pub(crate) fn parse_private_block(
        &mut self,
        diags: &mut lilac_error::Diags,
        in_object: bool,
    ) -> Result<Item, ErrorGuaranteed> {
        let keyword = self.bump();
        let items = self.parse_item_block(diags, in_object, "`private` block")?;
        self.part(Part::Body);
        Ok(Item {
            doc: None,
            span: join_spans(keyword.span, self.prev_span()),
            name: String::new(),
            kind: ItemKind::Private { items },
        })
    }

    /// `{ items }`, recovering past broken items; `what` names the block
    /// for errors.
    fn parse_item_block(
        &mut self,
        diags: &mut lilac_error::Diags,
        in_object: bool,
        what: &str,
    ) -> Result<Vec<Item>, ErrorGuaranteed> {
        let first = self.pos;
        let recoveries = self.recoveries;
        let open = self.expect(diags, TokenKind::LBrace, &format!("`{{` to open {what}"))?;
        let mut items = Vec::new();
        while self.peek().kind != TokenKind::RBrace {
            if self.peek().kind == TokenKind::Eof {
                return Err(self.unclosed(diags, &open, what, self.peek()));
            }
            items.push(self.parse_item_or_skip(diags, in_object));
        }
        self.close(diags, &open, recoveries, what);
        self.done(NodeKind::Items, first);
        Ok(items)
    }

    /// A top-level `if` chain or `match` over items, or an `if` around hooks
    /// in a type, one nesting level.
    fn parse_conditional_item(
        &mut self,
        diags: &mut lilac_error::Diags,
        in_object: bool,
    ) -> Result<Item, ErrorGuaranteed> {
        let start = self.peek().span;
        self.nested(
            diags,
            Self::skip_stmt,
            |span| Item {
                doc: None,
                name: String::new(),
                kind: ItemKind::Error { function: false },
                span,
            },
            |p, diags| {
                let conditional = if p.peek().kind == TokenKind::KwIf {
                    p.parse_item_if(diags, in_object)?
                } else {
                    p.parse_item_match(diags)?
                };
                Ok(Item {
                    doc: None,
                    name: String::new(),
                    kind: ItemKind::Conditional(conditional),
                    span: join_spans(start, p.prev_span()),
                })
            },
        )
    }

    /// `if a { items } else if b { items } else { items }`; in a type, with
    /// no `else`.
    fn parse_item_if(
        &mut self,
        diags: &mut lilac_error::Diags,
        in_object: bool,
    ) -> Result<Conditional, ErrorGuaranteed> {
        let mut arms = Vec::new();
        let mut els = None;
        let mut starts = Vec::new();
        loop {
            starts.push(self.pos);
            let keyword = self.bump();
            let cond = self.parse_head(diags, "a condition after `if`");
            if matches!(cond, Expr::Error { .. }) {
                self.wrong_header();
            }
            self.part(Part::Condition);
            let items = self.parse_item_block(diags, in_object, "`if` items")?;
            self.part(Part::Body);
            arms.push(ItemArm {
                test: ArmTest::If(cond),
                items,
                span: join_spans(keyword.span, self.prev_span()),
            });
            if self.peek().kind != TokenKind::KwElse {
                break;
            }
            if in_object {
                return Err(self.err(
                    diags,
                    self.peek().span,
                    "an `if` around a hook has no `else`: where it is false, the hook is not there",
                ));
            }
            self.bump();
            if self.peek().kind != TokenKind::KwIf {
                els = Some(self.parse_item_block(diags, false, "`else` items")?);
                self.part(Part::Else);
                break;
            }
        }
        // Each `if` behind an `else` is in the one before it; the first is the item.
        for first in starts.into_iter().skip(1).rev() {
            self.done(NodeKind::If, first);
            self.part(Part::Else);
        }
        Ok(Conditional {
            scrutinee: None,
            arms,
            els,
        })
    }

    /// `match s { .A { items } .B => item } else { items }`.
    fn parse_item_match(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Conditional, ErrorGuaranteed> {
        self.bump();
        let scrutinee = self.parse_head(diags, "a value after `match`");
        if matches!(scrutinee, Expr::Error { .. }) {
            self.wrong_header();
        }
        self.part(Part::Value);
        let first = self.pos;
        let recoveries = self.recoveries;
        let open = self.expect(diags, TokenKind::LBrace, "`{` to open match arms")?;
        let mut arms = Vec::new();
        while self.peek().kind != TokenKind::RBrace {
            if self.peek().kind == TokenKind::Eof {
                return Err(self.unclosed(diags, &open, "match", self.peek()));
            }
            let arm = self.pos;
            let (pattern, start) = self.parse_match_pattern(diags).unwrap_or_else(|_| {
                self.wrong_header();
                self.skip_pattern(arm)
            });
            let pattern_span = join_spans(start, self.prev_span());
            let is_behind = !matches!(
                self.peek().kind,
                TokenKind::FatArrow | TokenKind::LBrace | TokenKind::RBrace | TokenKind::Eof
            );
            if is_behind && !self.peek().newline_before {
                // Something else is behind the pattern: that is the mistake, and the items are read.
                if !self.header_is_wrong {
                    self.expected(diags, self.peek(), "`=>` or `{` for match arm items");
                }
                self.wrong_header();
                self.skip_on_line(arm, &[TokenKind::FatArrow]);
            }
            let items = match self.peek().kind {
                TokenKind::FatArrow if self.peek_at(1).kind == TokenKind::LBrace => {
                    self.bump();
                    self.parse_item_block(diags, false, "match arm items")?
                }
                TokenKind::FatArrow => {
                    self.bump();
                    vec![self.parse_item(diags, false)?]
                }
                TokenKind::LBrace => self.parse_item_block(diags, false, "match arm items")?,
                // A tag still being typed: an arm with no items (an empty
                // tag already reported).
                _ if matches!(&pattern, MatchPattern::Tag { .. }) => {
                    if matches!(&pattern, MatchPattern::Tag { name, .. } if !name.is_empty()) {
                        self.expected(diags, self.peek(), "`=>` or `{` for match arm items");
                        self.recover();
                    }
                    Vec::new()
                }
                _ => {
                    return Err(self.expected(
                        diags,
                        self.peek(),
                        "`=>` or `{` for match arm items",
                    ))
                }
            };
            self.part(Part::Body);
            self.done(NodeKind::Arm, arm);
            arms.push(ItemArm {
                test: ArmTest::Pattern(pattern, pattern_span),
                items,
                span: join_spans(start, self.prev_span()),
            });
        }
        self.close(diags, &open, recoveries, "match");
        self.done(NodeKind::Arms, first);
        self.part(Part::Body);
        let els = if self.peek().kind == TokenKind::KwElse {
            self.bump();
            let els = self.parse_item_block(diags, false, "`else` items")?;
            self.part(Part::Else);
            Some(els)
        } else {
            None
        };
        Ok(Conditional {
            scrutinee: Some(scrutinee),
            arms,
            els,
        })
    }

    pub(crate) fn parse_object_members(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Vec<Item>, ErrorGuaranteed> {
        let first = self.pos;
        let recoveries = self.recoveries;
        let open = self.expect(diags, TokenKind::LBrace, "`{` to open structure body")?;
        let mut members = Vec::new();
        while self.peek().kind != TokenKind::RBrace {
            if self.peek().kind == TokenKind::Eof {
                return Err(self.unclosed(diags, &open, "structure body", self.peek()));
            }
            members.push(self.parse_item_or_skip(diags, true));
        }
        self.close(diags, &open, recoveries, "structure body");
        self.done(NodeKind::Members, first);
        self.part(Part::Body);
        Ok(members)
    }

    /// Whether what starts here in an `either` can't be a variant.
    fn at_enum_member(&self) -> bool {
        matches!(
            self.peek().kind,
            TokenKind::At | TokenKind::KwPrivate | TokenKind::KwIf | TokenKind::KwMatch
        ) || (self.peek().kind == TokenKind::Ident && self.peek_at(1).kind == TokenKind::LBracket)
            || (self.peek().kind == TokenKind::Ident
                && self.peek_at(1).kind == TokenKind::Colon
                && matches!(
                    self.peek_at(2).kind,
                    TokenKind::KwStructure | TokenKind::KwEither | TokenKind::KwAlias
                ))
            || (self.peek().kind == TokenKind::Ident
                && self.peek_at(1).kind == TokenKind::Colon
                && matches!(self.peek_at(2).text.as_str(), "object" | "enum")
                && self.peek_at(3).kind == TokenKind::LBrace)
    }

    /// Parses an enum body: variants (`One`, `Some: T`) interleaved with
    /// members. A member is a hook (`@name: ...`), a `private { ... }` block,
    /// a generic declaration (`name[T]: ...`), a nested `structure`/`either`
    /// (rejected by the resolver, `E036`), a `function` with a body, or a
    /// constant (`name: Type => value`); any other `name: Type` is a
    /// payload variant.
    pub(crate) fn parse_enum_body(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<(Vec<EnumVariant>, Vec<Item>), ErrorGuaranteed> {
        let first = self.pos;
        let recoveries = self.recoveries;
        let open = self.expect(diags, TokenKind::LBrace, "`{` to open either body")?;
        let mut variants = Vec::new();
        let mut members = Vec::new();
        while self.peek().kind != TokenKind::RBrace {
            if self.peek().kind == TokenKind::Eof {
                return Err(self.unclosed(diags, &open, "either body", self.peek()));
            }
            let is_nameless = self.lacks_name() && !self.is_nameless_variant();
            let is_member = is_nameless || self.at_enum_member();
            if is_member {
                members.push(self.parse_item_or_skip(diags, true));
                continue;
            }
            let (before, place) = (self.pos, self.place());
            if self
                .parse_variant(diags, &mut variants, &mut members)
                .is_err()
            {
                self.recover();
                self.synchronize(diags, before);
                if self.place() == place {
                    self.step();
                }
                self.done(NodeKind::Error, before);
            }
            if self.peek().kind == TokenKind::Comma {
                self.bump();
            }
        }
        self.close(diags, &open, recoveries, "either body");
        self.done(NodeKind::Members, first);
        self.part(Part::Body);
        Ok((variants, members))
    }

    /// Whether a variant begins here with the `:` before its type.
    fn is_nameless_variant(&self) -> bool {
        let is_type = |kind| starts_type(kind) && kind != TokenKind::KwFunction;
        self.lacks_name() && is_type(self.peek_at(1).kind)
    }

    /// A variant, or a method or constant that begins like one.
    fn parse_variant(
        &mut self,
        diags: &mut lilac_error::Diags,
        variants: &mut Vec<EnumVariant>,
        members: &mut Vec<Item>,
    ) -> Result<(), ErrorGuaranteed> {
        let doc = self.peek().doc.clone();
        let start = self.pos;
        if self.is_nameless_variant() {
            let around = self.header_is_wrong;
            self.name_is_missing(diags, "variant name");
            self.header_is_wrong = around;
            self.bump();
            self.parse_type(diags);
            self.part(Part::Type);
            if self.peek().kind == TokenKind::Eq {
                self.bump();
                self.parse_expr(diags)?;
                self.part(Part::Value);
            }
            self.done(NodeKind::Variant, start);
            return Ok(());
        }
        let ident = self.expect(diags, TokenKind::Ident, "variant name")?;
        let name_span = ident.span;
        self.name_done(start);
        // `name: function (…) … { … }` is a method, never a payload: a
        // function payload is a `ref function`.
        if self.peek().kind == TokenKind::Colon && self.peek_at(1).kind == TokenKind::KwFunction {
            self.bump();
            self.bump();
            let around = std::mem::replace(&mut self.header_is_wrong, false);
            let decl = self.parse_func_rest(diags, Form::Code, Vec::new());
            let is_wrong = std::mem::replace(&mut self.header_is_wrong, around);
            let mut decl = decl?;
            decl.add_implicit();
            self.done(NodeKind::Function, start);
            if is_wrong {
                self.failed_header = Some((ident.text, true));
                members.push(self.error_item(start));
                return Ok(());
            }
            members.push(Item {
                doc,
                name: ident.text,
                kind: ItemKind::Func(Arc::new(decl)),
                span: join_spans(name_span, self.prev_span()),
            });
            return Ok(());
        }
        let payload = if self.peek().kind == TokenKind::Colon {
            self.bump();
            let ty = self.parse_type(diags);
            self.part(Part::Type);
            Some(ty)
        } else {
            None
        };
        // `NAME: Type => value` is a constant, not a variant.
        if let Some(ty) = payload
            .as_ref()
            .filter(|_| self.peek().kind == TokenKind::FatArrow)
        {
            self.bump();
            let value = self.parse_expr(diags)?;
            self.part(Part::Value);
            self.done(NodeKind::Constant, start);
            let mut item =
                self.const_item(diags, ident.text, name_span, &[], ty.clone(), value, true)?;
            item.doc = doc;
            members.push(item);
            return Ok(());
        }
        // `QUIT = 0x100`: the variant's tag number.
        let tag = if self.peek().kind == TokenKind::Eq {
            self.bump();
            let tag = self.parse_expr(diags)?;
            self.part(Part::Value);
            Some(tag)
        } else {
            None
        };
        let end = tag.as_ref().map_or_else(
            || payload.as_ref().map_or(name_span, |ty| ty.span),
            Expr::span,
        );
        self.done(NodeKind::Variant, start);
        variants.push(EnumVariant {
            doc,
            name: ident.text,
            payload,
            tag: tag.map(Arc::new),
            span: join_spans(name_span, end),
            name_span,
        });
        Ok(())
    }

    /// Whether something stands between a function's outs and the body that begins on this line. A value
    /// there is the body, and its `=>` is missing.
    fn is_behind_outs(&self) -> bool {
        if matches!(
            self.peek().kind,
            TokenKind::LBrace | TokenKind::FatArrow | TokenKind::KwIf | TokenKind::KwMatch
        ) {
            return false;
        }
        for ahead in 0.. {
            let token = self.peek_at(ahead);
            if token.newline_before || token.kind == TokenKind::Eof {
                break;
            }
            match token.kind {
                TokenKind::FatArrow => return true,
                TokenKind::LBrace => return self.peek_at(ahead + 1).newline_before,
                _ => {}
            }
        }
        false
    }

    /// Notes a mistake before the body of a declaration, which is read on.
    pub(crate) fn wrong_header(&mut self) {
        self.recover();
        self.header_is_wrong = true;
    }

    /// Skips what is wrong in a list of parameters, from the one that began at `first`: up to the `,` or `)`
    /// behind it, or to where the list must have ended.
    fn skip_in_params(&mut self, first: usize, indent: u8) {
        let begin = self.pos;
        let mut depth = 0usize;
        loop {
            let token = self.peek();
            match token.kind {
                TokenKind::Eof
                | TokenKind::LBrace
                | TokenKind::RBrace
                | TokenKind::KwNothing
                | TokenKind::KwElse => break,
                TokenKind::FatArrow if self.peek_at(1).kind != TokenKind::RParen => break,
                TokenKind::Comma | TokenKind::RParen if depth == 0 => break,
                TokenKind::LParen | TokenKind::LBracket => depth += 1,
                TokenKind::RParen | TokenKind::RBracket => depth = depth.saturating_sub(1),
                _ if self.pos > first && self.is_past(indent) => break,
                _ => {}
            }
            self.step();
        }
        self.done(NodeKind::Error, begin);
    }

    /// A function's `(…)`, and whether it ends in `...`. `indent` is how far in the declaration's line begins.
    fn parse_params(
        &mut self,
        diags: &mut lilac_error::Diags,
        form: Form,
        indent: u8,
    ) -> Result<(Vec<Param>, bool), ErrorGuaranteed> {
        if self.peek().kind != TokenKind::LParen && self.peek_at(1).kind == TokenKind::LParen {
            let starts = |token: &Token| token.kind == TokenKind::LParen;
            if self.pass_extra(diags, "`(` to open parameter list", starts) {
                self.wrong_header();
            }
        }
        let open = match self.expect(diags, TokenKind::LParen, "`(` to open parameter list") {
            Ok(open) => open,
            Err(failed) => {
                let next = self.peek();
                let is_there = matches!(
                    next.kind,
                    TokenKind::Ident | TokenKind::KwSelf | TokenKind::RParen | TokenKind::KwNothing
                );
                if !is_there || next.newline_before {
                    return Err(failed);
                }
                self.wrong_header();
                next_or_end(&self.eof, self.tokens.get(self.pos))
            }
        };
        let mut params = Vec::new();
        let mut variadic = false;
        while self.peek().kind != TokenKind::RParen {
            if self.peek().kind == TokenKind::Ellipsis {
                let dots = self.bump();
                if form != Form::Extern {
                    return Err(self.err(
                        diags,
                        dots.span,
                        "only `extern` functions can take `...`",
                    ));
                }
                if self.peek().kind != TokenKind::RParen {
                    let span = self.peek().span;
                    return Err(self.err(diags, span, "`...` must be the last parameter"));
                }
                variadic = true;
                break;
            }
            if self.peek().kind == TokenKind::Eof {
                return Err(self.unclosed(diags, &open, "parameter list", self.peek()));
            }
            if self.header_is_wrong && self.is_past(indent) {
                break;
            }
            let first = self.pos;
            let recoveries = self.recoveries;
            if self.peek().kind == TokenKind::Colon && starts_type(self.peek_at(1).kind) {
                params.push(self.parse_nameless_param(diags));
                if self.peek().kind == TokenKind::Comma {
                    self.bump();
                    continue;
                }
                self.skip_in_params(first, indent);
                if self.peek().kind != TokenKind::Comma {
                    break;
                }
                self.bump();
                continue;
            }
            let is_param = |token: &Token| {
                token.kind == TokenKind::At || Self::is_anonymous_param(token, token)
            };
            if !is_param(self.peek()) && self.pass_extra(diags, "parameter name", is_param) {
                self.wrong_header();
            }
            if let Ok(param) = self.parse_param(diags) {
                params.push(param);
                self.part(Part::Parameter);
            } else {
                self.wrong_header();
            }
            if self.peek().kind == TokenKind::RParen {
                break;
            }
            if self.peek().kind != TokenKind::Comma {
                if self.recoveries == recoveries && !self.header_is_wrong {
                    self.expected(diags, self.peek(), "`,` or `)` in parameter list");
                }
                self.wrong_header();
                if self.peek().kind == TokenKind::Ident
                    && self.peek_at(1).kind == TokenKind::Colon
                    && !self.peek().newline_before
                    && self.pos > first
                {
                    continue;
                }
                self.skip_in_params(first, indent);
                if self.peek().kind != TokenKind::Comma {
                    break;
                }
            }
            self.bump();
        }
        if self.peek().kind == TokenKind::RParen {
            self.bump();
        }
        Ok((fitted(params), variadic))
    }

    pub(crate) fn parse_func_rest(
        &mut self,
        diags: &mut lilac_error::Diags,
        form: Form,
        generic_params: Vec<String>,
    ) -> Result<FuncDecl, ErrorGuaranteed> {
        let is_extern = form != Form::Code;
        let indent = self.line_indent(self.pos.saturating_sub(1));
        let (params, variadic) = self.parse_params(diags, form, indent)?;
        // The rest of the declaration is missing, too.
        let is_over = self.peek().kind == TokenKind::Eof || self.is_past(indent);
        if self.header_is_wrong && is_over && self.peek().kind != TokenKind::LBrace {
            return Ok(FuncDecl {
                generic_params,
                generic_spans: Vec::new(),
                generic_types: Vec::new(),
                params,
                returns: Vec::new(),
                failures: None,
                never: false,
                body: None,
                is_extern,
                is_export: false,
                link_name: None,
                variadic,
                assembly: None,
                implicit: 0,
                closures: Vec::new(),
            });
        }
        let never = self.parse_never(diags)?;
        let (returns, failures) = if never {
            (Vec::new(), None)
        } else {
            self.parse_returns(diags)?
        };
        let (body, assembly, closures) = if form == Form::Assembly {
            (None, Some(self.parse_assembly_lines(diags)?), Vec::new())
        } else {
            if !is_extern && !self.header_is_wrong && self.is_behind_outs() {
                self.expected(diags, self.peek(), "`{` or `=>` for function body");
                self.wrong_header();
            }
            if self.header_is_wrong {
                self.skip_on_line(self.pos.saturating_sub(1), &[TokenKind::FatArrow]);
            }
            let (body, closures) = self.with_closures(|p| p.parse_func_body(diags, is_extern));
            (body?, None, closures)
        };
        // The last node of one without is its out.
        if body.is_some() || assembly.is_some() {
            self.part(Part::Body);
        }
        Ok(FuncDecl {
            generic_params,
            generic_spans: Vec::new(),
            generic_types: Vec::new(),
            params,
            returns,
            failures,
            never,
            body,
            is_extern,
            is_export: false,
            link_name: None,
            variadic,
            assembly,
            implicit: 0,
            closures,
        })
    }

    /// What `parse`, which reads a body, gives, with the closures in it.
    pub(crate) fn with_closures<T>(
        &mut self,
        parse: impl FnOnce(&mut Self) -> T,
    ) -> (T, Vec<Closure>) {
        let outer = std::mem::take(&mut self.closures);
        let parsed = parse(self);
        (parsed, std::mem::replace(&mut self.closures, outer))
    }

    /// An `assembly` function's body: `{`, one string literal per line,
    /// `}`.
    fn parse_assembly_lines(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Vec<AssemblyLine>, ErrorGuaranteed> {
        let first = self.pos;
        let open = self.expect(diags, TokenKind::LBrace, "`{` to open the assembly")?;
        let mut lines = Vec::new();
        while self.peek().kind == TokenKind::StringLit {
            let token = self.bump();
            self.done(NodeKind::Text, self.last_read());
            match String::from_utf8(token.bytes) {
                Ok(text) if !text.contains(['\0', '\n', '\r']) => lines.push(AssemblyLine {
                    text,
                    span: token.span,
                }),
                _ => {
                    return Err(self.err(
                        diags,
                        token.span,
                        "an assembly line is UTF-8 with no NUL or line break",
                    ))
                }
            }
        }
        match self.peek().kind {
            TokenKind::RBrace => {
                self.bump();
                self.done(NodeKind::Block, first);
            }
            TokenKind::Eof => return Err(self.unclosed(diags, &open, "assembly", self.peek())),
            _ => {
                return Err(self.expected(
                    diags,
                    self.peek(),
                    "a string (one line of assembly) or `}`",
                ))
            }
        }
        if lines.is_empty() {
            return Err(self.err(
                diags,
                open.span,
                "an `assembly` function needs at least one line",
            ));
        }
        Ok(lines)
    }

    /// Parses a function body (`{ ... }` or `=> expr`); `extern` declarations
    /// have none.
    pub(crate) fn parse_func_body(
        &mut self,
        diags: &mut lilac_error::Diags,
        is_extern: bool,
    ) -> Result<Option<FuncBody>, ErrorGuaranteed> {
        let has_body = matches!(self.peek().kind, TokenKind::LBrace | TokenKind::FatArrow);
        if is_extern {
            if has_body {
                let span = self.peek().span;
                return Err(self.err(diags, span, "`extern` declarations have no body"));
            }
            return Ok(None);
        }
        match self.peek().kind {
            TokenKind::LBrace => Ok(Some(FuncBody::Block(self.parse_block(diags)?))),
            TokenKind::FatArrow => {
                self.bump();
                if self.peek().kind == TokenKind::FatArrow {
                    self.pass_extra(diags, "expression", |token| starts_expression(token.kind));
                }
                Ok(Some(FuncBody::Inline(self.parse_expr(diags)?)))
            }
            // `name: function (…) …` with no body is most likely meant to
            // hold a function, which is a `ref function` (`E077`).
            _ => {
                let found = self.peek();
                let is_there = starts_expression(found.kind)
                    && !self.is_past(self.line_indent(self.pos.saturating_sub(1)));
                let failed = Err(self.report(
                    diags,
                    Diagnostic::error(
                        codes::E001,
                        format!(
                            "expected `{{` or `=>` for function body, found {}",
                            found.describe()
                        ),
                    )
                    .label(found.span, true, String::new())
                    .help(
                        "a function needs a body; a field or global that holds a function \
                         is a `ref function (…) …`",
                    ),
                ));
                if !is_there {
                    return failed;
                }
                // Only the `=>` is missing.
                self.recover();
                Ok(Some(FuncBody::Inline(self.parse_expr(diags)?)))
            }
        }
    }

    /// `: Type` in a list of parameters.
    fn parse_nameless_param(&mut self, diags: &mut lilac_error::Diags) -> Param {
        let first = self.pos;
        self.name_is_missing(diags, "parameter name");
        self.bump();
        let ty = self.parse_type(diags);
        self.part(Part::Type);
        self.done(NodeKind::Slot, first);
        self.part(Part::Parameter);
        Param {
            name: String::new(),
            span: ty.span,
            ty,
        }
    }

    pub(crate) fn parse_param(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Param, ErrorGuaranteed> {
        let first = self.pos;
        let param = self.parse_param_body(diags)?;
        self.part(Part::Type);
        self.done(NodeKind::Slot, first);
        Ok(param)
    }

    fn parse_param_body(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<Param, ErrorGuaranteed> {
        if self.peek().kind == TokenKind::At
            || Self::is_anonymous_param(self.peek(), self.peek_at(1))
        {
            let ty = self.parse_type(diags);
            let span = ty.span;
            return Ok(Param {
                name: String::new(),
                ty,
                span,
            });
        }
        let name = match self.peek().kind {
            TokenKind::Ident | TokenKind::KwSelf => self.bump_name(),
            _ => {
                return Err(self.expected(diags, self.peek(), "parameter name"));
            }
        };
        self.expect(diags, TokenKind::Colon, "`:` after parameter name")?;
        let ty = self.parse_type(diags);
        let span = join_spans(name.span, ty.span);
        Ok(Param {
            name: name.text,
            ty,
            span,
        })
    }

    /// Whether `first` starts an anonymous type (`@bit8`, `ref T`, `self`)
    /// rather than a `name:` slot, given the token after it.
    pub(crate) fn is_anonymous_param(first: &Token, second: &Token) -> bool {
        matches!(
            first.kind,
            TokenKind::Ident | TokenKind::KwRef | TokenKind::KwSelf | TokenKind::KwUnknown
        ) && second.kind != TokenKind::Colon
    }

    /// Whether the outs are `never` (contextual: `never: T` is a slot, and
    /// `never.T` a path), which it then takes.
    fn parse_never(&mut self, diags: &mut lilac_error::Diags) -> Result<bool, ErrorGuaranteed> {
        if !self.at_never() {
            return Ok(false);
        }
        self.bump();
        if self.peek().kind == TokenKind::KwElse {
            // Read and left out, so the rest parses.
            let start = self.bump().span;
            self.parse_out_slots(diags, Part::Failure)?;
            self.err(
                diags,
                join_spans(start, self.prev_span()),
                "a function that never returns has no failure outs",
            );
        }
        Ok(true)
    }

    /// Whether the next token is the out `never`.
    pub(crate) fn at_never(&self) -> bool {
        let token = self.peek();
        token.kind == TokenKind::Ident
            && token.text == "never"
            && !matches!(
                self.peek_at(1).kind,
                TokenKind::Colon | TokenKind::Dot | TokenKind::LBracket
            )
    }

    /// A signature's outs: the success outs, then, for a function that can
    /// fail, `else` and the failure outs (`else nothing` for none).
    pub(crate) fn parse_returns(
        &mut self,
        diags: &mut lilac_error::Diags,
    ) -> Result<(Vec<Param>, Option<Vec<Param>>), ErrorGuaranteed> {
        let returns = match self.peek().kind {
            TokenKind::LBrace | TokenKind::FatArrow | TokenKind::Eof | TokenKind::KwElse => {
                Vec::new()
            }
            _ => self.parse_out_slots(diags, Part::Out)?,
        };
        if self.peek().kind != TokenKind::KwElse {
            return Ok((returns, None));
        }
        self.bump();
        if matches!(
            self.peek().kind,
            TokenKind::LBrace | TokenKind::FatArrow | TokenKind::Eof
        ) {
            return Err(self.expected(
                diags,
                self.peek(),
                "failure outs or `nothing` after `else`",
            ));
        }
        let failures = self.parse_out_slots(diags, Part::Failure)?;
        Ok((returns, Some(failures)))
    }

    /// `nothing`, `name: Type` slots separated by commas, or the slots in
    /// parentheses as a function type writes them (no type starts with
    /// `(`, so the two never meet).
    fn parse_out_slots(
        &mut self,
        diags: &mut lilac_error::Diags,
        part: Part,
    ) -> Result<Vec<Param>, ErrorGuaranteed> {
        if matches!(self.peek().kind, TokenKind::KwNothing | TokenKind::LParen) {
            return self.parse_type_outs(diags, part);
        }
        let mut slots = Vec::new();
        loop {
            slots.push(self.parse_param(diags)?);
            self.part(part);
            if self.peek().kind == TokenKind::Comma {
                self.bump();
                continue;
            }
            break;
        }
        Ok(fitted(slots))
    }
}

/// What follows a function's signature.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// A body (`{ … }` or `=> …`).
    Code,
    /// Nothing: an `extern`.
    Extern,
    /// Lines of assembly: an `assembly` function.
    Assembly,
}

/// The token there, or the end of the file.
fn next_or_end(end: &Token, next: Option<&Token>) -> Token {
    next.unwrap_or(end).clone()
}
