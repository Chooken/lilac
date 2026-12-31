//! What samples say of a thread that works for a moment and sleeps again. This is a file of its own, since
//! nothing may fill the computer meanwhile: `cargo test` runs one file after another, and `scripts/test.sh`
//! runs this one after all others. On a Mac with every processor busy such bursts are measured wrong, which
//! is known (`docs/profiling-plan.md`), and `sampling.rs` has tests that fill it.

#[path = "support/sampled.rs"]
mod sampled;
mod support;

use sampled::{said, Built};

/// How often it is tried on a computer that others keep busy.
const MOST_TRIES: usize = 5;

/// What `bursts.lilac` exits with when it was wrong and the processors were busy. It only asks on macOS.
const HAD_NO_ROOM: i32 = 2;

/// What it exits with when it was wrong and the system's waits end on too coarse a beat.
const HAS_COARSE_WAITS: i32 = 3;

/// A thread that sleeps most of the time is measured as well as one that always works. Not yet on Windows,
/// where every wait ends on one beat, nor on one core, where whoever looks can come too late:
/// `docs/profiling-plan.md` has the numbers.
#[test]
fn short_bursts_are_measured_right() {
    if !cfg!(windows) {
        for mode in ["--mode=debug", "--mode=release"] {
            bursts_are_right(mode);
        }
    }
}

/// Wrong twice with processors to spare is a mistake: once may be chance. When others keep the computer busy in
/// every try, or its waits are too coarse, it only says so.
fn bursts_are_right(mode: &str) {
    let Some(built) = Built::new("bursts", &[mode]) else {
        return;
    };
    let mut wrong = Vec::new();
    let mut busy = Vec::new();
    for _ in 0..MOST_TRIES {
        let out = built.run(&[]);
        if out.status.success() {
            return;
        }
        if out.status.code() == Some(HAS_COARSE_WAITS) {
            eprintln!(
                "{mode}: bursts can't be right with this computer's waits:\n{}",
                said(&out)
            );
            return;
        }
        if out.status.code() == Some(HAD_NO_ROOM) {
            busy.push(said(&out));
        } else {
            wrong.push(said(&out));
        }
        assert!(wrong.len() < 2, "{mode}:\n{}", wrong.join("\nand again:\n"));
    }
    eprintln!(
        "{mode}: nobody can say whether bursts are right, since the computer was busy:\n{}",
        busy.join("\n")
    );
}
