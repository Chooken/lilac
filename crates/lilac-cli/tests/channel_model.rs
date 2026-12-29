//! A model of `Sync.Channel` (`lib/Standard/Sync/channel.lilac`): every
//! interleaving of a few senders and receivers, looking for a lost item, one
//! received twice or out of order, and threads that sleep forever. It is
//! the protocol, not the library's code: change one, change the other. The
//! run on real threads is `tests/standard`'s `Sync.channel`.
//!
//! A step is what no other thread can come between: a whole stretch with
//! the lock held, or one operation of a `Condvar` (reading its counter and
//! going to sleep is one step, which the kernel checks; a notify bumps the
//! counter in one and wakes in another). Nothing wakes for no reason here,
//! which would hide a lost wakeup.
//!
//! In some cases a thread dies with the lock held, as a contained thread that
//! runs out of memory there would: everybody else must find out, asleep or not.

use std::collections::HashSet;

/// The two `Condvar`s.
const HAS_ITEM: usize = 0;
const HAS_ROOM: usize = 1;

/// What a thread does next.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Step {
    /// Takes the lock and looks; `woken` when it was counted as waiting.
    Look {
        woken: bool,
    },
    /// Let go of the lock, having read the counter: about to sleep.
    Sleep {
        condvar: usize,
        counter: u8,
    },
    Asleep {
        condvar: usize,
    },
    /// Bumps the counter, then wakes one sleeper or all.
    Bump {
        condvar: usize,
        all: bool,
    },
    Wake {
        condvar: usize,
        all: bool,
    },
    /// Died with the lock held: wakes everybody at both `Condvar`s.
    Break {
        condvar: usize,
    },
    Done,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Thread {
    step: Step,
    is_sender: bool,
    /// Items a sender still has, and a receiver still wants before it
    /// closes its end.
    left: u8,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct State {
    threads: Vec<Thread>,
    /// The sender and number of each item.
    items: Vec<(usize, u8)>,
    counters: [u8; 2],
    /// The threads counted as waiting on each `Condvar`.
    waiting: [u8; 2],
    /// Per receiver and sender, the last number received.
    latest: Vec<Vec<u8>>,
    received: u8,
    /// Whether a thread left the lock broken.
    is_broken: bool,
}

/// A mistake to put in the protocol, which the model must find.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mistake {
    None,
    /// The last sender closes without waking the receivers.
    SilentClose,
    /// A sleeper does not check the counter before it sleeps.
    BlindSleep,
    /// Taking an item wakes no sender.
    NoRoomNotify,
    /// A thread that dies with the lock wakes nobody.
    SilentBreak,
}

struct Model {
    capacity: usize,
    /// The thread that dies the first time it has the lock.
    dies: Option<usize>,
    mistake: Mistake,
}

impl Model {
    fn ends(state: &State, senders: bool) -> bool {
        state
            .threads
            .iter()
            .any(|thread| thread.is_sender == senders && thread.left > 0)
    }

    /// The states one step of thread `who` leads to.
    fn step(&self, state: &State, who: usize) -> Vec<State> {
        let mut next = state.clone();
        match state.threads[who].step {
            Step::Done | Step::Asleep { .. } => return Vec::new(),
            // It panics.
            Step::Look { .. } if state.is_broken => next.threads[who].step = Step::Done,
            Step::Look { .. } if self.dies == Some(who) => {
                next.is_broken = true;
                next.threads[who].step = if self.mistake == Mistake::SilentBreak {
                    Step::Done
                } else {
                    Step::Break { condvar: HAS_ITEM }
                };
            }
            Step::Break { condvar } => {
                next.counters[condvar] += 1;
                next.threads[who].step = if condvar == HAS_ITEM {
                    Step::Break { condvar: HAS_ROOM }
                } else {
                    Step::Done
                };
                return Self::wake(&next, condvar, true);
            }
            Step::Look { woken } => {
                let condvar = if state.threads[who].is_sender {
                    HAS_ROOM
                } else {
                    HAS_ITEM
                };
                if woken {
                    next.waiting[condvar] -= 1;
                }
                next.threads[who].step = if state.threads[who].is_sender {
                    self.send(&mut next, who)
                } else {
                    self.receive(&mut next, who)
                };
            }
            Step::Sleep { condvar, counter } => {
                let changed = state.counters[condvar] != counter;
                next.threads[who].step = if changed && self.mistake != Mistake::BlindSleep {
                    Step::Look { woken: true }
                } else {
                    Step::Asleep { condvar }
                };
            }
            Step::Bump { condvar, all } => {
                next.counters[condvar] += 1;
                next.threads[who].step = Step::Wake { condvar, all };
            }
            Step::Wake { condvar, all } => {
                next.threads[who].step = Self::after(&next.threads[who]);
                return Self::wake(&next, condvar, all);
            }
        }
        vec![next]
    }

