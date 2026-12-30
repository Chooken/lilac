//! Turns a function of LIR into [`Function`], the first time it is called.

use lilac_ir::{
    AddressTarget, ArithOp, ConvertOp, LirCallee, LirConst, LirFunc, LirInst, LirLayout, LirModule,
    LirOperand, LirTerm, LirTy, PlaceName, Reg, VectorOp,
};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::Span;

use crate::code::{Function, Given, Op, Place, Rare, Shape, Slot};
use crate::memory::Memory;
use crate::{Host, FUNCTIONS};

/// Why a function can't be turned into code: what is missing here, or no room for its data.
pub type Missing = String;

/// What all functions share: where things are, found once.
pub struct Program<'a> {
    pub module: &'a LirModule,
    pub host: &'a Host,
    /// Each function's number, by its name.
    pub numbers: HashMap<&'a str, u32>,
    /// The export behind each C symbol.
    exports: HashMap<&'a str, u32>,
    data: HashMap<&'a str, Item>,
    addresses: HashMap<&'a str, u64>,
    trace_head: Option<u64>,
    panic_depth: Option<u64>,
}

/// Something with an address, by its number in the module.
#[derive(Clone, Copy)]
enum Item {
    Data(usize),
    Format(usize),
    Global(usize),
}

impl<'a> Program<'a> {
    pub fn new(module: &'a LirModule, host: &'a Host) -> Self {
        let number = |index: usize| u32::try_from(index).unwrap_or(u32::MAX);
        let mut data = HashMap::default();
        for (index, item) in module.data.iter().enumerate() {
            data.insert(item.name.as_str(), Item::Data(index));
        }
        for (index, item) in module.formats.iter().enumerate() {
            data.insert(item.name.as_str(), Item::Format(index));
        }
        for (index, item) in module.globals.iter().enumerate() {
            data.insert(item.name.as_str(), Item::Global(index));
        }
        let funcs = || module.funcs.iter().enumerate();
        Self {
            module,
            host,
            numbers: funcs()
                .map(|(index, func)| (func.name.as_str(), number(index)))
                .collect(),
            exports: funcs()
                .filter_map(|(index, func)| {
                    let export = func.export.as_ref()?;
                    Some((export.symbol.as_str(), number(index)))
                })
                .collect(),
            data,
            addresses: HashMap::default(),
            trace_head: None,
            panic_depth: None,
        }
    }

    /// Whether the function `symbol`, or the generic one that it is an instance of, may go wrong.
    pub fn is_guarded(&self, symbol: &str) -> bool {
        let name = symbol.split_once('[').map_or(symbol, |(name, _)| name);
        self.host.guarded.contains(symbol) || self.host.guarded.contains(name)
    }

    pub fn pointer_size(&self) -> u8 {
        if self.module.target.arch.is_64_bit() {
            8
        } else {
            4
        }
    }

    pub fn size_align(&self, ty: &LirTy) -> Result<(u32, u64), Missing> {
        let found = lilac_ir::size_align(&self.module.layouts, ty, &self.module.target)
            .ok_or_else(|| format!("`{ty}` has no size"))?;
        let size = u32::try_from(found.size).map_err(|_| format!("a `{ty}` is too large"))?;
        Ok((size, found.align))
    }

    /// Whether a value of `ty` has a reference in it to something that can change. Memory that it
    /// owns is no such thing, whose address has no type, nor is a table of functions.
    pub fn holds_reference(&self, ty: &LirTy) -> bool {
        match ty {
            LirTy::Ref(target) => {
                match target.name().and_then(|name| self.module.layouts.get(name)) {
                    Some(table) => table.fields.iter().any(|field| !field.ty.is_ref()),
                    None => target.name() != Some("unknown"),
                }
            }
            LirTy::Array(element, _) => self.holds_reference(element),
            LirTy::Bit(_) | LirTy::FBit(_) | LirTy::BitNative | LirTy::Vector(..) => false,
            LirTy::Named(name) => match self.module.layouts.get(name) {
                Some(layout) => layout
                    .fields
                    .iter()
                    .any(|field| self.holds_reference(&field.ty)),
                None => true,
            },
        }
    }

