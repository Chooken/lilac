//! All of a file as a tree: what the parser read, with the comments, and each byte's place.
//!
//! A [`Piece`] is a token or a comment, and a [`Node`] a run of them. Both are flat lists,
//! and the text is in neither: what lies between two pieces is white space. A file with
//! errors has a tree too, where [`NodeKind::Error`] is what could not be read.
//!
//! [`Known`] keeps a file's tree with a number for each node, which stays with the node
//! when the text changes (`same.rs`).

#![forbid(unsafe_code)]

mod known;
mod same;

use lilac_ast::ParsedNode;
use lilac_error::{Diagnostic, Diags};
use lilac_lex::{Comment, Lexer, Token, TokenKind};
use lilac_parse::Parser;
use lilac_span::FileId;

pub use known::Known;
pub use lilac_ast::{NodeKind, Part};
pub use lilac_parse::Loose;

/// What a piece is. `libraries/Lilac` has the same list in the same order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub enum PieceKind {
    /// A name, or a word that means something only in some places (`scoped`).
    Name,
    /// A word of the language.
    Word,
    /// A number.
    Number,
    /// A text, a character, or a part of a `$"…"`.
    Text,
    /// A bracket, an operator, a comma.
    Mark,
    /// `// …`
    Comment,
    /// `/// …`
    Doc,
    /// Something no code has.
    Unknown,
}

impl PieceKind {
    /// Each with its name, in the order of their numbers.
    pub const ALL: &'static [(Self, &'static str)] = &[
        (Self::Name, "Name"),
        (Self::Word, "Word"),
        (Self::Number, "Number"),
        (Self::Text, "Text"),
        (Self::Mark, "Mark"),
        (Self::Comment, "Comment"),
        (Self::Doc, "Doc"),
        (Self::Unknown, "Unknown"),
    ];

    /// Whether it says something that few others do, as brackets and `if` do not.
    fn is_word(self) -> bool {
        matches!(self, Self::Name | Self::Number | Self::Text)
    }

    fn is_comment(self) -> bool {
        matches!(self, Self::Comment | Self::Doc)
    }
}

/// A token or a comment.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Piece {
    /// What it is.
    pub kind: PieceKind,
    /// Its first byte.
    pub start: u32,
    /// The byte behind its last one.
    pub end: u32,
}

/// A part of the program: the pieces from `first` up to `end`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Node {
    /// What it is.
    pub kind: NodeKind,
    /// What it is to the one around it.
    pub part: Part,
    /// The one around it. The file's is itself.
    pub parent: u32,
    /// Its first piece.
    pub first: u32,
    /// The piece behind its last one.
    pub end: u32,
    /// The node behind all that are in it.
    pub next: u32,
    /// Whether the parser reported a mistake in it that is in none of the nodes inside of it.
    pub has_mistake: bool,
}

/// A file's tree.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Tree {
    /// All tokens and comments, in order.
    pub pieces: Vec<Piece>,
    /// All nodes, each before what is in it, in the order of the text. The first is the file.
    pub nodes: Vec<Node>,
}

impl Tree {
    /// Reads a file's `text`, whatever is wrong with it.
    #[must_use]
    pub fn read(text: &str) -> Self {
        Self::read_with_mistakes(text).0
    }

    /// The same, and what is wrong with it.
    #[must_use]
    pub fn read_with_mistakes(text: &str) -> (Self, Vec<Diagnostic>) {
        Self::parse(text, |parser, diags| {
            let mut parser = parser.with_nodes();
            parser.parse_program(diags).nodes
        })
    }

    /// Reads code that is no file. The first node is around all of it, as a file's is.
    #[must_use]
    pub fn read_loose(text: &str, code: Loose) -> Self {
        Self::parse(text, |parser, diags| parser.parse_loose(code, diags)).0
    }

    fn parse(
        text: &str,
        parse: impl FnOnce(Parser, &mut Diags) -> Vec<ParsedNode>,
    ) -> (Self, Vec<Diagnostic>) {
        // Nobody asks where in which file: every place in the tree is one in `text`.
        let file = FileId(0);
        let mut diags = Diags::new();
        let mut lexer = Lexer::new(text, file);
        // What makes no token is an unknown piece.
        let mut mistakes = Vec::new();
        let tokens: Vec<Token> = lexer
            .by_ref()
            .filter_map(|token| token.map_err(|mistake| mistakes.push(mistake)).ok())
            .collect();
        mistakes.extend(lexer.take_diagnostics());
        let comments = lexer.take_comments();
        let pieces: Vec<Piece> = tokens.iter().map(piece_of).collect();
        let parsed = parse(Parser::new(tokens, file), &mut diags);
        let mut tree = Self::from_pieces(text, &pieces, &comments, parsed);
        tree.mark_words(&mistakes);
        mistakes.extend(diags.diagnostics().iter().cloned());
        (tree, mistakes)
    }

