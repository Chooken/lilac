//! Which nodes of a new tree were in the old one.
//!
//! It goes from the file down: once two nodes are the same, it asks which of the nodes
//! right inside them are. The rules, the surest first:
//!
//! 1. It is where nothing changed.
//! 2. It says the same as before: among its neighbours in their order, else anywhere, when
//!    only one does.
//! 3. It is the one body of the same thing.
//! 4. There is one change, and it is inside it, and its two ends are where they were.
//! 5. It is of the same kind and has the same name, and no other one does.
//! 6. It has most of the same words, in the same gap, and no other one has as many.
//!
//! When none says so, the node is gone. A wrong answer is worse than none: whoever kept the
//! node goes on with another one and never hears of it.

use std::cmp::Ordering;
use std::hash::Hasher;

use lilac_span::hash::{HashMap, QuickHasher};

use crate::{NodeKind, Part, Tree};

/// How many words a node has at least that is found again anywhere in the file by what it
/// says. A short one, such as a name, says too little.
const TELLING_WORDS: u32 = 3;
/// The most neighbours times neighbours that are put in order for rule 2.
const MOST_IN_ORDER: usize = 4_000_000;
/// The most that are compared word by word for rule 6.
const MOST_COMPARED: usize = 2_500;

/// What [`shared_words`] says of two nodes with the same words.
const ALL_WORDS: u64 = 1_000_000;

/// What became of the nodes of a tree.
pub struct Carried {
    /// For each new node the old one it is, if any.
    pub old_of: Vec<Option<usize>>,
    /// What each new node says, as a hash of its kinds and tokens.
    pub says: Vec<u64>,
    /// The old nodes that are gone and say enough to be known again, each with what it
    /// said, but for those inside of another one of them.
    pub gone: Vec<(usize, u64)>,
    /// Whether each new node says that much.
    telling: Vec<bool>,
}

impl Carried {
    /// Whether the new node says enough to be known again by it.
    pub fn is_telling(&self, new: usize) -> bool {
        self.telling[new]
    }
}

/// Finds the nodes of `old` in `new`.
pub fn carry_over(old: (&str, &Tree), new: (&str, &Tree)) -> Carried {
    let change = Change::between(old.0, new.0);
    let mut pairs = Pairs {
        taken: vec![false; old.1.nodes.len()],
        old_of: vec![None; new.1.nodes.len()],
        old: Side::new(old.0, old.1),
        new: Side::new(new.0, new.1),
        change,
        found: Vec::new(),
    };
    pairs.pair(0, 0);

    // What surely stayed, before anything that says it by what is left over.
    let mut at = 0;
    while let Some(&(old, new)) = pairs.found.get(at) {
        pairs.pair_unchanged(old, new);
        at += 1;
    }
    pairs.pair_moved();

    let mut at = 0;
    loop {
        while let Some(&(old, new)) = pairs.found.get(at) {
            pairs.pair_unchanged(old, new);
            pairs.pair_changed(old, new);
            at += 1;
        }
        pairs.pair_moved_and_changed();
        if at == pairs.found.len() {
            return pairs.carried();
        }
    }
}

/// The bytes that differ: the old text's from `start` to `old_end`, the new one's from
/// `start` to `new_end`.
#[derive(Clone, Copy, Debug)]
struct Change {
    start: usize,
    old_end: usize,
    new_end: usize,
    /// Whether it surely is one change, and not all from the first to the last of several:
    /// something came, or went, or it is in one line.
    is_one: bool,
}

