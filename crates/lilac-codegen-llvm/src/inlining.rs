//! What an optimized build tells LLVM about inlining, beyond its own rules.

use inkwell::attributes::{Attribute, AttributeLoc};
use inkwell::context::Context;
use inkwell::module::Module;
use inkwell::values::FunctionValue;

use lilac_ir::{Leaf, LirBlock, LirCallee, LirFunc, LirInst, LirModule, LirTy, Symbol};
use lilac_span::hash::HashSet;

/// What a function that passes a small structure may cost and still be inlined;
/// LLVM's own limit is 225.
const SMALL_PASSER_LIMIT: &str = "500";

/// The largest structure that counts as small, in bytes.
const SMALL_STRUCTURE: u64 = 32;

/// Lets LLVM inline more of the functions that take or give a small structure.
/// Each of its fields goes through memory in a call, which LLVM counts against
/// the function though inlining it removes them. `bench/string` is 10 to 20%
/// faster for it and `bench/math` up to twice, for 6% more code.
pub(crate) fn inline_small_passers(context: &Context, module: &Module<'_>, lir: &LirModule) {
    let limit = context.create_string_attribute("function-inline-threshold", SMALL_PASSER_LIMIT);
    let is_small = |ty: &LirTy| {
        let size = lilac_ir::size_align(&lir.layouts, ty, &lir.target);
        !ty.is_scalar() && size.is_some_and(|size| size.size <= SMALL_STRUCTURE)
    };

    for (func, function) in defined(module, lir) {
        let mut slots = func.ins.iter().chain(&func.outs);
        if slots.any(|(_, ty)| is_small(ty)) {
            function.add_attribute(AttributeLoc::Function, limit);
        }
    }
}

/// Keeps the functions that only seldom-run code calls out of line and out of
/// the way: inlined, their registers and memory would cost the function around
/// them on every call. A `=>` function is inlined all the same: it says so.
pub(crate) fn set_aside_unlikely(
    context: &Context,
    module: &Module<'_>,
    lir: &LirModule,
    unlikely: &HashSet<&Symbol>,
) {
    let attributes = ["cold", "noinline"].map(|name| {
        let kind = Attribute::get_named_enum_kind_id(name);
        context.create_enum_attribute(kind, 0)
    });
    let is_set_aside = |func: &LirFunc| !func.inline && unlikely.contains(&func.name);
    for (_, function) in defined(module, lir).filter(|(func, _)| is_set_aside(func)) {
        for attribute in attributes {
            function.add_attribute(AttributeLoc::Function, attribute);
        }
    }
}

/// Whether `block` says it seldom runs (`@unlikely`).
pub(crate) fn is_unlikely(block: &LirBlock) -> bool {
    let says_so = |inst: &LirInst| {
        matches!(
            inst,
            LirInst::Call {
                func: LirCallee::Builtin(Leaf::Unlikely),
                ..
            }
        )
    };
    block.insts.iter().any(says_so)
}

/// The functions `lir` calls, each time from a block that seldom runs.
pub(crate) fn called_only_unlikely(lir: &LirModule) -> HashSet<&Symbol> {
    let mut seldom = HashSet::default();
    let mut often = HashSet::default();

    for block in lir.funcs.iter().flat_map(|func| &func.blocks) {
        let calls = if is_unlikely(block) {
            &mut seldom
        } else {
            &mut often
        };
        for inst in &block.insts {
            if let LirInst::Call {
                func: LirCallee::Func(name),
                ..
            } = inst
            {
                calls.insert(name);
            }
        }
    }

    seldom.retain(|name| !often.contains(name));
    seldom
}

/// Each function of `lir` with a body in `module`.
fn defined<'a, 'ctx>(
    module: &'a Module<'ctx>,
    lir: &'a LirModule,
) -> impl Iterator<Item = (&'a LirFunc, FunctionValue<'ctx>)> {
    lir.funcs.iter().filter_map(|func| {
        let function = module.get_function(func.name.as_str())?;
        (function.count_basic_blocks() > 0).then_some((func, function))
    })
}
