//! The loop that runs [`Function`]s.
//!
//! While everything is known, nothing is asked about that. Once something isn't, the loop goes on as
//! its other self (`KEEPS`), which looks at each instruction's operands first.

mod unknown;

use std::rc::Rc;
use std::sync::atomic::Ordering;

use lilac_float::{FloatBits, FloatWidth};
use lilac_ir::{Leaf, LirModule, RmwOp};
use lilac_span::hash::HashMap;
use lilac_span::Span;

use crate::code::{Function, Op, Place, Rare, Slot};
use crate::memory::{Memory, NoSuchAddress, FIRST};
use crate::translate::Program;
use crate::{number, vectors, Answer, End, Host, Limits, Note, Outcome, FUNCTIONS};

/// See the crate.
pub struct Interpreter<'a> {
    program: Program<'a>,
    limits: Limits,
    memory: Memory,
    functions: HashMap<u32, Rc<Function>>,
    registers: Vec<u64>,
    /// Beside each register, whether it isn't known. Empty until something isn't.
    unknown: Vec<bool>,
    callers: Vec<Frame>,
    frame: Frame,
    guards: Vec<Guard>,
    /// How much was written when a panic began.
    panicked_at: Option<usize>,
    /// Whether a function was left before its end, with what it held.
    has_left: bool,
    /// What it would have written, to a file or a screen ([`Answer::Write`]).
    pub written: Vec<u8>,
    /// What was said of each line and column.
    pub notes: HashMap<(u64, u64), Note>,
    /// The place of the value that is being described.
    said_last: Option<(u64, u64)>,
    /// How often something is made at each place in all, when that is known.
    last_rounds: HashMap<(u64, u64), u64>,
    /// Whether nobody wants to know what the value is that was made last.
    is_silent: bool,
    /// Steps taken.
    pub steps: u64,
    /// The step after which to look whether to go on.
    next_look: u64,
}

/// A function that is running.
#[derive(Clone)]
struct Frame {
    function: Rc<Function>,
    /// The next instruction.
    at: usize,
    /// The first of its registers.
    registers: usize,
    /// Its part of the stack.
    stack: u64,
}

/// A call of a function that may go wrong, and what to go back to then.
struct Guard {
    /// How many functions were running, its caller among them.
    callers: usize,
    most_steps: u64,
    steps: u64,
    written: usize,
    panicked_at: Option<usize>,
}

/// How often it is asked whether somebody still wants to know: about each hundredth of a second.
const STEPS_BETWEEN_LOOKS: u64 = 1_000_000;

/// The function that every panic goes through.
const PANIC: &str = ".lilac.panic";

/// How many bytes are kept of what is said of one value.
const MOST_SAID: usize = 10_000;

/// Why the loop stopped.
enum Stop {
    End(End),
    /// Something isn't known for the first time.
    Unknown,
}

impl From<NoSuchAddress> for Stop {
    fn from(_: NoSuchAddress) -> Self {
        Self::End(End::BadAddress)
    }
}

impl From<End> for Stop {
    fn from(end: End) -> Self {
        Self::End(end)
    }
}

/// What the loop does after an instruction.
enum Next {
    Go,
    /// Another function's code is to run, or this one's from another place.
    Turn,
}

impl<'a> Interpreter<'a> {
    #[must_use]
    pub fn new(module: &'a LirModule, host: &'a Host, limits: Limits) -> Self {
        let memory = Memory::new(limits.stack, limits.memory);
        let nothing = Rc::new(Function {
            name: String::new(),
            code: Vec::new(),
            spans: Vec::new(),
            places: Vec::new(),
            slots: 0,
            stack: 0,
            own: Vec::new(),
            arity: 0,
            is_guarded: false,
            is_own: false,
        });
        Self {
            program: Program::new(module, host),
            limits,
            frame: Frame {
                function: nothing,
                at: 0,
                registers: 0,
                stack: FIRST,
            },
            memory,
            functions: HashMap::default(),
            registers: Vec::new(),
            unknown: Vec::new(),
            callers: Vec::new(),
            guards: Vec::new(),
            panicked_at: None,
            has_left: false,
            written: Vec::new(),
            notes: HashMap::default(),
            said_last: None,
            last_rounds: HashMap::default(),
            is_silent: false,
            steps: 0,
            next_look: 0,
        }
    }

