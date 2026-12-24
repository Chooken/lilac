//! Models of `Sync.RwLock` (`lib/Standard/Sync/rw_lock.lilac`) and
//! `Sync.Semaphore` (`semaphore.lilac`): every interleaving of a few threads,
//! looking for two that hold what only one may, and threads that sleep
//! forever. They are the protocols, not the library's code: change one, change
//! the other. The runs on real threads are `tests/standard`'s `Sync.rw_lock`
//! and `Sync.semaphore`.
//!
//! A step is one atomic operation, or going to sleep, which the kernel does
//! only while the word still holds what the thread saw. Nothing wakes for no
//! reason, which would hide a lost wakeup. The models know one order of memory
//! for all threads, so they say nothing about the orderings the code asks for.

use std::collections::HashSet;
use std::fmt::Debug;
use std::hash::Hash;

/// A protocol to walk: a state is what the threads and the memory they share
/// are at.
trait Protocol {
    type State: Clone + Eq + Hash + Debug;

    /// The states one step of each thread leads to.
    fn next(&self, state: &Self::State) -> Vec<Self::State>;

    /// Whether every thread is finished.
    fn is_done(state: &Self::State) -> bool;

    /// What is wrong with `state`, if anything.
    fn problem(&self, state: &Self::State) -> Option<&'static str>;
}

/// Walks every state `first` leads to: how many there are, or what went wrong.
fn explore<P: Protocol>(protocol: &P, first: P::State) -> Result<usize, String> {
    let mut seen = HashSet::from([first.clone()]);
    let mut open = vec![first];
    while let Some(state) = open.pop() {
        if let Some(problem) = protocol.problem(&state) {
            return Err(format!("{problem}: {state:?}"));
        }
        let next = protocol.next(&state);
        if next.is_empty() && !P::is_done(&state) {
            return Err(format!("asleep forever: {state:?}"));
        }
        for state in next {
            if seen.insert(state.clone()) {
                open.push(state);
            }
        }
    }
    Ok(seen.len())
}

/// `state` once for each of `sleepers`, with that one woken by `wake`, or once
/// as it is when nobody sleeps.
fn wake_any<S: Clone>(state: &S, sleepers: &[usize], wake: impl Fn(&mut S, usize)) -> Vec<S> {
    if sleepers.is_empty() {
        return vec![state.clone()];
    }
    sleepers
        .iter()
        .map(|who| {
            let mut woken = state.clone();
            wake(&mut woken, *who);
            woken
        })
        .collect()
}

// The reader-writer lock.

const COUNT: u32 = 0x3FFF_FFFF;
const WRITE_LOCKED: u32 = COUNT;
const READERS_WAITING: u32 = 0x4000_0000;
const WRITERS_WAITING: u32 = 0x8000_0000;

fn is_unlocked(state: u32) -> bool {
    state & COUNT == 0
}

/// Whether a reader may join: no writer holds the lock, and nobody waits.
fn is_readable(state: u32) -> bool {
    state & COUNT != WRITE_LOCKED && state & (READERS_WAITING | WRITERS_WAITING) == 0
}

