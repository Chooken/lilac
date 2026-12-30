//! `lilac/tree`: all of a file as a tree (`lilac-tree`), for programs that show code as
//! something else than text.
//!
//! The answer comes from the text alone, so it never waits for a check. A file's tree is
//! kept once somebody asked for it, so that a node has the same number in the next one.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use lilac_span::hash::HashMap;

use lilac_driver::COMPILE_STACK_BYTES;
pub use lilac_tree::Loose;
use lilac_tree::{Known, Tree};
use lsp_types::Url;

/// How many files that aren't open keep the tree they were last asked for.
const MOST_CLOSED: usize = 16;

/// The trees that were asked for.
pub struct Trees {
    by_file: HashMap<Url, Kept>,
    /// How many times one was asked for.
    asked: u64,
    /// No node of any file has this number or a higher one.
    next_id: u32,
    /// What tells its numbers from those of another server.
    workspace: String,
}

impl Default for Trees {
    fn default() -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |since| since.as_nanos());
        let one = SERVERS.fetch_add(1, Ordering::Relaxed);
        Self {
            by_file: HashMap::default(),
            asked: 0,
            next_id: 0,
            workspace: format!("{now}-{one}"),
        }
    }
}

/// How many servers this program has had.
static SERVERS: AtomicU64 = AtomicU64::new(0);

/// How many other texts of one file have a tree.
const MOST_VIEWS: usize = 2;

/// How many changes of one file are remembered.
const MOST_CHANGES: usize = 4;

struct Kept {
    known: Known,
    asked: u64,
    /// Other texts of the file that were asked about, the newest last: that of the last check,
    /// and one that a program was built from.
    views: Vec<Arc<View>>,
    /// The file with changes that were asked for, from what it is now. When it
    /// becomes one of them, the nodes have the numbers that the answer named.
    changed: Vec<Known>,
}

impl Kept {
    fn new(known: Known, asked: u64) -> Self {
        Self {
            known,
            asked,
            views: Vec::new(),
            changed: Vec::new(),
        }
    }

    /// Has it hold `text`.
    fn update(&mut self, text: &str, next_id: &mut u32) {
        if self.known.text() == text {
            return;
        }
        let mut changed = std::mem::take(&mut self.changed).into_iter();
        if let Some(known) = changed.find(|known| known.text() == text) {
            self.known = known;
        } else {
            self.known.update(text, next_id);
        }
    }
}

/// A text of a file, and its tree with the numbers of the nodes.
#[derive(Debug)]
pub struct View {
    /// The text.
    pub text: String,
    /// Its tree.
    pub tree: Tree,
    /// The number of each node.
    pub ids: Vec<u32>,
    workspace: String,
}

impl View {
    fn new(known: &Known, workspace: &str) -> Self {
        Self {
            text: known.text().to_owned(),
            tree: known.tree().clone(),
            ids: known.ids().to_vec(),
            workspace: workspace.to_owned(),
        }
    }

    /// It as `lilac/tree` gives it.
    #[must_use]
    pub fn written(&self) -> serde_json::Value {
        written(&self.workspace, &self.text, &self.tree, &self.ids)
    }
}

impl Trees {
    /// The answer for the file at `uri`, which holds `text`. `is_open` says of a file whether
    /// its document is.
    pub fn answer(
        &mut self,
        uri: &Url,
        text: &str,
        is_open: impl Fn(&Url) -> bool,
    ) -> serde_json::Value {
        self.kept(uri, text);
        let known = &self.by_file[uri].known;
        let answer = written(&self.workspace, known.text(), known.tree(), known.ids());
        self.forget(is_open);
        answer
    }

    /// The tree of the file at `uri`, which holds `text`.
    pub fn known(&mut self, uri: &Url, text: &str, is_open: impl Fn(&Url) -> bool) -> &Known {
        self.kept(uri, text);
        self.forget(is_open);
        &self.by_file[uri].known
    }

    fn kept(&mut self, uri: &Url, text: &str) -> &mut Kept {
        self.asked += 1;
        let asked = self.asked;
        let next_id = &mut self.next_id;
        let kept = self
            .by_file
            .entry(uri.clone())
            .or_insert_with(|| Kept::new(Known::new(text.to_owned(), next_id), asked));
        kept.asked = asked;
        kept.update(text, &mut self.next_id);
        kept
    }

