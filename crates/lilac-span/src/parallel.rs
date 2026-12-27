//! Work on each function apart, on several threads: what only reads the checked
//! program, and answers for one function whatever the others are.

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread::{available_parallelism, Builder};

/// The stack a compile needs: run one on a thread this big.
///
/// Every pass recurses over the syntax tree, and the parser bounds its
/// nesting (`lilac_parse::MAX_NESTING`), so this covers the deepest program
/// it accepts, in a debug build. It is reserved address space, not memory
/// used up front. The main thread's stack (1 MiB on Windows) is too small.
pub const COMPILE_STACK_BYTES: usize = 64 << 20;

/// The most threads that share the work. More gave nothing on a
/// 16-core machine: they wait for each other's memory.
const MOST_THREADS: usize = 8;

/// How many items a thread takes at a time, and too few to share.
const BATCH: usize = 128;

/// The answer to each of `0..count`, in order. Each thread asks with a
/// `state` of its own, made by `start`: what it remembers between items.
/// An answer may not depend on which items the state has met.
pub fn each<S, T: Send>(
    count: usize,
    start: impl Fn() -> S + Sync,
    answer: impl Fn(&mut S, usize) -> T + Sync,
) -> Vec<T> {
    let answers = |state: &mut S, batch: Range<usize>| -> Vec<T> {
        batch.map(|index| answer(state, index)).collect()
    };
    batches(count, start, answers)
        .into_iter()
        .flatten()
        .collect()
}

/// Changes `items`, a run of neighbours at a time: `change` gets each run's
/// number and items. Gives its answers in order. Where runs are cut depends on
/// how many items there are alone.
pub fn change<I: Send, T: Send>(
    items: &mut [I],
    change: impl Fn(usize, &mut [I]) -> T + Sync,
) -> Vec<T> {
    let count = items.len();
    let runs: Vec<Mutex<&mut [I]>> = items.chunks_mut(BATCH).map(Mutex::new).collect();
    batches(
        count,
        || (),
        |(), batch| {
            let number = batch.start / BATCH;
            // Each run is locked once, by the thread that got it.
            let mut run = runs[number].lock().unwrap_or_else(PoisonError::into_inner);
            change(number, &mut run)
        },
    )
}

/// [`each`], a batch at a time: the answers to `0..count` cut into runs of
/// neighbours, in order. Where they are cut depends on `count` alone.
pub fn batches<S, T: Send>(
    count: usize,
    start: impl Fn() -> S + Sync,
    answer: impl Fn(&mut S, Range<usize>) -> T + Sync,
) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut state = start();
        let mut done = Vec::new();
        loop {
            let from = next.fetch_add(BATCH, Ordering::Relaxed);
            if from >= count {
                return done;
            }
            let to = count.min(from + BATCH);
            done.push((from, answer(&mut state, from..to)));
        }
    };

    let threads = available_parallelism().map_or(1, std::num::NonZero::get);
    let threads = threads.min(MOST_THREADS).min(count.div_ceil(BATCH));
    let mut batches = std::thread::scope(|scope| {
        // One that cannot start leaves its share to the others.
        let helpers: Vec<_> = (1..threads)
            .filter_map(|_| {
                let builder = Builder::new().stack_size(COMPILE_STACK_BYTES);
                builder.spawn_scoped(scope, work).ok()
            })
            .collect();
        let mut batches = work();
        for helper in helpers {
            match helper.join() {
                Ok(done) => batches.extend(done),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        batches
    });

    batches.sort_by_key(|(from, _)| *from);
    batches.into_iter().map(|(_, done)| done).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_come_in_order() {
        for count in [0, 1, BATCH, 10 * BATCH + 3] {
            let answers = each(count, || (), |(), index| index * 2);
            let wanted: Vec<usize> = (0..count).map(|index| index * 2).collect();
            assert_eq!(answers, wanted);
        }
    }

    #[test]
    fn every_item_changes_once() {
        for count in [0, 1, BATCH, 10 * BATCH + 3] {
            let mut items = vec![1; count];
            let runs = change(&mut items, |number, run| {
                for item in run.iter_mut() {
                    *item += number;
                }
                run.len()
            });
            let wanted: Vec<usize> = (0..count).map(|index| 1 + index / BATCH).collect();
            assert_eq!(items, wanted);
            assert_eq!(runs.iter().sum::<usize>(), count);
        }
    }

    #[test]
    #[should_panic(expected = "item 700")]
    fn a_panic_reaches_the_caller() {
        each(
            1000,
            || (),
            |(), index| assert!(index != 700, "item {index}"),
        );
    }
}
