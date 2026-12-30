//! A file's text with its tree, places cut out of it and put into it, and the proof that nothing
//! else changed.

use std::cell::OnceCell;

use lilac_error::Diagnostic;
use lilac_span::hash::HashMap;
use lilac_tree::{NodeKind, Part, Tree};

/// A file that is changed.
pub struct Code<'a> {
    pub text: &'a str,
    pub tree: &'a Tree,
    /// How its lines end.
    pub newline: &'static str,
    /// What one level is indented by.
    pub unit: String,
    /// The mistakes it has as it is, once somebody asked.
    mistakes: OnceCell<Vec<Diagnostic>>,
}

/// Bytes that go, and what comes in their place.
#[derive(Clone, Debug)]
pub struct Cut {
    pub start: usize,
    pub end: usize,
    pub text: String,
    /// What of `text` has to be what.
    pub wants: Vec<Want>,
}

/// What the parser has to make of a part of a [`Cut`].
#[derive(Clone, Debug)]
pub struct Want {
    /// Where in the cut's text.
    pub start: usize,
    pub end: usize,
    pub kind: Wanted,
    /// Whether it is what the change is about, for [`Changed::made`].
    pub is_made: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wanted {
    /// One value that is this to what is around it.
    Value(Part),
    /// One value, whatever it is to what is around it.
    AnyValue,
    /// A value in brackets, the same.
    AnyGroup,
    /// One node of this kind.
    Node(NodeKind, Part),
    /// One thing that is this to what is around it.
    One(Part),
    /// Statements, members or arms: whatever such a body has.
    Steps(NodeKind),
}

impl Cut {
    pub fn new(start: usize, end: usize, text: impl Into<String>) -> Self {
        Self {
            start,
            end,
            text: text.into(),
            wants: Vec::new(),
        }
    }

    /// All of its text has to be `kind`, and is what the change makes.
    #[must_use]
    pub fn wants(mut self, kind: Wanted) -> Self {
        let end = self.text.len();
        self.wants.push(Want {
            start: 0,
            end,
            kind,
            is_made: true,
        });
        self
    }
}

/// A text after its cuts.
#[derive(Debug)]
pub struct Changed {
    pub text: String,
    pub tree: Tree,
    /// The nodes that were made, in the order of the cuts.
    pub made: Vec<usize>,
    /// The places of what was put in.
    pub put: Vec<(usize, usize)>,
}

/// Whether nodes of `kind` hold one thing after the other.
pub fn is_body(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Block | NodeKind::Items | NodeKind::Members | NodeKind::Arms | NodeKind::File
    )
}

/// Whether nodes of `kind` stand for a value.
pub fn is_value(kind: NodeKind) -> bool {
    crate::meaning::is_value(kind)
}

impl<'a> Code<'a> {
    pub fn new(text: &'a str, tree: &'a Tree) -> Self {
        let has_returns = text
            .split_once('\n')
            .is_some_and(|(line, _)| line.ends_with('\r'));
        Self {
            text,
            tree,
            newline: if has_returns { "\r\n" } else { "\n" },
            unit: unit_of(text),
            mistakes: OnceCell::new(),
        }
    }

    fn mistakes(&self) -> &[Diagnostic] {
        self.mistakes
            .get_or_init(|| Tree::read_with_mistakes(self.text).1)
    }

    pub fn kind(&self, node: usize) -> NodeKind {
        self.tree.nodes[node].kind
    }

    pub fn part(&self, node: usize) -> Part {
        self.tree.nodes[node].part
    }

    pub fn parent(&self, node: usize) -> usize {
        self.tree.nodes[node].parent as usize
    }

    pub fn place(&self, node: usize) -> (usize, usize) {
        self.tree.place(node)
    }