    /// Runs `name`, and once more to say what the values were that each place made last: to
    /// say it of all of them would take many times as long as the rest. Both runs are the same.
    #[must_use]
    pub fn run_noted(
        module: &'a LirModule,
        host: &'a Host,
        limits: Limits,
        name: &str,
    ) -> (Outcome, Self) {
        let mut first = Self::new(module, host, limits);
        first.is_silent = true;
        let _ = first.run(name);

        let mut second = Self::new(module, host, limits);
        let rounds = first.notes.iter();
        second.last_rounds = rounds
            .map(|(place, note)| (*place, note.times_made))
            .collect();
        let outcome = second.run(name);
        (outcome, second)
    }

    /// Runs the function with the symbol `name`. Nobody knows its `in`s: for a program's first function, they
    /// are what the system says of its arguments and its environment.
    pub fn run(&mut self, name: &str) -> Outcome {
        let end = match self.begin(name) {
            Err(Stop::End(end)) => end,
            Err(Stop::Unknown) | Ok(()) => loop {
                let stopped = if self.unknown.is_empty() {
                    self.go::<false>()
                } else {
                    self.go::<true>()
                };
                match stopped {
                    Stop::End(end) => {
                        let end = self.panic_of(end);
                        if !self.leave_guarded(&end) && !self.leave_unknown(&end) {
                            break end;
                        }
                    }
                    Stop::Unknown => self.unknown = vec![false; self.registers.len()],
                }
            },
        };
        let frames = std::iter::once(&self.frame).chain(self.callers.iter().rev());
        Outcome {
            end,
            calls: frames
                .filter(|frame| !frame.function.name.is_empty())
                .map(|frame| {
                    let span = frame.function.spans.get(frame.at.saturating_sub(1));
                    let span = span.copied().unwrap_or_else(Span::dummy);
                    (frame.function.name.clone(), span)
                })
                .collect(),
        }
    }

    /// A program ends after a panic with what the panic wrote.
    fn panic_of(&self, end: End) -> End {
        match (end, self.panicked_at) {
            (End::Exited(_) | End::Trapped, Some(at)) => {
                End::Panicked(String::from_utf8_lossy(&self.written[at..]).into_owned())
            }
            (end, _) => end,
        }
    }

    /// Goes on after the innermost call of a function that may go wrong.
    fn leave_guarded(&mut self, end: &End) -> bool {
        if matches!(end, End::Returned | End::Cancelled) {
            return false;
        }
        let Some(guard) = self.guards.pop() else {
            return false;
        };
        self.limits.steps = guard.most_steps;
        self.steps = guard.steps;
        self.written.truncate(guard.written);
        self.panicked_at = guard.panicked_at;
        // Half of a value is worse than none.
        if let Some(note) = self.said_last.and_then(|place| self.notes.get_mut(&place)) {
            note.made = None;
        }
        self.go_back_to(guard.callers);
        true
    }

    /// Goes on in the function that is the `count`th of those running.
    fn go_back_to(&mut self, count: usize) {
        self.callers.truncate(count);
        if let Some(caller) = self.callers.pop() {
            self.frame = caller;
        }
        self.has_left = true;
    }

    fn begin(&mut self, name: &str) -> Result<(), Stop> {
        let missing = || End::CantRun(format!("there is no function `{name}`"));
        let number = *self.program.numbers.get(name).ok_or_else(missing)?;
        let func = &self.program.module.funcs[number as usize];
        let mut addresses = Vec::new();
        for (_, ty) in func.ins.iter().chain(&func.outs) {
            let (size, align) = self.program.size_align(ty).map_err(End::CantRun)?;
            let address = self.memory.take(u64::from(size), align);
            addresses.push(address.ok_or(End::TooMuchMemory)?);
        }
        self.enter(number, &addresses)?;
        for ((_, ty), address) in func.ins.iter().zip(&addresses) {
            let (size, _) = self.program.size_align(ty).map_err(End::CantRun)?;
            self.memory.set_unknown(*address, u64::from(size), true);
            self.unknown = vec![false; self.registers.len()];
        }
        Ok(())
    }

    fn is_guarded(&self, number: u32) -> bool {
        if let Some(function) = self.functions.get(&number) {
            return function.is_guarded;
        }
        let name = &self.program.module.funcs[number as usize].name;
        self.program.is_guarded(name.as_str())
    }

