//! What the checks after lowering read of a function, when nobody wants the module: which functions and
//! globals it names, and what cannot be compiled.

use crate::verify::wide_float_operations;
use crate::{LirBlock, LirFunc, LirInst};

/// Takes out of `func` whatever [`crate::uncalled_failures`], [`crate::prune_unreachable`],
/// [`crate::check_live_compile_errors`] and [`crate::check_live_wide_floats`] do not read. What is left can
/// neither be verified nor written: a project's functions take a tenth of the memory so.
pub fn keep_checked_part(func: &mut LirFunc) {
    // Whether one is such an operation depends on the registers before it.
    if func.blocks.is_empty() || !wide_float_operations(func).is_empty() {
        return;
    }
    let mut blocks = std::mem::take(&mut func.blocks);
    let insts = blocks
        .iter_mut()
        .flat_map(|block| std::mem::take(&mut block.insts));
    let kept = insts.filter_map(|inst| match inst {
        LirInst::Call { func, span, .. } => Some(LirInst::Call {
            func,
            ins: Vec::new(),
            outs: Vec::new(),
            span,
        }),
        LirInst::AddrFunc { .. }
        | LirInst::AddrGlobal { .. }
        | LirInst::Format { .. }
        | LirInst::CompileError { .. } => Some(inst),
        _ => None,
    });
    let mut insts: Vec<LirInst> = kept.collect();
    insts.shrink_to_fit();
    let first = blocks.swap_remove(0);
    func.blocks = vec![LirBlock { insts, ..first }];
}
