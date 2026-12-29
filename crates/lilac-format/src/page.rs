//! A file as a list of [`Piece`]s, and the text they make.

use lilac_ast::{NodeKind, Program};
use lilac_error::{Diagnostic, Diags};
use lilac_lex::{Lexer, Token, TokenKind};
use lilac_parse::Parser;
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::FileId;
use lilac_tree::Tree;

/// How far each level goes in.
pub const INDENT: usize = 4;

/// A file that parses.
#[derive(Clone)]
pub struct Source {
    pub text: String,
    pub tokens: Vec<Token>,
    pub program: Program,
    pub tree: Tree,
    /// Where each comment is.
    comments: Vec<(usize, usize)>,
}

/// Reads `text`, or says why it doesn't parse.
pub fn read(text: &str, file: FileId) -> Result<Source, Vec<Diagnostic>> {
    let mut lexer = Lexer::new(text, file);
    let mut tokens = Vec::new();
    let mut found = Vec::new();
    for item in lexer.by_ref() {
        match item {
            Ok(token) => tokens.push(token),
            Err(problem) => found.push(problem),
        }
    }
    found.extend(lexer.take_diagnostics());
    let comments = lexer.take_comments();

    let mut diags = Diags::new();
    for problem in found {
        diags.emit(problem);
    }
    let mut program = Parser::new(tokens.clone(), file)
        .with_nodes()
        .parse_program(&mut diags);
    if diags.has_errors() {
        return Err(diags.diagnostics().to_vec());
    }
    let parsed = std::mem::take(&mut program.nodes);
    let tree = Tree::of(text, &tokens, &comments, parsed);
    tokens.retain(|token| token.kind != TokenKind::Eof);
    let place = |at: lilac_span::Span| (at.lo.0 as usize, at.hi.0 as usize);
    Ok(Source {
        text: text.to_owned(),
        tokens,
        program,
        tree,
        comments: comments.iter().map(|comment| place(comment.span)).collect(),
    })
}

/// What an opening bracket holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// Parts of the program with a line each: what this kind of node holds.
    Body(NodeKind),
    /// The `{ … }` of a value.
    Literal,
    /// `( … )` and `[ … ]`.
    Group,
}

/// What a piece is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Token(TokenKind),
    /// A whole f-string, as it was written.
    FString,
    Comment,
}

/// A token, an f-string or a comment, and the white space before it.
#[derive(Clone, Debug)]
#[expect(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct Piece {
    pub kind: Kind,
    pub text: String,
    /// The line breaks before it: 0 on the same line, 2 for a blank line.
    pub lines: u8,
    /// The spaces before it when it is on the same line as the one before.
    pub spaces: usize,
    /// For an opening bracket.
    pub role: Option<Role>,
    /// For an opening bracket, where the one that closes it is.
    pub close: usize,
    /// Whether a statement, declaration, variant or arm starts here.
    pub is_start: bool,
    /// A sign or a star with nothing before it, which stands close to what follows.
    is_prefix: bool,
    /// A comma that is no longer needed.
    pub is_gone: bool,
    /// It cannot be put on a shorter line.
    pub is_stuck: bool,
}

impl Piece {
    pub fn is(&self, kind: TokenKind) -> bool {
        self.kind == Kind::Token(kind)
    }

    /// A `,` for a place where one is missing.
    pub fn comma() -> Self {
        Self {
            kind: Kind::Token(TokenKind::Comma),
            text: ",".to_owned(),
            lines: 0,
            spaces: 0,
            role: None,
            close: 0,
            is_start: false,
            is_prefix: false,
            is_gone: false,
            is_stuck: false,
        }
    }

    pub fn is_comment(&self) -> bool {
        self.kind == Kind::Comment
    }

    pub fn is_doc(&self) -> bool {
        self.is_comment() && self.text.starts_with("///")
    }

    pub fn is_closer(&self) -> bool {
        self.is(TokenKind::RBrace) || self.is(TokenKind::RParen) || self.is(TokenKind::RBracket)
    }

    pub fn opens_body(&self) -> bool {
        matches!(self.role, Some(Role::Body(_)))
    }

    /// Whether a value may end with it, so that an operator after it has two sides.
    pub fn ends_value(&self) -> bool {
        match self.kind {
            Kind::Token(kind) => ends_value(kind),
            Kind::FString => true,
            Kind::Comment => false,
        }
    }

