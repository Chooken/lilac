//! Writing machine code on several threads (`docs/roadmap-done.md` 7.4): a
//! module is split by function into parts, each lowered, inlined and
//! written in an LLVM context of its own, and the objects are linked
//! together.
//!
//! - **A part defines its share of the functions** ([`Part::owned`]): those of
//!   the source files that fall to it (a large file is shared out by its
//!   functions' names). The split depends on those names alone, so an edit moves no function to another part, and changes
//!   few of them. A part whose code is as before keeps its object.
//!   (An optimized build shares them out otherwise: [`optimized`].)
//! - **It copies the `=>` functions it calls** ([`Part::funcs`]), as
//!   `available_externally`, so they still inline; the owner's definition
//!   is the one address.
//! - **It holds nothing else of the program**, only what its functions use
//!   (`Lower::function`, `Lower::data_address`).
//! - **Part 0 holds what there is one of**: the global variables, the
//!   thread-local slots and the code around them, the backend's own
//!   routines that other objects link to (`memcpy`, the entry, exports'
//!   C entries, assembly). Other parts declare those and keep private
//!   copies of the routines that hold no state.

pub(crate) mod optimized;

use std::hash::{Hash, Hasher};
use std::sync::Barrier;

use lilac_ir::{LirCallee, LirFunc, LirInst, LirModule};
use lilac_span::hash::{HashMap, HashSet, QuickHasher};

/// The instructions a part should hold at least, before a module is split
/// further.
const INSTRUCTIONS_PER_PART: usize = 5_000;

/// The instructions of one source file that stay together. A larger one would
/// keep a thread busy long after the others are done.
const INSTRUCTIONS_PER_FILE: usize = 4_000;

/// The most parts a module is split into without being asked.
const MOST_PARTS: usize = 64;

/// The most threads that write them.
const MOST_THREADS: usize = 16;

/// How often the threads meet: after lowering, checking and the passes.
const MEETINGS: usize = 3;

/// One thread's meetings with the others. A thread that ends early, by a
/// panic too, still counts at those left, so the others never wait for it.
pub(crate) struct Steps<'a> {
    barrier: &'a Barrier,
    left: usize,
}

impl<'a> Steps<'a> {
    pub(crate) fn new(barrier: &'a Barrier) -> Self {
        Self {
            barrier,
            left: MEETINGS,
        }
    }

    /// Waits until every thread is done with this step.
    pub(crate) fn meet(&mut self) {
        self.left -= 1;
        self.barrier.wait();
    }
}

impl Drop for Steps<'_> {
    fn drop(&mut self) {
        while self.left > 0 {
            self.meet();
        }
    }
}

/// How a part holds a function.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Held {
    /// It defines it, and others may call it.
    Shared,
    /// It defines it, and nothing else names it.
    Private,
    /// Another part defines it. This one has a copy to inline.
    Copy,
}

/// One part of a split module.
#[derive(Debug)]
pub(crate) struct Part<'a> {
    /// Its number; part 0 holds what there is one of.
    pub index: usize,
    /// The functions it lowers, by name.
    pub funcs: Vec<(&'a LirFunc, Held)>,
}

impl<'a> Part<'a> {
    /// Whether it defines what there is one of.
    pub(crate) fn is_first(&self) -> bool {
        self.index == 0
    }

    /// The functions it defines.
    pub(crate) fn owned(&self) -> impl Iterator<Item = &'a LirFunc> + '_ {
        let owned = self.funcs.iter().filter(|(_, held)| *held != Held::Copy);
        owned.map(|(func, _)| *func)
    }
}

/// How many parts `lir` is split into when nobody says: one per
/// [`INSTRUCTIONS_PER_PART`], at most [`MOST_PARTS`]. Another count moves
/// most functions, so it is a power of two, which seldom changes.
pub(crate) fn automatic_count(lir: &LirModule) -> usize {
    let instructions: usize = lir.funcs.iter().map(size).sum();
    let count = (instructions / INSTRUCTIONS_PER_PART).max(1);
    (1 << count.ilog2()).min(MOST_PARTS)
}

