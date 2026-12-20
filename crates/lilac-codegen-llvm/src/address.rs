//! Pointer arithmetic: the one module of the workspace that may say
//! `unsafe` (`tests/unsafe_code.rs` in `lilac-cli` checks it stays so).

#![allow(unsafe_code)]

use inkwell::builder::{Builder, BuilderError};
use inkwell::types::IntType;
use inkwell::values::{IntValue, PointerValue};

/// `base + offset` bytes, as a `getelementptr` over `byte` (`i8`), which
/// keeps `base`'s provenance. With `in_bounds` the address stays inside
/// the object `base` points into, or at its end; without, it may wrap or
/// leave it as integer arithmetic could.
pub(crate) fn offset<'ctx>(
    builder: &Builder<'ctx>,
    byte: IntType<'ctx>,
    base: PointerValue<'ctx>,
    offset: IntValue<'ctx>,
    in_bounds: bool,
) -> Result<PointerValue<'ctx>, BuilderError> {
    // SAFETY: inkwell marks these `unsafe` because LLVM crashes on indices
    // that do not fit the pointee type, and one integer index into `i8`
    // always fits. What the address means is the compiled program's affair.
    unsafe {
        if in_bounds {
            builder.build_in_bounds_gep(byte, base, &[offset], "")
        } else {
            builder.build_gep(byte, base, &[offset], "")
        }
    }
}