    /// The numbers of all nodes of the file at `uri` once it holds `after` in place of `text`.
    pub fn numbers_after(&mut self, uri: &Url, text: &str, after: &str) -> Vec<u32> {
        self.kept(uri, text);
        let next_id = &mut self.next_id;
        let Some(kept) = self.by_file.get_mut(uri) else {
            return Vec::new();
        };
        let mut changed = kept.known.clone();
        changed.update(after, next_id);
        let ids = changed.ids().to_vec();
        if kept.changed.len() == MOST_CHANGES {
            kept.changed.remove(0);
        }
        kept.changed.push(changed);
        ids
    }

    /// The tree of `text`, which the file held a little earlier or later than what its
    /// tree was last asked for: a node that is in both has one number. The file's own tree
    /// stays as it is. `now` is what it holds, for one that nobody asked about before.
    pub fn view(
        &mut self,
        uri: &Url,
        now: &str,
        text: &str,
        is_open: impl Fn(&Url) -> bool,
    ) -> Arc<View> {
        self.asked += 1;
        let asked = self.asked;
        let next_id = &mut self.next_id;
        let kept = self
            .by_file
            .entry(uri.clone())
            .or_insert_with(|| Kept::new(Known::new(now.to_owned(), next_id), asked));
        kept.asked = asked;
        let known = kept.views.iter().position(|view| view.text == text);
        let view = if let Some(at) = known {
            kept.views.remove(at)
        } else {
            let mut other = kept.known.clone();
            other.update(text, &mut self.next_id);
            Arc::new(View::new(&other, &self.workspace))
        };
        kept.views.push(Arc::clone(&view));
        if kept.views.len() > MOST_VIEWS {
            kept.views.remove(0);
        }
        self.forget(is_open);
        view
    }

    /// Forgets the files that aren't open and were asked about longest ago.
    fn forget(&mut self, is_open: impl Fn(&Url) -> bool) {
        let closed = self.by_file.iter().filter(|(file, _)| !is_open(file));
        let mut closed: Vec<(u64, Url)> = closed
            .map(|(file, kept)| (kept.asked, file.clone()))
            .collect();
        closed.sort_unstable();
        for (_, file) in closed.iter().rev().skip(MOST_CLOSED) {
            self.by_file.remove(file);
        }
    }
}

/// The tree of `text`, which is a file or of the kind that `loose` says. Nothing is kept of
/// it, so its nodes are in no other tree. `None` when the system gives no thread for it.
#[must_use]
pub fn read(text: &str, loose: Option<Loose>) -> Option<String> {
    let work = || {
        let tree = loose.map_or_else(|| Tree::read(text), |code| Tree::read_loose(text, code));
        let ids: Vec<u32> = (0..).take(tree.nodes.len()).collect();
        written("", text, &tree, &ids).to_string()
    };
    if nesting(text) <= SHALLOW {
        return Some(work());
    }
    std::thread::scope(|scope| {
        let builder = std::thread::Builder::new().stack_size(COMPILE_STACK_BYTES);
        builder.spawn_scoped(scope, work).ok()?.join().ok()
    })
}

/// How deep code may nest that is read on whatever thread asks.
const SHALLOW: usize = 24;

/// The words that begin something inside of which there can be the same again without a
/// bracket: `else if`, `loop if`, a type that a function gives.
const NESTING_WORDS: [&str; 9] = [
    "else", "function", "if", "loop", "match", "readonly", "ref", "unsafe", "lent",
];

/// How deep `text` nests at most: its brackets, and all of those words. A bracket in a text
/// or a comment counts too.
fn nesting(text: &str) -> usize {
    let mut open = Vec::new();
    let mut deepest = 0;
    for byte in text.bytes() {
        match byte {
            b'(' => open.push(b')'),
            b'[' => open.push(b']'),
            b'{' => open.push(b'}'),
            _ if open.last() == Some(&byte) => {
                open.pop();
            }
            _ => {}
        }
        deepest = deepest.max(open.len());
    }
    let is_word = |letter: char| letter.is_alphanumeric() || letter == '_';
    let words = text.split(|letter: char| !is_word(letter));
    deepest + words.filter(|word| NESTING_WORDS.contains(word)).count()
}