    /// Whether `address` is that of a function.
    pub fn is_function(&self, address: u64) -> bool {
        let end = FUNCTIONS + self.module.funcs.len() as u64 * 16;
        (FUNCTIONS..end).contains(&address)
    }

    /// The number that stands for the address of `name`.
    fn function_address(&self, name: &str) -> Result<u64, Missing> {
        let number = self.numbers.get(name).or_else(|| self.exports.get(name));
        number
            .map(|number| FUNCTIONS + u64::from(*number) * 16)
            .ok_or_else(|| format!("there is no function `{name}`"))
    }

    /// The thread's own two slots, which the backends have.
    pub fn thread_slot(&mut self, is_trace: bool, memory: &mut Memory) -> Option<u64> {
        let slot = if is_trace {
            &mut self.trace_head
        } else {
            &mut self.panic_depth
        };
        if slot.is_none() {
            *slot = memory.take(8, 8);
        }
        *slot
    }

    /// Where the data, the template or the global `name` is, which is put there the first time.
    fn address(&mut self, name: &str, memory: &mut Memory) -> Result<u64, Missing> {
        if let Some(address) = self.addresses.get(name) {
            return Ok(*address);
        }
        let (name, item) = match self.data.get_key_value(name) {
            Some((name, item)) => (*name, *item),
            None => return Err(format!("there is no data `{name}`")),
        };
        let module = self.module;
        let full = || "there is no memory left".to_owned();
        match item {
            Item::Data(index) => {
                let bytes = &module.data[index].bytes;
                // With the zero that C wants after a text.
                let address = memory.take(bytes.len() as u64 + 1, 1).ok_or_else(full)?;
                self.addresses.insert(name, address);
                put(memory, address, bytes)?;
                Ok(address)
            }
            Item::Global(index) => {
                let global = &module.globals[index];
                let (size, align) = self.size_align(&global.ty)?;
                let address = memory.take(u64::from(size), align).ok_or_else(full)?;
                self.addresses.insert(name, address);
                for (offset, bytes) in &global.init {
                    put(memory, address + offset, bytes)?;
                }
                for slot in &global.addresses {
                    let target = match &slot.target {
                        AddressTarget::Func(func) => self.function_address(func.as_str())?,
                        AddressTarget::Global(other) | AddressTarget::Data(other) => {
                            self.address(other.as_str(), memory)?
                        }
                    };
                    self.put_pointer(memory, address + slot.offset, target)?;
                }
                Ok(address)
            }
            Item::Format(index) => self.put_template(index, name, memory),
        }
    }

    fn put_template(
        &mut self,
        index: usize,
        name: &'a str,
        memory: &mut Memory,
    ) -> Result<u64, Missing> {
        let format = &self.module.formats[index];
        let target = &self.module.target;
        let none = || "a template has no layout".to_owned();
        let layout =
            lilac_ir::format_template_layout(format.formats.len(), target).ok_or_else(none)?;
        let part = lilac_ir::builtin_layout(&LirTy::format_part(), target).ok_or_else(none)?;
        let text = lilac_ir::builtin_layout(&LirTy::byte_buffer(), target).ok_or_else(none)?;
        let full = || "there is no memory left".to_owned();
        let address = memory.take(layout.size, layout.align).ok_or_else(full)?;
        self.addresses.insert(name, address);
        self.put_pointer(memory, address, format.formats.len() as u64)?;
        for (index, piece) in format.pieces.iter().enumerate() {
            let at = address + layout.fields[1].offset + index as u64 * part.size;
            let bytes = memory.take(piece.len() as u64, 1).ok_or_else(full)?;
            put(memory, bytes, piece)?;
            let text_at = at + part.fields[0].offset;
            self.put_pointer(memory, text_at + text.fields[0].offset, piece.len() as u64)?;
            self.put_pointer(memory, text_at + text.fields[1].offset, bytes)?;
            if let Some(formatter) = format.formats.get(index) {
                let formatter = self.function_address(formatter.as_str())?;
                self.put_pointer(memory, at + part.fields[1].offset, formatter)?;
            }
        }
        Ok(address)
    }

