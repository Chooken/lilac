//! What a function is turned into before it runs: flat instructions over numbered
//! registers, with every offset and size worked out.

use lilac_ir::{ArithOp, ConvertOp, Leaf, RmwOp, UnaryOp, VectorOp};
use lilac_span::Span;

use crate::Answer;

/// A register of a frame: its first word of 8 bytes.
pub type Slot = u32;

/// Where a place is: in the function's own part of the stack, or at an address that it was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// So many bytes into the function's part of the stack.
    Own(u32),
    /// An `in` or `out`: the register with its address.
    Given(Slot),
}

/// A number in memory or in a register.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    /// How many bits a number has, or each lane of a vector.
    pub bits: u8,
    /// Whether it is a float.
    pub is_float: bool,
    /// How many there are: more than one for a vector.
    pub lanes: u8,
}

impl Shape {
    /// Bytes in all.
    pub fn size(self) -> u32 {
        u32::from(self.bits) / 8 * u32::from(self.lanes)
    }

    /// Registers of 8 bytes that it takes.
    pub fn words(self) -> u32 {
        self.size().div_ceil(8)
    }
}

/// One instruction. `dst` is the register it sets.
#[derive(Debug)]
pub enum Op {
    Const {
        dst: Slot,
        value: u64,
    },
    /// `dst = &place + offset`
    Address {
        dst: Slot,
        place: Place,
        offset: u32,
    },
    /// `dst = *place + offset`: into what a reference in a place points at.
    Into {
        dst: Slot,
        place: Place,
        offset: u32,
    },
    Load {
        dst: Slot,
        place: Place,
        offset: u32,
        size: u8,
    },
    Store {
        src: Slot,
        place: Place,
        offset: u32,
        size: u8,
    },
    /// Through the address in a register.
    LoadAt {
        dst: Slot,
        address: Slot,
        size: u8,
    },
    StoreAt {
        src: Slot,
        address: Slot,
        size: u8,
    },
    /// More than 8 bytes: a vector, or a float of 128 bits.
    LoadWide {
        dst: Slot,
        address: Slot,
        size: u32,
    },
    StoreWide {
        src: Slot,
        address: Slot,
        size: u32,
    },
    /// From the address in one register to that in the other.
    Copy {
        to: Slot,
        from: Slot,
        size: u32,
    },
    Zero {
        place: Place,
        size: u32,
    },
    Move {
        dst: Slot,
        src: Slot,
        words: u32,
    },
    /// `dst = array + index * size`
    Element {
        dst: Slot,
        array: Slot,
        index: Slot,
        size: u32,
    },
    Pair {
        op: ArithOp,
        bits: u8,
        dst: Slot,
        left: Slot,
        right: Slot,
    },
    /// The two that are most of all, on 64 bits.
    Add {
        dst: Slot,
        left: Slot,
        right: Slot,
    },
    Less {
        dst: Slot,
        left: Slot,
        right: Slot,
    },
    Unary {
        op: UnaryOp,
        bits: u8,
        dst: Slot,
        src: Slot,
    },
    Convert {
        op: ConvertOp,
        from: u8,
        to: u8,
        dst: Slot,
        src: Slot,
    },
    /// Anything on more than 8 bytes, and what is seldom.
    Rare(Box<Rare>),
    /// `args` are places in [`Function::places`], the `in`s and then the `out`s.
    Call {
        function: u32,
        args: u32,
    },
    /// Of the function whose address is in a register.
    CallAt {
        address: Slot,
        args: u32,
        count: u32,
    },
    Jump {
        to: u32,
    },
    Branch {
        test: Slot,
        to: u32,
        otherwise: u32,
    },
    Return,
    Unreachable,
}

/// See [`Op::Rare`].
#[derive(Debug)]
pub enum Rare {
    MultiplyAdd {
        bits: u8,
        dst: Slot,
        args: [Slot; 3],
    },
    Vector {
        op: VectorOp,
        dst: Slot,
        args: Vec<(Slot, Shape)>,
        shape: Shape,
    },
    /// `==` of a float of 128 bits.
    EqualWide {
        dst: Slot,
        left: Slot,
        right: Slot,
    },
    /// Between a float of 128 bits and another.
    ConvertWide {
        from: u8,
        to: u8,
        dst: Slot,
        src: Slot,
    },
    Atomic {
        op: RmwOp,
        bits: u8,
        dst: Slot,
        address: Slot,
        value: Slot,
    },
    CompareSwap {
        bits: u8,
        dst: Slot,
        address: Slot,
        expected: Slot,
        desired: Slot,
    },
    /// Puts the addresses in `holes` at `array`, and that beside the template.
    Format {
        template: u64,
        holes: Vec<Slot>,
        array: Place,
        view: Place,
    },
    Leaf {
        leaf: Leaf,
        args: u32,
    },
    /// A function that isn't run: the caller says what comes of it.
    Answer {
        answer: Answer,
        args: u32,
        /// The sizes of its `in`s and `out`s.
        ins: Vec<u32>,
        outs: Vec<u32>,
    },
    /// A function that isn't Lilac's.
    Foreign {
        name: String,
        args: u32,
        ins: Vec<Given>,
        outs: Vec<u32>,
    },
}

/// What a function that isn't Lilac's is given as one of its `in`s.
#[derive(Debug, Clone, Copy)]
pub struct Given {
    pub size: u32,
    pub is_reference: bool,
    /// Whether it may be an address: a reference, or a number of that size that goes to code for the
    /// processor, such as a system call.
    pub may_lead: bool,
}

/// A function that is ready to run.
#[derive(Debug)]
pub struct Function {
    pub name: String,
    pub code: Vec<Op>,
    /// Where each instruction comes from.
    pub spans: Vec<Span>,
    /// The places that its calls are given.
    pub places: Vec<Place>,
    /// Registers it needs, those with the addresses of its own `in`s and `out`s first.
    pub slots: u32,
    /// How much of the stack.
    pub stack: u32,
    /// Its places: where each is, and how large. For what a foreign function is handed.
    pub own: Vec<(u32, u32)>,
    /// How many `in`s and `out`s.
    pub arity: u32,
    /// Whether it may go wrong ([`crate::Host::guarded`]).
    pub is_guarded: bool,
    /// Whether it is in one of [`crate::Host::own_files`].
    pub is_own: bool,
}