    /// Marks the nodes that words with a mistake are in, which the parser never hears of.
    fn mark_words(&mut self, mistakes: &[Diagnostic]) {
        for label in mistakes.iter().flat_map(|mistake| &mistake.labels) {
            if label.primary {
                let node = self.node_around(label.span.lo.0, label.span.hi.0);
                self.nodes[node].has_mistake = true;
            }
        }
    }

    /// The smallest node around the bytes from `start` to `end`.
    fn node_around(&self, start: u32, end: u32) -> usize {
        let is_around = |node: &usize| {
            let (first, behind) = self.place(*node);
            first <= start as usize && end as usize <= behind
        };
        let mut node = 0;
        while let Some(inner) = self.children(node).find(is_around) {
            node = inner;
        }
        node
    }

    /// The tree of `text`, which has these tokens and comments, from what a parser said of
    /// the tokens ([`Parser::with_nodes`]).
    #[must_use]
    pub fn of(text: &str, tokens: &[Token], comments: &[Comment], parsed: Vec<ParsedNode>) -> Self {
        let tokens: Vec<Piece> = tokens.iter().map(piece_of).collect();
        Self::from_pieces(text, &tokens, comments, parsed)
    }

    fn from_pieces(
        text: &str,
        tokens: &[Piece],
        comments: &[Comment],
        parsed: Vec<ParsedNode>,
    ) -> Self {
        let comments = comments.iter().map(|comment| {
            let start = comment.span.lo.0;
            // The `\r` of a line that ends in `\r\n` is no part of it.
            let written = &text[start as usize..comment.span.hi.0 as usize];
            let length = written.trim_end_matches('\r').len();
            Piece {
                kind: if written.starts_with("///") && !written.starts_with("////") {
                    PieceKind::Doc
                } else {
                    PieceKind::Comment
                },
                start,
                end: start + u32::try_from(length).unwrap_or(0),
            }
        });
        let (pieces, token_at) = all_pieces(text, tokens, comments);
        let nodes = nest(&token_at, pieces.len(), parsed);
        Self { pieces, nodes }
    }

    /// The nodes right inside `node`, in order.
    pub fn children(&self, node: usize) -> impl Iterator<Item = usize> + '_ {
        let end = self.nodes[node].next as usize;
        let first = (node + 1 < end).then_some(node + 1);
        std::iter::successors(first, move |child| {
            Some(self.nodes[*child].next as usize).filter(|next| *next < end)
        })
    }

    /// The first and the last byte (behind it) of `node`.
    #[must_use]
    pub fn place(&self, node: usize) -> (usize, usize) {
        let node = &self.nodes[node];
        let (first, end) = (node.first as usize, node.end as usize);
        if first == end {
            return (0, 0);
        }
        (
            self.pieces[first].start as usize,
            self.pieces[end - 1].end as usize,
        )
    }
}

/// A token as a piece, but for the end of the file, which has no bytes.
fn piece_of(token: &Token) -> Piece {
    let kind = match token.kind {
        TokenKind::Ident => PieceKind::Name,
        TokenKind::Number => PieceKind::Number,
        TokenKind::StringLit
        | TokenKind::CharLit
        | TokenKind::FStrStart
        | TokenKind::FStrMid
        | TokenKind::FStrEnd => PieceKind::Text,
        TokenKind::KwStructure
        | TokenKind::KwFunction
        | TokenKind::KwEither
        | TokenKind::KwAlias
        | TokenKind::KwExtern
        | TokenKind::KwExport
        | TokenKind::KwUsing
        | TokenKind::KwPrivate
        | TokenKind::KwRef
        | TokenKind::KwSelf
        | TokenKind::KwUnknown
        | TokenKind::KwNothing
        | TokenKind::KwLoop
        | TokenKind::KwIf
        | TokenKind::KwThen
        | TokenKind::KwElse
        | TokenKind::KwMatch
        | TokenKind::KwBreak
        | TokenKind::KwContinue
        | TokenKind::KwAnd
        | TokenKind::KwOr
        | TokenKind::KwNot
        | TokenKind::KwReturn
        | TokenKind::KwFail
        | TokenKind::KwAs => PieceKind::Word,
        _ => PieceKind::Mark,
    };
    Piece {
        kind,
        start: token.span.lo.0,
        end: token.span.hi.0,
    }
}

