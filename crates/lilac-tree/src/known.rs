//! A file's tree as it goes on through its changes.

use lilac_span::hash::HashSet;

use crate::same::{carry_over, Carried};
use crate::Tree;

/// How many nodes that are gone are remembered, those inside of others too.
const MOST_GONE: usize = 20_000;

/// A file's text and tree, and a number for each node. A node that is still there after a
/// change keeps its number, and no number is ever given twice.
///
/// One that is gone and there again a little later, saying the same, has its number again:
/// after an undo, a cut and a paste, or half a line before it that took it for its own.
#[derive(Clone, Debug)]
pub struct Known {
    text: String,
    tree: Tree,
    ids: Vec<u32>,
    gone: Vec<Gone>,
}

fn take_one(next_id: &mut u32) -> u32 {
    *next_id += 1;
    *next_id - 1
}

/// A node that is gone, with all that was in it.
#[derive(Clone, Debug)]
struct Gone {
    /// What it said ([`Carried::says`]).
    says: u64,
    /// The numbers of it and of each node in it, in their order.
    ids: Vec<u32>,
}

impl Known {
    /// Reads a file for the first time. No node has the number `next_id` yet or a higher
    /// one, and none has afterwards.
    #[must_use]
    pub fn new(text: String, next_id: &mut u32) -> Self {
        let tree = Tree::read(&text);
        let ids = tree.nodes.iter().map(|_| take_one(next_id)).collect();
        Self {
            text,
            ids,
            tree,
            gone: Vec::new(),
        }
    }

    /// Reads it again with another text.
    pub fn update(&mut self, text: &str, next_id: &mut u32) {
        if text == self.text {
            return;
        }
        let tree = Tree::read(text);
        let carried = carry_over((&self.text, &self.tree), (text, &tree));
        let mut ids: Vec<Option<u32>> = carried
            .old_of
            .iter()
            .map(|old| old.map(|old| self.ids[old]))
            .collect();
        self.bring_back(&carried, &tree, &mut ids);
        self.remember_gone(&carried);

        self.ids = ids
            .into_iter()
            .map(|id| id.unwrap_or_else(|| take_one(next_id)))
            .collect();
        self.tree = tree;
        text.clone_into(&mut self.text);
    }

    /// Gives nodes with no number the one of a node that is gone and said the same.
    fn bring_back(&mut self, carried: &Carried, tree: &Tree, ids: &mut [Option<u32>]) {
        if self.gone.is_empty() {
            return;
        }
        let mut used: HashSet<u32> = ids.iter().copied().flatten().collect();
        for node in 0..ids.len() {
            if ids[node].is_some() || !carried.is_telling(node) {
                continue;
            }
            let says = carried.says[node];
            let count = tree.nodes[node].next as usize - node;
            let is_it = |gone: &Gone| gone.says == says && gone.ids.len() == count;
            // The last one that went.
            let Some(at) = self.gone.iter().rposition(is_it) else {
                continue;
            };
            let gone = self.gone.remove(at);
            for (id, old) in ids[node..].iter_mut().zip(gone.ids) {
                // A part of it may have stayed somewhere.
                if id.is_none() && used.insert(old) {
                    *id = Some(old);
                }
            }
        }
    }

    fn remember_gone(&mut self, carried: &Carried) {
        for (node, says) in &carried.gone {
            let end = self.tree.nodes[*node].next as usize;
            self.gone.push(Gone {
                says: *says,
                ids: self.ids[*node..end].to_vec(),
            });
        }
        let mut kept = 0;
        let is_too_much = |gone: &Gone| {
            kept += gone.ids.len();
            kept > MOST_GONE
        };
        if let Some(first) = self.gone.iter().rposition(is_too_much) {
            self.gone.drain(..=first);
        }
    }

    /// What it was last read from.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Its tree.
    #[must_use]
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    /// The number of each of the tree's nodes.
    #[must_use]
    pub fn ids(&self) -> &[u32] {
        &self.ids
    }

    /// About how many bytes it takes.
    #[must_use]
    pub fn size(&self) -> usize {
        let gone: usize = self.gone.iter().map(|gone| gone.ids.len() + 8).sum();
        self.text.capacity()
            + self.tree.pieces.capacity() * size_of::<crate::Piece>()
            + self.tree.nodes.capacity() * size_of::<crate::Node>()
            + (self.ids.capacity() + gone) * size_of::<u32>()
    }
}