    pub fn of(&self, node: usize) -> &'a str {
        let (start, end) = self.place(node);
        &self.text[start..end]
    }

    pub fn children(&self, node: usize) -> Vec<usize> {
        self.tree.children(node).collect()
    }

    pub fn child(&self, node: usize, part: Part) -> Option<usize> {
        self.tree
            .children(node)
            .find(|child| self.part(*child) == part)
    }

    /// Whether `node` is one of the things that a body has one after the other.
    pub fn is_step(&self, node: usize) -> bool {
        node != 0 && is_body(self.kind(self.parent(node)))
    }

    pub fn is_inside(&self, node: usize, around: usize) -> bool {
        node >= around && node < self.tree.nodes[around].next as usize
    }

    /// Where the line of the byte `at` begins.
    pub fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |end| end + 1)
    }

    /// The byte behind the line of `at`, and its ending.
    pub fn line_end(&self, at: usize) -> usize {
        self.text[at..]
            .find('\n')
            .map_or(self.text.len(), |end| at + end + 1)
    }

    /// The white space that the line of `at` begins with.
    pub fn lead(&self, at: usize) -> &'a str {
        let line = &self.text[self.line_start(at)..];
        let end = line.find(|letter| letter != ' ' && letter != '\t');
        &line[..end.unwrap_or(line.len())]
    }

    fn piece_text(&self, piece: usize) -> &'a str {
        let piece = &self.tree.pieces[piece];
        &self.text[piece.start as usize..piece.end as usize]
    }

    fn is_comment(&self, piece: usize) -> bool {
        self.piece_text(piece).starts_with("//")
    }

    fn piece_start(&self, piece: usize) -> usize {
        self.tree.pieces[piece].start as usize
    }

    fn piece_end(&self, piece: usize) -> usize {
        self.tree.pieces[piece].end as usize
    }

    /// Whether piece `piece` is the first on its line.
    fn begins_line(&self, piece: usize) -> bool {
        piece == 0
            || self.piece_end(piece - 1) <= self.line_start(self.piece_start(piece))
                && self.piece_start(piece - 1) < self.line_start(self.piece_start(piece))
    }

    /// The first piece of the comments right above `node`, or its own first one without any
    /// (`Node.first_comment` in `libraries/Lilac`).
    pub fn first_comment(&self, node: usize) -> usize {
        let mut first = self.tree.nodes[node].first as usize;
        if !self.begins_line(first) {
            return first;
        }
        while first > 0 && self.is_comment(first - 1) && self.begins_line(first - 1) {
            let own = self.line_start(self.piece_start(first));
            if self.line_end(self.piece_start(first - 1)) != own {
                break;
            }
            first -= 1;
        }
        first
    }

    /// The comments right above `node`, each as a piece.
    pub fn comments(&self, node: usize) -> std::ops::Range<usize> {
        self.first_comment(node)..self.tree.nodes[node].first as usize
    }

    /// The whole lines of what is from `first` to `last`, with the comments above and behind.
    /// `None` when it shares one with something else.
    pub fn lines_of(&self, first: usize, last: usize) -> Option<(usize, usize)> {
        Some((self.line_of_first(first)?, self.line_behind(last)?))
    }

    /// Where the lines of `node` begin, with the comments above. `None` when something else is before
    /// it on its line.
    pub fn line_of_first(&self, node: usize) -> Option<usize> {
        let begin = self.first_comment(node);
        self.begins_line(begin)
            .then(|| self.line_start(self.piece_start(begin)))
    }

    /// Where the lines of `node` end, with the comment behind it. `None` when something else is there.
    pub fn line_behind(&self, node: usize) -> Option<usize> {
        let mut end = self.tree.nodes[node].end as usize;
        let line = self.line_end(self.piece_end(end - 1));
        if end < self.tree.pieces.len() && self.piece_start(end) < line && self.is_comment(end) {
            end += 1;
        }
        if end < self.tree.pieces.len() && self.piece_start(end) < line {
            return None;
        }
        Some(line)
    }

    /// The first byte of the empty lines before `at`, which begins a line.
    pub fn before_gap(&self, at: usize) -> usize {
        let mut start = at;
        while start > 0 {
            let line = self.line_start(start - 1);
            if !self.text[line..start].trim().is_empty() {
                break;
            }
            start = line;
        }
        start
    }

    /// The byte behind the empty lines from `at` on, which begins a line.
    pub fn after_gap(&self, at: usize) -> usize {
        let mut end = at;
        while end < self.text.len() {
            let line = self.line_end(end);
            if !self.text[end..line].trim().is_empty() {
                break;
            }
            end = line;
        }
        end
    }

    /// The first and the last piece of `node`.
    fn ends(&self, node: usize) -> (usize, usize) {
        let own = &self.tree.nodes[node];
        (own.first as usize, own.end as usize - 1)
    }

    /// What is between the brackets that `node` ends with: behind the `{` or `(`, and before the
    /// `}` or `)`. `None` when it ends with none.
    pub fn inside(&self, node: usize) -> Option<(usize, usize)> {
        let (first, last) = self.ends(node);
        let open = match self.piece_text(last) {
            ")" => "(",
            "}" => "{",
            _ => return None,
        };
        let close = self.piece_text(last);
        let mut depth = 0;
        let at = (first..=last).rev().find(|piece| {
            let text = self.piece_text(*piece);
            depth += i32::from(text == close) - i32::from(text == open);
            depth == 0
        })?;
        Some((self.piece_end(at), self.piece_start(last)))
    }

    /// Whether there is a comment between two bytes.
    pub fn has_comment(&self, start: usize, end: usize) -> bool {
        let first = self
            .tree
            .pieces
            .partition_point(|piece| (piece.start as usize) < start);
        (first..self.tree.pieces.len())
            .take_while(|piece| self.piece_start(*piece) < end)
            .any(|piece| self.is_comment(piece))
    }

    /// Whether there is nothing but white space and comments between two bytes, and a comma.
    pub fn comma_between(&self, start: usize, end: usize) -> Option<usize> {
        let first = self
            .tree
            .pieces
            .partition_point(|piece| (piece.start as usize) < start);
        (first..self.tree.pieces.len())
            .take_while(|piece| self.piece_start(*piece) < end)
            .find(|piece| self.piece_text(*piece) == ",")
            .map(|piece| self.piece_start(piece))
    }

    /// The first piece at or behind the byte `at`, as text.
    pub fn next_word(&self, at: usize) -> &'a str {
        let piece = self
            .tree
            .pieces
            .partition_point(|piece| (piece.start as usize) < at);
        if piece < self.tree.pieces.len() {
            self.piece_text(piece)
        } else {
            ""
        }
    }

    /// The text after `cuts`, once the parser said that all else is as it was. Fails with why it
    /// can't be, for people.
    pub fn apply(&self, cuts: &[Cut]) -> Result<Changed, String> {
        let mut cuts: Vec<&Cut> = cuts.iter().collect();
        cuts.sort_by_key(|cut| (cut.start, cut.end));
        if cuts.windows(2).any(|two| two[0].end > two[1].start) {
            return Err("Two of these changes are in the same place".to_owned());
        }

        let mut text = String::with_capacity(self.text.len() + 256);
        let mut starts = Vec::with_capacity(cuts.len());
        let mut copied = 0;
        for cut in &cuts {
            text.push_str(&self.text[copied..cut.start]);
            starts.push(text.len());
            text.push_str(&cut.text);
            copied = cut.end;
        }
        text.push_str(&self.text[copied..]);

        let (tree, mistakes) = Tree::read_with_mistakes(&text);
        if !mistakes.is_empty() && mistakes.len() > self.mistakes().len() {
            return Err(self.reason(&cuts, &starts, &mistakes));
        }
        let new = Code::new(&text, &tree);
        self.same_around(&new, &cuts, &starts)?;

        let mut made = Vec::new();
        for (cut, start) in cuts.iter().zip(&starts) {
            for want in &cut.wants {
                let place = (start + want.start, start + want.end);
                let node = new.find(place, want.kind).ok_or_else(|| {
                    let written = text[place.0..place.1].trim();
                    match want.kind {
                        Wanted::Steps(_) => format!("`{written}` can't stand by itself here"),
                        _ => format!("`{written}` isn't one thing that can stand here"),
                    }
                })?;
                if want.is_made {
                    made.push(node);
                }
            }
        }
        let put = cuts.iter().zip(&starts);
        let put = put.map(|(cut, start)| (*start, start + cut.text.len()));
        Ok(Changed {
            put: put.collect(),
            text,
            tree,
            made,
        })
    }

    /// What the parser says of the first mistake that wasn't there before.
    fn reason(&self, cuts: &[&Cut], starts: &[usize], mistakes: &[Diagnostic]) -> String {
        let place = |mistake: &Diagnostic| {
            let label = mistake.labels.iter().find(|label| label.primary)?;
            Some((label.span.lo.0 as usize, label.span.hi.0 as usize))
        };
        let is_new = |mistake: &&Diagnostic| {
            place(mistake).is_some_and(|(lo, hi)| {
                let mut places = cuts.iter().zip(starts);
                places.any(|(cut, start)| lo <= start + cut.text.len() && *start <= hi)
            })
        };
        let known = |mistake: &&Diagnostic| {
            let same = |old: &&Diagnostic| old.msg == mistake.msg;
            let count = |all: &[Diagnostic]| all.iter().filter(same).count();
            count(mistakes) > count(self.mistakes())
        };
        let found = mistakes.iter().find(|mistake| is_new(mistake));
        let found = found.or_else(|| mistakes.iter().find(|mistake| known(mistake)));
        found.map_or_else(
            || "That can't stand there".to_owned(),
            |mistake| format!("That can't stand there: {}", mistake.msg),
        )
    }

    /// That every node which no cut touches is where it was, and that no others are there but in
    /// what was put in.
    fn same_around(&self, new: &Code, cuts: &[&Cut], starts: &[usize]) -> Result<(), String> {
        let ends: Vec<usize> = cuts
            .iter()
            .zip(starts)
            .map(|(cut, start)| start + cut.text.len())
            .collect();
        // How far a byte moves with all cuts that are before it.
        let moved = |at: usize, counts: &dyn Fn(&Cut) -> bool| {
            let last = cuts.iter().rposition(|cut| cut.end <= at && counts(cut));
            last.map_or(at, |last| at - cuts[last].end + ends[last])
        };

        let mut left: HashMap<(usize, usize, NodeKind, Part), usize> = HashMap::default();
        for node in 1..self.tree.nodes.len() {
            let (start, end) = self.place(node);
            // Those around a cut and those beside it stay, and one that is all of it doesn't.
            let is_gone = |cut: &&Cut| {
                let is_beside = end <= cut.start || cut.end <= start;
                let is_around = start <= cut.start && cut.end <= end;
                !is_beside && (!is_around || (start, end) == (cut.start, cut.end))
            };
            let first = cuts.partition_point(|cut| cut.end <= start);
            if cuts[first..]
                .iter()
                .take_while(|cut| cut.start < end)
                .any(is_gone)
            {
                continue;
            }
            // What is put in where it begins or ends is beside it.
            let start = moved(start, &|_| true);
            let end = moved(end, &|cut| cut.start < cut.end || cut.end < end);
            let key = (start, end, self.kind(node), self.part(node));
            *left.entry(key).or_default() += 1;
        }

        let is_same = (1..new.tree.nodes.len()).all(|node| {
            let (start, end) = new.place(node);
            let near = starts.partition_point(|at| *at <= start);
            if near > 0 && end <= ends[near - 1] {
                return true;
            }
            let key = (start, end, new.kind(node), new.part(node));
            left.get_mut(&key).is_some_and(|count| {
                *count = count.wrapping_sub(1);
                *count != usize::MAX
            })
        });
        if is_same && left.values().all(|count| *count == 0) {
            Ok(())
        } else {
            Err("That would change what is around it".to_owned())
        }
    }

    /// The node at `place` that `wanted` asks for.
    fn find(&self, place: (usize, usize), wanted: Wanted) -> Option<usize> {
        let first = self.tree.nodes.partition_point(|node| {
            let piece = node.first as usize;
            self.tree
                .pieces
                .get(piece)
                .map_or(0, |piece| piece.start as usize)
                < place.0
        });
        let inside = (first.max(1)..self.tree.nodes.len())
            .take_while(|node| self.place(*node).0 < place.1.max(place.0 + 1));
        let is_all = |node: &usize| self.place(*node) == place;
        match wanted {
            Wanted::Value(part) => inside
                .filter(is_all)
                .find(|node| self.part(*node) == part && is_value(self.kind(*node))),
            Wanted::AnyGroup => inside
                .filter(is_all)
                .find(|node| self.kind(*node) == NodeKind::Group),
            Wanted::AnyValue => inside
                .filter(is_all)
                .find(|node| is_value(self.kind(*node))),
            Wanted::One(part) => inside.filter(is_all).find(|node| self.part(*node) == part),
            Wanted::Node(kind, part) => inside
                .filter(is_all)
                .find(|node| self.kind(*node) == kind && self.part(*node) == part),
            Wanted::Steps(kind) => {
                let mut all = inside.filter(|node| {
                    self.parent(*node) == 0 || self.place(self.parent(*node)).0 < place.0
                });
                let first = all.next()?;
                let is_right = self.kind(self.parent(first)) == kind;
                (is_right && all.all(|node| self.parent(node) == self.parent(first)))
                    .then_some(first)
            }
        }
    }
}

/// What the first body in `text` that is on lines of its own is indented by.
fn unit_of(text: &str) -> String {
    let lead = |line: &str| line.len() - line.trim_start_matches([' ', '\t']).len();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(next) = lines.peek() else { break };
        if line.trim_end().ends_with('{') && !next.trim().is_empty() && lead(next) > lead(line) {
            return next[lead(line)..lead(next)].to_owned();
        }
    }
    "    ".to_owned()
}