    pub fn width(&self) -> usize {
        self.text.chars().count()
    }
}

/// Whether a value may end with a token of this kind.
fn ends_value(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Ident
            | TokenKind::Number
            | TokenKind::StringLit
            | TokenKind::CharLit
            | TokenKind::FStrEnd
            | TokenKind::KwSelf
            | TokenKind::KwUnknown
            | TokenKind::KwNothing
            | TokenKind::RBrace
            | TokenKind::RParen
            | TokenKind::RBracket
    )
}

/// A line of the page: its pieces, and how far in it starts.
#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub start: usize,
    pub end: usize,
    pub indent: usize,
}

pub struct Page {
    pub pieces: Vec<Piece>,
}

impl Page {
    pub fn new(source: &Source) -> Self {
        let mut pieces = pieces(source);
        find_closers(&mut pieces);
        Self { pieces }
    }

    /// Takes out the pieces that are gone.
    pub fn sweep(&mut self) {
        if !self.pieces.iter().any(|piece| piece.is_gone) {
            return;
        }
        self.pieces.retain(|piece| !piece.is_gone);
        find_closers(&mut self.pieces);
    }

    /// Puts a `,` before each of the pieces at `places`, which go up.
    pub fn add_commas(&mut self, places: &[usize]) {
        for at in places.iter().rev() {
            self.pieces.insert(*at, Piece::comma());
        }
        find_closers(&mut self.pieces);
    }

    /// Moves the piece at `from` back to `to`.
    pub fn move_back(&mut self, from: usize, to: usize) {
        self.pieces[to..=from].rotate_right(1);
        find_closers(&mut self.pieces);
    }

    /// How deep in brackets each piece of `start..end` is, against the first.
    /// A closing bracket is as deep as the one that opens it.
    pub fn depths(&self, start: usize, end: usize) -> Vec<i32> {
        let mut depth = 0;
        let pieces = self.pieces[start..end].iter();
        pieces
            .map(|piece| {
                if piece.is_closer() {
                    depth -= 1;
                }
                let own = depth;
                if piece.role.is_some() {
                    depth += 1;
                }
                own
            })
            .collect()
    }

    /// Whether several parts are in `start..end`, which is inside a bracket.
    pub fn has_parts(&self, start: usize, end: usize) -> bool {
        let depths = self.depths(start, end);
        let mut found = self.pieces[start..end].iter().zip(depths);
        found.any(|(piece, depth)| depth == 0 && piece.is(TokenKind::Comma))
    }

    /// How wide `start..end` is on one line that starts at `indent`.
    pub fn width(&self, start: usize, end: usize, indent: usize) -> usize {
        let pieces = self.pieces[start..end].iter().enumerate();
        let widths =
            pieces.map(|(at, piece)| piece.width() + if at == 0 { 0 } else { piece.spaces });
        indent + widths.sum::<usize>()
    }

    /// Whether the piece at `at` goes on with something above its line.
    fn is_continued(&self, at: usize, holder: Option<Role>) -> bool {
        let piece = &self.pieces[at];
        let before = self.pieces[..at].iter().rfind(|piece| !piece.is_comment());
        let Some(before) = before else {
            return false;
        };
        if piece.is_comment() {
            return before.is(TokenKind::FatArrow);
        }
        if piece.is_start || before.role.is_some() || before.is(TokenKind::Comma) {
            return false;
        }
        if piece.is(TokenKind::KwElse) {
            return !before.is(TokenKind::RBrace);
        }
        let names_field = holder == Some(Role::Literal)
            && self
                .pieces
                .get(at + 1)
                .is_some_and(|next| next.is(TokenKind::Eq))
            && before.ends_value();
        !names_field
    }

