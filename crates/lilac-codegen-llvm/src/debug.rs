//! Debug information: a `DISubprogram` per function of the program and a
//! location on each instruction, from the LIR's spans through
//! [`DebugSources`]. Windows gets `CodeView` (a PDB at link time), every
//! other target DWARF.

use std::collections::HashMap;

use inkwell::context::Context;
use inkwell::debug_info::{
    AsDIScope, DICompileUnit, DIFile, DIFlags, DIFlagsConstants, DILocation, DIScope, DISubprogram,
    DWARFEmissionKind, DWARFSourceLanguage, DebugInfoBuilder,
};
use inkwell::module::{FlagBehavior, Linkage, Module};
use inkwell::values::FunctionValue;
use lilac_ir::debug::DebugSources;
use lilac_ir::{LirFunc, LirOrigin};
use lilac_span::Span;
use lilac_target::{Os, Target};

/// The DWARF version written off Windows: 4, which every debugger and
/// linker the targets use reads.
const DWARF_VERSION: u64 = 4;

/// One module's debug information while it is lowered.
pub(crate) struct Debug<'ctx, 'a> {
    context: &'ctx Context,
    sources: &'a DebugSources,
    builder: DebugInfoBuilder<'ctx>,
    unit: DICompileUnit<'ctx>,
    /// The `DIFile` of each source file met, by its index in `sources`.
    files: std::cell::RefCell<HashMap<u32, DIFile<'ctx>>>,
}

/// One function's debug scope: its subprogram, its file and, for an
/// instruction from another file (a `=>` body lowering placed here), a
/// block in that file.
pub(crate) struct FunctionDebug<'ctx> {
    subprogram: DISubprogram<'ctx>,
    file: u32,
    others: HashMap<u32, DIScope<'ctx>>,
}

impl<'ctx, 'a> Debug<'ctx, 'a> {
    /// Starts `module`'s debug information for `target`, naming its unit
    /// after the first function's file.
    pub(crate) fn new(
        context: &'ctx Context,
        module: &Module<'ctx>,
        target: Target,
        sources: &'a DebugSources,
        funcs: &[LirFunc],
    ) -> Self {
        let version = context.i32_type().const_int(3, false);
        module.add_basic_value_flag("Debug Info Version", FlagBehavior::Warning, version);
        if target.os == Os::Windows {
            let on = context.i32_type().const_int(1, false);
            module.add_basic_value_flag("CodeView", FlagBehavior::Warning, on);
        } else {
            let dwarf = context.i32_type().const_int(DWARF_VERSION, false);
            module.add_basic_value_flag("Dwarf Version", FlagBehavior::Warning, dwarf);
        }
        let unit_file = funcs
            .iter()
            .filter_map(first_span)
            .find_map(|span| sources.locate(span))
            .and_then(|at| sources.file(at.file));
        let (name, directory) = unit_file.map_or(("lilac", ""), |file| {
            (file.name.as_str(), file.directory.as_str())
        });
        let (builder, unit) = module.create_debug_info_builder(
            true,
            DWARFSourceLanguage::C,
            name,
            directory,
            concat!("lilac ", env!("CARGO_PKG_VERSION")),
            false,
            "",
            0,
            "",
            DWARFEmissionKind::Full,
            0,
            false,
            false,
            "",
            "",
        );
        Self {
            context,
            sources,
            builder,
            unit,
            files: std::cell::RefCell::new(HashMap::new()),
        }
    }

    /// The `DIFile` of `sources`' file `index`.
    fn file(&self, index: u32) -> Option<DIFile<'ctx>> {
        if let Some(file) = self.files.borrow().get(&index) {
            return Some(*file);
        }
        let source = self.sources.file(index)?;
        let file = self.builder.create_file(&source.name, &source.directory);
        self.files.borrow_mut().insert(index, file);
        Some(file)
    }

    /// Gives `function`, the body of `func`, its subprogram: at its first
    /// located line, named as in source. `None` for a function the
    /// compiler wrote or one with no line in a file on disk, which then
    /// has no debug information.
    pub(crate) fn begin(
        &self,
        func: &LirFunc,
        function: FunctionValue<'ctx>,
    ) -> Option<FunctionDebug<'ctx>> {
        if func.origin == LirOrigin::Compiler {
            return None;
        }
        let at = func
            .blocks
            .iter()
            .flat_map(|block| {
                block
                    .insts
                    .iter()
                    .map(lilac_ir::LirInst::span)
                    .chain(std::iter::once(block.term.span()))
            })
            .find_map(|span| self.sources.locate(span))?;
        let file = self.file(at.file)?;
        let signature = self
            .builder
            .create_subroutine_type(file, None, &[], DIFlags::ZERO);
        let local = matches!(function.get_linkage(), Linkage::Internal | Linkage::Private);
        let subprogram = self.builder.create_function(
            file.as_debug_info_scope(),
            self.sources.name(func.name.as_str()),
            Some(func.name.as_str()),
            file,
            at.line,
            signature,
            local,
            true,
            at.line,
            DIFlags::ZERO,
            false,
        );
        function.set_subprogram(subprogram);
        Some(FunctionDebug {
            subprogram,
            file: at.file,
            others: HashMap::new(),
        })
    }

    /// Where an instruction of `scope`'s function at `span` is: its line and
    /// column, or line 0 (code no line stands for) for a span in no file
    /// on disk.
    pub(crate) fn location(&self, scope: &mut FunctionDebug<'ctx>, span: Span) -> DILocation<'ctx> {
        let own = scope.subprogram.as_debug_info_scope();
        let Some(at) = self.sources.locate(span) else {
            return self
                .builder
                .create_debug_location(self.context, 0, 0, own, None);
        };
        let place = if at.file == scope.file {
            own
        } else if let Some(other) = scope.others.get(&at.file) {
            *other
        } else {
            let Some(file) = self.file(at.file) else {
                return self
                    .builder
                    .create_debug_location(self.context, 0, 0, own, None);
            };
            let block = self
                .builder
                .create_lexical_block(own, file, at.line, at.column)
                .as_debug_info_scope();
            scope.others.insert(at.file, block);
            block
        };
        self.builder
            .create_debug_location(self.context, at.line, at.column, place, None)
    }

    /// Ends the module's debug information, before it is checked.
    pub(crate) fn finish(&self) {
        let _ = self.unit;
        self.builder.finalize();
    }
}

/// The first span in `func`'s blocks that is not a dummy.
fn first_span(func: &LirFunc) -> Option<Span> {
    func.blocks
        .iter()
        .flat_map(|block| {
            block
                .insts
                .iter()
                .map(lilac_ir::LirInst::span)
                .chain(std::iter::once(block.term.span()))
        })
        .find(|span| !span.is_dummy())
}