impl Change {
    fn between(old: &str, new: &str) -> Self {
        let same = |pair: &(&u8, &u8)| pair.0 == pair.1;
        let (old, new) = (old.as_bytes(), new.as_bytes());
        let start = old.iter().zip(new).take_while(same).count();
        let (old_rest, new_rest) = (&old[start..], &new[start..]);
        let backwards = old_rest.iter().rev().zip(new_rest.iter().rev());
        let end = backwards.take_while(same).count();
        let (old_end, new_end) = (old.len() - end, new.len() - end);
        let in_line = |text: &[u8]| !text.contains(&b'\n');
        let (gone, came) = (&old[start..old_end], &new[start..new_end]);
        Self {
            start,
            old_end,
            new_end,
            is_one: gone.is_empty() || came.is_empty() || (in_line(gone) && in_line(came)),
        }
    }

    /// Where a byte of the old text behind the change is in the new one.
    fn moved(self, at: usize) -> usize {
        at - self.old_end + self.new_end
    }
}

/// One of the two texts, and what each of its nodes says.
struct Side<'a> {
    text: &'a str,
    tree: &'a Tree,
    /// A hash of each node's kinds and tokens. White space and comments don't count.
    says: Vec<u64>,
    /// How many words come before each piece.
    words: Vec<u32>,
}

impl<'a> Side<'a> {
    fn new(text: &'a str, tree: &'a Tree) -> Self {
        let mut words = Vec::with_capacity(tree.pieces.len() + 1);
        let mut count = 0;
        words.push(0);
        for piece in &tree.pieces {
            count += u32::from(piece.kind.is_word());
            words.push(count);
        }
        let mut side = Self {
            text,
            tree,
            says: vec![0; tree.nodes.len()],
            words,
        };
        for node in (0..tree.nodes.len()).rev() {
            side.says[node] = side.hash(node);
        }
        side
    }

    /// Of a node whose children's hashes are there.
    fn hash(&self, node: usize) -> u64 {
        let mut hasher = QuickHasher::default();
        let own = &self.tree.nodes[node];
        hasher.write_u8(own.kind as u8);
        let mut at = own.first as usize;
        for child in self.tree.children(node) {
            self.hash_pieces(at, self.tree.nodes[child].first as usize, &mut hasher);
            hasher.write_u64(self.says[child]);
            at = self.tree.nodes[child].end as usize;
        }
        self.hash_pieces(at, own.end as usize, &mut hasher);
        hasher.finish()
    }

    fn hash_pieces(&self, first: usize, end: usize, hasher: &mut QuickHasher) {
        for piece in first..end {
            if !self.tree.pieces[piece].kind.is_comment() {
                hasher.write(self.piece(piece).as_bytes());
                hasher.write_u8(0xff);
            }
        }
    }

    fn piece(&self, piece: usize) -> &'a str {
        let piece = &self.tree.pieces[piece];
        &self.text[piece.start as usize..piece.end as usize]
    }

    fn kind(&self, node: usize) -> NodeKind {
        self.tree.nodes[node].kind
    }

    /// How many words are in `node`.
    fn word_count(&self, node: usize) -> u32 {
        let node = &self.tree.nodes[node];
        self.words[node.end as usize] - self.words[node.first as usize]
    }

    /// How often `node` has each of its words.
    fn words_in(&self, node: usize) -> HashMap<&'a str, u32> {
        let node = &self.tree.nodes[node];
        let mut words = HashMap::default();
        for piece in node.first as usize..node.end as usize {
            if self.tree.pieces[piece].kind.is_word() {
                *words.entry(self.piece(piece)).or_insert(0) += 1;
            }
        }
        words
    }

    /// [`Side::words_in`] without the nodes inside for which `is_other` says so.
    fn words_but(&self, node: usize, is_other: impl Fn(NodeKind) -> bool) -> HashMap<&'a str, u32> {
        let mut words = self.words_in(node);
        let mut at = node + 1;
        while at < self.tree.nodes[node].next as usize {
            if !is_other(self.kind(at)) {
                at += 1;
                continue;
            }
            for (word, count) in self.words_in(at) {
                if let Some(all) = words.get_mut(word) {
                    *all -= count;
                }
            }
            at = self.tree.nodes[at].next as usize;
        }
        words
    }

    /// What tells `node` from others of its kind, as a hash: its name, what it calls, what
    /// it sets, or what it is for.
    fn name(&self, node: usize) -> Option<u64> {
        let part = match self.kind(node) {
            NodeKind::Assign => Part::Target,
            NodeKind::Arm => Part::Pattern,
            NodeKind::Call => Part::Callee,
            NodeKind::Variable | NodeKind::Guard => {
                let mut children = self.tree.children(node);
                let slot = children.find(|child| self.kind(*child) == NodeKind::Slot)?;
                return self.name(slot);
            }
            _ => Part::Name,
        };
        let mut children = self.tree.children(node);
        let name = children.find(|child| self.tree.nodes[*child].part == part)?;
        Some(self.says[name])
    }

    /// Whether `node` is declared with a name, which few others in the file have.
    fn is_declaration(&self, node: usize) -> bool {
        matches!(
            self.kind(node),
            NodeKind::Function
                | NodeKind::Structure
                | NodeKind::Either
                | NodeKind::Alias
                | NodeKind::Constant
                | NodeKind::Global
                | NodeKind::Field
                | NodeKind::Variant
                | NodeKind::Test
        )
    }
}

