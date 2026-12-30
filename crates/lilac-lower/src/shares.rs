//! Lowering on several threads (`docs/roadmap.md` 22.5): each lowers a run of the
//! program's functions into a module of its own, a [`Share`], and the shares
//! are joined in order. What a share numbers (`c12`, `fmt3`, a table) gets the
//! number it would have if the functions were lowered one after another, so
//! the module is the same however many threads there were.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use lilac_hir::HirFunc;
use lilac_ir::debug::LirVariable;
use lilac_ir::{
    AddressTarget, LirAssembly, LirConst, LirFunc, LirInst, LirModule, LirOrigin, Symbol,
};
use lilac_span::hash::{HashMap, HashSet};

use crate::Lower;

/// What one run of functions was lowered to.
pub(crate) struct Share {
    module: LirModule,
    notes: bool,
    variables: HashMap<String, Vec<LirVariable>>,
}

/// The functions joined so far that more than one share may have.
#[derive(Default)]
pub(crate) struct Joined {
    /// Externs sharing a link name are one declaration (their signatures match:
    /// `check_extern_signatures` rejected any that differ).
    externs: HashSet<Symbol>,
    /// Drop, copy and equality routines, which a share writes when it needs them.
    routines: HashSet<Symbol>,
}

impl Joined {
    fn is_new(&mut self, func: &LirFunc) -> bool {
        if func.is_extern {
            self.externs.insert(func.name.clone())
        } else if func.origin == LirOrigin::Compiler {
            self.routines.insert(func.name.clone())
        } else {
            true
        }
    }
}

impl Lower<'_> {
    /// Lowers `funcs` on their own, stopping between two when `cancel` is set.
    pub(crate) fn lower_share(&self, funcs: &[HirFunc], cancel: Option<&AtomicBool>) -> Share {
        let mut lower = self.afresh();
        for func in funcs {
            if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
                break;
            }
            let first = lower.module.funcs.len();
            let lowered = lower.lower_func(func);
            let assembly = lower.assembly_of(func, &lowered);
            lower.module.assembly.extend(assembly);
            lower.module.funcs.push(lowered);
            if self.only_checked {
                // With the routines it needed.
                lower.module.funcs[first..]
                    .iter_mut()
                    .for_each(lilac_ir::keep_checked_part);
            }
        }
        Share {
            module: lower.module,
            notes: lower.notes,
            variables: lower.variables,
        }
    }

    /// A lowering of the same program that has lowered nothing.
    fn afresh(&self) -> Self {
        Self {
            checks: self.checks,
            only_checked: self.only_checked,
            layouts: Arc::clone(&self.layouts),
            symbols: Arc::clone(&self.symbols),
            externs: Arc::clone(&self.externs),
            type_names: Arc::clone(&self.type_names),
            funcs: Arc::clone(&self.funcs),
            ..Self::empty(self.hir, self.res, self.types, self.sources, self.target)
        }
    }

    /// The definition of `func`, when it is an `assembly` function.
    fn assembly_of(&self, func: &HirFunc, lowered: &LirFunc) -> Option<LirAssembly> {
        let def = self.res.def(func.key.def);
        let lines = def.func()?.assembly.as_ref()?.iter();
        Some(LirAssembly {
            symbol: lowered.name.as_str().to_owned(),
            lines: lines.map(|line| (line.text.clone(), line.span)).collect(),
            span: def.name_span,
        })
    }

    /// Adds `share`, the next in order.
    pub(crate) fn join(&mut self, share: Share, joined: &mut Joined) {
        let module = share.module;
        let mut names: HashMap<Symbol, Symbol> = HashMap::default();
        for datum in module.data {
            let name = self.intern_data(&datum.bytes);
            names.insert(datum.name, name);
        }
        for format in module.formats {
            let name = self.intern_template(&format.pieces, format.formats, format.span);
            names.insert(format.name, name);
        }
        for mut table in module.globals {
            for address in &mut table.addresses {
                if let AddressTarget::Data(name) = &mut address.target {
                    rename(name, &names);
                }
            }
            let old = table.name.clone();
            let name = self.name_table(table);
            names.insert(old, name);
        }

        for mut func in module.funcs {
            if joined.is_new(&func) {
                rename_in(&mut func, &names);
                self.module.funcs.push(func);
            }
        }
        self.module.assembly.extend(module.assembly);
        self.variables.extend(share.variables);
        self.notes |= share.notes;
    }
}

/// Gives `func` the new `names` of what it uses.
fn rename_in(func: &mut LirFunc, names: &HashMap<Symbol, Symbol>) {
    for inst in func.blocks.iter_mut().flat_map(|block| &mut block.insts) {
        match inst {
            LirInst::Const {
                value: LirConst::Data(name),
                ..
            }
            | LirInst::Format { template: name, .. }
            | LirInst::AddrGlobal { global: name, .. } => rename(name, names),
            _ => {}
        }
    }
}

/// A name with no new one is a global variable's, which is its own.
fn rename(name: &mut Symbol, names: &HashMap<Symbol, Symbol>) {
    if let Some(new) = names.get(name) {
        name.clone_from(new);
    }
}
