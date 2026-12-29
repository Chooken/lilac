//! Globals that nothing alive writes. Such a global is its first value, so a
//! test of it is decided here, and what only runs behind it goes: with it the
//! functions nobody else calls. So a library can ask a global whether anybody
//! watches, and a program that never starts to watch has none of it, however it
//! is optimized.
//!
//! Only atomic loads are looked at. That is how a global that other threads
//! change is asked, and a global whose address goes anywhere else is left
//! alone.

use lilac_span::hash::{HashMap, HashSet};

use crate::written::mentions;
use crate::{
    prune_unreachable, ArithOp, Label, LirBlock, LirConst, LirFunc, LirGlobal, LirInst, LirModule,
    LirOperand, LirTerm, LirTy, PlaceName, Reg, Symbol,
};

/// Reads the globals that no function of `module` writes as what they start as,
/// and drops what that leaves without a use. Run it on a pruned module: a
/// function that nothing calls counts as a writer.
pub fn settle_unwritten_globals(module: &mut LirModule) {
    while settle_once(module) {
        prune_unreachable(module);
    }
}

fn settle_once(module: &mut LirModule) -> bool {
    let values = unwritten(module);
    if values.is_empty() {
        return false;
    }
    let mut has_changed = false;
    for func in &mut module.funcs {
        has_changed |= settle(func, &values);
    }
    has_changed
}

/// The first value of each global that is only ever read by atomic loads.
fn unwritten(module: &LirModule) -> HashMap<Symbol, u64> {
    let mut loaded = HashSet::default();
    let mut escaped = HashSet::default();
    for func in &module.funcs {
        note_uses(func, &mut loaded, &mut escaped);
    }
    let pointed_at: HashSet<&Symbol> = module
        .globals
        .iter()
        .flat_map(LirGlobal::address_targets)
        .filter_map(|target| match target {
            crate::AddressTarget::Global(name) => Some(name),
            _ => None,
        })
        .collect();

    module
        .globals
        .iter()
        .filter(|global| loaded.contains(&global.name) && !escaped.contains(&global.name))
        .filter(|global| !global.thread_local && !pointed_at.contains(&global.name))
        .filter_map(|global| Some((global.name.clone(), first_value(global)?)))
        .collect()
}

/// The number a global starts as. Every target stores the lowest byte first.
fn first_value(global: &LirGlobal) -> Option<u64> {
    if !matches!(global.ty, LirTy::Bit(8 | 16 | 32 | 64) | LirTy::BitNative)
        || !global.addresses.is_empty()
    {
        return None;
    }
    let mut value = 0;
    for (offset, bytes) in &global.init {
        for (index, byte) in bytes.iter().enumerate() {
            let place = offset + index as u64;
            if place >= 8 {
                return None;
            }
            value |= u64::from(*byte) << (place * 8);
        }
    }
    Some(value)
}

/// Follows the addresses of globals through one block: a register or a place
/// that holds one.
#[derive(Default)]
struct Addresses<'a> {
    regs: HashMap<&'a Reg, &'a Symbol>,
    places: HashMap<&'a PlaceName, &'a Symbol>,
}

/// What an instruction does with a global's address.
enum Step<'a> {
    /// It makes one, or hands it on in the block.
    Moves,
    /// It reads the global.
    Loads(&'a Symbol),
    /// Nothing, or something that isn't followed.
    Other,
}