/// `tokens` and `comments` in one list with what is neither, and where in it each token is.
fn all_pieces(
    text: &str,
    tokens: &[Piece],
    comments: impl Iterator<Item = Piece>,
) -> (Vec<Piece>, Vec<u32>) {
    let mut pieces: Vec<Piece> = Vec::with_capacity(tokens.len());
    let mut token_at = Vec::with_capacity(tokens.len());
    let mut end = 0;
    let mut comments = comments.peekable();
    let mut add = |pieces: &mut Vec<Piece>, piece: Piece| {
        add_unknown(text, end, piece.start, pieces);
        end = piece.end.max(end);
        pieces.push(piece);
    };

    for token in tokens {
        while let Some(comment) = comments.next_if(|comment| comment.start < token.start) {
            add(&mut pieces, comment);
        }
        // Tokens with no bytes end a text that nobody ended, and the file.
        if token.start < token.end {
            add(&mut pieces, *token);
            token_at.push(count(pieces.len() - 1));
        } else {
            token_at.push(count(pieces.len()));
        }
    }
    for comment in comments {
        add(&mut pieces, comment);
    }
    add_unknown(text, end, count(text.len()), &mut pieces);
    (pieces, token_at)
}

/// What `start..end` holds that is not white space.
fn add_unknown(text: &str, start: u32, end: u32, pieces: &mut Vec<Piece>) {
    if start >= end {
        return;
    }
    let mut at = start;
    let gap = &text[start as usize..end as usize];
    for word in gap
        .split(|letter: char| letter.is_ascii_whitespace() || letter == lilac_span::BYTE_ORDER_MARK)
    {
        let place = word.as_ptr() as usize - text.as_ptr() as usize;
        if !word.is_empty() {
            at = count(place);
            pieces.push(Piece {
                kind: PieceKind::Unknown,
                start: at,
                end: at + count(word.len()),
            });
        }
    }
    debug_assert!(at <= end);
}

/// The nodes of the parser, each before what is in it, with their places among the pieces.
fn nest(token_at: &[u32], pieces: usize, mut parsed: Vec<ParsedNode>) -> Vec<Node> {
    // Of two with the same tokens the later one is around the other, and a sort keeps
    // the order of equals, so they are turned around first.
    parsed.reverse();
    parsed.sort_by_key(|node| (node.first, std::cmp::Reverse(node.end)));

    let mut nodes = Vec::with_capacity(parsed.len() + 1);
    nodes.push(Node {
        kind: NodeKind::File,
        part: Part::Item,
        parent: 0,
        first: 0,
        end: count(pieces),
        next: 0,
        has_mistake: false,
    });
    let mut open: Vec<(usize, u32)> = vec![(0, u32::MAX)];
    for node in &parsed {
        if node.kind == NodeKind::File {
            nodes[0].has_mistake = node.has_mistake;
            continue;
        }
        while let Some((done, _)) = open.pop_if(|(_, end)| *end <= node.first) {
            nodes[done].next = count(nodes.len());
        }
        let &(parent, around) = open.last().expect("the file is around everything");
        debug_assert!(node.end <= around, "{node:?} ends outside of what it is in");
        let first = token_at[node.first as usize];
        // Behind its last token, so that comments after it are not in it.
        let last = token_at[node.end as usize - 1];
        let end = token_at
            .get(node.end as usize)
            .map_or(last + 1, |next| (last + 1).min(*next));
        if first >= end {
            nodes[parent].has_mistake |= node.has_mistake;
            continue;
        }
        open.push((nodes.len(), node.end.min(around)));
        nodes.push(Node {
            kind: node.kind,
            part: node.part,
            parent: count(parent),
            first,
            end,
            next: 0,
            has_mistake: node.has_mistake,
        });
    }
    let all = count(nodes.len());
    for (done, _) in open {
        nodes[done].next = all;
    }
    nodes
}

/// A count of bytes or parts of a file, of which it has fewer than four billion.
fn count(of: usize) -> u32 {
    u32::try_from(of).unwrap_or(u32::MAX)
}