    fn put_pointer(&self, memory: &mut Memory, at: u64, value: u64) -> Result<(), Missing> {
        memory
            .write(at, self.pointer_size(), value)
            .map_err(|_| "data past its end".to_owned())
    }

    /// Function number `number`, ready to run.
    pub fn function(&mut self, number: u32, memory: &mut Memory) -> Result<Function, Missing> {
        let (module, host) = (self.module, self.host);
        let func = &module.funcs[number as usize];
        let mut translator = Translator {
            program: self,
            memory,
            func,
            places: HashMap::default(),
            own: Vec::new(),
            regs: HashMap::default(),
            next_slot: 0,
            most_slots: 0,
            stack: 0,
            code: Vec::new(),
            spans: Vec::new(),
            args: Vec::new(),
            written_first: lilac_ir::written_first(func),
            blocks: (0..)
                .zip(&func.blocks)
                .map(|(index, block)| (block.label.as_str(), index))
                .collect(),
            span: Span::dummy(),
        };
        translator.run()?;
        let is_guarded = translator.program.is_guarded(func.name.as_str());
        let place = translator.spans.iter().find(|span| !span.is_dummy());
        let is_own = place.is_some_and(|span| host.own_files.contains(&span.file));
        Ok(Function {
            name: func.name.as_str().to_owned(),
            code: translator.code,
            spans: translator.spans,
            places: translator.args,
            slots: translator.most_slots,
            stack: translator.stack.next_multiple_of(16),
            own: translator.own,
            arity: u32::try_from(func.ins.len() + func.outs.len()).unwrap_or(u32::MAX),
            is_guarded,
            is_own,
        })
    }
}

fn put(memory: &mut Memory, address: u64, bytes: &[u8]) -> Result<(), Missing> {
    memory
        .slice_mut(address, bytes.len() as u64)
        .map_err(|_| "data past its end".to_owned())?
        .copy_from_slice(bytes);
    Ok(())
}

struct Translator<'p, 'a> {
    program: &'p mut Program<'a>,
    memory: &'p mut Memory,
    func: &'a LirFunc,
    places: HashMap<&'a PlaceName, (Place, LirTy)>,
    own: Vec<(u32, u32)>,
    /// The registers of this block.
    regs: HashMap<&'a Reg, (Slot, Shape)>,
    next_slot: Slot,
    most_slots: Slot,
    stack: u32,
    code: Vec<Op>,
    spans: Vec<Span>,
    args: Vec<Place>,
    /// The places that needn't be zeroed.
    written_first: HashSet<&'a PlaceName>,
    /// Each block's number.
    blocks: HashMap<&'a str, u32>,
    span: Span,
}

/// Where a value is that an aggregate is copied from or to, and through what.
type Spot = (Place, u32, bool);