    /// Goes into function `number`, whose `in`s and `out`s are at `addresses`.
    fn enter(&mut self, number: u32, addresses: &[u64]) -> Result<(), Stop> {
        if self.is_silent && self.is_guarded(number) {
            return Ok(());
        }
        let function = if let Some(function) = self.functions.get(&number) {
            Rc::clone(function)
        } else {
            let made = self.program.function(number, &mut self.memory);
            let made = Rc::new(made.map_err(End::CantRun)?);
            self.functions.insert(number, Rc::clone(&made));
            made
        };
        if function.arity as usize != addresses.len() {
            return Err(End::CantRun(format!("`{}` is called with too few", function.name)).into());
        }
        let registers = self.frame.registers + self.frame.function.slots as usize;
        let stack = self.frame.stack + u64::from(self.frame.function.stack);
        let is_full = stack + u64::from(function.stack) > FIRST + self.limits.stack as u64;
        if is_full || self.callers.len() >= self.limits.calls {
            return Err(End::TooDeep.into());
        }
        let needed = registers + function.slots as usize;
        if self.registers.len() < needed {
            self.registers.resize(needed.next_power_of_two(), 0);
            if !self.unknown.is_empty() {
                self.unknown.resize(self.registers.len(), false);
            }
        }
        self.registers[registers..registers + addresses.len()].copy_from_slice(addresses);
        if !self.unknown.is_empty() {
            self.unknown[registers..registers + addresses.len()].fill(false);
        }
        if function.is_guarded {
            // Its steps are its own, so that a run is as long whether or not it is asked.
            self.guards.push(Guard {
                callers: self.callers.len() + 1,
                most_steps: self.limits.steps,
                steps: self.steps,
                written: self.written.len(),
                panicked_at: self.panicked_at,
            });
            let most = self.steps.saturating_add(self.limits.guarded_steps);
            self.limits.steps = self.limits.steps.min(most);
        }
        if function.name == PANIC && self.panicked_at.is_none() {
            self.panicked_at = Some(self.written.len());
        }
        let entered = Frame {
            function,
            at: 0,
            registers,
            stack,
        };
        self.callers
            .push(std::mem::replace(&mut self.frame, entered));
        Ok(())
    }