impl<'a> Addresses<'a> {
    fn step(&mut self, inst: &'a LirInst) -> Step<'a> {
        match inst {
            LirInst::AddrGlobal { global, dst, .. } => {
                self.regs.insert(dst, global);
                Step::Moves
            }
            LirInst::CopyPlace {
                src: LirOperand::Reg(src),
                dst,
                ..
            } if self.regs.contains_key(src) => {
                self.places.insert(dst, self.regs[src]);
                Step::Moves
            }
            LirInst::CopyReg { src, dst, .. } => {
                let global = match src {
                    LirOperand::Reg(reg) => self.regs.get(reg),
                    LirOperand::Place(place) => self.places.get(place),
                };
                match global.copied() {
                    Some(global) => {
                        self.regs.insert(dst, global);
                        Step::Moves
                    }
                    None => Step::Other,
                }
            }
            LirInst::AtomicLoad { ptr, .. } => match self.regs.get(ptr) {
                Some(global) => Step::Loads(global),
                None => Step::Other,
            },
            _ => Step::Other,
        }
    }
}

/// Puts the globals `func` loads in `loaded`, and those whose address it gives to
/// anything but an atomic load in `escaped`.
fn note_uses(func: &LirFunc, loaded: &mut HashSet<Symbol>, escaped: &mut HashSet<Symbol>) {
    if !names_a_global(func) {
        return;
    }
    let blocks = blocks_of_places(func);
    for block in &func.blocks {
        let mut addresses = Addresses::default();
        let mut used_before: HashSet<&PlaceName> = HashSet::default();
        for inst in &block.insts {
            match addresses.step(inst) {
                Step::Moves => {
                    // A place is only followed where all of it is in this block.
                    if let LirInst::CopyPlace { dst, .. } = inst {
                        let is_alone = blocks.get(dst).copied() == Some(1)
                            && !used_before.contains(dst)
                            && !func.outs.iter().any(|(name, _)| name == dst);
                        if !is_alone {
                            escaped.insert(addresses.places[dst].clone());
                        }
                    }
                }
                Step::Loads(global) => {
                    loaded.insert(global.clone());
                }
                Step::Other => {
                    for reg in used_regs(inst) {
                        if let Some(global) = addresses.regs.get(reg) {
                            escaped.insert((*global).clone());
                        }
                    }
                    let (used, set) = mentions(inst);
                    for place in used {
                        used_before.insert(place);
                        if let Some(global) = addresses.places.get(place) {
                            escaped.insert((*global).clone());
                        }
                    }
                    if let Some(place) = set {
                        addresses.places.remove(place);
                    }
                }
            }
        }
    }
}

fn names_a_global(func: &LirFunc) -> bool {
    let mut insts = func.blocks.iter().flat_map(|block| &block.insts);
    insts.any(|inst| matches!(inst, LirInst::AddrGlobal { .. }))
}

/// In how many blocks each place is named, but for where it is made.
fn blocks_of_places(func: &LirFunc) -> HashMap<PlaceName, usize> {
    let mut count = HashMap::default();
    for block in &func.blocks {
        let mut here: HashSet<&PlaceName> = HashSet::default();
        for inst in &block.insts {
            let (used, set) = mentions(inst);
            here.extend(used);
            here.extend(set);
        }
        for place in here {
            *count.entry(place.clone()).or_insert(0) += 1;
        }
    }
    count
}

/// Reads the globals of `values` as numbers in `func`, and decides the branches that
/// hang on them.
fn settle(func: &mut LirFunc, values: &HashMap<Symbol, u64>) -> bool {
    let names_one = func.blocks.iter().flat_map(|block| &block.insts).any(
        |inst| matches!(inst, LirInst::AddrGlobal { global, .. } if values.contains_key(global)),
    );
    if !names_one {
        return false;
    }
    let before = blocks_of_places(func);
    let next: Vec<Option<Label>> = (1..=func.blocks.len())
        .map(|index| func.blocks.get(index).map(|block| block.label.clone()))
        .collect();
    for (block, next) in func.blocks.iter_mut().zip(next) {
        read_values(block, values);
        decide(block, next);
    }
    drop_unreached(func);
    join_blocks(func);

    // A place that only the lost code used.
    let after = blocks_of_places(func);
    for block in &mut func.blocks {
        block.insts.retain(|inst| match inst {
            LirInst::Alloca { place, .. } => {
                after.contains_key(place) || !before.contains_key(place)
            }
            _ => true,
        });
    }
    true
}

fn read_values(block: &mut LirBlock, values: &HashMap<Symbol, u64>) {
    let insts = std::mem::take(&mut block.insts);
    let mut addresses = Addresses::default();
    for inst in &insts {
        let moved = match addresses.step(inst) {
            Step::Moves => match inst {
                LirInst::AddrGlobal { dst, .. } | LirInst::CopyReg { dst, .. } => {
                    Some(addresses.regs[dst])
                }
                LirInst::CopyPlace { dst, .. } => Some(addresses.places[dst]),
                _ => None,
            },
            Step::Loads(global) => {
                if let (Some(value), LirInst::AtomicLoad { dst, ty, span, .. }) =
                    (values.get(global), inst)
                {
                    block.insts.push(LirInst::Const {
                        dst: dst.clone(),
                        value: LirConst::Int(*value),
                        ty: ty.clone(),
                        span: *span,
                    });
                    continue;
                }
                None
            }
            Step::Other => None,
        };
        if moved.is_none_or(|global| !values.contains_key(global)) {
            block.insts.push(inst.clone());
        }
    }
}

/// Makes a branch whose condition is a number a plain one. `next` is the block after
/// this one, where a branch with no other label goes on.
fn decide(block: &mut LirBlock, next: Option<Label>) {
    let LirTerm::BranchIf {
        cond,
        then,
        els,
        span,
    } = &block.term
    else {
        return;
    };
    let mut known: HashMap<&Reg, u64> = HashMap::default();
    for inst in &block.insts {
        match inst {
            LirInst::Const {
                dst,
                value: LirConst::Int(value),
                ..
            } => {
                known.insert(dst, *value);
            }
            LirInst::Arith {
                op: ArithOp::Eq,
                lhs,
                rhs,
                dst,
                ..
            } => {
                if let (Some(lhs), Some(rhs)) = (known.get(lhs), known.get(rhs)) {
                    let is_equal = u64::from(lhs == rhs);
                    known.insert(dst, is_equal);
                }
            }
            _ => {}
        }
    }
    let target = match known.get(cond) {
        Some(0) => els.clone().or(next),
        Some(_) => Some(then.clone()),
        None => None,
    };
    if let Some(target) = target {
        block.term = LirTerm::Branch {
            target,
            span: *span,
        };
    }
}

fn drop_unreached(func: &mut LirFunc) {
    let places: HashMap<&Label, usize> = func
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| (&block.label, index))
        .collect();
    let mut reached = vec![false; func.blocks.len()];
    let mut waiting = vec![0];
    while let Some(index) = waiting.pop() {
        if index >= reached.len() || std::mem::replace(&mut reached[index], true) {
            continue;
        }
        match &func.blocks[index].term {
            LirTerm::Branch { target, .. } => waiting.extend(places.get(target)),
            LirTerm::BranchIf { then, els, .. } => {
                waiting.extend(places.get(then));
                match els {
                    Some(els) => waiting.extend(places.get(els)),
                    None => waiting.push(index + 1),
                }
            }
            LirTerm::Return { .. } | LirTerm::Unreachable { .. } => {}
        }
    }
    let mut reached = reached.into_iter();
    func.blocks.retain(|_| reached.next().unwrap_or(true));
}