/// What a thread of the lock does next. `seen` is the state it last read.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Lock {
    Start,
    ReadLoad,
    /// Acts on what it saw: joins, says that it waits, or goes to sleep.
    Read {
        seen: u32,
    },
    ReadSleep {
        expected: u32,
    },
    ReadAsleep,
    Reading,
    WriteLoad {
        others: u32,
    },
    Write {
        seen: u32,
        others: u32,
    },
    /// Reads the writers' counter, then the state again, then sleeps.
    WriteCount,
    WriteCheck {
        count: u8,
    },
    WriteSleep {
        count: u8,
    },
    WriteAsleep,
    Writing,
    /// An unlock that left `seen`, unlocked with somebody waiting.
    Hand {
        seen: u32,
    },
    /// Wakes a writer: bumps the counter, then wakes. Then the readers if
    /// `readers`.
    Bump {
        readers: bool,
    },
    WakeWriter {
        readers: bool,
    },
    WakeReaders,
    Done,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct LockState {
    state: u32,
    count: u8,
    /// What each thread does, and what it has left to do: true is to write.
    threads: Vec<(Lock, Vec<bool>)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LockMistake {
    None,
    /// A writer that takes the lock forgets the ones that still wait.
    ForgottenWriters,
    /// A writer goes to sleep without looking at the state again.
    NoSecondLook,
    /// With both kinds waiting, only the writer is woken.
    ForgottenReaders,
    /// A reader joins while a writer holds the lock.
    CarelessReader,
}

struct RwLock {
    mistake: LockMistake,
}

impl RwLock {
    fn start(threads: &[&[bool]]) -> LockState {
        LockState {
            state: 0,
            count: 0,
            threads: threads
                .iter()
                .map(|work| (Lock::Start, work.to_vec()))
                .collect(),
        }
    }

    /// `state` where thread `who` goes on to `step`.
    fn go(state: &LockState, who: usize, step: Lock) -> LockState {
        let mut next = state.clone();
        next.threads[who].0 = step;
        next
    }

    /// Compares the state with `seen` and sets it to `new`: on to `taken` when
    /// they are the same, else to what `lost` makes of the one found.
    fn swap(
        state: &LockState,
        who: usize,
        (seen, new): (u32, u32),
        taken: Lock,
        lost: impl Fn(u32) -> Lock,
    ) -> LockState {
        if state.state == seen {
            let mut next = Self::go(state, who, taken);
            next.state = new;
            next
        } else {
            Self::go(state, who, lost(state.state))
        }
    }

    fn sleepers(state: &LockState, asleep: Lock) -> Vec<usize> {
        (0..state.threads.len())
            .filter(|who| state.threads[*who].0 == asleep)
            .collect()
    }

    #[allow(clippy::too_many_lines)] // One arm per step.
    fn step(&self, state: &LockState, who: usize) -> Vec<LockState> {
        let next = match state.threads[who].0 {
            Lock::Done | Lock::ReadAsleep | Lock::WriteAsleep => return Vec::new(),
            Lock::Start => {
                let step = match state.threads[who].1.first() {
                    None => Lock::Done,
                    Some(true) => Lock::Write { seen: 0, others: 0 },
                    Some(false) => Lock::ReadLoad,
                };
                Self::go(state, who, step)
            }
            Lock::ReadLoad => Self::go(state, who, Lock::Read { seen: state.state }),
            Lock::Read { seen } => {
                let careless = self.mistake == LockMistake::CarelessReader && seen == WRITE_LOCKED;
                let lost = |found| Lock::Read { seen: found };
                if is_readable(seen) || careless {
                    Self::swap(state, who, (seen, seen + 1), Lock::Reading, lost)
                } else if seen & READERS_WAITING == 0 {
                    let expected = seen | READERS_WAITING;
                    let sleep = Lock::ReadSleep { expected };
                    Self::swap(state, who, (seen, expected), sleep, lost)
                } else {
                    let expected = seen;
                    Self::sleep(state, who, state.state == expected, Lock::ReadAsleep)
                }
            }
            Lock::ReadSleep { expected } => {
                Self::sleep(state, who, state.state == expected, Lock::ReadAsleep)
            }
            Lock::Reading => {
                let mut next = state.clone();
                next.state -= 1;
                let left = next.state;
                let hand = is_unlocked(left) && left & WRITERS_WAITING != 0;
                Self::leave(&mut next, who, hand);
                next
            }
            Lock::WriteLoad { others } => {
                let seen = state.state;
                Self::go(state, who, Lock::Write { seen, others })
            }
            Lock::Write { seen, others } => {
                let lost = |found| Lock::Write {
                    seen: found,
                    others,
                };
                if is_unlocked(seen) {
                    let kept = if self.mistake == LockMistake::ForgottenWriters {
                        0
                    } else {
                        others
                    };
                    let new = seen | WRITE_LOCKED | kept;
                    Self::swap(state, who, (seen, new), Lock::Writing, lost)
                } else if seen & WRITERS_WAITING == 0 {
                    let new = seen | WRITERS_WAITING;
                    Self::swap(state, who, (seen, new), Lock::WriteCount, lost)
                } else {
                    Self::go(state, who, Lock::WriteCheck { count: state.count })
                }
            }
            Lock::WriteCount => Self::go(state, who, Lock::WriteCheck { count: state.count }),
            Lock::WriteCheck { count } => {
                let seen = state.state;
                let changed = is_unlocked(seen) || seen & WRITERS_WAITING == 0;
                let step = if changed && self.mistake != LockMistake::NoSecondLook {
                    Lock::Write {
                        seen,
                        others: WRITERS_WAITING,
                    }
                } else {
                    Lock::WriteSleep { count }
                };
                Self::go(state, who, step)
            }
            Lock::WriteSleep { count } => {
                let others = WRITERS_WAITING;
                let step = if state.count == count {
                    Lock::WriteAsleep
                } else {
                    Lock::WriteLoad { others }
                };
                Self::go(state, who, step)
            }
            Lock::Writing => {
                let mut next = state.clone();
                next.state -= WRITE_LOCKED;
                let hand = next.state != 0;
                Self::leave(&mut next, who, hand);
                next
            }
            Lock::Hand { seen } => self.hand(state, who, seen),
            Lock::Bump { readers } => {
                let mut next = Self::go(state, who, Lock::WakeWriter { readers });
                next.count += 1;
                next
            }
            Lock::WakeWriter { readers } => {
                let step = if readers {
                    Lock::Hand {
                        seen: READERS_WAITING,
                    }
                } else {
                    Lock::Start
                };
                let next = Self::go(state, who, step);
                let sleepers = Self::sleepers(&next, Lock::WriteAsleep);
                return wake_any(&next, &sleepers, |state, who| {
                    let others = WRITERS_WAITING;
                    state.threads[who].0 = Lock::WriteLoad { others };
                });
            }
            Lock::WakeReaders => {
                let mut next = Self::go(state, who, Lock::Start);
                for sleeper in Self::sleepers(state, Lock::ReadAsleep) {
                    next.threads[sleeper].0 = Lock::ReadLoad;
                }
                next
            }
        };
        vec![next]
    }

    /// Thread `who` sleeps if what it saw is `unchanged`, else looks again.
    fn sleep(state: &LockState, who: usize, unchanged: bool, asleep: Lock) -> LockState {
        Self::go(state, who, if unchanged { asleep } else { Lock::ReadLoad })
    }

    /// Thread `who`, which unlocked, hands the lock on or starts its next work.
    fn leave(state: &mut LockState, who: usize, hand: bool) {
        let seen = state.state;
        state.threads[who].1.remove(0);
        state.threads[who].0 = if hand {
            Lock::Hand { seen }
        } else {
            Lock::Start
        };
    }

    /// `wake_waiting`: takes the marks off, then wakes whom they were for. When
    /// another thread took the lock meanwhile, its unlock does it.
    fn hand(&self, state: &LockState, who: usize, seen: u32) -> LockState {
        if seen == WRITERS_WAITING {
            let step = Lock::Bump { readers: false };
            return Self::swap(state, who, (seen, 0), step, |found| {
                if found == READERS_WAITING | WRITERS_WAITING {
                    Lock::Hand { seen: found }
                } else {
                    Lock::Start
                }
            });
        }
        if seen == READERS_WAITING | WRITERS_WAITING {
            let readers = self.mistake != LockMistake::ForgottenReaders;
            let step = Lock::Bump { readers };
            return Self::swap(state, who, (seen, READERS_WAITING), step, |_| Lock::Start);
        }
        assert_eq!(seen, READERS_WAITING);
        Self::swap(state, who, (seen, 0), Lock::WakeReaders, |_| Lock::Start)
    }
}

impl Protocol for RwLock {
    type State = LockState;

    fn next(&self, state: &LockState) -> Vec<LockState> {
        (0..state.threads.len())
            .flat_map(|who| self.step(state, who))
            .collect()
    }

    fn is_done(state: &LockState) -> bool {
        state.threads.iter().all(|thread| thread.0 == Lock::Done)
    }

    fn problem(&self, state: &LockState) -> Option<&'static str> {
        let holding = |step| state.threads.iter().filter(|each| each.0 == step).count();
        let writers = holding(Lock::Writing);
        if writers > 1 {
            Some("two writers")
        } else if writers == 1 && holding(Lock::Reading) > 0 {
            Some("a writer and a reader")
        } else {
            None
        }
    }
}

