//! Writing machine code on several threads (`docs/roadmap-done.md` 7.4): a
//! module is split by function into parts, each lowered, inlined and
//! written in an LLVM context of its own, and the objects are linked
//! together.
//!
//! - **A part defines its share of the functions** ([`Part::owned`]),
//!   balanced by instruction count in module order, so the split depends on
//!   the module alone, never on the machine.
//! - **It copies the `=>` functions it calls** ([`Part::copies`]), as
//!   `available_externally`, so they still inline; the owner's definition
//!   is the one address.
//! - **Part 0 holds what there is one of**: the global variables, the
//!   thread-local slots and the code around them, the backend's own
//!   routines that other objects link to (`memcpy`, the entry, exports'
//!   C entries, assembly). Other parts declare those and keep private
//!   copies of the routines that hold no state.

use std::sync::Barrier;

use lilac_ir::{LirCallee, LirFunc, LirInst, LirModule};
use lilac_span::hash::{HashMap, HashSet};

/// The instructions a part should hold at least, before a module is split
/// further.
const INSTRUCTIONS_PER_PART: usize = 40_000;

/// The most parts a module is split into without being asked.
const MOST_PARTS: usize = 8;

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

/// One part of a split module.
#[derive(Debug)]
pub(crate) struct Part<'a> {
    /// Its number; part 0 holds what there is one of.
    pub index: usize,
    /// The functions whose bodies it defines.
    pub owned: HashSet<&'a str>,
    /// The `=>` functions it lowers as `available_externally` copies,
    /// because it calls them.
    pub copies: HashSet<&'a str>,
}

impl Part<'_> {
    /// Whether it defines what there is one of.
    pub(crate) fn is_first(&self) -> bool {
        self.index == 0
    }
}

/// How many parts `lir` is split into when nobody says: one per
/// [`INSTRUCTIONS_PER_PART`], at most [`MOST_PARTS`].
pub(crate) fn automatic_count(lir: &LirModule) -> usize {
    let instructions: usize = lir.funcs.iter().map(size).sum();
    (instructions / INSTRUCTIONS_PER_PART).clamp(1, MOST_PARTS)
}

/// Splits `lir`'s function bodies into `count` parts.
pub(crate) fn plan(lir: &LirModule, count: usize) -> Vec<Part<'_>> {
    let count = count.max(1);
    let mut parts: Vec<Part<'_>> = (0..count)
        .map(|index| Part {
            index,
            owned: HashSet::default(),
            copies: HashSet::default(),
        })
        .collect();
    let mut loads = vec![0usize; count];
    for func in lir.funcs.iter().filter(|func| !func.is_extern) {
        let lightest = (0..count).min_by_key(|&index| loads[index]).unwrap_or(0);
        loads[lightest] += size(func).max(1);
        parts[lightest].owned.insert(func.name.as_str());
    }
    let by_name: HashMap<&str, &LirFunc> = lir
        .funcs
        .iter()
        .map(|func| (func.name.as_str(), func))
        .collect();
    for part in &mut parts {
        let mut pending: Vec<&str> = part.owned.iter().copied().collect();
        while let Some(name) = pending.pop() {
            let Some(func) = by_name.get(name) else {
                continue;
            };
            for callee in callees(func) {
                let Some(target) = by_name.get(callee) else {
                    continue;
                };
                if target.inline
                    && !target.is_extern
                    && !part.owned.contains(callee)
                    && part.copies.insert(target.name.as_str())
                {
                    pending.push(target.name.as_str());
                }
            }
        }
    }
    parts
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
