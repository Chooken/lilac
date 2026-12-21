//! A shared library's visible names (`build.emit = "library"`): only the
//! project's own `export`s can be seen from outside. On Mach-O every other
//! definition is hidden. On ELF it is local (internal), since an ELF linker
//! reads the `@` in a name like `Standard.Int.@add` as a symbol version
//! even in a hidden one; a weak definition stays global and hidden. On
//! COFF, where nothing is exported unless it says so, the exports are
//! `dllexport`.

use std::collections::HashSet;

use inkwell::module::{Linkage, Module};
use inkwell::values::GlobalValue;
use inkwell::{DLLStorageClass, GlobalVisibility};
use lilac_ir::LirModule;
use lilac_target::{Os, Target};

use crate::threads::append_assembly;

/// Makes `exports` (C symbols) the only names `module` shows, and hides
/// `lir`'s assembly functions when it holds them (`assembly`: the whole
/// module, or a split one's first part).
pub(crate) fn hide(
    module: &Module<'_>,
    target: Target,
    lir: &LirModule,
    exports: &[String],
    assembly: bool,
) {
    let exports: HashSet<&str> = exports.iter().map(String::as_str).collect();
    let windows = target.os == Os::Windows;
    let elf = !(windows || target.os.is_apple());
    let show = |value: GlobalValue<'_>| {
        if value.is_declaration()
            || matches!(value.get_linkage(), Linkage::Internal | Linkage::Private)
        {
            return;
        }
        let name = value.get_name().to_string_lossy().into_owned();
        if !exports.contains(name.as_str()) {
            if elf && value.get_linkage() == Linkage::External {
                value.set_linkage(Linkage::Internal);
            } else {
                value.set_visibility(GlobalVisibility::Hidden);
            }
        } else if windows {
            value.set_dll_storage_class(DLLStorageClass::Export);
        }
    };
    for function in module.get_functions() {
        show(function.as_global_value());
    }
    for global in module.get_globals() {
        show(global);
    }
    if windows || !assembly {
        return;
    }
    for assembly in &lir.assembly {
        let directive = if target.os.is_apple() {
            format!(".private_extern \"_{}\"", assembly.symbol)
        } else {
            format!(".hidden \"{}\"", assembly.symbol)
        };
        append_assembly(module, &format!("{}.hidden", assembly.symbol), &directive);
    }
}
