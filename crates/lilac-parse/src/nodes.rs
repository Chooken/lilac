//! The parser's list of what it read ([`Program::nodes`](lilac_ast::Program::nodes)), kept
//! only for who asks. Whatever a function here gets is known to the parser anyway, so a
//! compile pays for a test and nothing else.

use lilac_ast::{Expr, Item, ItemKind, NodeKind, Param, ParsedNode, Part, Stmt, TypeShape};
use lilac_error::{Diagnostic, Diags};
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

/// Something that was reported.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Mistake {
    /// What was read from the token `first` to `last` is wrong.
    Of { first: usize, last: usize },
    /// Something is missing before the token `at`. The first `done` nodes were read by then, so
    /// they lack nothing.
    Before { at: usize, done: usize },
}

impl Mistake {
    /// Which of `nodes` it is in: the smallest one, which was done before those around it.
    fn find_in(self, nodes: &[ParsedNode]) -> Option<usize> {
        let is_around = |node: &ParsedNode| {
            let (begin, end) = (node.first as usize, node.end as usize);
            match self {
                Self::Of { first, last } => begin <= first && last < end,
                // What begins at the token was read after it, but for what could not be read.
                Self::Before { at, .. } => {
                    let is_there = begin == at && node.kind == NodeKind::Error;
                    is_there || (begin < at && at <= end)
                }
            }
        };
        let from = match self {
            Self::Of { .. } => 0,
            Self::Before { done, .. } => done,
        };
        let found = nodes[from..].iter().position(is_around)?;
        Some(from + found)
    }
}

impl Parser {
    pub(crate) fn note_mistake(&self, problem: &Diagnostic) {
        let Some(nodes) = &self.nodes else {
            return;
        };
        let Some(label) = problem.labels.iter().find(|label| label.primary) else {
            return;
        };
        let place = label.span;
        let tokens = &self.tokens;
        // The end of the file has no width.
        let is_past = |token: &Token| token.span.hi <= place.lo && token.span.lo < place.lo;
        let first = tokens.partition_point(is_past);
        let behind = tokens.partition_point(|token| token.span.lo < place.hi);
        let is_end = |token: &Token| token.kind == TokenKind::Eof;

        let is_unread = first >= self.pos || tokens.get(first).is_none_or(is_end);
        let mistake = if is_unread {
            Mistake::Before {
                at: first,
                done: nodes.len(),
            }
        } else {
            Mistake::Of {
                first,
                last: behind.saturating_sub(1).max(first),
            }
        };
        self.mistakes.borrow_mut().push(mistake);
    }

    /// Notes that what begins at the `:` here has no name (`what`): it has the mistake, not what is before
    /// it.
    pub(crate) fn name_is_missing(&mut self, diags: &mut Diags, what: &str) {
        self.expected(diags, self.peek(), what);
        self.wrong_header();
        let (first, last) = (self.pos, self.pos);
        if let Some(own) = self.mistakes.get_mut().last_mut() {
            *own = Mistake::Of { first, last };
        }
    }

    /// Forgets all nodes but the first `count`: their code is read again.
    pub(crate) fn keep_nodes(&mut self, count: usize) {
        if let Some(nodes) = &mut self.nodes {
            nodes.truncate(count);
        }
        for mistake in self.mistakes.get_mut() {
            if let Mistake::Before { done, .. } = mistake {
                *done = count.min(*done);
            }
        }
    }

    /// Forgets all nodes that go past the token `line`, where the parser reads on. A mistake that
    /// showed itself later is one before it.
    pub(crate) fn keep_nodes_before(&mut self, line: usize) {
        let Some(nodes) = &mut self.nodes else {
            return;
        };
        nodes.retain(|node| node.end as usize <= line);
        let count = nodes.len();
        for mistake in self.mistakes.get_mut() {
            match mistake {
                Mistake::Before { at, .. } => *at = line.min(*at),
                Mistake::Of { last, .. } if *last >= line => {
                    *mistake = Mistake::Before {
                        at: line,
                        done: count,
                    };
                }
                Mistake::Of { .. } => {}
            }
        }
        self.keep_nodes(count);
    }

    /// The nodes with their mistakes. The last one is the file.
    pub(crate) fn finish_nodes(&mut self) -> Vec<ParsedNode> {
        let Some(mut nodes) = self.nodes.take() else {
            return Vec::new();
        };
        let mut file = ParsedNode {
            kind: NodeKind::File,
            part: Part::Item,
            first: 0,
            end: index(self.tokens.len()),
            has_mistake: false,
        };
        for mistake in self.mistakes.take() {
            let own = mistake.find_in(&nodes);
            own.map_or(&mut file, |own| &mut nodes[own]).has_mistake = true;
        }
        nodes.push(file);
        nodes
    }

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
        self.finish_nodes()
    }

    /// Behind the last token that was read: braces that were passed over since are of nothing.
    fn end_here(&self) -> usize {
        self.end_before(self.pos)
    }

    /// Behind the last token before `end` that is no brace the parser passed over.
    fn end_before(&self, mut end: usize) -> usize {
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
        self.read_before(self.pos)
    }

    /// The place of the last token before `at` that was read. It may be further back than one: this is the
    /// only way to go backwards.
    pub(crate) fn read_before(&self, at: usize) -> usize {
        self.end_before(at).saturating_sub(1)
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
                    has_mistake: false,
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
        let was = index(self.end_here());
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
        let first = self.read_before(self.read_before(at));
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