    /// The lines the pieces make.
    pub fn lines(&self) -> Vec<Line> {
        /// An open bracket, or the file.
        struct Level {
            /// How far in what it holds is.
            inner: usize,
            role: Option<Role>,
            /// What the last statement in it started with.
            head: Option<TokenKind>,
        }

        let mut lines: Vec<Line> = Vec::new();
        let mut levels = vec![Level {
            inner: 0,
            role: None,
            head: None,
        }];
        for (at, piece) in self.pieces.iter().enumerate() {
            let is_closer = piece.is_closer();
            let begins_line = piece.lines > 0 || at == 0;
            let level = levels.last_mut().expect("the file's level");
            if begins_line {
                let mut indent = level.inner;
                if is_closer {
                    indent -= INDENT;
                } else if self.is_continued(at, level.role) {
                    let next = self.pieces.get(at + 1);
                    indent += INDENT * Self::steps_in(piece, next, level.head);
                } else if let Kind::Token(kind) = piece.kind {
                    level.head = Some(kind);
                }
                if let Some(line) = lines.last_mut() {
                    line.end = at;
                }
                lines.push(Line {
                    start: at,
                    end: self.pieces.len(),
                    indent,
                });
            }

            if is_closer {
                levels.pop();
                if begins_line {
                    let level = levels.last_mut().expect("the file's level");
                    level.head = Some(TokenKind::RBrace);
                }
            }
            if piece.role.is_some() {
                let statement = levels.last().expect("the file's level").inner;
                let line = lines.last().expect("a line").indent;
                let is_deeper = piece.opens_body() && line > statement;
                levels.push(Level {
                    inner: INDENT + if is_deeper { statement } else { line },
                    role: piece.role,
                    head: None,
                });
            }
        }
        lines
    }

    /// How many levels in a line goes that continues what is above it. Two keep a
    /// condition from lining up with the body under it.
    fn steps_in(piece: &Piece, next: Option<&Piece>, head: Option<TokenKind>) -> usize {
        let in_condition = matches!(
            head,
            Some(TokenKind::KwIf | TokenKind::KwLoop | TokenKind::RBrace)
        );
        let joins = piece.is(TokenKind::KwAnd)
            || piece.is(TokenKind::KwOr)
            || matches!(piece.kind, Kind::Token(kind) if operator_level(kind).is_some());
        let opens_guard = piece.is(TokenKind::KwElse)
            && next.is_some_and(|next| next.is(TokenKind::Arrow) || next.is(TokenKind::LBrace));
        if piece.is(TokenKind::KwThen) || opens_guard || (joins && in_condition) {
            2
        } else {
            1
        }
    }

    /// The page as text.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for line in self.lines() {
            let pieces = &self.pieces[line.start..line.end];
            if line.start > 0 {
                text.extend(std::iter::repeat_n('\n', pieces[0].lines.into()));
            }
            text.extend(std::iter::repeat_n(' ', line.indent));
            for (at, piece) in pieces.iter().enumerate() {
                if at > 0 {
                    text.extend(std::iter::repeat_n(' ', piece.spaces));
                }
                text.push_str(&piece.text);
            }
        }
        if !text.is_empty() {
            text.push('\n');
        }
        text
    }
}

/// How loosely an operator with two sides binds, the loosest first.
pub fn operator_level(kind: TokenKind) -> Option<usize> {
    match kind {
        TokenKind::EqEq
        | TokenKind::BangEq
        | TokenKind::Lt
        | TokenKind::Gt
        | TokenKind::LtEq
        | TokenKind::GtEq => Some(0),
        TokenKind::Plus | TokenKind::Minus => Some(1),
        TokenKind::Star | TokenKind::Slash | TokenKind::Percent => Some(2),
        _ => None,
    }
}

