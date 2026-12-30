//! What isn't known: what a function that isn't Lilac's gives, and all that is worked out from that.
//!
//! A register and a byte of memory each have a flag beside them. Before an instruction runs, the
//! loop asks here whether one of its operands isn't known ([`Interpreter::is_passed_on`]).

use lilac_ir::Leaf;

use crate::code::{Given, Op, Place, Rare, Slot};
use crate::memory::Memory;
use crate::{Answer, End};

use super::{Interpreter, Stop};

impl Interpreter<'_> {
    /// Goes on after a function of somebody else's that hangs on what isn't known, called from one
    /// of [`Host::own_files`]. What it gives isn't known, nor are the variables that it may change.
    pub(super) fn leave_unknown(&mut self, end: &End) -> bool {
        let hangs = match end {
            End::NotKnown(_) => true,
            // It may be so only since another one was left: a lock that is still held.
            End::Panicked(_) | End::Trapped => self.has_left,
            _ => false,
        };
        if !hangs || self.frame.function.is_own {
            return false;
        }
        let Some(caller) = self.callers.iter().rposition(|frame| frame.function.is_own) else {
            return false;
        };
        let (Op::Call { args, .. } | Op::CallAt { args, .. }) =
            self.callers[caller].function.code[self.callers[caller].at - 1]
        else {
            return false;
        };
        let left = self.callers.get(caller + 1).unwrap_or(&self.frame);
        let Some(number) = self
            .program
            .numbers
            .get(left.function.name.as_str())
            .copied()
        else {
            return false;
        };
        let func = &self.program.module.funcs[number as usize];

        let mut unknown = Vec::new();
        let own = &self.callers[caller];
        let places = &own.function.places[args as usize..];
        let address = |place: Place| match place {
            Place::Own(offset) => own.stack + u64::from(offset),
            Place::Given(slot) => self.registers[own.registers + slot as usize],
        };
        for ((_, ty), place) in func.ins.iter().zip(places) {
            if !ty.is_ref() {
                // One inside of a value could lead anywhere.
                if self.program.holds_reference(ty) {
                    return false;
                }
                continue;
            }
            let Ok(target) = self
                .memory
                .read(address(*place), self.program.pointer_size())
            else {
                return false;
            };
            match self.variable_at(target) {
                Some(variable) => unknown.push(variable),
                None => return false,
            }
        }
        for ((_, ty), place) in func.outs.iter().zip(&places[func.ins.len()..]) {
            let Ok((size, _)) = self.program.size_align(ty) else {
                return false;
            };
            unknown.push((address(*place), u64::from(size)));
        }

        self.go_back_to(caller + 1);
        for (start, size) in unknown {
            self.memory.set_unknown(start, size, true);
        }
        if self.unknown.is_empty() {
            self.unknown = vec![false; self.registers.len()];
        }
        if let Some(at) = self.panicked_at.take() {
            self.written.truncate(at);
        }
        true
    }

    /// Nobody knows what a foreign function gives, nor what it left in the variables that it can
    /// reach: those that it was handed the address of, and those whose address is in one of them.
    ///
    /// An address may also be handed over as a number, as Linux' system calls have it.
    pub(super) fn foreign(
        &mut self,
        name: &str,
        args: u32,
        ins: &[Given],
        outs: &[u32],
    ) -> Result<(), Stop> {
        let does = || End::NotKnown(format!("what `{name}` does with memory"));
        let pointer = self.program.pointer_size();
        let places = self.arguments(args, ins.len() + outs.len());
        let mut to_look_at = Vec::new();
        for (place, given) in places.iter().zip(ins) {
            if given.may_lead && self.memory.is_unknown(*place, u64::from(pointer)) {
                return Err(does().into());
            }
            if given.is_reference {
                let address = self.memory.read(*place, pointer)?;
                if address != 0 && !self.memory.is_there(address) {
                    return Err(does().into());
                }
            }
            to_look_at.push((*place, u64::from(given.size)));
        }
        let mut reached: Vec<(u64, u64)> = Vec::new();
        while let Some((start, size)) = to_look_at.pop() {
            for word in 0..size / u64::from(pointer) {
                let place = start + word * u64::from(pointer);
                // What isn't known inside of a variable is what came from outside: a number or a handle.
                if self.memory.is_unknown(place, u64::from(pointer)) {
                    continue;
                }
                let address = self.memory.read(place, pointer)?;
                if self.program.is_function(address) {
                    return Err(does().into());
                }
                if !self.memory.is_there(address) {
                    continue;
                }
                let variable = self.variable_at(address).ok_or_else(does)?;
                if !reached.contains(&variable) {
                    reached.push(variable);
                    to_look_at.push(variable);
                }
            }
        }
        for (start, size) in reached {
            self.memory.set_unknown(start, size, true);
        }
        for (place, size) in places[ins.len()..].iter().zip(outs) {
            self.memory.set_unknown(*place, u64::from(*size), true);
        }
        // Also when it gives nothing, so that the loop needn't ask again.
        self.memory.set_unknown(0, 0, true);
        Ok(())
    }

    /// The variable of a running function that `address` is in.
    pub(super) fn variable_at(&self, address: u64) -> Option<(u64, u64)> {
        let frames = std::iter::once(&self.frame).chain(self.callers.iter().rev());
        frames.into_iter().find_map(|frame| {
            let own = frame.function.own.iter();
            own.map(|(offset, size)| (frame.stack + u64::from(*offset), u64::from(*size)))
                .find(|(start, size)| (*start..start + size).contains(&address))
        })
    }

    /// Does what an instruction does to what isn't known, before it runs. Whether that was all of it,
    /// since one of its operands isn't known.
    #[inline]
    pub(super) fn is_passed_on(&mut self, op: &Op, pointer: u8) -> Result<bool, Stop> {
        let first = self.frame.registers;
        let is_unknown = |slot: Slot| self.unknown[first + slot as usize];
        let (dst, known) = match op {
            Op::Const { dst, .. } | Op::Address { dst, .. } => (*dst, true),
            Op::Add { dst, left, right }
            | Op::Less { dst, left, right }
            | Op::Pair {
                dst, left, right, ..
            }
            | Op::Element {
                dst,
                array: left,
                index: right,
                ..
            } => (*dst, !is_unknown(*left) && !is_unknown(*right)),
            Op::Unary { dst, src, .. }
            | Op::Convert { dst, src, .. }
            | Op::Move { dst, src, .. } => (*dst, !is_unknown(*src)),
            Op::Load {
                dst,
                place,
                offset,
                size,
            } => {
                let address = self.address(*place) + u64::from(*offset);
                (*dst, !self.memory.is_unknown(address, u64::from(*size)))
            }
            Op::Into { dst, place, .. } => {
                let address = self.address(*place);
                (*dst, !self.memory.is_unknown(address, u64::from(pointer)))
            }
            Op::LoadAt { dst, address, size } => {
                let size = u64::from(*size);
                let is_there = !is_unknown(*address);
                let at = self.get(*address);
                (*dst, is_there && !self.memory.is_unknown(at, size))
            }
            Op::LoadWide { dst, address, size } => {
                let size = u64::from(*size);
                let is_there = !is_unknown(*address);
                let at = self.get(*address);
                (*dst, is_there && !self.memory.is_unknown(at, size))
            }
            Op::Store {
                src,
                place,
                offset,
                size,
            } => {
                let address = self.address(*place) + u64::from(*offset);
                let known = !is_unknown(*src);
                self.memory.set_unknown(address, u64::from(*size), !known);
                return Ok(!known);
            }
            Op::StoreAt { src, address, size } => {
                let known = !is_unknown(*src);
                return self.store_unknown(*address, u64::from(*size), known);
            }
            Op::StoreWide { src, address, size } => {
                let known = !is_unknown(*src);
                return self.store_unknown(*address, u64::from(*size), known);
            }
            Op::Zero { place, size } => {
                let address = self.address(*place);
                self.memory.set_unknown(address, u64::from(*size), false);
                return Ok(false);
            }
            Op::Copy { to, from, size } => {
                if is_unknown(*to) {
                    return Err(not_known("where something is put"));
                }
                if is_unknown(*from) {
                    let to = self.get(*to);
                    self.memory.set_unknown(to, u64::from(*size), true);
                    return Ok(true);
                }
                return Ok(false);
            }
            Op::Branch { test, .. } => {
                if is_unknown(*test) {
                    return Err(not_known("which way it goes on"));
                }
                return Ok(false);
            }
            Op::CallAt { address, .. } => {
                if is_unknown(*address) {
                    return Err(not_known("which function is called"));
                }
                return Ok(false);
            }
            Op::Rare(rare) => return self.is_rare_passed_on(rare, pointer),
            Op::Call { .. } | Op::Jump { .. } | Op::Return | Op::Unreachable => return Ok(false),
        };
        self.unknown[first + dst as usize] = !known;
        Ok(!known)
    }

    pub(super) fn store_unknown(
        &mut self,
        address: Slot,
        size: u64,
        known: bool,
    ) -> Result<bool, Stop> {
        if self.unknown[self.frame.registers + address as usize] {
            return Err(not_known("where something is put"));
        }
        self.memory.set_unknown(self.get(address), size, !known);
        Ok(!known)
    }

    pub(super) fn is_rare_passed_on(&mut self, rare: &Rare, pointer: u8) -> Result<bool, Stop> {
        let first = self.frame.registers;
        let is_unknown = |slot: Slot| self.unknown[first + slot as usize];
        let (dst, known) = match rare {
            Rare::MultiplyAdd { dst, args, .. } => (*dst, !args.iter().any(|arg| is_unknown(*arg))),
            Rare::Vector { dst, args, .. } => (*dst, !args.iter().any(|arg| is_unknown(arg.0))),
            Rare::EqualWide { dst, left, right } => {
                (*dst, !is_unknown(*left) && !is_unknown(*right))
            }
            Rare::ConvertWide { dst, src, .. } => (*dst, !is_unknown(*src)),
            Rare::Atomic {
                bits,
                dst,
                address,
                value,
                ..
            }
            | Rare::CompareSwap {
                bits,
                dst,
                address,
                expected: value,
                ..
            } => {
                if is_unknown(*address) {
                    return Err(not_known("where something is put"));
                }
                let mut known = !is_unknown(*value);
                if let Rare::CompareSwap { desired, .. } = rare {
                    known = known && !is_unknown(*desired);
                }
                let (at, size) = (self.get(*address), u64::from(bits / 8));
                known = known && !self.memory.is_unknown(at, size);
                self.memory.set_unknown(at, size, !known);
                (*dst, known)
            }
            Rare::Format { holes, .. } => {
                if holes.iter().any(|hole| is_unknown(*hole)) {
                    return Err(not_known("what is in a text"));
                }
                return Ok(false);
            }
            Rare::Leaf { leaf, args } => return self.is_leaf_passed_on(*leaf, *args, pointer),
            Rare::Answer {
                answer, args, ins, ..
            } => {
                let places = self.arguments(*args, ins.len());
                let text = match answer {
                    Answer::Write => 1,
                    Answer::Text => 2,
                    _ => usize::MAX,
                };
                if let (Some(from), Some(count)) =
                    (places.get(text), places.get(text.saturating_add(1)))
                {
                    let from = self.memory.read(*from, pointer)?;
                    let count = self.memory.read(*count, pointer)?;
                    if self.memory.is_unknown(from, count) {
                        return Err(not_known("what is written"));
                    }
                }
                let some =
                    |(place, size): (&u64, &u32)| self.memory.is_unknown(*place, u64::from(*size));
                if places.iter().zip(ins).any(some) {
                    return Err(not_known("what a call is given"));
                }
                return Ok(false);
            }
            Rare::Foreign { .. } => return Ok(false),
        };
        self.unknown[first + dst as usize] = !known;
        Ok(!known)
    }

    pub(super) fn is_leaf_passed_on(
        &mut self,
        leaf: Leaf,
        args: u32,
        pointer: u8,
    ) -> Result<bool, Stop> {
        let sig = leaf.sig();
        let places = self.arguments(args, sig.ins.len() + sig.outs.len());
        let word = u64::from(pointer);
        let some = |memory: &Memory| {
            (sig.ins.iter().zip(places))
                .any(|(ty, place)| memory.is_unknown(place, if ty.is_ref() { word } else { 1 }))
        };
        match leaf {
            Leaf::PtrAdd => {
                let is_unknown = some(&self.memory);
                self.memory.set_unknown(places[2], word, is_unknown);
                Ok(is_unknown)
            }
            Leaf::Memcmp => {
                if some(&self.memory) {
                    self.memory.set_unknown(places[3], 4, true);
                    return Ok(true);
                }
                let [left, right, count] =
                    [0, 1, 2].map(|index: usize| self.memory.read(places[index], pointer));
                let count = count?;
                let is_unknown =
                    self.memory.is_unknown(left?, count) || self.memory.is_unknown(right?, count);
                self.memory.set_unknown(places[3], 4, is_unknown);
                Ok(is_unknown)
            }
            Leaf::Memset | Leaf::Memcpy | Leaf::Memmove => {
                if some(&self.memory) {
                    return Err(not_known("where something is put"));
                }
                if leaf == Leaf::Memset {
                    let to = self.memory.read(places[0], pointer)?;
                    let count = self.memory.read(places[2], pointer)?;
                    self.memory.set_unknown(to, count, false);
                }
                Ok(false)
            }
            _ => {
                for (ty, place) in sig.outs.iter().zip(&places[sig.ins.len()..]) {
                    let size = if ty.is_ref() { word } else { 8 };
                    self.memory.set_unknown(*place, size, false);
                }
                Ok(false)
            }
        }
    }
}

pub(super) fn not_known(what: &str) -> Stop {
    Stop::End(End::NotKnown(what.to_owned()))
}
