//! Models of `Sync.RawMutex` with `Sync.Condvar`
//! (`lib/Standard/Sync/raw_mutex.lilac`, `condvar.lilac`), `Sync.RwLock`
//! (`rw_lock.lilac`) and `Sync.Semaphore` (`semaphore.lilac`): every
//! interleaving of a few threads, looking for two that hold what only one may,
//! and threads that sleep forever. Some threads die while they hold the lock or
//! are asked to stop while they wait, as a contained thread may
//! (`Threads.ContainedThread`). They are the protocols, not the library's code: change one, change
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
/// Left by a thread that died while it wrote.
const BROKEN: u32 = 0x3FFF_FFFE;
const READERS_WAITING: u32 = 0x4000_0000;
const WRITERS_WAITING: u32 = 0x8000_0000;

fn is_unlocked(state: u32) -> bool {
    state & COUNT == 0
}

/// Whether a reader may join: no writer holds the lock, and nobody waits.
fn is_readable(state: u32) -> bool {
    state & COUNT < BROKEN && state & (READERS_WAITING | WRITERS_WAITING) == 0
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
    /// It died writing: the lock is broken, and all who wait are woken, the
    /// readers first.
    BreakReaders,
    BreakBump,
    BreakWriters,
    /// It found the lock broken, and panicked.
    Told,
    Done,
}

/// What a thread does with the lock once it has it. One that dies does nothing
/// after that.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Work {
    Read,
    Write,
    DieReading,
    DieWriting,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct LockState {
    state: u32,
    count: u8,
    /// What each thread does, and what it has left to do.
    threads: Vec<(Lock, Vec<Work>)>,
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
    /// A writer that dies leaves the lock as it is.
    LeftLocked,
    /// A writer that dies wakes no reader, or no writer.
    SilentToReaders,
    SilentToWriters,
    /// A reader that dies does not give the lock back.
    LostReader,
}

struct RwLock {
    mistake: LockMistake,
}

