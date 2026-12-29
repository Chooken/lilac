//! How one function of the program calls another. LIR passes places. Here a
//! place that is a scalar or a few of them goes in registers, and what an out
//! is comes back in them; anything larger is the address of its place. Both sides
//! read it off the slots' types, a call through an address too, so any two functions
//! with the same slots are called the same way.
//!
//! What LLVM would do by itself where it sees both sides of a call, this does in debug
//! builds and across the parts of a split module (`crate::parts`) as well.

use inkwell::basic_block::BasicBlock;
use inkwell::builder::Builder;
use inkwell::types::{BasicMetadataTypeEnum, BasicType, BasicTypeEnum, FunctionType};
use inkwell::values::{
    BasicMetadataValueEnum, BasicValue, BasicValueEnum, CallSiteValue, FunctionValue, PointerValue,
};

use lilac_error::bug;
use lilac_ir::{LirFunc, LirTerm, LirTy, PlaceName};
use lilac_target::Arch;

use super::{FnState, Lower};

/// The most scalars an argument is passed as.
const MOST_ARGUMENT_PARTS: usize = 2;

/// The most scalars a function's outs come back as, all together: what each
/// processor has registers for.
const MOST_RESULT_PARTS: usize = 3;

/// The scalars of a slot, each with its offset, or nothing when it is passed as the
/// address of its place.
type Parts<'ctx> = Option<Vec<(u64, BasicTypeEnum<'ctx>)>>;

/// How a function with given slots is called.
pub(super) struct Convention<'ctx> {
    ins: Vec<Parts<'ctx>>,
    outs: Vec<Parts<'ctx>>,
    pub fn_type: FunctionType<'ctx>,
}

