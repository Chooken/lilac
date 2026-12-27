//! What each function of a program does, told by what those it calls do
//! (`stays.rs`): each is looked at after the ones it calls, so once, on several
//! threads. Functions that call each other in a circle are looked at together,
//! again and again until nothing new comes up.

use std::sync::OnceLock;

use lilac_span::hash::HashMap;
use lilac_span::parallel;

/// What is known of each function while the others are looked at.
pub(crate) struct Known<'k, T> {
    done: &'k [OnceLock<T>],
    /// Those of the circle being looked at, so far.
    open: HashMap<usize, T>,
    nothing: T,
}

impl<T> Known<'_, T> {
    /// What function `index` does, as far as is known.
    pub(crate) fn of(&self, index: usize) -> &T {
        let known = self.open.get(&index).or_else(|| self.done[index].get());
        known.unwrap_or(&self.nothing)
    }
}

/// What each function does. `callees` lists those each calls; `look` says what
/// one does given what is `Known`, which may only grow with that. Each thread has
/// a state of its own, made by `start`.
pub(crate) fn solve<S, T: Default + PartialEq + Send + Sync>(
    callees: &[Vec<usize>],
    start: impl Fn() -> S + Sync,
    look: impl Fn(&S, &Known<T>, usize) -> T + Sync,
) -> Vec<T> {
    let circles = circles(callees);
    let mut circle_of = vec![0; callees.len()];
    for (number, members) in circles.iter().enumerate() {
        for member in members {
            circle_of[*member] = number;
        }
    }
    let needs: Vec<Vec<usize>> = circles
        .iter()
        .enumerate()
        .map(|(number, members)| {
            let called = members.iter().flat_map(|member| &callees[*member]);
            let mut needs: Vec<usize> = called.map(|callee| circle_of[*callee]).collect();
            needs.sort_unstable();
            needs.dedup();
            needs.retain(|needed| *needed != number);
            needs
        })
        .collect();

    let done: Vec<OnceLock<T>> = callees.iter().map(|_| OnceLock::new()).collect();
    parallel::in_order(&needs, start, |state, number| {
        let mut known = Known {
            done: &done,
            open: HashMap::default(),
            nothing: T::default(),
        };
        let members = &circles[number];
        let is_circle = members.len() > 1 || callees[members[0]].contains(&members[0]);
        loop {
            let mut grew = false;
            for member in members {
                let new = look(state, &known, *member);
                if new != *known.of(*member) {
                    known.open.insert(*member, new);
                    grew = true;
                }
            }
            if !grew || !is_circle {
                break;
            }
        }
        for member in members {
            let found = known.open.remove(member).unwrap_or_default();
            // Each function is in one circle, which one thread looks at.
            let _ = done[*member].set(found);
        }
    });
    let done = done.into_iter();
    done.map(|found| found.into_inner().unwrap_or_default())
        .collect()
}

/// The functions that reach each other, in groups, most of one: each group after
/// those it calls (Tarjan's algorithm, with a stack of its own).
fn circles(callees: &[Vec<usize>]) -> Vec<Vec<usize>> {
    const UNSEEN: usize = usize::MAX;
    let mut number = vec![UNSEEN; callees.len()];
    let mut lowest = vec![0; callees.len()];
    let mut is_open = vec![false; callees.len()];
    let mut open = Vec::new();
    let mut circles = Vec::new();
    let mut next = 0;
    for root in 0..callees.len() {
        if number[root] != UNSEEN {
            continue;
        }
        // Each function being visited, and how many callees it has done.
        let mut visits = vec![(root, 0)];
        while let Some((index, done)) = visits.pop() {
            if done == 0 {
                number[index] = next;
                lowest[index] = next;
                next += 1;
                open.push(index);
                is_open[index] = true;
            } else {
                let callee = callees[index][done - 1];
                if is_open[callee] {
                    lowest[index] = lowest[index].min(lowest[callee]);
                }
            }
            if let Some(&callee) = callees[index].get(done) {
                visits.push((index, done + 1));
                if number[callee] == UNSEEN {
                    visits.push((callee, 0));
                }
                continue;
            }

            if lowest[index] == number[index] {
                let start = open.iter().rposition(|other| *other == index);
                let circle = open.split_off(start.unwrap_or_default());
                for member in &circle {
                    is_open[*member] = false;
                }
                circles.push(circle);
            }
        }
    }
    circles
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// The functions each reaches, itself aside unless it calls itself.
    fn reached(callees: &[Vec<usize>]) -> Vec<BTreeSet<usize>> {
        solve(
            callees,
            || (),
            |(), known, index| {
                let mut all: BTreeSet<usize> = callees[index].iter().copied().collect();
                for callee in &callees[index] {
                    all.extend(known.of(*callee));
                }
                all
            },
        )
    }

    fn reached_slowly(callees: &[Vec<usize>], from: usize) -> BTreeSet<usize> {
        let mut found = BTreeSet::new();
        let mut stack = callees[from].clone();
        while let Some(index) = stack.pop() {
            if found.insert(index) {
                stack.extend(&callees[index]);
            }
        }
        found
    }

    #[test]
    fn circles_come_after_what_they_call() {
        let callees = [vec![1], vec![2, 3], vec![1], vec![], vec![4], vec![0, 4]];
        let mut circles = circles(&callees);
        for circle in &mut circles {
            circle.sort_unstable();
        }
        assert_eq!(circles, [vec![3], vec![1, 2], vec![0], vec![4], vec![5]]);
    }

    /// Programs with chains, circles and shared callees, by a simple generator.
    #[test]
    fn every_function_is_told_what_it_reaches() {
        let mut seed = 7_u64;
        let mut random = |below: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            usize::try_from(seed >> 33).unwrap_or(0) % below
        };
        for count in [1, 2, 10, 60, 400] {
            for calls in [1, 2, 3] {
                let callees: Vec<Vec<usize>> = (0..count)
                    .map(|_| (0..random(calls + 1)).map(|_| random(count)).collect())
                    .collect();
                for (index, found) in reached(&callees).iter().enumerate() {
                    let wanted = reached_slowly(&callees, index);
                    assert_eq!(*found, wanted, "{index} of {count}: {callees:?}");
                }
            }
        }
    }
}