/// The tokens and comments of `source`, in order.
fn pieces(source: &Source) -> Vec<Piece> {
    let mut starts: HashSet<usize> = HashSet::default();
    let mut bodies: HashMap<usize, NodeKind> = HashMap::default();
    for (at, node) in source.tree.nodes.iter().enumerate() {
        let is_body = matches!(
            node.kind,
            NodeKind::Block | NodeKind::Arms | NodeKind::Members | NodeKind::Items
        );
        if is_body {
            bodies.insert(source.tree.place(at).0, node.kind);
        }
        if is_body || node.kind == NodeKind::File {
            starts.extend(
                source
                    .tree
                    .children(at)
                    .map(|part| source.tree.place(part).0),
            );
        }
    }

    let mut pieces: Vec<Piece> = Vec::new();
    let mut end = 0;
    let mut add = |lo: usize, hi: usize, kind: Kind| {
        let gap = &source.text[end..lo];
        let breaks = gap.bytes().filter(|byte| *byte == b'\n').count();
        let is_first = pieces.is_empty();
        let spaces = match pieces.last() {
            Some(before) => spaces(before, kind, gap.len()),
            None => 0,
        };
        let role = match kind {
            Kind::Token(TokenKind::LBrace) => {
                let body = bodies.get(&lo);
                Some(body.map_or(Role::Literal, |body| Role::Body(*body)))
            }
            Kind::Token(TokenKind::LParen | TokenKind::LBracket) => Some(Role::Group),
            _ => None,
        };
        let before = pieces.iter().rfind(|piece| !piece.is_comment());
        let is_prefix = matches!(kind, Kind::Token(TokenKind::Minus | TokenKind::Star))
            && !before.is_some_and(Piece::ends_value);
        let text = &source.text[lo..hi];
        // The spaces at the end of a doc's line are part of its Markdown.
        let is_text = kind == Kind::Comment && text.starts_with("///") && breaks > 0;
        let text = if is_text && !text[3..].trim().is_empty() {
            text.trim_end_matches('\r')
        } else {
            text.trim_end()
        };
        pieces.push(Piece {
            kind,
            text: text.to_owned(),
            lines: if is_first {
                0
            } else {
                u8::try_from(breaks.min(2)).unwrap_or(2)
            },
            spaces,
            role,
            close: 0,
            is_start: kind != Kind::Comment && starts.contains(&lo),
            is_prefix,
            is_gone: false,
            is_stuck: false,
        });
        end = hi;
    };

    let mut comments = source.comments.iter().peekable();
    let mut tokens = source.tokens.iter().peekable();
    while let Some(token) = tokens.next() {
        let lo = token.span.lo.0 as usize;
        while let Some((start, stop)) = comments.next_if(|(start, _)| *start < lo) {
            add(*start, *stop, Kind::Comment);
        }
        if token.kind != TokenKind::FStrStart {
            add(lo, token.span.hi.0 as usize, Kind::Token(token.kind));
            continue;
        }

        // An f-string is one piece, the code in its holes too.
        let mut open = 1;
        let mut hi = token.span.hi.0 as usize;
        while open > 0 {
            let Some(part) = tokens.next() else {
                break;
            };
            hi = part.span.hi.0 as usize;
            match part.kind {
                TokenKind::FStrStart => open += 1,
                TokenKind::FStrEnd => open -= 1,
                _ => {}
            }
        }
        add(lo, hi, Kind::FString);
        // One in a hole is in the piece already.
        while comments.next_if(|(start, _)| *start < hi).is_some() {}
    }
    for (start, stop) in comments {
        add(*start, *stop, Kind::Comment);
    }
    pieces
}

/// How many spaces go between `before` and a piece of `kind` on the same line, which has
/// `written` of them now.
fn spaces(before: &Piece, kind: Kind, written: usize) -> usize {
    use TokenKind as T;

    let kind = match kind {
        // Comments in a row of lines may be lined up.
        Kind::Comment => return written.max(1),
        Kind::FString => T::StringLit,
        Kind::Token(kind) => kind,
    };
    let after = match before.kind {
        Kind::Comment => return 0,
        Kind::FString => T::StringLit,
        Kind::Token(kind) => kind,
    };
    let is_open = match (after, kind) {
        (T::LBrace, T::RBrace) => false,
        (T::LBrace, _) | (_, T::RBrace) => true,
        (T::LParen | T::LBracket | T::At | T::Bang, _)
        | (_, T::RParen | T::RBracket | T::Comma | T::Colon) => false,
        // A member, or a tag, which starts a value.
        (_, T::Dot) => !ends_value(after) && !before.is_prefix,
        (T::Dot, _) => false,
        // A call, or the outs in brackets after the parameters.
        (T::RParen, T::LParen) => written > 0,
        (_, T::LParen) => {
            after == T::RBrace || !(ends_value(after) || after == T::KwEither || before.is_prefix)
        }
        (_, T::LBracket) => !ends_value(after),
        _ => !before.is_prefix,
    };
    usize::from(is_open)
}

/// Notes where the bracket is that closes each one.
fn find_closers(pieces: &mut [Piece]) {
    let mut open = Vec::new();
    for at in 0..pieces.len() {
        if pieces[at].role.is_some() {
            open.push(at);
        } else if pieces[at].is_closer() {
            let opener: usize = open.pop().expect("the file parses, so brackets match");
            pieces[opener].close = at;
        }
    }
}