/// What each thread does, in order: `W` is to write, `R` to read.
const W: bool = true;
const R: bool = false;
const LOCK_CASES: &[&[&[bool]]] = &[
    &[&[W, W], &[W, W]],
    &[&[W, R], &[R, W]],
    &[&[W], &[W], &[W]],
    &[&[W], &[R], &[R]],
    &[&[W, W], &[R, R], &[R]],
    &[&[W, W], &[W, R], &[R]],
    &[&[W], &[W], &[R], &[R]],
    &[&[W], &[W], &[W], &[R]],
];

#[test]
fn a_rw_lock_lets_in_one_writer_or_readers_and_forgets_nobody() {
    let lock = RwLock {
        mistake: LockMistake::None,
    };
    for case in LOCK_CASES {
        let states =
            explore(&lock, RwLock::start(case)).unwrap_or_else(|error| panic!("{case:?}: {error}"));
        assert!(states > 10, "{case:?}: {states} states");
    }
}

/// The model sees what it looks for.
#[test]
fn the_rw_lock_model_finds_mistakes() {
    for mistake in [
        LockMistake::ForgottenWriters,
        LockMistake::NoSecondLook,
        LockMistake::ForgottenReaders,
        LockMistake::CarelessReader,
    ] {
        let lock = RwLock { mistake };
        let found = LOCK_CASES
            .iter()
            .any(|case| explore(&lock, RwLock::start(case)).is_err());
        assert!(found, "{mistake:?} was not found");
    }
}

