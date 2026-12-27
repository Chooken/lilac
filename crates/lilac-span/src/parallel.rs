//! Work on each function apart, on several threads: what only reads the checked
//! program, and answers for one function whatever the others are.

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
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

/// How many items of [`in_order`] a thread takes at a time, at most.
const MOST_TAKEN: usize = 16;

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

    let mut batches = on_threads(thread_count(count), work);
    batches.sort_by_key(|(from, _)| *from);
    batches.into_iter().map(|(_, done)| done).collect()
}

/// How many threads share `count` items.
fn thread_count(count: usize) -> usize {
    let threads = available_parallelism().map_or(1, std::num::NonZero::get);
    threads.min(MOST_THREADS).min(count.div_ceil(BATCH))
}

/// What `work` gives on each of `threads` threads, this one among them.
fn on_threads<T: Send>(threads: usize, work: impl Fn() -> Vec<T> + Sync) -> Vec<T> {
    std::thread::scope(|scope| {
        // One that cannot start leaves its share to the others.
        let helpers: Vec<_> = (1..threads)
            .filter_map(|_| {
                let builder = Builder::new().stack_size(COMPILE_STACK_BYTES);
                builder.spawn_scoped(scope, &work).ok()
            })
            .collect();
        let mut all = work();
        for helper in helpers {
            match helper.join() {
                Ok(done) => all.extend(done),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        all
    })
}

/// Does `work` for each of `0..needs.len()`, after it is done for all that
/// item `needs`, which may not lead back to it. Each thread has a state of its own, made
/// by `start`.
pub fn in_order<S>(
    needs: &[Vec<usize>],
    start: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, usize) + Sync,
) {
    let mut used_by: Vec<Vec<usize>> = vec![Vec::new(); needs.len()];
    for (item, needs) in needs.iter().enumerate() {
        for needed in needs {
            used_by[*needed].push(item);
        }
    }
    let missing: Vec<AtomicUsize> = needs
        .iter()
        .map(|needs| AtomicUsize::new(needs.len()))
        .collect();
    let ready = (0..needs.len()).filter(|item| needs[*item].is_empty());
    let line = Line {
        waiting: Mutex::new(Waiting {
            ready: ready.collect(),
            left: needs.len(),
            busy: 0,
        }),
        changed: Condvar::new(),
    };

    on_threads(thread_count(needs.len()), || {
        let mut state = start();
        let _stop = StopOnPanic(&line);
        while let Some(items) = line.take() {
            let mut ready = Vec::new();
            for item in &items {
                work(&mut state, *item);
                for user in &used_by[*item] {
                    if missing[*user].fetch_sub(1, Ordering::AcqRel) == 1 {
                        ready.push(*user);
                    }
                }
            }
            line.done(items.len(), ready);
        }
        Vec::<()>::new()
    });
}

/// The items [`in_order`] may do next.
struct Line {
    waiting: Mutex<Waiting>,
    changed: Condvar,
}

struct Waiting {
    ready: Vec<usize>,
    /// How many are not done.
    left: usize,
    /// How many threads are at work.
    busy: usize,
}

impl Line {
    /// The next items, once there are any; `None` when all are done.
    fn take(&self) -> Option<Vec<usize>> {
        let mut waiting = self.lock();
        while waiting.ready.is_empty() && waiting.left > 0 {
            assert!(waiting.busy > 0, "items that need each other");
            let woken = self.changed.wait(waiting);
            waiting = woken.unwrap_or_else(PoisonError::into_inner);
        }
        if waiting.left == 0 {
            return None;
        }

        // A few at a time, but never most of them.
        let count = waiting.ready.len().div_ceil(MOST_THREADS).min(MOST_TAKEN);
        let from = waiting.ready.len() - count;
        waiting.busy += 1;
        Some(waiting.ready.split_off(from))
    }

    fn done(&self, count: usize, ready: Vec<usize>) {
        let mut waiting = self.lock();
        waiting.left = waiting.left.saturating_sub(count);
        waiting.busy -= 1;
        waiting.ready.extend(ready);
        self.changed.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Sends the other threads home when this one panics: they would wait for what
/// it had begun.
struct StopOnPanic<'l>(&'l Line);

impl Drop for StopOnPanic<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.lock().left = 0;
            self.0.changed.notify_all();
        }
    }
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

    /// Each item after what it needs, on several threads, and each once.
    #[test]
    fn items_wait_for_what_they_need() {
        let count = 5 * BATCH;
        let needs = |item: usize| match item {
            0 => Vec::new(),
            _ => vec![item / 2, item - 1 - (item - 1) % 7],
        };
        let needs: Vec<Vec<usize>> = (0..count).map(needs).collect();
        let needs: Vec<Vec<usize>> = needs
            .into_iter()
            .enumerate()
            .map(|(item, needs)| needs.into_iter().filter(|needed| *needed != item).collect())
            .collect();
        let times: Vec<AtomicUsize> = (0..count).map(|_| AtomicUsize::new(0)).collect();
        in_order(
            &needs,
            || (),
            |(), item| {
                let is_done = |needed: &usize| times[*needed].load(Ordering::Acquire) == 1;
                assert!(needs[item].iter().all(is_done), "item {item}");
                times[item].fetch_add(1, Ordering::AcqRel);
            },
        );
        assert!(times.iter().all(|times| times.load(Ordering::Acquire) == 1));
    }

    #[test]
    #[should_panic(expected = "item 300")]
    fn a_panic_leaves_nobody_waiting() {
        let needs: Vec<Vec<usize>> = (0..600)
            .map(|item| (item.max(1) - 1..item).collect())
            .collect();
        in_order(
            &needs,
            || (),
            |(), item| assert!(item != 300, "item {item}"),
        );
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