impl RwLock {
    fn start(threads: &[&[Work]]) -> LockState {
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
            Lock::Done | Lock::Told | Lock::ReadAsleep | Lock::WriteAsleep => return Vec::new(),
            Lock::Start => {
                let step = match state.threads[who].1.first() {
                    None => Lock::Done,
                    Some(Work::Write | Work::DieWriting) => Lock::Write { seen: 0, others: 0 },
                    Some(Work::Read | Work::DieReading) => Lock::ReadLoad,
                };
                Self::go(state, who, step)
            }
            Lock::ReadLoad => Self::go(state, who, Lock::Read { seen: state.state }),
            Lock::Read { seen } => {
                let careless = self.mistake == LockMistake::CarelessReader && seen == WRITE_LOCKED;
                let lost = |found| Lock::Read { seen: found };
                if is_readable(seen) || careless {
                    Self::swap(state, who, (seen, seen + 1), Lock::Reading, lost)
                } else if seen == BROKEN {
                    Self::go(state, who, Lock::Told)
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
            Lock::Reading
                if self.mistake == LockMistake::LostReader
                    && state.threads[who].1[0] == Work::DieReading =>
            {
                Self::go(state, who, Lock::Done)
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
                } else if seen == BROKEN {
                    Self::go(state, who, Lock::Told)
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
            Lock::Writing if state.threads[who].1[0] == Work::DieWriting => {
                let step = match self.mistake {
                    LockMistake::LeftLocked => Lock::Done,
                    LockMistake::SilentToReaders => Lock::BreakBump,
                    _ => Lock::BreakReaders,
                };
                let mut next = Self::go(state, who, step);
                if self.mistake != LockMistake::LeftLocked {
                    next.state = BROKEN;
                }
                next
            }
            Lock::BreakReaders => {
                let silent = self.mistake == LockMistake::SilentToWriters;
                let step = if silent { Lock::Done } else { Lock::BreakBump };
                let mut next = Self::go(state, who, step);
                Self::wake_readers(&mut next);
                next
            }
            Lock::BreakBump => {
                let mut next = Self::go(state, who, Lock::BreakWriters);
                next.count += 1;
                next
            }
            Lock::BreakWriters => {
                let mut next = Self::go(state, who, Lock::Done);
                for sleeper in Self::sleepers(state, Lock::WriteAsleep) {
                    let others = WRITERS_WAITING;
                    next.threads[sleeper].0 = Lock::WriteLoad { others };
                }
                next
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
                Self::wake_readers(&mut next);
                next
            }
        };
        vec![next]
    }

    fn wake_readers(state: &mut LockState) {
        for sleeper in Self::sleepers(state, Lock::ReadAsleep) {
            state.threads[sleeper].0 = Lock::ReadLoad;
        }
    }

    /// Thread `who` sleeps if what it saw is `unchanged`, else looks again.
    fn sleep(state: &LockState, who: usize, unchanged: bool, asleep: Lock) -> LockState {
        Self::go(state, who, if unchanged { asleep } else { Lock::ReadLoad })
    }

    /// Thread `who`, which unlocked, hands the lock on or starts its next work.
    fn leave(state: &mut LockState, who: usize, hand: bool) {
        let seen = state.state;
        if state.threads[who].1.remove(0) == Work::DieReading {
            state.threads[who].1.clear();
        }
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
        let is_done = |step| matches!(step, Lock::Done | Lock::Told);
        state.threads.iter().all(|thread| is_done(thread.0))
    }

    fn problem(&self, state: &LockState) -> Option<&'static str> {
        let holding = |step| state.threads.iter().filter(|each| each.0 == step).count();
        let writers = holding(Lock::Writing);
        if writers > 1 {
            Some("two writers")
        } else if writers == 1 && holding(Lock::Reading) > 0 {
            Some("a writer and a reader")
        } else if state.state & COUNT == BROKEN && writers + holding(Lock::Reading) > 0 {
            Some("a broken lock is held")
        } else {
            None
        }
    }
}

/// What each thread does, in order: `W` is to write, `R` to read, and `DW` and
/// `DR` to die at it.
const W: Work = Work::Write;
const R: Work = Work::Read;
const DW: Work = Work::DieWriting;
const DR: Work = Work::DieReading;
const LOCK_CASES: &[&[&[Work]]] = &[
    &[&[W, W], &[W, W]],
    &[&[W, R], &[R, W]],
    &[&[W], &[W], &[W]],
    &[&[W], &[R], &[R]],
    &[&[W, W], &[R, R], &[R]],
    &[&[W, W], &[W, R], &[R]],
    &[&[W], &[W], &[R], &[R]],
    &[&[W], &[W], &[W], &[R]],
    &[&[DW], &[W], &[W]],
    &[&[DW], &[R], &[R]],
    &[&[DW], &[W], &[R], &[R]],
    &[&[DW], &[W], &[W], &[R]],
    &[&[W, DW], &[W, R], &[R, W]],
    &[&[DW], &[DW], &[R]],
    &[&[DR], &[W], &[W]],
    &[&[DR], &[W], &[R], &[W]],
    &[&[DR], &[DR], &[W, W]],
    &[&[DR], &[DW], &[W], &[R]],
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
        LockMistake::LeftLocked,
        LockMistake::SilentToReaders,
        LockMistake::SilentToWriters,
        LockMistake::LostReader,
    ] {
        let lock = RwLock { mistake };
        let found = LOCK_CASES
            .iter()
            .any(|case| explore(&lock, RwLock::start(case)).is_err());
        assert!(found, "{mistake:?} was not found");
    }
}

