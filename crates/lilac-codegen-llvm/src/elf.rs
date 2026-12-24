//! How symbols are spelled in an ELF object. The `@` of a hook's name
//! (`Standard.Int.@add`) starts a symbol version there: GNU `ld` cuts the
//! name at it, so two hooks outside a namespace (`@conversion(…)`) are both
//! the empty name, defined twice. In an object each is a `$`, which no
//! Lilac name has. `lilac demangle` reads it back as `@`.

use std::borrow::Cow;

use inkwell::module::Module;
use lilac_ir::{LirFunc, LirModule};
use lilac_target::{Os, Target};

/// Whether `target`'s objects are ELF.
pub(crate) fn is_elf(target: Target) -> bool {
    target.os != Os::Windows && !target.os.is_apple()
}

/// The symbol of `func` in an object for `target`. A C function keeps its
/// own, where an `@` really is a version.
pub(crate) fn symbol(func: &LirFunc, target: Target) -> Cow<'_, str> {
    let name = func.name.as_str();
    if is_elf(target) && !func.uses_c_abi() && name.contains('@') {
        Cow::Owned(name.replace('@', "$"))
    } else {
        Cow::Borrowed(name)
    }
}

/// Spells `lir`'s functions in `module` as an object for `target` needs
/// them ([`symbol`]).
pub(crate) fn spell_symbols(module: &Module<'_>, lir: &LirModule, target: Target) {
    for func in &lir.funcs {
        let Cow::Owned(symbol) = symbol(func, target) else {
            continue;
        };
        if let Some(function) = module.get_function(func.name.as_str()) {
            function.as_global_value().set_name(&symbol);
        }
    }
}