// The semaphore: a number under a mutex, and a condition variable. A stretch
// with the mutex held is one step.

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Permit {
    Look,
    /// Let go of the mutex, having read the counter: about to sleep.
    Sleep {
        count: u8,
    },
    Asleep,
    Inside,
    /// Gave its permit back; the counter is up, and it wakes one sleeper.
    Wake,
    Done,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct SemaphoreState {
    available: u8,
    count: u8,
    /// What each thread does, and how often it still goes in.
    threads: Vec<(Permit, u8)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SemaphoreMistake {
    None,
    /// A sleeper does not check the counter before it sleeps.
    BlindSleep,
    /// Giving a permit back wakes nobody.
    SilentRelease,
}

struct Semaphore {
    permits: u8,
    mistake: SemaphoreMistake,
}

impl Semaphore {
    fn start(&self, threads: &[u8]) -> SemaphoreState {
        SemaphoreState {
            available: self.permits,
            count: 0,
            threads: threads.iter().map(|times| (Permit::Look, *times)).collect(),
        }
    }

    fn step(&self, state: &SemaphoreState, who: usize) -> Vec<SemaphoreState> {
        let mut next = state.clone();
        let blind = self.mistake == SemaphoreMistake::BlindSleep;
        next.threads[who].0 = match state.threads[who].0 {
            Permit::Done | Permit::Asleep => return Vec::new(),
            Permit::Look if state.available > 0 => {
                next.available -= 1;
                Permit::Inside
            }
            Permit::Look => Permit::Sleep { count: state.count },
            Permit::Sleep { count } if state.count == count || blind => Permit::Asleep,
            Permit::Sleep { .. } => Permit::Look,
            Permit::Inside => {
                next.available += 1;
                next.threads[who].1 -= 1;
                if self.mistake == SemaphoreMistake::SilentRelease {
                    Self::after(next.threads[who].1)
                } else {
                    next.count += 1;
                    Permit::Wake
                }
            }
            Permit::Wake => {
                next.threads[who].0 = Self::after(state.threads[who].1);
                let sleepers: Vec<usize> = (0..next.threads.len())
                    .filter(|other| next.threads[*other].0 == Permit::Asleep)
                    .collect();
                return wake_any(&next, &sleepers, |state, who| {
                    state.threads[who].0 = Permit::Look;
                });
            }
        };
        vec![next]
    }

    fn after(times: u8) -> Permit {
        if times == 0 {
            Permit::Done
        } else {
            Permit::Look
        }
    }
}

impl Protocol for Semaphore {
    type State = SemaphoreState;

    fn next(&self, state: &SemaphoreState) -> Vec<SemaphoreState> {
        (0..state.threads.len())
            .flat_map(|who| self.step(state, who))
            .collect()
    }

    fn is_done(state: &SemaphoreState) -> bool {
        state.threads.iter().all(|thread| thread.0 == Permit::Done)
    }

    fn problem(&self, state: &SemaphoreState) -> Option<&'static str> {
        let inside = state
            .threads
            .iter()
            .filter(|thread| thread.0 == Permit::Inside)
            .count();
        (inside > usize::from(self.permits)).then_some("too many inside")
    }
}

/// The permits, and how often each thread goes in.
const SEMAPHORE_CASES: &[(u8, &[u8])] = &[
    (1, &[2, 2]),
    (1, &[2, 2, 1]),
    (2, &[2, 2, 2]),
    (2, &[1, 1, 1, 1]),
];

#[test]
fn a_semaphore_keeps_its_limit_and_forgets_nobody() {
    for (permits, threads) in SEMAPHORE_CASES {
        let semaphore = Semaphore {
            permits: *permits,
            mistake: SemaphoreMistake::None,
        };
        let states = explore(&semaphore, semaphore.start(threads))
            .unwrap_or_else(|error| panic!("{permits} {threads:?}: {error}"));
        assert!(states > 10, "{permits} {threads:?}: {states} states");
    }
}

#[test]
fn the_semaphore_model_finds_mistakes() {
    for mistake in [
        SemaphoreMistake::BlindSleep,
        SemaphoreMistake::SilentRelease,
    ] {
        let found = SEMAPHORE_CASES.iter().any(|(permits, threads)| {
            let semaphore = Semaphore {
                permits: *permits,
                mistake,
            };
            explore(&semaphore, semaphore.start(threads)).is_err()
        });
        assert!(found, "{mistake:?} was not found");
    }
}