// The semaphore: a number under a mutex, and a condition variable. A stretch
// with the mutex held is one step. A thread that dies inside gives its place
// back, which is the same as one that leaves for the last time.

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Permit {
    Look,
    /// Let go of the mutex, having read the counter: about to sleep.
    Sleep {
        count: u8,
    },
    Asleep,
    Woken,
    Inside,
    /// Was asked to stop in its wait: passes on the notify it may have got.
    PassOn,
    /// Was not asked yet when it looked: takes the mutex again.
    Retake,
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
    /// The thread that is asked to stop, at any time while it waits.
    stops: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SemaphoreMistake {
    None,
    /// A sleeper does not check the counter before it sleeps.
    BlindSleep,
    /// Giving a permit back wakes nobody.
    SilentRelease,
    /// A thread that stops in its wait keeps the notify it got.
    KeptNotify,
    /// A thread asked to stop after it looked ends as it takes the mutex again.
    StopAtRetake,
}

struct Semaphore {
    permits: u8,
    mistake: SemaphoreMistake,
}

impl Semaphore {
    fn start(&self, threads: &[u8], stops: Option<usize>) -> SemaphoreState {
        SemaphoreState {
            available: self.permits,
            count: 0,
            threads: threads.iter().map(|times| (Permit::Look, *times)).collect(),
            stops,
        }
    }

    fn step(&self, state: &SemaphoreState, who: usize) -> Vec<SemaphoreState> {
        let mut next = state.clone();
        let blind = self.mistake == SemaphoreMistake::BlindSleep;
        let stops = state.stops == Some(who);
        if stops && state.threads[who].0 == Permit::Woken {
            // It is asked before it looks, or after.
            let mut later = next.clone();
            later.threads[who].0 = Permit::Retake;
            next.threads[who].0 = if self.mistake == SemaphoreMistake::KeptNotify {
                Permit::Done
            } else {
                Permit::PassOn
            };
            return vec![next, later];
        }
        next.threads[who].0 = match state.threads[who].0 {
            // It looks for itself whether it is asked, though nobody woke it.
            Permit::Asleep if stops => {
                if self.mistake == SemaphoreMistake::KeptNotify {
                    Permit::Done
                } else {
                    Permit::PassOn
                }
            }
            Permit::PassOn => {
                next.count += 1;
                next.threads[who].1 = 0;
                Permit::Wake
            }
            Permit::Retake if self.mistake == SemaphoreMistake::StopAtRetake => Permit::Done,
            Permit::Retake => Permit::Look,
            Permit::Done | Permit::Asleep => return Vec::new(),
            Permit::Look if state.available > 0 => {
                next.available -= 1;
                Permit::Inside
            }
            Permit::Look => Permit::Sleep { count: state.count },
            Permit::Sleep { count } if state.count == count || blind => Permit::Asleep,
            Permit::Woken | Permit::Sleep { .. } => Permit::Look,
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
                    state.threads[who].0 = Permit::Woken;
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

/// The permits, how often each thread goes in, and who is asked to stop.
const SEMAPHORE_CASES: &[(u8, &[u8], Option<usize>)] = &[
    (1, &[2, 2], None),
    (1, &[2, 2, 1], None),
    (2, &[2, 2, 2], None),
    (2, &[1, 1, 1, 1], None),
    (1, &[1, 1, 1], Some(2)),
    (1, &[2, 2, 1], Some(0)),
    (2, &[1, 1, 1, 1], Some(3)),
];

#[test]
fn a_semaphore_keeps_its_limit_and_forgets_nobody() {
    for (permits, threads, stops) in SEMAPHORE_CASES {
        let semaphore = Semaphore {
            permits: *permits,
            mistake: SemaphoreMistake::None,
        };
        let states = explore(&semaphore, semaphore.start(threads, *stops))
            .unwrap_or_else(|error| panic!("{permits} {threads:?}: {error}"));
        assert!(states > 10, "{permits} {threads:?}: {states} states");
    }
}

#[test]
fn the_semaphore_model_finds_mistakes() {
    for mistake in [
        SemaphoreMistake::BlindSleep,
        SemaphoreMistake::SilentRelease,
        SemaphoreMistake::KeptNotify,
        SemaphoreMistake::StopAtRetake,
    ] {
        let found = SEMAPHORE_CASES.iter().any(|(permits, threads, stops)| {
            let semaphore = Semaphore {
                permits: *permits,
                mistake,
            };
            explore(&semaphore, semaphore.start(threads, *stops)).is_err()
        });
        assert!(found, "{mistake:?} was not found");
    }
}

// The mutex, and a condition variable threads wait at with it until the value is
// ready.

const FREE: u8 = 0;
const LOCKED: u8 = 1;
const CONTENDED: u8 = 2;
const MUTEX_BROKEN: u8 = 8;

/// What a thread with the mutex does.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Use {
    /// Holds it, and unlocks it.
    Hold,
    /// Dies while it holds it.
    Die,
    /// Waits with the condition variable until the value is ready.
    Await,
    /// Makes the value ready, unlocks and notifies one, or all.
    Announce,
    AnnounceAll,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Hold {
    /// The first try, of a free lock.
    Try,
    Look,
    /// Acts on the state it saw.
    Act {
        seen: u8,
    },
    Sleep {
        expected: u8,
    },
    Asleep,
    Holding,
    /// Unlocked with somebody waiting.
    WakeOne,
    /// Broke the lock: wakes those who want it, then bumps the condition
    /// variable of those who wait with it, and wakes them.
    BreakWake,
    BreakBump,
    BreakNotify,
    /// Unlocked for the wait, having read the counter.
    AwaitUnlock,
    AwaitWake {
        count: u8,
    },
    AwaitSleep {
        count: u8,
    },
    AwaitAsleep,
    NotifyBump,
    Notify,
    Told,
    Done,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct MutexState {
    state: u8,
    count: u8,
    is_ready: bool,
    threads: Vec<(Hold, Vec<Use>)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MutexMistake {
    None,
    /// A thread that slept takes the lock without the mark that others may wait.
    ForgottenWaiters,
    /// A thread that dies leaves the lock as it is.
    LeftLocked,
    /// It wakes nobody when the state says that nobody waits.
    TrustsMark,
    /// It wakes one that wants the lock, where all must be told.
    TellsOne,
    /// It wakes none of those at the condition variable.
    SilentToAwaiting,
}

struct Mutex {
    mistake: MutexMistake,
}

impl Mutex {
    fn start(threads: &[&[Use]]) -> MutexState {
        MutexState {
            state: FREE,
            count: 0,
            is_ready: false,
            threads: threads
                .iter()
                .map(|uses| (Hold::Try, uses.to_vec()))
                .collect(),
        }
    }

    fn go(state: &MutexState, who: usize, step: Hold) -> MutexState {
        let mut next = state.clone();
        next.threads[who].0 = step;
        next
    }

    fn sleepers(state: &MutexState, asleep: Hold) -> Vec<usize> {
        (0..state.threads.len())
            .filter(|who| state.threads[*who].0 == asleep)
            .collect()
    }

    fn wake_all(state: &mut MutexState, asleep: Hold, awake: Hold) {
        for who in Self::sleepers(state, asleep) {
            state.threads[who].0 = awake;
        }
    }

    /// Frees the lock; on to `awake` when nobody waits for it.
    fn unlock(state: &MutexState, who: usize, contended: Hold, awake: Hold) -> MutexState {
        let step = if state.state & CONTENDED != 0 {
            contended
        } else {
            awake
        };
        let mut next = Self::go(state, who, step);
        next.state = FREE;
        next
    }

    /// Where a thread goes once it unlocked for good.
    fn after(state: &mut MutexState, who: usize) {
        let used = state.threads[who].1.remove(0);
        state.threads[who].0 = match used {
            Use::Announce | Use::AnnounceAll => {
                // `Notify` still reads what kind it was.
                state.threads[who].1.insert(0, used);
                Hold::NotifyBump
            }
            _ => Hold::Try,
        };
    }

    #[allow(clippy::too_many_lines)] // One arm per step.
    fn step(&self, state: &MutexState, who: usize) -> Vec<MutexState> {
        let used = state.threads[who].1.first().copied();
        let next = match state.threads[who].0 {
            Hold::Done | Hold::Told | Hold::Asleep | Hold::AwaitAsleep => return Vec::new(),
            Hold::Try if used.is_none() => Self::go(state, who, Hold::Done),
            Hold::Try if state.state == FREE => {
                let mut next = Self::go(state, who, Hold::Holding);
                next.state = LOCKED;
                next
            }
            Hold::Try | Hold::Look => Self::go(state, who, Hold::Act { seen: state.state }),
            Hold::Act { seen } if seen & MUTEX_BROKEN != 0 => Self::go(state, who, Hold::Told),
            Hold::Act { seen } if seen & CONTENDED != 0 => {
                Self::go(state, who, Hold::Sleep { expected: seen })
            }
            Hold::Act { seen } if state.state != seen => {
                Self::go(state, who, Hold::Act { seen: state.state })
            }
            Hold::Act { seen } => {
                let expected = seen | LOCKED | CONTENDED;
                let step = if seen == FREE {
                    Hold::Holding
                } else {
                    Hold::Sleep { expected }
                };
                let mut next = Self::go(state, who, step);
                let forgets = self.mistake == MutexMistake::ForgottenWaiters;
                next.state = if seen == FREE && forgets {
                    LOCKED
                } else {
                    expected
                };
                next
            }
            Hold::Sleep { expected } => {
                let step = if state.state == expected {
                    Hold::Asleep
                } else {
                    Hold::Look
                };
                Self::go(state, who, step)
            }
            Hold::Holding => match used.expect("it wanted the lock for something") {
                Use::Die => {
                    if self.mistake == MutexMistake::LeftLocked {
                        return vec![Self::go(state, who, Hold::Done)];
                    }
                    let trusts_mark = self.mistake == MutexMistake::TrustsMark;
                    let quiet = if trusts_mark {
                        Hold::BreakBump
                    } else {
                        Hold::BreakWake
                    };
                    let mut next = Self::unlock(state, who, Hold::BreakWake, quiet);
                    next.state = MUTEX_BROKEN;
                    next
                }
                Use::Await if !state.is_ready => Self::go(state, who, Hold::AwaitUnlock),
                used => {
                    let mut next = Self::unlock(state, who, Hold::WakeOne, Hold::Try);
                    next.is_ready |= matches!(used, Use::Announce | Use::AnnounceAll);
                    if next.threads[who].0 == Hold::Try {
                        Self::after(&mut next, who);
                    }
                    next
                }
            },
            Hold::WakeOne => {
                let mut next = state.clone();
                Self::after(&mut next, who);
                let sleepers = Self::sleepers(&next, Hold::Asleep);
                return wake_any(&next, &sleepers, |state, who| {
                    state.threads[who].0 = Hold::Look;
                });
            }
            Hold::BreakWake => {
                let mut next = Self::go(state, who, Hold::BreakBump);
                if self.mistake == MutexMistake::TellsOne {
                    let sleepers = Self::sleepers(&next, Hold::Asleep);
                    return wake_any(&next, &sleepers, |state, who| {
                        state.threads[who].0 = Hold::Look;
                    });
                }
                Self::wake_all(&mut next, Hold::Asleep, Hold::Look);
                next
            }
            Hold::BreakBump if self.mistake == MutexMistake::SilentToAwaiting => {
                Self::go(state, who, Hold::Done)
            }
            Hold::BreakBump => {
                let mut next = Self::go(state, who, Hold::BreakNotify);
                next.count += 1;
                next
            }
            Hold::BreakNotify => {
                let mut next = Self::go(state, who, Hold::Done);
                Self::wake_all(&mut next, Hold::AwaitAsleep, Hold::Try);
                next
            }
            Hold::AwaitUnlock => {
                let count = state.count;
                let (wake, sleep) = (Hold::AwaitWake { count }, Hold::AwaitSleep { count });
                Self::unlock(state, who, wake, sleep)
            }
            Hold::AwaitWake { count } => {
                let next = Self::go(state, who, Hold::AwaitSleep { count });
                let sleepers = Self::sleepers(&next, Hold::Asleep);
                return wake_any(&next, &sleepers, |state, who| {
                    state.threads[who].0 = Hold::Look;
                });
            }
            Hold::AwaitSleep { count } => {
                let step = if state.count == count {
                    Hold::AwaitAsleep
                } else {
                    Hold::Try
                };
                Self::go(state, who, step)
            }
            Hold::NotifyBump => {
                let mut next = Self::go(state, who, Hold::Notify);
                next.count += 1;
                next
            }
            Hold::Notify => {
                let mut next = Self::go(state, who, Hold::Try);
                next.threads[who].1.remove(0);
                if used == Some(Use::AnnounceAll) {
                    Self::wake_all(&mut next, Hold::AwaitAsleep, Hold::Try);
                    next
                } else {
                    let sleepers = Self::sleepers(&next, Hold::AwaitAsleep);
                    return wake_any(&next, &sleepers, |state, who| {
                        state.threads[who].0 = Hold::Try;
                    });
                }
            }
        };
        vec![next]
    }
}

impl Protocol for Mutex {
    type State = MutexState;

    fn next(&self, state: &MutexState) -> Vec<MutexState> {
        (0..state.threads.len())
            .flat_map(|who| self.step(state, who))
            .collect()
    }

    fn is_done(state: &MutexState) -> bool {
        let is_done = |step| matches!(step, Hold::Done | Hold::Told);
        state.threads.iter().all(|thread| is_done(thread.0))
    }

    fn problem(&self, state: &MutexState) -> Option<&'static str> {
        let holds = |step| matches!(step, Hold::Holding | Hold::AwaitUnlock);
        let holding = state.threads.iter().filter(|each| holds(each.0)).count();
        if holding > 1 {
            Some("two hold the mutex")
        } else if holding == 1 && state.state & MUTEX_BROKEN != 0 {
            Some("a broken mutex is held")
        } else {
            None
        }
    }
}

const MUTEX_CASES: &[&[&[Use]]] = &[
    &[&[Use::Hold, Use::Hold], &[Use::Hold, Use::Hold]],
    &[&[Use::Hold, Use::Hold], &[Use::Hold], &[Use::Hold]],
    &[&[Use::Hold], &[Use::Hold], &[Use::Hold], &[Use::Hold]],
    &[&[Use::Await], &[Use::Announce]],
    &[&[Use::Await], &[Use::Await], &[Use::AnnounceAll]],
    &[&[Use::Await], &[Use::Hold, Use::Hold], &[Use::Announce]],
    &[&[Use::Die], &[Use::Hold], &[Use::Hold]],
    &[
        &[Use::Hold, Use::Die],
        &[Use::Hold, Use::Hold],
        &[Use::Hold],
    ],
    &[&[Use::Die], &[Use::Die], &[Use::Hold]],
    // Dies before it announces anything.
    &[&[Use::Await], &[Use::Die]],
    &[&[Use::Await], &[Use::Await], &[Use::Die]],
    &[&[Use::Await], &[Use::Hold], &[Use::Die]],
    &[&[Use::Await], &[Use::AnnounceAll], &[Use::Die]],
];

#[test]
fn a_mutex_has_one_holder_and_forgets_nobody_when_one_dies() {
    let mutex = Mutex {
        mistake: MutexMistake::None,
    };
    for case in MUTEX_CASES {
        let states =
            explore(&mutex, Mutex::start(case)).unwrap_or_else(|error| panic!("{case:?}: {error}"));
        assert!(states > 10, "{case:?}: {states} states");
    }
}

#[test]
fn the_mutex_model_finds_mistakes() {
    for mistake in [
        MutexMistake::ForgottenWaiters,
        MutexMistake::LeftLocked,
        MutexMistake::TrustsMark,
        MutexMistake::TellsOne,
        MutexMistake::SilentToAwaiting,
    ] {
        let mutex = Mutex { mistake };
        let found = MUTEX_CASES
            .iter()
            .any(|case| explore(&mutex, Mutex::start(case)).is_err());
        assert!(found, "{mistake:?} was not found");
    }
}