/// What a call reaches: a function, or an address with a function's type.
#[derive(Clone, Copy)]
pub(super) enum Target<'ctx> {
    Function(FunctionValue<'ctx>),
    Address(PointerValue<'ctx>),
}

impl<'ctx> Lower<'ctx, '_> {
    /// The convention for slots of the types `ins` and `outs`.
    pub(super) fn convention<'t>(
        &self,
        ins: impl Iterator<Item = &'t LirTy>,
        outs: impl Iterator<Item = &'t LirTy>,
    ) -> Convention<'ctx> {
        let ins: Vec<Parts<'ctx>> = ins
            .map(|ty| self.passed_parts(ty, MOST_ARGUMENT_PARTS))
            .collect();
        let mut room = MOST_RESULT_PARTS;
        let outs: Vec<Parts<'ctx>> = outs
            .map(|ty| {
                let parts = self.passed_parts(ty, room);
                let parts = parts.filter(|parts| !self.changes_floats(parts));
                room -= parts.as_ref().map_or(0, Vec::len);
                parts
            })
            .collect();

        let ptr = self.ptr_type();
        let mut params: Vec<BasicMetadataTypeEnum<'ctx>> = Vec::new();
        for slot in &ins {
            match slot {
                Some(parts) => {
                    params.extend(parts.iter().map(|(_, ty)| BasicMetadataTypeEnum::from(*ty)));
                }
                None => params.push(ptr.into()),
            }
        }
        params.extend(
            outs.iter()
                .filter(|slot| slot.is_none())
                .map(|_| BasicMetadataTypeEnum::from(ptr)),
        );
        let results: Vec<BasicTypeEnum<'ctx>> =
            outs.iter().flatten().flatten().map(|(_, ty)| *ty).collect();
        let fn_type = match results.as_slice() {
            [] => self.context().void_type().fn_type(&params, false),
            [result] => result.fn_type(&params, false),
            results => self
                .context()
                .struct_type(results, false)
                .fn_type(&params, false),
        };
        Convention { ins, outs, fn_type }
    }

    /// Whether a float among `parts` could come back changed: 32-bit x86 returns
    /// one in its x87 unit, which makes a signaling NaN a quiet one.
    fn changes_floats(&self, parts: &[(u64, BasicTypeEnum<'ctx>)]) -> bool {
        let is_float = |(_, ty): &(u64, BasicTypeEnum<'ctx>)| ty.is_float_type();
        self.arch() == Arch::X86 && parts.iter().any(is_float)
    }

    /// The convention `func` is called by.
    pub(super) fn convention_of(&self, func: &LirFunc) -> Convention<'ctx> {
        let types = |slots: &'_ [(PlaceName, LirTy)]| -> Vec<LirTy> {
            slots.iter().map(|(_, ty)| ty.clone()).collect()
        };
        let (ins, outs) = (types(&func.ins), types(&func.outs));
        self.convention(ins.iter(), outs.iter())
    }

    /// The scalars `ty` is passed as when they are `most` or fewer.
    fn passed_parts(&self, ty: &LirTy, most: usize) -> Parts<'ctx> {
        let parts = if ty.is_scalar() {
            vec![(0, self.lir_type(ty))]
        } else {
            self.parts_of(ty)?
        };
        (!parts.is_empty() && parts.len() <= most).then_some(parts)
    }

    /// Calls `target` with the places at `ins`, and fills those at `outs`.
    pub(super) fn call_places(
        &self,
        target: Target<'ctx>,
        convention: &Convention<'ctx>,
        ins: &[PointerValue<'ctx>],
        outs: &[PointerValue<'ctx>],
        builder: &Builder<'ctx>,
    ) {
        if ins.len() != convention.ins.len() || outs.len() != convention.outs.len() {
            bug!(self.at(), "a call with the wrong number of places");
        }
        let mut args: Vec<BasicMetadataValueEnum<'ctx>> = Vec::new();
        for (place, slot) in ins.iter().zip(&convention.ins) {
            match slot {
                Some(parts) => {
                    let values = self.load_each(builder, *place, parts);
                    args.extend(values.into_iter().map(BasicMetadataValueEnum::from));
                }
                None => args.push((*place).into()),
            }
        }
        let memory = outs.iter().zip(&convention.outs);
        let memory = memory.filter(|(_, slot)| slot.is_none());
        args.extend(memory.map(|(place, _)| BasicMetadataValueEnum::from(*place)));

        let call = match target {
            Target::Function(function) => builder.build_call(function, &args, ""),
            Target::Address(address) => {
                builder.build_indirect_call(convention.fn_type, address, &args, "")
            }
        };
        let call = self.checked(call, "call");
        self.store_results(call, convention, outs, builder);
    }

    /// Puts what `call` gave back in the places at `outs`.
    fn store_results(
        &self,
        call: CallSiteValue<'ctx>,
        convention: &Convention<'ctx>,
        outs: &[PointerValue<'ctx>],
        builder: &Builder<'ctx>,
    ) {
        let Some(result) = call.try_as_basic_value().basic() else {
            return;
        };
        let count = convention.outs.iter().flatten().flatten().count();
        let mut index = 0;
        for (place, slot) in outs.iter().zip(&convention.outs) {
            for (offset, _) in slot.iter().flatten() {
                let value = if count == 1 {
                    result
                } else {
                    let whole = result.into_struct_value();
                    self.checked(builder.build_extract_value(whole, index, ""), "a result")
                };
                self.store(
                    builder,
                    self.part(builder, *place, *offset),
                    value,
                    "a result",
                );
                index += 1;
            }
        }
    }

    /// Gives each slot of `func`, the body of `function`, a place in `state`: the
    /// caller's, or one of its own for what came, or goes back, in registers.
    pub(super) fn enter(
        &self,
        func: &LirFunc,
        function: FunctionValue<'ctx>,
        builder: &Builder<'ctx>,
        state: &mut FnState<'ctx>,
    ) {
        let convention = self.convention_of(func);
        let mut params = function.get_params().into_iter();
        let mut next = |name: &str| {
            let Some(value) = params.next() else {
                bug!(self.at(), "`{}` lost a parameter", func.name);
            };
            value.set_name(name);
            value
        };

        for (index, ((place, ty), slot)) in func.ins.iter().zip(&convention.ins).enumerate() {
            let name = format!("in{index}");
            let own = match slot {
                Some(parts) => {
                    let own = self.slot_place(builder, place, ty);
                    for (offset, _) in parts {
                        let value = next(&name);
                        self.store(builder, self.part(builder, own, *offset), value, "argument");
                    }
                    own
                }
                None => next(&name).into_pointer_value(),
            };
            state.places.insert(place.clone(), own);
            state.place_types.insert(place.clone(), ty.clone());
        }
        for (index, ((place, ty), slot)) in func.outs.iter().zip(&convention.outs).enumerate() {
            let own = match slot {
                Some(_) => {
                    let own = self.slot_place(builder, place, ty);
                    if !state.written_first.contains(place) {
                        self.zero_bytes(builder, own, ty);
                    }
                    own
                }
                None => next(&format!("out{index}")).into_pointer_value(),
            };
            state.places.insert(place.clone(), own);
            state.place_types.insert(place.clone(), ty.clone());
        }
        let results = func.outs.iter().zip(convention.outs);
        state.results = results
            .filter_map(|((place, _), slot)| Some((place.clone(), slot?)))
            .collect();
    }

    fn slot_place(
        &self,
        builder: &Builder<'ctx>,
        place: &PlaceName,
        ty: &LirTy,
    ) -> PointerValue<'ctx> {
        let own = self.checked(
            builder.build_alloca(self.lir_type(ty), place.as_str()),
            "slot",
        );
        self.aligned(own.as_instruction(), self.align_of(ty), "slot");
        own
    }

    /// The block that all of `func` returns from, for an optimized build of a function
    /// that gives back several scalars. LLVM would join its `return`s into
    /// one of the whole, which it can't take apart again: the flag that says whether
    /// `next` failed would stay in every loop over a view.
    pub(super) fn one_exit(
        &self,
        func: &LirFunc,
        function: FunctionValue<'ctx>,
        state: &FnState<'ctx>,
    ) -> Option<BasicBlock<'ctx>> {
        let scalars: usize = state.results.iter().map(|(_, parts)| parts.len()).sum();
        let terms = func.blocks.iter().map(|block| &block.term);
        let returns = terms.filter(|term| matches!(term, LirTerm::Return { .. }));
        let is_needed = !self.zero_with_stores && scalars > 1 && returns.count() > 1;
        is_needed.then(|| self.context().append_basic_block(function, "exit"))
    }

    /// Returns with the outs that go back in registers.
    pub(super) fn leave(&self, builder: &Builder<'ctx>, state: &FnState<'ctx>) {
        let mut values: Vec<BasicValueEnum<'ctx>> = Vec::new();
        for (place, parts) in &state.results {
            values.extend(self.load_each(builder, self.place_ptr(place, state), parts));
        }
        let returned = match values.as_slice() {
            [] => builder.build_return(None),
            [value] => builder.build_return(Some(value as &dyn BasicValue)),
            values => builder.build_aggregate_return(values),
        };
        self.checked(returned, "return");
    }

    fn load_each(
        &self,
        builder: &Builder<'ctx>,
        place: PointerValue<'ctx>,
        parts: &[(u64, BasicTypeEnum<'ctx>)],
    ) -> Vec<BasicValueEnum<'ctx>> {
        let load = |(offset, ty): &(u64, BasicTypeEnum<'ctx>)| {
            self.load(
                builder,
                *ty,
                self.part(builder, place, *offset),
                "a slot's part",
            )
        };
        parts.iter().map(load).collect()
    }

    /// Where the part of `place` at `offset` is.
    fn part(
        &self,
        builder: &Builder<'ctx>,
        place: PointerValue<'ctx>,
        offset: u64,
    ) -> PointerValue<'ctx> {
        if offset == 0 {
            return place;
        }
        self.offset_ptr(builder, place, self.native_int().const_int(offset, false))
    }
}