/// Whether it is the `{ … }` of something, with statements, declarations or arms.
fn is_body(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Block | NodeKind::Items | NodeKind::Members | NodeKind::Arms
    )
}

struct Pairs<'a> {
    old: Side<'a>,
    new: Side<'a>,
    change: Change,
    /// For each new node the old one it is.
    old_of: Vec<Option<usize>>,
    /// The old nodes that a new one is.
    taken: Vec<bool>,
    /// The pairs whose children weren't looked at yet, and before them the others.
    found: Vec<(usize, usize)>,
}

impl Pairs<'_> {
    fn pair(&mut self, old: usize, new: usize) {
        if !self.taken[old] && self.old_of[new].is_none() {
            self.taken[old] = true;
            self.old_of[new] = Some(old);
            self.found.push((old, new));
        }
    }

    /// Pairs two nodes that say the same, with all that is in them.
    fn pair_whole(&mut self, old: usize, new: usize) {
        let count = self.old.tree.nodes[old].next as usize - old;
        if count != self.new.tree.nodes[new].next as usize - new {
            return;
        }
        for at in 0..count {
            if self.old.kind(old + at) == self.new.kind(new + at) {
                self.pair(old + at, new + at);
            }
        }
    }

    fn carried(self) -> Carried {
        let mut gone = Vec::new();
        let mut old = 0;
        while old < self.taken.len() {
            if self.taken[old] || self.old.word_count(old) < TELLING_WORDS {
                old += 1;
                continue;
            }
            gone.push((old, self.old.says[old]));
            old = self.old.tree.nodes[old].next as usize;
        }
        let telling = 0..self.old_of.len();
        let telling = telling.map(|new| self.new.word_count(new) >= TELLING_WORDS);
        Carried {
            gone,
            telling: telling.collect(),
            says: self.new.says,
            old_of: self.old_of,
        }
    }

    /// The nodes right inside of `old` and of `new` that have no pair yet.
    fn left_over(&self, old: usize, new: usize) -> (Vec<usize>, Vec<usize>) {
        let olds = self.old.tree.children(old);
        let news = self.new.tree.children(new);
        (
            olds.filter(|child| !self.taken[*child]).collect(),
            news.filter(|child| self.old_of[*child].is_none()).collect(),
        )
    }

    /// Rules 1 and 2 for what is right inside of a pair.
    fn pair_unchanged(&mut self, old: usize, new: usize) {
        let (olds, news) = self.left_over(old, new);
        if olds.is_empty() || news.is_empty() {
            return;
        }

        let mut places = HashMap::default();
        for old in olds {
            let (start, end) = self.old.tree.place(old);
            if end <= self.change.start {
                places.insert((start, end), old);
            } else if start >= self.change.old_end {
                places.insert((self.change.moved(start), self.change.moved(end)), old);
            }
        }
        for new in news {
            let same = places.get(&self.new.tree.place(new));
            if let Some(&old) = same {
                if self.old.says[old] == self.new.says[new] {
                    self.pair_whole(old, new);
                }
            }
        }

        let (olds, news) = self.left_over(old, new);
        self.pair_in_order(&olds, &news);
    }

    /// Pairs those of two lists of neighbours that say the same, as many as can be with none
    /// of them passing another.
    fn pair_in_order(&mut self, olds: &[usize], news: &[usize]) {
        let same =
            |pairs: &Self, old: usize, new: usize| pairs.old.says[old] == pairs.new.says[new];
        let both = olds.iter().zip(news);
        let front = both
            .take_while(|(old, new)| same(self, **old, **new))
            .count();
        let (olds, old_middle) = olds.split_at(front);
        let (news, new_middle) = news.split_at(front);
        let backwards = old_middle.iter().rev().zip(new_middle.iter().rev());
        let back = backwards
            .take_while(|(old, new)| same(self, **old, **new))
            .count();
        let (old_middle, old_back) = old_middle.split_at(old_middle.len() - back);
        let (new_middle, new_back) = new_middle.split_at(new_middle.len() - back);
        for (old, new) in olds.iter().zip(news).chain(old_back.iter().zip(new_back)) {
            self.pair_whole(*old, *new);
        }

        let (rows, columns) = (old_middle.len(), new_middle.len());
        if rows * columns > MOST_IN_ORDER {
            self.pair_only_ones(old_middle, new_middle);
            return;
        }
        // How many can be paired from each row and column on.
        let mut counts = vec![0_u32; (rows + 1) * (columns + 1)];
        let at = |row: usize, column: usize| row * (columns + 1) + column;
        for row in (0..rows).rev() {
            for column in (0..columns).rev() {
                counts[at(row, column)] = if same(self, old_middle[row], new_middle[column]) {
                    counts[at(row + 1, column + 1)] + 1
                } else {
                    counts[at(row + 1, column)].max(counts[at(row, column + 1)])
                };
            }
        }
        let (mut row, mut column) = (0, 0);
        while row < rows && column < columns {
            if same(self, old_middle[row], new_middle[column]) {
                self.pair_whole(old_middle[row], new_middle[column]);
                row += 1;
                column += 1;
            } else if counts[at(row + 1, column)] >= counts[at(row, column + 1)] {
                row += 1;
            } else {
                column += 1;
            }
        }
    }

    /// Pairs those of two lists that say the same, where only one in each list says it.
    /// Whether one that is in the lists may be paired that isn't in `old_tops` or `new_tops`
    /// hangs on how much it says.
    fn pair_only_ones(&mut self, olds: &[usize], news: &[usize]) {
        for (old, new) in only_ones(
            olds.iter().map(|old| (self.old.says[*old], *old)),
            news.iter().map(|new| (self.new.says[*new], *new)),
        ) {
            self.pair_whole(old, new);
        }
    }

    /// Rule 2 for what is somewhere else now.
    fn pair_moved(&mut self) {
        let olds: Vec<usize> = (0..self.taken.len())
            .filter(|old| !self.taken[*old] && self.old.word_count(*old) >= TELLING_WORDS)
            .collect();
        let news: Vec<usize> = (0..self.old_of.len())
            .filter(|new| self.old_of[*new].is_none())
            .filter(|new| self.new.word_count(*new) >= TELLING_WORDS)
            .collect();
        // One around others comes before them, and takes them with it.
        self.pair_only_ones(&olds, &news);
    }

    /// Rule 5 for a declaration that is somewhere else now.
    fn pair_moved_and_changed(&mut self) {
        let olds = (0..self.taken.len())
            .filter(|old| !self.taken[*old] && self.old.is_declaration(*old))
            .filter_map(|old| Some(((self.old.kind(old), self.old.name(old)?), old)));
        let news = (0..self.old_of.len())
            .filter(|new| self.old_of[*new].is_none() && self.new.is_declaration(*new))
            .filter_map(|new| Some(((self.new.kind(new), self.new.name(new)?), new)));
        for (old, new) in only_ones(olds, news) {
            self.pair(old, new);
        }
    }

    /// Rules 2 to 6 for what is right inside of a pair and still has none.
    fn pair_changed(&mut self, old: usize, new: usize) {
        let (olds, news) = self.left_over(old, new);
        if olds.is_empty() || news.is_empty() {
            return;
        }
        for (olds, news) in self.gaps(old, new) {
            self.pair_bodies(&olds, &news);
            self.pair_wrapped(&olds, &news);
            self.pair_around_change(&olds, &news);
        }

        // Declarations by their names, in whatever order they are now.
        let (olds, news) = self.left_over(old, new);
        let named = |side: &Side, of: &[usize]| -> Vec<((NodeKind, u64), usize)> {
            of.iter()
                .filter(|node| side.is_declaration(**node))
                .filter_map(|node| Some(((side.kind(*node), side.name(*node)?), *node)))
                .collect()
        };
        for (old, new) in only_ones(named(&self.old, &olds), named(&self.new, &news)) {
            self.pair(old, new);
        }

        for (olds, news) in self.gaps(old, new) {
            self.pair_named(&olds, &news);
            self.pair_similar(&olds, &news);
        }
    }

    /// The unpaired nodes right inside of a pair, in groups: what is between the same two
    /// neighbours that have a pair.
    fn gaps(&self, old: usize, new: usize) -> Vec<(Vec<usize>, Vec<usize>)> {
        let mut gaps = Vec::new();
        let mut old_gap = Vec::new();
        let mut olds = self.old.tree.children(old).peekable();
        let mut new_gap = Vec::new();
        for new in self.new.tree.children(new) {
            let Some(pair) = self.old_of[new] else {
                new_gap.push(new);
                continue;
            };
            // One that came from elsewhere, or from further up, is no neighbour.
            if self.old.tree.nodes[pair].parent as usize != old
                || olds.peek().is_none_or(|next| *next > pair)
            {
                continue;
            }
            while let Some(before) = olds.next_if(|old| *old < pair) {
                if !self.taken[before] {
                    old_gap.push(before);
                }
            }
            olds.next();
            gaps.push((std::mem::take(&mut old_gap), std::mem::take(&mut new_gap)));
        }
        old_gap.extend(olds.filter(|old| !self.taken[*old]));
        gaps.push((old_gap, new_gap));
        gaps.retain(|(olds, news)| !olds.is_empty() && !news.is_empty());
        gaps
    }

    /// Rule 2 where something was put around a node, or taken away from around it.
    fn pair_wrapped(&mut self, olds: &[usize], news: &[usize]) {
        let inside = |tree: &Tree, tops: &[usize]| -> Vec<(usize, bool)> {
            tops.iter()
                .flat_map(|top| {
                    (*top..tree.nodes[*top].next as usize).map(move |at| (at, at == *top))
                })
                .collect()
        };
        let olds = inside(self.old.tree, olds).into_iter();
        let olds: Vec<_> = olds.filter(|(old, _)| !self.taken[*old]).collect();
        let news = inside(self.new.tree, news).into_iter();
        let news: Vec<_> = news
            .filter(|(new, _)| self.old_of[*new].is_none())
            .collect();
        let pairs = only_ones(
            olds.iter().map(|old| (self.old.says[old.0], *old)),
            news.iter().map(|new| (self.new.says[new.0], *new)),
        );
        for ((old, is_old_top), (new, is_new_top)) in pairs {
            // A name in the middle of both is likely another use of it.
            if is_old_top || is_new_top || self.old.word_count(old) >= TELLING_WORDS {
                self.pair_whole(old, new);
            }
        }
    }

    /// Rule 4.
    fn pair_around_change(&mut self, olds: &[usize], news: &[usize]) {
        let Change {
            start,
            old_end,
            is_one,
            ..
        } = self.change;
        if !is_one {
            return;
        }
        for &old in olds {
            let (from, to) = self.old.tree.place(old);
            if from > start || to < old_end || self.taken[old] {
                continue;
            }
            let place = (from, self.change.moved(to));
            let same = news.iter().find(|new| {
                self.old_of[**new].is_none()
                    && self.new.kind(**new) == self.old.kind(old)
                    && self.new.tree.place(**new) == place
            });
            if let Some(&new) = same.filter(|new| self.is_around_change(old, **new)) {
                self.pair_best(old, new);
            }
        }
    }

    /// Whether all that changed, be it one change or several, is in both, and they begin and end where
    /// they did.
    fn is_around_change(&self, old: usize, new: usize) -> bool {
        let Change {
            start,
            old_end,
            new_end,
            ..
        } = self.change;
        let (from, to) = self.old.tree.place(old);
        let is_around = from <= start && to >= old_end && to - from > old_end - start;
        let place = self.new.tree.place(new);
        is_around && place == (from, self.change.moved(to)) && place.1 - place.0 > new_end - start
    }

    /// Pairs two nodes that seem to be the same but for a change inside, unless one was put
    /// around the other: then it is a node in one of them that is more alike.
    fn pair_best(&mut self, old: usize, new: usize) {
        let kind = self.old.kind(old);
        let inside = |side: &Side, node: usize| -> Vec<usize> {
            (node + 1..side.tree.nodes[node].next as usize)
                .filter(|at| side.kind(*at) == kind)
                .collect()
        };
        let mut olds = inside(&self.old, old);
        olds.retain(|old| !self.taken[*old]);
        let mut news = inside(&self.new, new);
        news.retain(|new| self.old_of[*new].is_none());
        if olds.is_empty() && news.is_empty() {
            self.pair(old, new);
            return;
        }

        // What is in a body says little of what is around it: when something is put around a
        // body's statements, or taken away, they stay. So the heads come first, then what
        // is in no other of the kind.
        let alike = |pairs: &Self, old: usize, new: usize| {
            let same_kind = |other| other == kind;
            let in_head = |other| other == kind || is_body(other);
            [
                shared_words(
                    &pairs.old.words_but(old, in_head),
                    &pairs.new.words_but(new, in_head),
                ),
                shared_words(
                    &pairs.old.words_but(old, same_kind),
                    &pairs.new.words_but(new, same_kind),
                ),
                shared_words(&pairs.old.words_in(old), &pairs.new.words_in(new)),
            ]
        };
        let given = alike(self, old, new);
        let is_placed = self.is_around_change(old, new);
        let mut best = (given, Some((old, new)));
        let others = news.into_iter().map(|at| (old, at));
        for (old, new) in others.chain(olds.into_iter().map(|at| (at, new))) {
            let score = alike(self, old, new);
            // The place of the change says which of two with the same head it is.
            if is_placed && given[0] == ALL_WORDS && score[0] == given[0] {
                continue;
            }
            match score.cmp(&best.0) {
                Ordering::Greater => best = (score, Some((old, new))),
                // As much alike as another one: nobody can tell.
                Ordering::Equal => best.1 = None,
                Ordering::Less => {}
            }
        }
        if let Some((old, new)) = best.1 {
            self.pair(old, new);
        }
    }

    /// Rule 5.
    fn pair_named(&mut self, olds: &[usize], news: &[usize]) {
        let named = |side: &Side, of: &[usize]| -> Vec<((NodeKind, u64), usize)> {
            of.iter()
                .filter_map(|node| Some(((side.kind(*node), side.name(*node)?), *node)))
                .collect()
        };
        for (old, new) in only_ones(named(&self.old, olds), named(&self.new, news)) {
            self.pair_best(old, new);
        }
    }

    /// Rule 3.
    fn pair_bodies(&mut self, olds: &[usize], news: &[usize]) {
        let bodies = |side: &Side, of: &[usize]| -> Vec<((NodeKind, Part), usize)> {
            of.iter()
                .map(|node| ((side.kind(*node), side.tree.nodes[*node].part), *node))
                .filter(|((kind, part), _)| *part != Part::Item && is_body(*kind))
                .collect()
        };
        for (old, new) in only_ones(bodies(&self.old, olds), bodies(&self.new, news)) {
            self.pair(old, new);
        }
    }

    /// Rule 6.
    fn pair_similar(&mut self, olds: &[usize], news: &[usize]) {
        let olds: Vec<usize> = olds
            .iter()
            .copied()
            .filter(|old| !self.taken[*old])
            .collect();
        let is_free = |new: &usize| self.old_of[*new].is_none();
        let news: Vec<usize> = news.iter().copied().filter(is_free).collect();
        if olds.len() * news.len() > MOST_COMPARED {
            return;
        }

        let new_words: Vec<_> = news.iter().map(|new| self.new.words_in(*new)).collect();
        let mut scores: Vec<(u64, usize, usize)> = Vec::new();
        for &old in &olds {
            let old_words = self.old.words_in(old);
            for (&new, new_words) in news.iter().zip(&new_words) {
                if self.old.kind(old) != self.new.kind(new) {
                    continue;
                }
                let score = shared_words(&old_words, new_words);
                if score > ALL_WORDS / 2 {
                    scores.push((score, old, new));
                }
            }
        }
        scores.sort_by_key(|(score, old, new)| (std::cmp::Reverse(*score), *old, *new));
        let mut rest = scores.as_slice();
        while let Some(&(score, old, new)) = rest.first() {
            rest = &rest[1..];
            if self.taken[old] || self.old_of[new].is_some() {
                continue;
            }
            // Another one just as similar makes it a guess.
            let is_tie = scores.iter().any(|(other, other_old, other_new)| {
                *other == score
                    && ((*other_old == old
                        && *other_new != new
                        && self.old_of[*other_new].is_none())
                        || (*other_new == new && *other_old != old && !self.taken[*other_old]))
            });
            if !is_tie {
                self.pair_best(old, new);
            }
        }
    }
}

