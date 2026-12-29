//! Runs a function of LIR without compiling it, to see what it does with some values.
//!
//! It runs inside of the program that asks, such as an editor, so nothing it does may reach that:
//! it has a [memory](Memory) of its own whose addresses are only numbers, and it ends when it has taken
//! too many steps, too much memory or too many calls ([`Limits`]). A function that isn't Lilac's isn't
//! called. What it would have given isn't known, nor is what is worked out from that ([`End::NotKnown`]).
//!
//! Each function becomes flat code over registers when it is first called ([`code`]).

#![forbid(unsafe_code)]

mod code;
mod memory;
mod number;
mod run;
mod translate;
mod vectors;

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use lilac_span::hash::{HashMap, HashSet};
use lilac_span::{FileId, Span};

pub use run::Interpreter;

/// The address of the first function: far from all memory, and small enough for 32 bits.
const FUNCTIONS: u64 = 0xF000_0000;

/// When a function has gone on for long enough.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Instructions. A copy of many bytes counts for more than one.
    pub steps: u64,
    /// Bytes, all in all.
    pub memory: usize,
    /// Bytes for the variables of the functions that are running.
    pub stack: usize,
    /// Bytes that are kept of what it writes.
    pub written: usize,
    /// Functions that are running, one called by another.
    pub calls: usize,
    /// Instructions of a function that may go wrong ([`Host::guarded`]).
    pub guarded_steps: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            steps: 50_000_000,
            memory: 64 << 20,
            stack: 1 << 20,
            written: 1 << 20,
            calls: 10_000,
            guarded_steps: 200_000,
        }
    }
}

/// What comes of a call of a function that isn't run. `In`s are counted from 1, and a `place` is a line
/// and a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// It gives so many zeroed bytes as its first `in` says: their address, and 1 as its last `out`,
    /// where that says that it went well.
    Memory,
    /// It writes the bytes at its second `in`, as many as its third, which are kept in
    /// [`Interpreter::written`]. It gives an either: its variant 1, with how many those were.
    Write,
    /// It ends the program, with its first `in` as the code.
    Exit,
    /// It does nothing, and all it gives is 0.
    Nothing,
    /// It does nothing, and gives a 1.
    One,
    /// It says that something begins at the place in its first two `in`s ([`Interpreter::notes`]).
    Begins,
    /// It says that a value was made at the place in its first two `in`s. The next two are the
    /// address and the length of its type's name.
    Made,
    /// It says more of what that value is: a place, then the address and the length of a text.
    Text,
}

impl Answer {
    /// The one called `name`: `memory`, `write`, `exit`, `nothing`, `one`, `begins`, `made` or `text`.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "memory" => Self::Memory,
            "write" => Self::Write,
            "exit" => Self::Exit,
            "nothing" => Self::Nothing,
            "one" => Self::One,
            "begins" => Self::Begins,
            "made" => Self::Made,
            "text" => Self::Text,
            _ => return None,
        })
    }
}

/// What stands around the function that is tried.
#[derive(Debug, Default)]
pub struct Host {
    /// The functions that aren't run, by symbol.
    pub answers: HashMap<String, Answer>,
    /// Functions that another one is called in the place of.
    pub instead: HashMap<String, String>,
    /// Functions, by symbol or all instances of a generic one, that may go wrong, hang on what isn't known or take too long: they just
    /// return then. They give nothing.
    pub guarded: HashSet<String>,
    /// The files that somebody wants to know about. When a function of another file, called from
    /// one of these, hangs on what isn't known, only what it gives isn't known, and what it could change.
    pub own_files: HashSet<FileId>,
    /// Ends the run when somebody sets it.
    pub cancel: Option<Arc<AtomicBool>>,
}

/// What was said of a place in the code: its line and column.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Note {
    /// How often something began here.
    pub begun: u64,
    /// How often something was made here.
    pub times_made: u64,
    /// The type of what it made.
    pub type_name: Option<String>,
    /// What it made the last time, as a text. `None` when nobody knows, or nothing says what it is.
    pub made: Option<Vec<u8>>,
}

impl Note {
    /// How often it went by here. A statement that makes something is at one place with that.
    #[must_use]
    pub fn rounds(&self) -> u64 {
        self.begun.max(self.times_made)
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// The function returned.
    Returned,
    /// It ended the program with this code.
    Exited(u32),
    /// It panicked, and what it wrote about that.
    Panicked(String),
    /// It hangs on something that isn't known, and why.
    NotKnown(String),
    /// [`Host::cancel`] was set.
    Cancelled,
    /// More than [`Limits::steps`].
    TooLong,
    /// More than [`Limits::memory`].
    TooMuchMemory,
    /// More than [`Limits::stack`] or [`Limits::calls`].
    TooDeep,
    /// It used an address where nothing is.
    BadAddress,
    /// It gave up (`@trap`), or came to where nothing should.
    Trapped,
    /// This interpreter can't run it, and why.
    CantRun(String),
}

/// [`End`], and where that was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub end: End,
    /// The symbols of the functions that were running and where each was, the innermost first.
    pub calls: Vec<(String, Span)>,
}