fn written(workspace: &str, text: &str, tree: &Tree, ids: &[u32]) -> serde_json::Value {
    serde_json::json!({
        "workspace": workspace,
        "text": text,
        "pieces": pieces(tree),
        "nodes": nodes(tree, ids),
        "mistakes": mistakes(tree),
    })
}

/// Of each piece the bytes between it and the one before, its length and its kind.
fn pieces(tree: &Tree) -> String {
    let mut out = String::with_capacity(tree.pieces.len() * 4);
    let mut end = 0;
    for piece in &tree.pieces {
        put(&mut out, i64::from(piece.start) - end);
        put(&mut out, i64::from(piece.end - piece.start));
        put(&mut out, piece.kind as i64);
        end = i64::from(piece.end);
    }
    out
}

/// Of each node its kind, its part, and how much its number and its first piece are past
/// those of the node before; and how many pieces it has. One around others comes before
/// them.
fn nodes(tree: &Tree, ids: &[u32]) -> String {
    let mut out = String::with_capacity(tree.nodes.len() * 7);
    let (mut last_id, mut last_first) = (0, 0);
    for (node, id) in tree.nodes.iter().zip(ids) {
        put(&mut out, node.kind as i64);
        put(&mut out, node.part as i64);
        put(&mut out, i64::from(*id) - last_id);
        put(&mut out, i64::from(node.first) - last_first);
        put(&mut out, i64::from(node.end - node.first));
        last_id = i64::from(*id);
        last_first = i64::from(node.first);
    }
    out
}

/// Of each node with a mistake of its own how far it is behind the one before.
fn mistakes(tree: &Tree) -> String {
    let mut out = String::new();
    let mut last = 0;
    for (row, node) in (0..).zip(&tree.nodes) {
        if node.has_mistake {
            put(&mut out, row - last);
            last = row;
        }
    }
    out
}

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Writes `number` as source maps do (Base64 VLQ): five bits to a letter, the lowest ones
/// first, with the sixth where more follow. The lowest bit of all is the sign.
pub(crate) fn put(out: &mut String, number: i64) {
    let mut rest = number.unsigned_abs() << 1 | u64::from(number < 0);
    loop {
        let more = rest > 31;
        let digit = (rest & 31) | (u64::from(more) << 5);
        out.push(char::from(DIGITS[usize::try_from(digit).unwrap_or(0)]));
        rest >>= 5;
        if !more {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{nesting, put, read, Loose, SHALLOW};

    #[test]
    fn deep_code_is_known_before_it_is_read() {
        assert_eq!(nesting("f(a, b[1], { c })"), 2);
        assert_eq!(nesting("if a then b else if c then d else e"), 4);
        assert_eq!(nesting("(]](("), 3);
    }

    /// On a stack as small as Windows gives a program's own thread, in a debug build.
    #[test]
    fn code_that_is_shallow_enough_needs_no_large_stack() {
        let around = |open: &str, close: &str| {
            let depth = SHALLOW / open.matches(['(', '[', '{']).count().max(1);
            format!("{}a{}", open.repeat(depth), close.repeat(depth))
        };
        let codes = [
            around("(-", ")"),
            around("f(1, ", ")"),
            around("f({ x = ", " })"),
            around("a or b and c == d < e + f * (", ")"),
            around("T { a = ", " }"),
            "if a then b else ".repeat(SHALLOW / 2) + "c",
        ];
        for code in codes {
            assert!(nesting(&code) <= SHALLOW, "{code}");
            for loose in [None, Some(Loose::Values), Some(Loose::Statements)] {
                let code = code.clone();
                let thread = std::thread::Builder::new().stack_size(1 << 20);
                let read = thread.spawn(move || read(&code, loose)).expect("a thread");
                assert!(read.join().expect("no overflow").is_some());
            }
        }
    }

    #[test]
    fn numbers_are_written_as_in_source_maps() {
        for (number, text) in [
            (0, "A"),
            (1, "C"),
            (-1, "D"),
            (15, "e"),
            (16, "gB"),
            (1000, "w+B"),
        ] {
            let mut out = String::new();
            put(&mut out, number);
            assert_eq!(out, text);
        }
    }
}