/// How many of the words of two nodes both have, out of [`ALL_WORDS`].
fn shared_words(olds: &HashMap<&str, u32>, news: &HashMap<&str, u32>) -> u64 {
    let count = |words: &HashMap<&str, u32>| words.values().copied().map(u64::from).sum::<u64>();
    let shared = olds.iter().map(|(word, count)| {
        let other = news.get(word).copied().unwrap_or(0);
        u64::from(other.min(*count))
    });
    shared.sum::<u64>() * ALL_WORDS / count(olds).max(count(news)).max(1)
}

/// The pairs of what has the same key, where only one on each side has it, in the order of
/// the first.
fn only_ones<K, V>(
    olds: impl IntoIterator<Item = (K, V)>,
    news: impl IntoIterator<Item = (K, V)>,
) -> Vec<(V, V)>
where
    K: Eq + std::hash::Hash + Copy,
    V: Copy,
{
    let only = |found: Vec<(K, V)>| {
        let mut by_key: HashMap<K, Option<V>> = HashMap::default();
        for (key, value) in &found {
            by_key
                .entry(*key)
                .and_modify(|only| *only = None)
                .or_insert(Some(*value));
        }
        (found, by_key)
    };
    let (olds, old_ones) = only(olds.into_iter().collect());
    let (_, new_ones) = only(news.into_iter().collect());
    olds.into_iter()
        .filter_map(|(key, _)| {
            let old = old_ones.get(&key).copied().flatten()?;
            let new = new_ones.get(&key).copied().flatten()?;
            Some((old, new))
        })
        .collect()
}
