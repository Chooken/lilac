//! Work on each function apart, on several threads: what only reads the checked
//! program, and answers for one function whatever the others are.

use std::sync::atomic::{AtomicUsize, Ordering};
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
pub(crate) fn each<S, T: Send>(
    count: usize,
    start: impl Fn() -> S + Sync,
    answer: impl Fn(&mut S, usize) -> T + Sync,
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
            let answers: Vec<T> = (from..to).map(|index| answer(&mut state, index)).collect();
            done.push((from, answers));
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
    batches.into_iter().flat_map(|(_, done)| done).collect()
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
    #[should_panic(expected = "item 700")]
    fn a_panic_reaches_the_caller() {
        each(
            1000,
            || (),
            |(), index| assert!(index != 700, "item {index}"),
        );
    }
}