/// Splits `lir`'s function bodies into `count` parts. Functions `home` gives one
/// answer for, such as a source file's, go in one part, or in a few when they
/// are more than [`INSTRUCTIONS_PER_FILE`].
pub(crate) fn plan(lir: &LirModule, count: usize, home: impl Fn(&LirFunc) -> u64) -> Vec<Part<'_>> {
    let count = count.max(1);
    let defined = lir.funcs.iter().filter(|func| !func.is_extern);
    let homes: Vec<(&LirFunc, u64)> = defined.map(|func| (func, home(func))).collect();
    let mut sizes: HashMap<u64, usize> = HashMap::default();
    for (func, home) in &homes {
        *sizes.entry(*home).or_default() += size(func);
    }

    let mut owned: Vec<Vec<&LirFunc>> = vec![Vec::new(); count];
    for (func, home) in homes {
        // A power of two, so a file that grows seldom moves its functions.
        let shares = (sizes[&home] / INSTRUCTIONS_PER_FILE + 1).next_power_of_two();
        let place = match shares {
            1 => home,
            _ => hash_of(&(home, hash_of(&func.name.as_str()) % shares as u64)),
        };
        let part = usize::try_from(place % count as u64).unwrap_or(0);
        owned[part].push(func);
    }

    let inlined = lir.funcs.iter();
    let inlined = inlined.filter(|func| func.inline && !func.is_extern);
    let inlined: HashMap<&str, &LirFunc> = inlined.map(|func| (func.name.as_str(), func)).collect();
    let parts = owned.into_iter().enumerate();
    parts
        .map(|(index, owned)| with_copies(index, owned, &inlined))
        .collect()
}

fn hash_of(value: &impl Hash) -> u64 {
    let mut hasher = QuickHasher::default();
    value.hash(&mut hasher);
    hasher.finish()
}

/// The part `index` defining `owned`, with copies of those of `inlined` they
/// call.
fn with_copies<'a>(
    index: usize,
    owned: Vec<&'a LirFunc>,
    inlined: &HashMap<&str, &'a LirFunc>,
) -> Part<'a> {
    let mut held: HashSet<&str> = owned.iter().map(|func| func.name.as_str()).collect();
    let mut funcs: Vec<(&LirFunc, Held)> =
        owned.into_iter().map(|func| (func, Held::Shared)).collect();
    let mut at = 0;
    while let Some((func, _)) = funcs.get(at) {
        let called = callees(func).filter_map(|name| inlined.get(name));
        let new: Vec<&LirFunc> = called
            .filter(|callee| held.insert(callee.name.as_str()))
            .copied()
            .collect();
        funcs.extend(new.into_iter().map(|func| (func, Held::Copy)));
        at += 1;
    }

    // The order the program was checked in says nothing about this part.
    funcs.sort_by(|(left, _), (right, _)| left.name.as_str().cmp(right.name.as_str()));
    Part { index, funcs }
}

/// Shares `parts` out among the threads that write them, by size: each to the
/// one with the least to do, the largest first.
pub(crate) fn shares(mut parts: Vec<Part<'_>>) -> Vec<Vec<Part<'_>>> {
    let work = |part: &Part<'_>| -> usize { part.funcs.iter().map(|(func, _)| size(func)).sum() };
    parts.sort_by_cached_key(|part| std::cmp::Reverse(work(part)));

    let threads = parts.len().clamp(1, MOST_THREADS);
    let mut shares: Vec<(usize, Vec<Part<'_>>)> = (0..threads).map(|_| (0, Vec::new())).collect();
    for part in parts {
        if let Some((load, share)) = shares.iter_mut().min_by_key(|(load, _)| *load) {
            *load += work(&part).max(1);
            share.push(part);
        }
    }
    shares.into_iter().map(|(_, share)| share).collect()
}

/// A function's instruction count.
fn size(func: &LirFunc) -> usize {
    func.blocks.iter().map(|block| block.insts.len() + 1).sum()
}

/// The functions `func` calls by name.
fn callees(func: &LirFunc) -> impl Iterator<Item = &str> {
    func.blocks
        .iter()
        .flat_map(|block| &block.insts)
        .filter_map(|inst| match inst {
            LirInst::Call {
                func: LirCallee::Func(name),
                ..
            } => Some(name.as_str()),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use super::{Steps, MEETINGS};

    /// A compiler bug in one part has to end the build, not hang it.
    #[test]
    fn a_part_that_panics_keeps_no_other_waiting() {
        let barrier = Barrier::new(2);
        std::thread::scope(|scope| {
            let broken = scope.spawn(|| {
                let mut steps = Steps::new(&barrier);
                steps.meet();
                panic!("a compiler bug");
            });
            let mut steps = Steps::new(&barrier);
            for _ in 0..MEETINGS {
                steps.meet();
            }
            assert!(broken.join().is_err());
        });
    }
}
