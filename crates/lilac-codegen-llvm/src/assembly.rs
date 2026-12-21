//! `assembly` functions: each is module assembly defining its C symbol,
//! with the directives the target's object format wants around a function
//! (ELF's `.type` and `.size`, COFF's `.def`), and the symbol prefix the
//! platform's C names carry (`_` on Apple and 32-bit Windows).

use std::fmt::Write as _;

use inkwell::module::Module;
use lilac_ir::LirAssembly;
use lilac_target::{Arch, Os, Target};

use crate::threads::append_assembly;

/// Appends `assembly`'s definition to `module`.
pub(crate) fn define(module: &Module<'_>, target: Target, assembly: &LirAssembly) {
    append_assembly(module, &assembly.symbol, &text(target, assembly));
}

/// The module assembly defining `assembly` on `target`: a header, then
/// its lines in order, then a footer. [`HEADER_LINES`] lines come before the
/// first of its own, so an assembler's line number maps back to one.
pub(crate) fn text(target: Target, assembly: &LirAssembly) -> String {
    let symbol = format!("\"{}{}\"", prefix(target), assembly.symbol);
    let x86 = matches!(target.arch, Arch::X86_64 | Arch::X86);
    let align = if x86 { 4 } else { 2 };
    let mut text = String::new();
    let _ = writeln!(text, ".text");
    let _ = writeln!(text, ".globl {symbol}");
    if target.os == Os::Windows {
        let _ = writeln!(text, ".def {symbol}; .scl 2; .type 32; .endef");
    } else if target.os.is_apple() {
        let _ = writeln!(text, "# {symbol}");
    } else {
        let kind = if x86 { "@function" } else { "%function" };
        let _ = writeln!(text, ".type {symbol},{kind}");
    }
    let _ = writeln!(text, ".p2align {align}");
    let _ = writeln!(text, "{symbol}:");
    for (line, _) in &assembly.lines {
        let _ = writeln!(text, "{line}");
    }
    if !(target.os == Os::Windows || target.os.is_apple()) {
        let _ = writeln!(text, ".size {symbol}, .-{symbol}");
    }
    text
}

/// The lines [`text`] writes before an assembly function's own.
pub(crate) const HEADER_LINES: usize = 5;

/// What the platform puts before a C name in its symbol.
fn prefix(target: Target) -> &'static str {
    if target.os.is_apple() || (target.os == Os::Windows && target.arch == Arch::X86) {
        "_"
    } else {
        ""
    }
}