/// Puts a block that only the one before it goes to at that one's end, so that no
/// backend looks at what a lost branch left behind.
fn join_blocks(func: &mut LirFunc) {
    let mut index = 0;
    while index < func.blocks.len() {
        match only_next(func, index) {
            Some(next) => {
                let joined = func.blocks.remove(next);
                let index = if next < index { index - 1 } else { index };
                func.blocks[index].insts.extend(joined.insts);
                func.blocks[index].term = joined.term;
            }
            None => index += 1,
        }
    }
}

/// The block that `index` always goes on with, when nothing else goes there.
fn only_next(func: &LirFunc, index: usize) -> Option<usize> {
    let LirTerm::Branch { target, .. } = &func.blocks[index].term else {
        return None;
    };
    let next = func
        .blocks
        .iter()
        .position(|block| block.label == *target)?;
    let falls_through = |term: &LirTerm| matches!(term, LirTerm::BranchIf { els: None, .. });
    if next == 0 || next == index || falls_through(&func.blocks[next].term) {
        return None;
    }
    let ways_in = func
        .blocks
        .iter()
        .enumerate()
        .filter(|(from, block)| match &block.term {
            LirTerm::Branch { target, .. } => *target == func.blocks[next].label,
            LirTerm::BranchIf { then, els, .. } => {
                *then == func.blocks[next].label
                    || els.as_ref() == Some(&func.blocks[next].label)
                    || (els.is_none() && from + 1 == next)
            }
            LirTerm::Return { .. } | LirTerm::Unreachable { .. } => false,
        })
        .count();
    (ways_in == 1).then_some(next)
}

/// The registers `inst` reads.
fn used_regs(inst: &LirInst) -> Vec<&Reg> {
    fn of(operand: &LirOperand) -> Vec<&Reg> {
        match operand {
            LirOperand::Reg(reg) => vec![reg],
            LirOperand::Place(_) => Vec::new(),
        }
    }

    match inst {
        LirInst::CopyReg { src, .. }
        | LirInst::CopyPlace { src, .. }
        | LirInst::Store { src, .. } => of(src),
        LirInst::StoreField { value, .. } => of(value),
        LirInst::Convert { src, .. } | LirInst::Unary { src, .. } => vec![src],
        LirInst::ElemAddr { array, index, .. } => vec![array, index],
        LirInst::Arith { lhs, rhs, .. } => vec![lhs, rhs],
        LirInst::MulAdd { a, b, c, .. } => vec![a, b, c],
        LirInst::Vector { args, .. } => args.iter().collect(),
        LirInst::Format { holes, .. } => holes.iter().collect(),
        LirInst::AtomicLoad { ptr, .. } => vec![ptr],
        LirInst::AtomicStore { value, ptr, .. } | LirInst::AtomicRmw { value, ptr, .. } => {
            vec![value, ptr]
        }
        LirInst::CmpXchg {
            ptr,
            expected,
            desired,
            ..
        } => vec![ptr, expected, desired],
        LirInst::Call { func, .. } => match func {
            crate::LirCallee::Reg(reg) | crate::LirCallee::CReg(reg) => vec![reg],
            crate::LirCallee::Func(_) | crate::LirCallee::Builtin(_) => Vec::new(),
        },
        LirInst::Const { .. }
        | LirInst::CopyDeref { .. }
        | LirInst::Load { .. }
        | LirInst::Addr { .. }
        | LirInst::AddrFunc { .. }
        | LirInst::AddrGlobal { .. }
        | LirInst::Field { .. }
        | LirInst::FieldAddr { .. }
        | LirInst::Alloca { .. }
        | LirInst::Drop { .. }
        | LirInst::Zero { .. }
        | LirInst::CompileError { .. }
        | LirInst::Fence { .. } => Vec::new(),
    }
}
