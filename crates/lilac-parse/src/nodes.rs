//! The parser's list of what it read ([`Program::nodes`](lilac_ast::Program::nodes)), kept
//! only for who asks. Whatever a function here gets is known to the parser anyway, so a
//! compile pays for a test and nothing else.

use lilac_ast::{Expr, Item, ItemKind, NodeKind, Param, ParsedNode, Part, Stmt, TypeShape};
use lilac_error::Diags;
use lilac_lex::{Token, TokenKind};
use lilac_span::Span;

use crate::{Chain, Parser};

/// Code that is no file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Loose {
    /// Values, each maybe with captures (`-> name: Type`).
    Values,
    /// Statements.
    Statements,
}

/// A place in the tokens, as a [`ParsedNode`] has it.
fn index(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

impl Parser {
    /// The same parser, which also makes [`Program::nodes`](lilac_ast::Program::nodes).
    #[must_use]
    pub fn with_nodes(mut self) -> Self {
        self.nodes = Some(Vec::new());
        self
    }

    /// [`Program::nodes`](lilac_ast::Program::nodes) of code that is no file: values with `,`
    /// between them, or statements. What can't be read is an error, and the rest is read on.
    pub fn parse_loose(mut self, code: Loose, diags: &mut Diags) -> Vec<ParsedNode> {
        self = self.with_nodes();
        self.pass_strays();
        while self.peek().kind != TokenKind::Eof {
            let first = self.pos;
            self.too_deep_reported = false;
            let read = match code {
                // The names behind it, as after an `if`, are nodes beside it.
                Loose::Values => self
                    .parse_expr(diags)
                    .and_then(|_| self.parse_captures(diags, Part::Capture))
                    .map(|_| ()),
                Loose::Statements => self.parse_stmt(diags).map(|_| ()),
            };
            if read.is_err() {
                self.recover();
                match code {
                    Loose::Values => self.synchronize_args(0),
                    Loose::Statements => self.synchronize_stmt(first),
                }
                if self.pos <= first {
                    self.step();
                }
                self.done(NodeKind::Error, first);
            }
            if matches!(code, Loose::Values) && self.peek().kind == TokenKind::Comma {
                self.bump();
            }
            self.report_strays(diags);
            self.item_recoveries = self.recoveries;
        }
        self.report_strays(diags);
        self.nodes.take().unwrap_or_default()
    }

    /// Behind the last token that was read: braces that were passed over since are of nothing.
    fn end_here(&self) -> usize {
        let mut end = self.pos;
        let is_stray = |at: usize| {
            let token = self.tokens.get(at);
            token.is_some_and(|token| token.kind == TokenKind::StrayBrace)
        };
        while self.braces.is_some() && end > 0 && is_stray(end - 1) {
            end -= 1;
        }
        end
    }

    /// The place of the last token that was read.
    pub(crate) fn last_read(&self) -> usize {
        self.end_here().saturating_sub(1)
    }

    /// Notes that the tokens from `first` to here are a `kind`.
    pub(crate) fn done(&mut self, kind: NodeKind, first: usize) {
        // Broken code is read up to the end of the file, and that is no word of it.
        let end = self.end_here().min(self.tokens.len());
        let is_end = |token: &Token| token.kind == TokenKind::Eof;
        let end = end - usize::from(self.tokens[..end].last().is_some_and(is_end));
        if let Some(nodes) = &mut self.nodes {
            if first < end {
                nodes.push(ParsedNode {
                    kind,
                    part: Part::Item,
                    first: index(first),
                    end: index(end),
                });
            }
        }
    }

    /// Says what the node that ends here is to the one around it.
    pub(crate) fn part(&mut self, part: Part) {
        let end = index(self.end_here());
        if let Some(last) = self.nodes.as_mut().and_then(|nodes| nodes.last_mut()) {
            if last.end == end {
                last.part = part;
            }
        }
    }

    /// Notes that the tokens from `first` to here are the name of what is being read.
    pub(crate) fn name_done(&mut self, first: usize) {
        self.done(NodeKind::Name, first);
        self.part(Part::Name);
    }

    /// Takes a token that is such a name.
    pub(crate) fn bump_name(&mut self) -> Token {
        let token = self.bump();
        self.name_done(self.last_read());
        token
    }

    /// [`Parser::done`] for a link of a chain. One that became an error nests no deeper.
    pub(crate) fn link_done(&mut self, chain: &Chain, kind: NodeKind, first: usize) {
        if !chain.collapsed {
            self.done(kind, first);
        }
    }

    pub(crate) fn expr_done(&mut self, expr: &Expr, first: usize) {
        let kind = match expr {
            Expr::Ident(..) => NodeKind::Name,
            Expr::Number(..) => NodeKind::Number,
            Expr::Str(..) => NodeKind::Text,
            Expr::Char(..) => NodeKind::Character,
            Expr::FString { .. } => NodeKind::Format,
            Expr::Tag(..) => NodeKind::Tag,
            Expr::IfValue { .. } => NodeKind::IfValue,
            Expr::MatchValue { .. } => NodeKind::MatchValue,
            Expr::StructLit { .. } | Expr::Listed { .. } => NodeKind::Build,
            Expr::TypeApp(..) => NodeKind::Type,
            Expr::Closure(..) => NodeKind::Closure,
            // Noted where they were read: what was skipped, and links of a chain
            // ([`Parser::link_done`]).
            Expr::Error { .. }
            | Expr::BinOp { .. }
            | Expr::Cast(..)
            | Expr::Not { .. }
            | Expr::RefOf { .. }
            | Expr::Member { .. }
            | Expr::Call { .. }
            | Expr::Construct { .. }
            | Expr::Instance { .. } => return,
        };
        self.done(kind, first);
    }

    pub(crate) fn stmt_done(&mut self, stmt: &Stmt, first: usize) {
        let kind = match stmt {
            Stmt::Let { .. } | Stmt::MultiLet { .. } => NodeKind::Variable,
            Stmt::Assign { .. } | Stmt::CompoundAssign { .. } => NodeKind::Assign,
            Stmt::If { .. } => NodeKind::If,
            Stmt::Loop { .. } => NodeKind::Loop,
            Stmt::Match { .. } => NodeKind::Match,
            Stmt::Guard { .. } => NodeKind::Guard,
            Stmt::Return { .. } => NodeKind::Return,
            Stmt::Fail { .. } => NodeKind::Fail,
            Stmt::Break { .. } => NodeKind::Break,
            Stmt::Continue { .. } => NodeKind::Continue,
            // Noted where they were read.
            Stmt::Block(_) | Stmt::ExprStmt(_) | Stmt::Error { .. } => return,
        };
        self.done(kind, first);
    }

    pub(crate) fn item_done(&mut self, item: &Item, first: usize) {
        let kind = match &item.kind {
            ItemKind::Using { .. } => NodeKind::Using,
            ItemKind::Private { .. } => NodeKind::Private,
            ItemKind::Test { .. } => NodeKind::Test,
            ItemKind::Func(_) => NodeKind::Function,
            ItemKind::Object { .. } => NodeKind::Structure,
            ItemKind::Enum { .. } => NodeKind::Either,
            ItemKind::Alias { .. } => NodeKind::Alias,
            ItemKind::Const { .. } => NodeKind::Constant,
            ItemKind::Global { .. } => NodeKind::Global,
            ItemKind::Field { .. } => NodeKind::Field,
            ItemKind::Conditional(conditional) => match conditional.scrutinee {
                Some(_) => NodeKind::Match,
                None => NodeKind::If,
            },
            ItemKind::Error { .. } => return,
        };
        self.done(kind, first);
    }

    /// The type just read held what is behind it: it ends at `end` instead, and so does
    /// the slot around it.
    pub(crate) fn shorten_type(&mut self, end: usize) {
        let was = index(self.pos);
        if let Some(nodes) = &mut self.nodes {
            for node in nodes.iter_mut().rev().take_while(|node| node.end == was) {
                node.end = index(end);
            }
        }
    }

    /// Takes the `.name` at `name`, with what is in brackets behind it, off the type just
    /// read, and gives the place where it starts.
    pub(crate) fn split_tag_off(&mut self, name: Span) -> usize {
        let mut at = self.pos;
        while at > 1 && self.tokens[at - 1].span.hi.0 != name.hi.0 {
            at -= 1;
        }
        let first = at.saturating_sub(2);
        if self.nodes.is_none() {
            return first;
        }

        self.shorten_type(first);
        let end = std::mem::replace(&mut self.pos, at);
        self.name_done(at - 1);
        self.done(NodeKind::Tag, first);
        self.part(Part::Callee);
        self.pos = end;
        first
    }

    /// A closure's parameters without a type were read as types without a name; its
    /// tokens start at `first`.
    pub(crate) fn untyped_params_done(&mut self, params: &[Param], first: usize) {
        let first = index(first);
        let Some(nodes) = &mut self.nodes else {
            return;
        };
        for param in params {
            if !matches!(param.ty.shape, TypeShape::Omitted) {
                continue;
            }
            let own = nodes
                .iter_mut()
                .rev()
                .take_while(|node| node.first >= first);
            for node in own {
                let token = self.tokens[node.first as usize].span;
                if node.kind == NodeKind::Type && token.lo == param.span.lo {
                    node.kind = NodeKind::Name;
                    node.part = Part::Name;
                }
            }
        }
    }
}