    /// Where a thread goes once its item is dealt with.
    fn after(thread: &Thread) -> Step {
        if thread.left == 0 {
            Step::Done
        } else {
            Step::Look { woken: false }
        }
    }

    /// `next` with the sleepers on `condvar` woken: all of them, or any one.
    fn wake(next: &State, condvar: usize, all: bool) -> Vec<State> {
        let sleepers: Vec<usize> = (0..next.threads.len())
            .filter(|index| next.threads[*index].step == Step::Asleep { condvar })
            .collect();
        let woken = |who: &[usize]| {
            let mut state = next.clone();
            for index in who {
                state.threads[*index].step = Step::Look { woken: true };
            }
            state
        };
        if all || sleepers.is_empty() {
            vec![woken(&sleepers)]
        } else {
            sleepers.iter().map(|index| woken(&[*index])).collect()
        }
    }

    fn wait(state: &mut State, condvar: usize) -> Step {
        state.waiting[condvar] += 1;
        Step::Sleep {
            condvar,
            counter: state.counters[condvar],
        }
    }

    /// `Sender.send`, and the sender's drop after its last item.
    fn send(&self, state: &mut State, who: usize) -> Step {
        if Self::ends(state, false) {
            if state.items.len() == self.capacity {
                return Self::wait(state, HAS_ROOM);
            }
            let number = state.threads[who].left;
            state.items.push((who, number));
        }
        state.threads[who].left -= 1;
        // The drop is a stretch of its own in the library; joining the two
        // leaves out only orders in which this sender does nothing.
        if !Self::ends(state, true) && self.mistake != Mistake::SilentClose {
            return Step::Bump {
                condvar: HAS_ITEM,
                all: true,
            };
        }
        if state.waiting[HAS_ITEM] > 0 {
            return Step::Bump {
                condvar: HAS_ITEM,
                all: false,
            };
        }
        Self::after(&state.threads[who])
    }

    /// `Receiver.receive`, and the receiver's drop once it has enough or
    /// the channel is finished.
    fn receive(&self, state: &mut State, who: usize) -> Step {
        if state.items.is_empty() {
            if Self::ends(state, true) {
                return Self::wait(state, HAS_ITEM);
            }
            state.threads[who].left = 0;
            return Step::Done;
        }
        let (sender, number) = state.items.remove(0);
        // Numbers count down.
        assert!(
            state.latest[who][sender] > number,
            "receiver {who} got item {number} of sender {sender} late: {state:?}"
        );
        state.latest[who][sender] = number;
        state.received += 1;
        state.threads[who].left -= 1;
        if !Self::ends(state, false) {
            // The last receiver: what is left drops with it.
            state.items.clear();
            return Step::Bump {
                condvar: HAS_ROOM,
                all: true,
            };
        }
        if state.waiting[HAS_ROOM] > 0 && self.mistake != Mistake::NoRoomNotify {
            return Step::Bump {
                condvar: HAS_ROOM,
                all: false,
            };
        }
        Self::after(&state.threads[who])
    }