impl<'a> Translator<'_, 'a> {
    fn run(&mut self) -> Result<(), Missing> {
        let func = self.func;
        for (name, ty) in func.ins.iter().chain(&func.outs) {
            let slot = self.words(1);
            self.places.insert(name, (Place::Given(slot), ty.clone()));
        }
        let first = self.next_slot;
        let mut starts: HashMap<&str, u32> = HashMap::default();
        for block in &func.blocks {
            self.regs.clear();
            self.next_slot = first;
            starts.insert(block.label.as_str(), self.at());
            for inst in &block.insts {
                self.span = inst.span();
                self.inst(inst)?;
            }
            self.span = block.term.span();
            self.term(&block.term)?;
        }
        // The jumps name blocks by their number in the function until all are known.
        let start = |index: &mut u32| {
            *index = starts[func.blocks[*index as usize].label.as_str()];
        };
        for op in &mut self.code {
            match op {
                Op::Jump { to } => start(to),
                Op::Branch { to, otherwise, .. } => {
                    start(to);
                    start(otherwise);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn at(&self) -> u32 {
        u32::try_from(self.code.len()).unwrap_or(u32::MAX)
    }

    fn push(&mut self, op: Op) {
        self.code.push(op);
        self.spans.push(self.span);
    }

    fn rare(&mut self, rare: Rare) {
        self.push(Op::Rare(Box::new(rare)));
    }

    fn words(&mut self, count: u32) -> Slot {
        let slot = self.next_slot;
        self.next_slot += count;
        self.most_slots = self.most_slots.max(self.next_slot);
        slot
    }

    /// A type that a register holds.
    fn shape(&self, ty: &LirTy) -> Result<Shape, Missing> {
        let one = |bits: u16, is_float| Shape {
            bits: u8::try_from(bits).unwrap_or(u8::MAX),
            is_float,
            lanes: 1,
        };
        Ok(match ty {
            LirTy::Bit(bits) => one(*bits, false),
            LirTy::FBit(bits) => one(*bits, true),
            LirTy::BitNative | LirTy::Ref(_) => {
                one(u16::from(self.program.pointer_size()) * 8, false)
            }
            LirTy::Vector(lane, count) => Shape {
                lanes: u8::try_from(*count).unwrap_or(u8::MAX),
                ..self.shape(lane)?
            },
            _ => return Err(format!("a register can't hold a `{ty}`")),
        })
    }

    fn define(&mut self, reg: &'a Reg, ty: &LirTy) -> Result<(Slot, Shape), Missing> {
        let shape = self.shape(ty)?;
        let slot = self.words(shape.words());
        self.regs.insert(reg, (slot, shape));
        Ok((slot, shape))
    }

    fn reg(&self, reg: &Reg) -> Result<(Slot, Shape), Missing> {
        let found = self.regs.get(reg).copied();
        found.ok_or_else(|| format!("register `{reg}` isn't set"))
    }

    fn place(&self, name: &PlaceName) -> Result<(Place, LirTy), Missing> {
        let found = self.places.get(name).cloned();
        found.ok_or_else(|| format!("there is no place `{name}`"))
    }

    /// `size` bytes of the function's part of the stack.
    fn room(&mut self, size: u32, align: u64) -> Result<u32, Missing> {
        let align = u32::try_from(align.max(1)).unwrap_or(1);
        let full = || "its places are too large".to_owned();
        let offset = self
            .stack
            .checked_next_multiple_of(align)
            .ok_or_else(full)?;
        self.stack = offset.checked_add(size.max(1)).ok_or_else(full)?;
        self.own.push((offset, size));
        Ok(offset)
    }

    /// The address of a spot in a register of its own.
    fn address_of(&mut self, (place, offset, is_through): Spot) -> Slot {
        let dst = self.words(1);
        self.push(if is_through {
            Op::Into { dst, place, offset }
        } else {
            Op::Address { dst, place, offset }
        });
        dst
    }

    /// Reads the number at a spot.
    fn load(&mut self, dst: Slot, shape: Shape, spot: Spot) {
        let size = shape.size();
        match (u8::try_from(size), spot) {
            (Ok(size), (place, offset, false)) if size <= 8 => self.push(Op::Load {
                dst,
                place,
                offset,
                size,
            }),
            _ => {
                let address = self.address_of(spot);
                self.load_at(dst, address, shape);
            }
        }
    }

    fn load_at(&mut self, dst: Slot, address: Slot, shape: Shape) {
        let size = shape.size();
        self.push(match u8::try_from(size) {
            Ok(size) if size <= 8 => Op::LoadAt { dst, address, size },
            _ => Op::LoadWide { dst, address, size },
        });
    }

    fn store_at(&mut self, src: Slot, address: Slot, shape: Shape) {
        let size = shape.size();
        self.push(match u8::try_from(size) {
            Ok(size) if size <= 8 => Op::StoreAt { src, address, size },
            _ => Op::StoreWide { src, address, size },
        });
    }

    /// Writes an operand to a spot.
    fn write(&mut self, operand: &LirOperand, to: Spot) -> Result<(), Missing> {
        let (src, shape) = match operand {
            LirOperand::Reg(reg) => self.reg(reg)?,
            LirOperand::Place(name) => {
                let (place, ty) = self.place(name)?;
                if !ty.is_scalar() {
                    let (size, _) = self.program.size_align(&ty)?;
                    return self.copy((place, 0, false), to, size);
                }
                let shape = self.shape(&ty)?;
                let slot = self.words(shape.words());
                self.load(slot, shape, (place, 0, false));
                (slot, shape)
            }
        };
        match (u8::try_from(shape.size()), to) {
            (Ok(size), (place, offset, false)) if size <= 8 => self.push(Op::Store {
                src,
                place,
                offset,
                size,
            }),
            _ => {
                let address = self.address_of(to);
                self.store_at(src, address, shape);
            }
        }
        Ok(())
    }

    #[allow(clippy::unnecessary_wraps)]
    fn copy(&mut self, from: Spot, to: Spot, size: u32) -> Result<(), Missing> {
        if size > 0 {
            let from = self.address_of(from);
            let to = self.address_of(to);
            self.push(Op::Copy { to, from, size });
        }
        Ok(())
    }

    /// Field `index` of the object in a place, or of what a reference there points at.
    fn field(&self, object: &PlaceName, index: u32) -> Result<Spot, Missing> {
        let (place, ty) = self.place(object)?;
        let owner = ty.strip_ref();
        let field =
            |layout: &LirLayout| layout.fields.get(index as usize).map(|field| field.offset);
        let module = self.program.module;
        let offset = match owner.name().and_then(|name| module.layouts.get(name)) {
            Some(layout) => field(layout),
            None => {
                lilac_ir::builtin_layout(owner, &module.target).and_then(|layout| field(&layout))
            }
        };
        let offset = offset
            .and_then(|offset| u32::try_from(offset).ok())
            .ok_or_else(|| format!("`{owner}` has no field {index}"))?;
        Ok((place, offset, ty.is_ref()))
    }

    fn arguments(&mut self, ins: &[PlaceName], outs: &[PlaceName]) -> Result<u32, Missing> {
        let first = u32::try_from(self.args.len()).unwrap_or(u32::MAX);
        for name in ins.iter().chain(outs) {
            let place = self.place(name)?.0;
            self.args.push(place);
        }
        Ok(first)
    }

    #[allow(clippy::too_many_lines)]
    fn inst(&mut self, inst: &'a LirInst) -> Result<(), Missing> {
        match inst {
            LirInst::CopyReg { src, dst, ty, .. } => {
                let (to, shape) = self.define(dst, ty)?;
                match src {
                    LirOperand::Reg(src) => {
                        let (src, _) = self.reg(src)?;
                        let words = shape.words();
                        self.push(Op::Move {
                            dst: to,
                            src,
                            words,
                        });
                    }
                    LirOperand::Place(name) => {
                        let place = self.place(name)?.0;
                        self.load(to, shape, (place, 0, false));
                    }
                }
            }
            LirInst::CopyPlace { src, dst, .. } => {
                let place = self.place(dst)?.0;
                self.write(src, (place, 0, false))?;
            }
            LirInst::Const { dst, value, ty, .. } => {
                let (slot, _) = self.define(dst, ty)?;
                match value {
                    LirConst::Int(value) => self.push(Op::Const {
                        dst: slot,
                        value: *value,
                    }),
                    LirConst::Float(bits) => {
                        let bits = bits.to_bits();
                        let word = |shift: u32| {
                            u64::try_from(bits >> shift & u128::from(u64::MAX)).unwrap_or(0)
                        };
                        self.push(Op::Const {
                            dst: slot,
                            value: word(0),
                        });
                        if *ty == LirTy::FBit(128) {
                            self.push(Op::Const {
                                dst: slot + 1,
                                value: word(64),
                            });
                        }
                    }
                    LirConst::Data(name) => {
                        let value = self.program.address(name.as_str(), self.memory)?;
                        self.push(Op::Const { dst: slot, value });
                    }
                }
            }
            LirInst::CopyDeref { src, dst, .. } => {
                let from = self.place(src)?.0;
                let (to, ty) = self.place(dst)?;
                let (size, _) = self.program.size_align(&ty)?;
                self.copy((from, 0, true), (to, 0, false), size)?;
            }
            LirInst::Load { src, dst, ty, .. } => {
                let place = self.place(src)?.0;
                let (dst, shape) = self.define(dst, ty)?;
                self.load(dst, shape, (place, 0, true));
            }
            LirInst::Addr { place, dst, ty, .. } => {
                let place = self.place(place)?.0;
                let (dst, _) = self.define(dst, ty)?;
                self.push(Op::Address {
                    dst,
                    place,
                    offset: 0,
                });
            }
            LirInst::AddrFunc { func, dst, ty, .. } => {
                let value = self.program.function_address(func.as_str())?;
                let (dst, _) = self.define(dst, ty)?;
                self.push(Op::Const { dst, value });
            }
            LirInst::AddrGlobal {
                global, dst, ty, ..
            } => {
                let value = self.program.address(global.as_str(), self.memory)?;
                let (dst, _) = self.define(dst, ty)?;
                self.push(Op::Const { dst, value });
            }
            LirInst::Field {
                obj, idx, dst, ty, ..
            } => {
                let from = self.field(obj, *idx)?;
                let (dst, shape) = self.define(dst, ty)?;
                self.load(dst, shape, from);
            }
            LirInst::FieldAddr {
                obj, idx, dst, ty, ..
            } => {
                let (place, offset, is_through) = self.field(obj, *idx)?;
                let (dst, _) = self.define(dst, ty)?;
                self.push(if is_through {
                    Op::Into { dst, place, offset }
                } else {
                    Op::Address { dst, place, offset }
                });
            }
            LirInst::StoreField {
                value, obj, idx, ..
            } => {
                let spot = self.field(obj, *idx)?;
                self.write(value, spot)?;
            }
            LirInst::Store { src, dst, .. } => {
                let place = self.place(dst)?.0;
                self.write(src, (place, 0, true))?;
            }
            LirInst::ElemAddr {
                array,
                index,
                dst,
                ty,
                ..
            } => {
                let (size, _) = self.program.size_align(ty.strip_ref())?;
                let (array, index) = (self.reg(array)?.0, self.reg(index)?.0);
                let (dst, _) = self.define(dst, ty)?;
                self.push(Op::Element {
                    dst,
                    array,
                    index,
                    size,
                });
            }
            LirInst::Alloca { ty, place, .. } => {
                let (size, align) = self.program.size_align(ty)?;
                let own = Place::Own(self.room(size, align)?);
                self.places.insert(place, (own, ty.clone()));
                if !self.written_first.contains(place) {
                    self.push(Op::Zero { place: own, size });
                }
            }
            LirInst::Zero { place, .. } => {
                let (place, ty) = self.place(place)?;
                let (size, _) = self.program.size_align(&ty)?;
                self.push(Op::Zero { place, size });
            }
            LirInst::Drop { .. } | LirInst::Fence { .. } => {}
            LirInst::Arith {
                op,
                lhs,
                rhs,
                dst,
                ty,
                ..
            } => self.pair(op, lhs, rhs, dst, ty)?,
            LirInst::Unary {
                op, src, dst, ty, ..
            } => {
                let (src, shape) = self.reg(src)?;
                let (dst, _) = self.define(dst, ty)?;
                self.push(Op::Unary {
                    op: *op,
                    bits: shape.bits,
                    dst,
                    src,
                });
            }
            LirInst::MulAdd {
                a, b, c, dst, ty, ..
            } => {
                let args = [self.reg(a)?.0, self.reg(b)?.0, self.reg(c)?.0];
                let (dst, shape) = self.define(dst, ty)?;
                self.rare(Rare::MultiplyAdd {
                    bits: shape.bits,
                    dst,
                    args,
                });
            }
            LirInst::Convert {
                op, src, dst, ty, ..
            } => self.convert(op, src, dst, ty)?,
            LirInst::Vector {
                op, args, dst, ty, ..
            } => self.vector(op, args, dst.as_ref(), ty)?,
            LirInst::AtomicLoad { ptr, dst, ty, .. } => {
                let address = self.reg(ptr)?.0;
                let (dst, shape) = self.define(dst, ty)?;
                self.load_at(dst, address, shape);
            }
            LirInst::AtomicStore { value, ptr, .. } => {
                let ((src, shape), (address, _)) = (self.reg(value)?, self.reg(ptr)?);
                self.store_at(src, address, shape);
            }
            LirInst::AtomicRmw {
                op,
                ptr,
                value,
                dst,
                ty,
                ..
            } => {
                let (address, value) = (self.reg(ptr)?.0, self.reg(value)?.0);
                let (dst, shape) = self.define(dst, ty)?;
                self.rare(Rare::Atomic {
                    op: *op,
                    bits: shape.bits,
                    dst,
                    address,
                    value,
                });
            }
            LirInst::CmpXchg {
                ptr,
                expected,
                desired,
                dst,
                ty,
                ..
            } => {
                let (address, expected) = (self.reg(ptr)?.0, self.reg(expected)?.0);
                let desired = self.reg(desired)?.0;
                let (dst, shape) = self.define(dst, ty)?;
                self.rare(Rare::CompareSwap {
                    bits: shape.bits,
                    dst,
                    address,
                    expected,
                    desired,
                });
            }
            LirInst::Format {
                template,
                holes,
                dst,
                ..
            } => {
                let template = self.program.address(template.as_str(), self.memory)?;
                let view = self.place(dst)?.0;
                let holes = holes
                    .iter()
                    .map(|hole| Ok(self.reg(hole)?.0))
                    .collect::<Result<Vec<_>, Missing>>()?;
                let pointer = u32::from(self.program.pointer_size());
                let count = u32::try_from(holes.len()).unwrap_or(u32::MAX);
                let array = Place::Own(self.room(pointer * count, u64::from(pointer))?);
                self.rare(Rare::Format {
                    template,
                    holes,
                    array,
                    view,
                });
            }
            LirInst::Call {
                func, ins, outs, ..
            } => self.call(func, ins, outs)?,
            LirInst::CompileError { msg, .. } => return Err(msg.clone()),
        }
        Ok(())
    }

    fn pair(
        &mut self,
        op: &ArithOp,
        left: &Reg,
        right: &Reg,
        dst: &'a Reg,
        ty: &LirTy,
    ) -> Result<(), Missing> {
        let ((left, shape), (right, _)) = (self.reg(left)?, self.reg(right)?);
        let (dst, _) = self.define(dst, ty)?;
        if shape.words() > 1 {
            if *op != ArithOp::Eq {
                return Err("arithmetic on 128 bits".to_owned());
            }
            self.rare(Rare::EqualWide { dst, left, right });
            return Ok(());
        }
        self.push(match (op, shape.bits) {
            (ArithOp::IAdd, 64) => Op::Add { dst, left, right },
            (ArithOp::ILt, 64) => Op::Less { dst, left, right },
            _ => Op::Pair {
                op: op.clone(),
                bits: shape.bits,
                dst,
                left,
                right,
            },
        });
        Ok(())
    }

    fn convert(
        &mut self,
        op: &ConvertOp,
        src: &Reg,
        dst: &'a Reg,
        ty: &LirTy,
    ) -> Result<(), Missing> {
        let (src, from) = self.reg(src)?;
        let (dst, to) = self.define(dst, ty)?;
        if from.bits == 128 || to.bits == 128 {
            if *op != ConvertOp::FloatConvert {
                return Err("a conversion of 128 bits".to_owned());
            }
            self.rare(Rare::ConvertWide {
                from: from.bits,
                to: to.bits,
                dst,
                src,
            });
        } else if *op == ConvertOp::Bitcast {
            let words = to.words();
            self.push(Op::Move { dst, src, words });
        } else {
            self.push(Op::Convert {
                op: op.clone(),
                from: from.bits,
                to: to.bits,
                dst,
                src,
            });
        }
        Ok(())
    }

    fn vector(
        &mut self,
        op: &VectorOp,
        args: &[Reg],
        dst: Option<&'a Reg>,
        ty: &LirTy,
    ) -> Result<(), Missing> {
        let args = args
            .iter()
            .map(|arg| self.reg(arg))
            .collect::<Result<Vec<_>, Missing>>()?;
        let shape = self.shape(ty)?;
        match (op, dst) {
            (VectorOp::Store, _) => {
                let ((address, _), (src, shape)) = (args[0], args[1]);
                self.store_at(src, address, shape);
            }
            (_, None) => return Err("a vector operation that gives nothing".to_owned()),
            (VectorOp::Load, Some(dst)) => {
                let (dst, shape) = self.define(dst, ty)?;
                self.load_at(dst, args[0].0, shape);
            }
            (_, Some(dst)) => {
                let (dst, _) = self.define(dst, ty)?;
                self.rare(Rare::Vector {
                    op: op.clone(),
                    dst,
                    args,
                    shape,
                });
            }
        }
        Ok(())
    }

    fn call(
        &mut self,
        callee: &LirCallee,
        ins: &[PlaceName],
        outs: &[PlaceName],
    ) -> Result<(), Missing> {
        let args = self.arguments(ins, outs)?;
        match callee {
            LirCallee::Builtin(leaf) => self.rare(Rare::Leaf { leaf: *leaf, args }),
            LirCallee::Reg(reg) | LirCallee::CReg(reg) => {
                let address = self.reg(reg)?.0;
                let count = u32::try_from(ins.len() + outs.len()).unwrap_or(u32::MAX);
                self.push(Op::CallAt {
                    address,
                    args,
                    count,
                });
            }
            LirCallee::Func(name) => {
                let name = self
                    .program
                    .host
                    .instead
                    .get(name.as_str())
                    .map_or(name.as_str(), String::as_str);
                let sizes = |places: &[PlaceName]| {
                    places
                        .iter()
                        .map(|name| Ok(self.program.size_align(&self.place(name)?.1)?.0))
                        .collect::<Result<Vec<_>, Missing>>()
                };
                if let Some(answer) = self.program.host.answers.get(name) {
                    let outs = sizes(outs)?;
                    let ins = sizes(ins)?;
                    self.rare(Rare::Answer {
                        answer: *answer,
                        args,
                        ins,
                        outs,
                    });
                    return Ok(());
                }
                let number = self.program.numbers.get(name).copied();
                let func =
                    number.map(|number| (number, &self.program.module.funcs[number as usize]));
                let func = match func {
                    // What another part of the program exports.
                    Some((_, func)) if func.is_extern => self.program.exports.get(name).copied(),
                    Some((number, _)) => Some(number),
                    None => return Err(format!("there is no function `{name}`")),
                };
                if let Some(function) = func {
                    self.push(Op::Call { function, args });
                } else {
                    let outs = sizes(outs)?;
                    let mut assembly = self.program.module.assembly.iter();
                    let is_assembly = assembly.any(|assembly| assembly.symbol == name);
                    let ins = ins
                        .iter()
                        .map(|name| {
                            let ty = self.place(name)?.1;
                            let size = self.program.size_align(&ty)?.0;
                            let is_word = size == u32::from(self.program.pointer_size());
                            Ok(Given {
                                size,
                                is_reference: ty.is_ref(),
                                may_lead: ty.is_ref() || is_assembly && is_word,
                            })
                        })
                        .collect::<Result<Vec<_>, Missing>>()?;
                    self.rare(Rare::Foreign {
                        name: name.to_owned(),
                        args,
                        ins,
                        outs,
                    });
                }
            }
        }
        Ok(())
    }

    fn block(&self, label: &str) -> Result<u32, Missing> {
        let found = self.blocks.get(label).copied();
        found.ok_or_else(|| format!("there is no block `{label}`"))
    }

    fn term(&mut self, term: &LirTerm) -> Result<(), Missing> {
        let op = match term {
            LirTerm::Return { .. } => Op::Return,
            LirTerm::Unreachable { .. } => Op::Unreachable,
            LirTerm::Branch { target, .. } => Op::Jump {
                to: self.block(target.as_str())?,
            },
            LirTerm::BranchIf {
                cond, then, els, ..
            } => {
                let (test, _) = self.reg(cond)?;
                let to = self.block(then.as_str())?;
                let otherwise = match els {
                    Some(els) => self.block(els.as_str())?,
                    None => return Err("a branch that falls through".to_owned()),
                };
                Op::Branch {
                    test,
                    to,
                    otherwise,
                }
            }
        };
        self.push(op);
        Ok(())
    }
}