    /// Once in a while: whether to go on, and until which step.
    #[cold]
    fn look_up(&mut self) -> Result<u64, Stop> {
        if self.steps > self.limits.steps {
            return Err(End::TooLong.into());
        }
        let cancel = self.program.host.cancel.as_ref();
        if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return Err(End::Cancelled.into());
        }
        self.next_look = self.steps + STEPS_BETWEEN_LOOKS;
        Ok(self.limits.steps.min(self.next_look))
    }

    #[inline]
    fn get(&self, slot: Slot) -> u64 {
        self.registers[self.frame.registers + slot as usize]
    }

    #[inline]
    fn set(&mut self, slot: Slot, value: u64) {
        self.registers[self.frame.registers + slot as usize] = value;
    }

    #[inline]
    fn address(&self, place: Place) -> u64 {
        match place {
            Place::Own(offset) => self.frame.stack + u64::from(offset),
            Place::Given(slot) => self.get(slot),
        }
    }

    /// Runs until something ends it. `KEEPS` when some things aren't known.
    fn go<const KEEPS: bool>(&mut self) -> Stop {
        loop {
            let function = Rc::clone(&self.frame.function);
            if let Err(stop) = self.steps_of::<KEEPS>(&function) {
                return stop;
            }
        }
    }

    /// Runs one function's code until another one's is to run.
    #[allow(clippy::too_many_lines)]
    fn steps_of<const KEEPS: bool>(&mut self, function: &Function) -> Result<(), Stop> {
        let mut at = self.frame.at;
        let pointer = self.program.pointer_size();
        let mut most = self.limits.steps.min(self.next_look);
        loop {
            let Some(op) = function.code.get(at) else {
                return Err(End::Trapped.into());
            };
            at += 1;
            self.steps += 1;
            if self.steps > most {
                self.frame.at = at;
                most = self.look_up()?;
            }
            if KEEPS {
                self.frame.at = at;
                if self.is_passed_on(op, pointer)? {
                    continue;
                }
            }
            match op {
                Op::Const { dst, value } => self.set(*dst, *value),
                Op::Address { dst, place, offset } => {
                    self.set(*dst, self.address(*place) + u64::from(*offset));
                }
                Op::Load {
                    dst,
                    place,
                    offset,
                    size,
                } => {
                    let address = self.address(*place) + u64::from(*offset);
                    let value = self.memory.read(address, *size);
                    let value = self.or_stop(value, at)?;
                    self.set(*dst, value);
                }
                Op::Store {
                    src,
                    place,
                    offset,
                    size,
                } => {
                    let address = self.address(*place) + u64::from(*offset);
                    let done = self.memory.write(address, *size, self.get(*src));
                    self.or_stop(done, at)?;
                }
                Op::Into { dst, place, offset } => {
                    let base = self.memory.read(self.address(*place), pointer);
                    let base = self.or_stop(base, at)?;
                    self.set(*dst, base.wrapping_add(u64::from(*offset)));
                }
                Op::LoadAt { dst, address, size } => {
                    let value = self.memory.read(self.get(*address), *size);
                    let value = self.or_stop(value, at)?;
                    self.set(*dst, value);
                }
                Op::StoreAt { src, address, size } => {
                    let done = self.memory.write(self.get(*address), *size, self.get(*src));
                    self.or_stop(done, at)?;
                }
                Op::Add { dst, left, right } => {
                    self.set(*dst, self.get(*left).wrapping_add(self.get(*right)));
                }
                Op::Less { dst, left, right } => {
                    let (left, right) = (self.get(*left), self.get(*right));
                    self.set(
                        *dst,
                        u64::from(number::signed(left, 64) < number::signed(right, 64)),
                    );
                }
                Op::Pair {
                    op,
                    bits,
                    dst,
                    left,
                    right,
                } => {
                    let value = number::pair(op, *bits, self.get(*left), self.get(*right));
                    self.frame.at = at;
                    self.set(*dst, value.ok_or(End::Trapped)?);
                }
                Op::Convert {
                    op,
                    from,
                    to,
                    dst,
                    src,
                } => self.set(*dst, number::convert(op, *from, *to, self.get(*src))),
                Op::Move { dst, src, words } => {
                    for word in 0..*words {
                        self.set(dst + word, self.get(src + word));
                    }
                }
                Op::Element {
                    dst,
                    array,
                    index,
                    size,
                } => {
                    let offset = self.get(*index).wrapping_mul(u64::from(*size));
                    self.set(*dst, self.get(*array).wrapping_add(offset));
                }
                Op::Zero { place, size } => {
                    self.steps += u64::from(*size) / 64;
                    let bytes = self
                        .memory
                        .slice_mut(self.address(*place), u64::from(*size));
                    match bytes {
                        Ok(bytes) => bytes.fill(0),
                        Err(error) => {
                            self.frame.at = at;
                            return Err(error.into());
                        }
                    }
                }
                Op::Copy { to, from, size } => {
                    self.steps += u64::from(*size) / 64;
                    let (to, from) = (self.get(*to), self.get(*from));
                    let done = self.memory.copy(to, from, u64::from(*size));
                    self.or_stop(done, at)?;
                }
                Op::Unary { op, bits, dst, src } => {
                    self.set(*dst, number::unary(*op, *bits, self.get(*src)));
                }
                Op::Jump { to } => at = *to as usize,
                Op::Branch {
                    test,
                    to,
                    otherwise,
                } => {
                    let next = if self.get(*test) == 0 {
                        *otherwise
                    } else {
                        *to
                    };
                    at = next as usize;
                }
                Op::Call { function, args } => {
                    self.frame.at = at;
                    self.call(*function, *args)?;
                    return Ok(());
                }
                Op::Return => {
                    self.frame.at = at;
                    let Some(caller) = self.callers.pop() else {
                        return Err(End::Returned.into());
                    };
                    if self.frame.function.is_guarded {
                        if let Some(guard) = self.guards.pop() {
                            self.limits.steps = guard.most_steps;
                            self.steps = guard.steps;
                        }
                    }
                    let returned = std::mem::replace(&mut self.frame, caller);
                    if self.callers.is_empty() {
                        self.frame = returned;
                        return Err(End::Returned.into());
                    }
                    return Ok(());
                }
                op => {
                    self.frame.at = at;
                    if let Next::Turn = self.seldom(op)? {
                        return Ok(());
                    }
                }
            }
        }
    }

    #[inline]
    fn or_stop<T>(&mut self, done: Result<T, NoSuchAddress>, at: usize) -> Result<T, Stop> {
        done.map_err(|error| {
            self.frame.at = at;
            error.into()
        })
    }

    fn call(&mut self, number: u32, args: u32) -> Result<(), Stop> {
        let count = self.program.module.funcs[number as usize].ins.len()
            + self.program.module.funcs[number as usize].outs.len();
        let addresses = self.arguments(args, count);
        self.enter(number, &addresses[..count.min(MOST_ARGUMENTS)])
    }

    /// The addresses of the places that a call is given.
    fn arguments(&self, args: u32, count: usize) -> [u64; MOST_ARGUMENTS] {
        let mut addresses = [0; MOST_ARGUMENTS];
        let places = &self.frame.function.places[args as usize..args as usize + count];
        for (address, place) in addresses.iter_mut().zip(places) {
            *address = self.address(*place);
        }
        addresses
    }

    fn seldom(&mut self, op: &Op) -> Result<Next, Stop> {
        match op {
            Op::LoadWide { dst, address, size } => {
                let bytes = self.memory.slice(self.get(*address), u64::from(*size))?;
                let first = self.frame.registers + *dst as usize;
                for (slot, chunk) in self.registers[first..].iter_mut().zip(bytes.chunks(8)) {
                    let mut word = [0; 8];
                    word[..chunk.len()].copy_from_slice(chunk);
                    *slot = u64::from_le_bytes(word);
                }
            }
            Op::StoreWide { src, address, size } => {
                let first = self.frame.registers + *src as usize;
                let to = self.get(*address);
                let bytes = self.memory.slice_mut(to, u64::from(*size))?;
                for (chunk, word) in bytes.chunks_mut(8).zip(&self.registers[first..]) {
                    chunk.copy_from_slice(&word.to_le_bytes()[..chunk.len()]);
                }
            }
            Op::CallAt {
                address,
                args,
                count,
            } => {
                let number = self.get(*address).wrapping_sub(FUNCTIONS) / 16;
                let func = u32::try_from(number)
                    .ok()
                    .filter(|number| (*number as usize) < self.program.module.funcs.len())
                    .ok_or(End::BadAddress)?;
                if self.program.module.funcs[func as usize].is_extern {
                    let name = &self.program.module.funcs[func as usize].name;
                    return Err(End::NotKnown(format!("what `{}` does", name.as_str())).into());
                }
                let count = *count as usize;
                let addresses = self.arguments(*args, count);
                self.enter(func, &addresses[..count.min(MOST_ARGUMENTS)])?;
                return Ok(Next::Turn);
            }
            Op::Rare(rare) => self.rare(rare)?,
            _ => return Err(End::Trapped.into()),
        }
        Ok(Next::Go)
    }

    fn wide(&self, slot: Slot) -> u128 {
        u128::from(self.get(slot)) | u128::from(self.get(slot + 1)) << 64
    }

    fn rare(&mut self, rare: &Rare) -> Result<(), Stop> {
        match rare {
            Rare::MultiplyAdd { bits, dst, args } => {
                let [a, b, c] = args.map(|slot| self.get(slot));
                self.set(*dst, number::multiply_add(*bits, a, b, c));
            }
            Rare::Vector {
                op,
                dst,
                args,
                shape,
            } => {
                let words = |(slot, shape): &(Slot, crate::code::Shape)| {
                    let words = (0..shape.words()).map(|word| self.get(slot + word));
                    (words.collect::<Vec<_>>(), *shape)
                };
                let args: Vec<_> = args.iter().map(words).collect();
                let made = vectors::run(op, &args, *shape).ok_or(End::Trapped)?;
                for (word, value) in (0..).zip(made) {
                    self.set(dst + word, value);
                }
            }
            Rare::EqualWide { dst, left, right } => {
                self.set(*dst, u64::from(self.wide(*left) == self.wide(*right)));
            }
            Rare::ConvertWide { from, to, dst, src } => {
                self.convert_wide(*from, *to, *dst, *src)?;
            }
            Rare::Atomic {
                op,
                bits,
                dst,
                address,
                value,
            } => {
                let address = self.get(*address);
                let old = self.memory.read(address, bits / 8)?;
                let new = changed(*op, *bits, old, self.get(*value));
                self.memory.write(address, bits / 8, new)?;
                self.set(*dst, old);
            }
            Rare::CompareSwap {
                bits,
                dst,
                address,
                expected,
                desired,
            } => {
                let address = self.get(*address);
                let old = self.memory.read(address, bits / 8)?;
                if old == self.get(*expected) {
                    self.memory.write(address, bits / 8, self.get(*desired))?;
                }
                self.set(*dst, old);
            }
            Rare::Format {
                template,
                holes,
                array,
                view,
            } => {
                let pointer = self.program.pointer_size();
                let array = self.address(*array);
                for (index, hole) in (0..).zip(holes) {
                    let at = array + index * u64::from(pointer);
                    self.memory.write(at, pointer, self.get(*hole))?;
                }
                self.memory
                    .set_unknown(array, holes.len() as u64 * u64::from(pointer), false);
                let view = self.address(*view);
                self.memory.set_unknown(view, 2 * u64::from(pointer), false);
                self.memory.write(view, pointer, *template)?;
                let array = if holes.is_empty() { 0 } else { array };
                self.memory
                    .write(view + u64::from(pointer), pointer, array)?;
            }
            Rare::Leaf { leaf, args } => self.leaf(*leaf, *args)?,
            Rare::Answer {
                answer,
                args,
                ins,
                outs,
            } => self.answer(*answer, *args, ins.len(), outs)?,
            Rare::Foreign {
                name,
                args,
                ins,
                outs,
            } => {
                self.foreign(name, *args, ins, outs)?;
                if self.unknown.is_empty() {
                    return Err(Stop::Unknown);
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::cast_possible_truncation)]
    fn convert_wide(&mut self, from: u8, to: u8, dst: Slot, src: Slot) -> Result<(), Stop> {
        let missing = || End::CantRun("a float of 128 bits that isn't a number".to_owned());
        let width = |bits: u8| FloatWidth::from_bits(u32::from(bits)).ok_or_else(missing);
        let bits = if from == 128 {
            self.wide(src)
        } else {
            u128::from(self.get(src))
        };
        let made = FloatBits::from_bits(width(from)?, bits)
            .zip(Some(width(to)?))
            .and_then(|(value, to)| value.convert(to))
            .ok_or_else(missing)?
            .to_bits();
        self.set(dst, made as u64);
        if to == 128 {
            self.set(dst + 1, (made >> 64) as u64);
        }
        Ok(())
    }

    fn leaf(&mut self, leaf: Leaf, args: u32) -> Result<(), Stop> {
        let pointer = self.program.pointer_size();
        let places = self.arguments(args, leaf.sig().ins.len() + leaf.sig().outs.len());
        let number = |memory: &Memory, index: usize| memory.read(places[index], pointer);
        match leaf {
            Leaf::Memcpy | Leaf::Memmove => {
                let [to, from, count] = [0, 1, 2].map(|index| number(&self.memory, index));
                let count = count?;
                self.steps += count / 64;
                self.memory.copy(to?, from?, count)?;
            }
            Leaf::Memset => {
                let (to, count) = (number(&self.memory, 0)?, number(&self.memory, 2)?);
                let byte = self.memory.read(places[1], 1)?;
                self.steps += count / 64;
                let bytes = self.memory.slice_mut(to, count)?;
                bytes.fill(u8::try_from(byte).unwrap_or(0));
            }
            Leaf::Memcmp => {
                let [left, right, count] = [0, 1, 2].map(|index| number(&self.memory, index));
                let count = count?;
                self.steps += count / 64;
                let is_same =
                    self.memory.slice(left?, count)? == self.memory.slice(right?, count)?;
                self.memory.write(places[3], 4, u64::from(!is_same))?;
            }
            Leaf::PtrAdd => {
                let (base, offset) = (number(&self.memory, 0)?, number(&self.memory, 1)?);
                let sum = base.wrapping_add(offset);
                self.memory.write(places[2], pointer, sum)?;
            }
            Leaf::Abort => return Err(End::Trapped.into()),
            Leaf::SpinHint | Leaf::Unlikely => {}
            Leaf::ImageHeader => return Err(End::NotKnown("the program's file".to_owned()).into()),
            Leaf::TraceHead | Leaf::PanicDepth => {
                let is_trace = leaf == Leaf::TraceHead;
                let slot = self.program.thread_slot(is_trace, &mut self.memory);
                let slot = slot.ok_or(End::TooMuchMemory)?;
                self.memory.write(places[0], pointer, slot)?;
            }
        }
        Ok(())
    }

    fn answer(&mut self, answer: Answer, args: u32, ins: usize, outs: &[u32]) -> Result<(), Stop> {
        let pointer = self.program.pointer_size();
        let places = self.arguments(args, ins + outs.len());
        for (place, size) in places[ins..].iter().zip(outs) {
            self.memory.slice_mut(*place, u64::from(*size))?.fill(0);
            self.memory.set_unknown(*place, u64::from(*size), false);
        }
        match answer {
            Answer::Nothing => {}
            Answer::One => {
                let size = u8::try_from(outs[0]).unwrap_or(8).min(8);
                self.memory.write(places[ins], size, 1)?;
            }
            Answer::Exit => {
                let code = self.memory.read(places[0], 4)?;
                return Err(End::Exited(u32::try_from(code).unwrap_or(0)).into());
            }
            Answer::Memory => {
                let size = self.memory.read(places[0], pointer)?;
                let made = self.memory.take(size, u64::from(PAGE));
                let made = made.ok_or(End::TooMuchMemory)?;
                self.steps += size / 64;
                self.memory.write(places[ins], pointer, made)?;
                if outs.len() > 1 {
                    self.memory.write(places[ins + outs.len() - 1], 1, 1)?;
                }
            }
            Answer::Write => {
                let from = self.memory.read(places[1], pointer)?;
                let count = self.memory.read(places[2], pointer)?;
                self.steps += count / 64;
                let bytes = self.memory.slice(from, count)?;
                let room = self.limits.written.saturating_sub(self.written.len());
                self.written
                    .extend_from_slice(&bytes[..bytes.len().min(room)]);
                self.memory.write(places[ins], 1, 1)?;
                let into = places[ins] + u64::from(pointer);
                self.memory.write(into, pointer, count)?;
            }
            Answer::Begins => {
                let place = self.place_of(&places)?;
                self.notes.entry(place).or_default().begun += 1;
            }
            Answer::Made | Answer::Text => {
                let from = self.memory.read(places[2], pointer)?;
                let count = self.memory.read(places[3], pointer)?;
                let bytes = self.memory.slice(from, count)?.to_vec();
                let place = self.place_of(&places)?;
                self.said_last = Some(place);
                let note = self.notes.entry(place).or_default();
                if answer == Answer::Made {
                    note.times_made += 1;
                    note.type_name = Some(String::from_utf8_lossy(&bytes).into_owned());
                    note.made = None;
                    let last = self.last_rounds.get(&place);
                    self.is_silent = last != Some(&note.times_made);
                } else {
                    let made = note.made.get_or_insert_default();
                    let room = MOST_SAID.saturating_sub(made.len());
                    made.extend_from_slice(&bytes[..bytes.len().min(room)]);
                }
            }
        }
        Ok(())
    }

    /// The line and column in the first two of `places`.
    fn place_of(&self, places: &[u64]) -> Result<(u64, u64), Stop> {
        let pointer = self.program.pointer_size();
        let line = self.memory.read(places[0], pointer)?;
        Ok((line, self.memory.read(places[1], pointer)?))
    }
}

/// The most places that one call may be given.
const MOST_ARGUMENTS: usize = 64;

/// What memory from [`Answer::Memory`] begins at a multiple of.
const PAGE: u32 = 0x1_0000;

/// What a read-modify-write leaves behind.
fn changed(op: RmwOp, bits: u8, old: u64, value: u64) -> u64 {
    let (a, b) = (number::signed(old, bits), number::signed(value, bits));
    let made = match op {
        RmwOp::Add => old.wrapping_add(value),
        RmwOp::Sub => old.wrapping_sub(value),
        RmwOp::And => old & value,
        RmwOp::Or => old | value,
        RmwOp::Xor => old ^ value,
        RmwOp::Max if a > b => old,
        RmwOp::Min if a < b => old,
        RmwOp::MaxU => old.max(value),
        RmwOp::MinU => old.min(value),
        RmwOp::Swap | RmwOp::Max | RmwOp::Min => value,
    };
    made & number::mask(bits)
}