    /// Walks every state `senders` (the items each sends) and `receivers`
    /// (the most each takes) can reach. An error is a state nobody can
    /// leave with a thread asleep, or a lost item.
    fn explore(&self, senders: &[u8], receivers: &[u8]) -> Result<usize, String> {
        let thread = |is_sender: bool| {
            move |left: &u8| Thread {
                step: Step::Look { woken: false },
                is_sender,
                left: *left,
            }
        };
        let threads: Vec<Thread> = senders
            .iter()
            .map(thread(true))
            .chain(receivers.iter().map(thread(false)))
            .collect();
        let count = threads.len();
        let sent: u8 = senders.iter().sum();
        let wanted = receivers
            .iter()
            .fold(0u8, |sum, most| sum.saturating_add(*most));
        let first = State {
            threads,
            items: Vec::new(),
            counters: [0; 2],
            waiting: [0; 2],
            latest: vec![vec![u8::MAX; count]; count],
            received: 0,
            is_broken: false,
        };
        let mut seen = HashSet::from([first.clone()]);
        let mut open = vec![first];
        while let Some(state) = open.pop() {
            let next: Vec<State> = (0..count).flat_map(|who| self.step(&state, who)).collect();
            if next.is_empty() {
                if state.threads.iter().any(|thread| thread.step != Step::Done) {
                    return Err(format!("asleep forever: {state:?}"));
                }
                if !state.is_broken
                    && receivers.iter().all(|most| *most >= sent)
                    && state.received != sent
                {
                    return Err(format!("{} of {sent} received: {state:?}", state.received));
                }
                assert!(state.received <= sent.min(wanted));
            }
            for state in next {
                if seen.insert(state.clone()) {
                    open.push(state);
                }
            }
        }
        Ok(seen.len())
    }
}

/// Senders' items, receivers' limits (all of them: until it is finished),
/// and capacities.
const ALL: u8 = 100;
const CASES: &[(&[u8], &[u8], usize)] = &[
    (&[2, 2], &[ALL], usize::MAX),
    (&[2, 2], &[ALL], 1),
    (&[2, 1], &[ALL, ALL], usize::MAX),
    (&[2, 2], &[ALL, ALL], 1),
    (&[2, 2], &[ALL, ALL], 2),
    (&[1, 1, 1], &[ALL, ALL], 1),
    // Receivers that leave early.
    (&[3, 2], &[1], 1),
    (&[2, 2], &[1, 2], 1),
    (&[3], &[1, ALL], 1),
];

#[test]
fn no_interleaving_loses_an_item_or_a_wakeup() {
    for (senders, receivers, capacity) in CASES {
        let model = Model {
            capacity: *capacity,
            dies: None,
            mistake: Mistake::None,
        };
        let states = model
            .explore(senders, receivers)
            .unwrap_or_else(|error| panic!("{senders:?} {receivers:?} {capacity}: {error}"));
        assert!(states > 10, "{senders:?} {receivers:?}: {states} states");
    }
}

#[test]
fn everybody_finds_out_when_a_thread_dies_with_the_lock() {
    for (senders, receivers, capacity) in CASES {
        for who in 0..senders.len() + receivers.len() {
            let model = Model {
                capacity: *capacity,
                dies: Some(who),
                mistake: Mistake::None,
            };
            model
                .explore(senders, receivers)
                .unwrap_or_else(|error| panic!("{senders:?} {receivers:?} {who}: {error}"));
        }
    }
}

/// The model sees what it looks for: each mistake leaves a thread asleep.
#[test]
fn the_model_finds_mistakes() {
    for mistake in [
        Mistake::SilentClose,
        Mistake::BlindSleep,
        Mistake::NoRoomNotify,
        Mistake::SilentBreak,
    ] {
        let dies = (mistake == Mistake::SilentBreak).then_some(0);
        let found = CASES.iter().any(|(senders, receivers, capacity)| {
            let model = Model {
                capacity: *capacity,
                dies,
                mistake,
            };
            model.explore(senders, receivers).is_err()
        });
        assert!(found, "{mistake:?} was not found");
    }
}
