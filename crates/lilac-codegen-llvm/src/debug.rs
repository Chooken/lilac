//! Debug information: a `DISubprogram` per function of the program and a
//! location on each instruction, from the LIR's spans through
//! [`DebugSources`]. Windows gets `CodeView` (a PDB at link time), every
//! other target DWARF.

use std::cell::RefCell;

use inkwell::context::Context;
use inkwell::debug_info::{
    AsDIScope, DICompileUnit, DIFile, DIFlags, DIFlagsConstants, DILocation, DIScope, DISubprogram,
    DIType, DWARFEmissionKind, DWARFSourceLanguage, DebugInfoBuilder,
};
use inkwell::module::{FlagBehavior, Linkage, Module};
use inkwell::values::FunctionValue;
use inkwell::values::{InstructionOpcode, InstructionValue, PointerValue};
use inkwell::AddressSpace;
use lilac_ir::debug::DebugSources;
use lilac_ir::{LirFunc, LirLayoutKind, LirModule, LirOrigin, LirTy, PlaceName};
use lilac_span::hash::{HashMap, HashSet};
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
    files: RefCell<HashMap<u32, DIFile<'ctx>>>,
    /// The module, whose layouts the types are built from.
    lir: &'a LirModule,
    target: Target,
    /// Each type built, by its LIR type.
    types: RefCell<HashMap<LirTy, DIType<'ctx>>>,
    /// The layouts being built, so one reached again through a `ref` is
    /// a forward declaration.
    building: RefCell<HashSet<String>>,
    /// Whether variables stay in memory ([`Debug::keep_in_memory`]).
    keeps_variables: bool,
}

/// `DW_ATE_float`.
const FLOAT: u32 = 0x04;
/// `DW_ATE_unsigned`.
const UNSIGNED: u32 = 0x07;

/// One function's debug scope: its subprogram, its file and, for an
/// instruction from another file (a `=>` body lowering placed here), a
/// block in that file.
pub(crate) struct FunctionDebug<'ctx> {
    subprogram: DISubprogram<'ctx>,
    file: u32,
    /// The line it starts at.
    line: u32,
    others: HashMap<u32, DIScope<'ctx>>,
    /// The blocks inside it that hold variables, the outer ones first.
    blocks: Vec<(Span, DIScope<'ctx>)>,
}

impl<'ctx> FunctionDebug<'ctx> {
    /// The innermost scope around `span`, a place in the function's file.
    fn around(&self, span: Span) -> DIScope<'ctx> {
        let mut blocks = self.blocks.iter().rev();
        blocks
            .find(|(block, _)| is_inside(span, *block))
            .map_or(self.subprogram.as_debug_info_scope(), |(_, scope)| *scope)
    }
}

/// Whether `span` starts in `block`.
fn is_inside(span: Span, block: Span) -> bool {
    span.file == block.file && block.lo <= span.lo && span.lo < block.hi
}

impl<'ctx, 'a> Debug<'ctx, 'a> {
    /// Starts `module`'s debug information for `target`, its unit named after
    /// `unit_file`.
    pub(crate) fn new(
        context: &'ctx Context,
        module: &Module<'ctx>,
        target: Target,
        sources: &'a DebugSources,
        lir: &'a LirModule,
        unit_file: Option<&lilac_ir::debug::DebugFile>,
        keeps_variables: bool,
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
            files: RefCell::new(HashMap::default()),
            lir,
            target,
            types: RefCell::new(HashMap::default()),
            building: RefCell::new(HashSet::default()),
            keeps_variables,
        }
    }

    /// The debug type of `ty`, built once: a scalar as LIR spells it, a
    /// `ref` as a pointer, a layout as its structure, either or union under
    /// the type's name as written, an array as one.
    fn ty(&self, ty: &LirTy) -> DIType<'ctx> {
        if let Some(found) = self.types.borrow().get(ty) {
            return *found;
        }
        let built = self.build(ty);
        if !matches!(ty, LirTy::Named(name) if self.building.borrow().contains(name)) {
            self.types.borrow_mut().insert(ty.clone(), built);
        }
        built
    }

    /// The name a debugger shows for the layout `name`: as written, but on
    /// Windows spelled as C++ ([`lilac_ir::natvis`]).
    fn shown(&self, name: &str) -> String {
        let written = self.sources.type_name(name);
        if self.target.os == Os::Windows {
            lilac_ir::natvis::spelling(written)
        } else {
            written.to_owned()
        }
    }

    /// Bits from bytes, for sizes and offsets.
    fn bits(bytes: u64) -> u64 {
        bytes.saturating_mul(8)
    }

    /// An alignment in bits.
    fn align_bits(bytes: u64) -> u32 {
        u32::try_from(bytes.saturating_mul(8)).unwrap_or(0)
    }

    fn basic(&self, name: &str, bits: u64, encoding: u32) -> DIType<'ctx> {
        match self
            .builder
            .create_basic_type(name, bits, encoding, DIFlags::ZERO)
        {
            Ok(basic) => basic.as_type(),
            Err(_) => self.opaque(name),
        }
    }

    /// A type with no members a debugger can show: `#unknown`, a function.
    fn opaque(&self, name: &str) -> DIType<'ctx> {
        self.builder
            .create_struct_type(
                self.unit.get_file().as_debug_info_scope(),
                name,
                self.unit.get_file(),
                0,
                0,
                8,
                DIFlags::FWD_DECL,
                None,
                &[],
                0,
                None,
                name,
            )
            .as_type()
    }

    fn build(&self, ty: &LirTy) -> DIType<'ctx> {
        let size = lilac_ir::size_align(&self.lir.layouts, ty, &self.target);
        match ty {
            LirTy::Bit(width) => self.basic(&format!("@bit{width}"), u64::from(*width), UNSIGNED),
            LirTy::BitNative => {
                let bits = if self.target.arch.is_64_bit() { 64 } else { 32 };
                self.basic("@bit_native", bits, UNSIGNED)
            }
            LirTy::FBit(width) => self.basic(&format!("@fbit{width}"), u64::from(*width), FLOAT),
            LirTy::Ref(pointee) => {
                let bits = if self.target.arch.is_64_bit() { 64 } else { 32 };
                let target = match pointee.as_ref() {
                    LirTy::Named(name) if name == "unknown" => self.opaque("unknown"),
                    other => self.ty(other),
                };
                self.builder
                    .create_pointer_type(
                        "ref",
                        target,
                        bits,
                        Self::align_bits(bits / 8),
                        AddressSpace::default(),
                    )
                    .as_type()
            }
            // A debugger shows a vector's lanes as it does an array's elements.
            LirTy::Array(element, count) | LirTy::Vector(element, count) => {
                let element = self.ty(element);
                let (bits, align) = size.map_or((0, 8), |size| {
                    (Self::bits(size.size), Self::align_bits(size.align))
                });
                let count = i64::try_from(*count).unwrap_or(i64::MAX);
                self.builder
                    .create_array_type(element, bits, align, std::slice::from_ref(&(0..count)))
                    .as_type()
            }
            LirTy::Named(name) => self.layout(name),
        }
    }

    /// A module or builtin layout as a structure (an either as its tag and
    /// a union of its payloads) or a union.
    fn layout(&self, name: &str) -> DIType<'ctx> {
        let shown = &self.shown(name);
        // Reached again through a `ref`, maybe one to an array of it.
        if self.building.borrow().contains(name) {
            return self.opaque(shown);
        }
        let Some(layout) = lilac_ir::layout_of(
            &self.lir.layouts,
            &LirTy::Named(name.to_owned()),
            &self.target,
        ) else {
            return self.opaque(shown);
        };
        self.building.borrow_mut().insert(name.to_owned());
        let size = Self::bits(layout.size);
        let align = Self::align_bits(layout.align);
        let built = match layout.kind {
            LirLayoutKind::Struct => {
                let members: Vec<DIType<'ctx>> = layout
                    .fields
                    .iter()
                    .map(|field| self.member(field, field.offset))
                    .collect();
                self.structure(shown, size, align, &members, name)
            }
            LirLayoutKind::Union => {
                let members: Vec<DIType<'ctx>> = layout
                    .fields
                    .iter()
                    .map(|field| self.member(field, 0))
                    .collect();
                self.union(shown, size, align, &members, name)
            }
            LirLayoutKind::Tagged => {
                let mut members = Vec::new();
                if let Some((tag, payloads)) = layout.fields.split_first() {
                    members.push(self.member(tag, tag.offset));
                    if let Some(offset) = payloads.first().map(|field| field.offset) {
                        let fields: Vec<DIType<'ctx>> =
                            payloads.iter().map(|field| self.member(field, 0)).collect();
                        let bits = Self::bits(layout.size.saturating_sub(offset));
                        let unique = format!("{name}.payload");
                        let union =
                            self.union(&format!("{shown}::payload"), bits, align, &fields, &unique);
                        members.push(self.field("payload", bits, align, offset, union));
                    }
                }
                self.structure(shown, size, align, &members, name)
            }
        };
        self.building.borrow_mut().remove(name);
        built
    }

    /// `field` as a member at `offset` bytes.
    fn member(&self, field: &lilac_ir::LirField, offset: u64) -> DIType<'ctx> {
        let ty = self.ty(&field.ty);
        let size = lilac_ir::size_align(&self.lir.layouts, &field.ty, &self.target);
        let (bits, align) = size.map_or((0, 8), |size| {
            (Self::bits(size.size), Self::align_bits(size.align))
        });
        self.field(&field.name, bits, align, offset, ty)
    }

    /// A member `name` of `ty`, `bits` long, at `offset` bytes.
    fn field(
        &self,
        name: &str,
        bits: u64,
        align: u32,
        offset: u64,
        ty: DIType<'ctx>,
    ) -> DIType<'ctx> {
        let file = self.unit.get_file();
        self.builder
            .create_member_type(
                file.as_debug_info_scope(),
                name,
                file,
                0,
                bits,
                align,
                Self::bits(offset),
                DIFlags::ZERO,
                ty,
            )
            .as_type()
    }

    fn union(
        &self,
        shown: &str,
        size: u64,
        align: u32,
        members: &[DIType<'ctx>],
        unique: &str,
    ) -> DIType<'ctx> {
        let file = self.unit.get_file();
        self.builder
            .create_union_type(
                file.as_debug_info_scope(),
                shown,
                file,
                0,
                size,
                align,
                DIFlags::ZERO,
                members,
                0,
                unique,
            )
            .as_type()
    }

    fn structure(
        &self,
        shown: &str,
        size: u64,
        align: u32,
        members: &[DIType<'ctx>],
        unique: &str,
    ) -> DIType<'ctx> {
        let file = self.unit.get_file();
        self.builder
            .create_struct_type(
                file.as_debug_info_scope(),
                shown,
                file,
                0,
                size,
                align,
                DIFlags::ZERO,
                None,
                members,
                0,
                None,
                unique,
            )
            .as_type()
    }

    /// The variables of `func` that the source named.
    pub(crate) fn variables(&self, func: &LirFunc) -> &[lilac_ir::debug::LirVariable] {
        self.sources.variables(func.name.as_str())
    }

    /// Declares `func`'s variables, held at `places`, in `scope`: each
    /// parameter and local the source named, with its type, so a debugger
    /// shows them. The declarations go after the entry block's
    /// allocations.
    pub(crate) fn declare_variables(
        &self,
        scope: &mut FunctionDebug<'ctx>,
        func: &LirFunc,
        function: inkwell::values::FunctionValue<'ctx>,
        places: &HashMap<PlaceName, PointerValue<'ctx>>,
        types: &HashMap<PlaceName, LirTy>,
    ) {
        let variables = self.variables(func);
        if variables.is_empty() {
            return;
        }
        let Some(entry) = function.get_first_basic_block() else {
            return;
        };
        let mut before = entry.get_first_instruction();
        while let Some(instruction) = before {
            if instruction.get_opcode() != InstructionOpcode::Alloca {
                break;
            }
            before = instruction.get_next_instruction();
        }
        let Some(before) = before else {
            return;
        };
        let Some(file) = self.file(scope.file) else {
            return;
        };
        for variable in variables {
            let (Some(storage), Some(ty)) =
                (places.get(&variable.place), types.get(&variable.place))
            else {
                continue;
            };
            let line = self
                .sources
                .locate(variable.span)
                .filter(|at| at.file == scope.file)
                .map_or(0, |at| at.line);
            let ty = self.ty(ty);
            let own = scope
                .blocks
                .iter()
                .find(|(block, _)| Some(*block) == variable.block)
                .map_or(scope.subprogram.as_debug_info_scope(), |(_, block)| *block);
            let info = match variable.argument {
                Some(argument) => self.builder.create_parameter_variable(
                    own,
                    &variable.name,
                    argument,
                    file,
                    line,
                    ty,
                    true,
                    DIFlags::ZERO,
                ),
                None => self.builder.create_auto_variable(
                    own,
                    &variable.name,
                    file,
                    line,
                    ty,
                    true,
                    DIFlags::ZERO,
                    0,
                ),
            };
            let at = self
                .builder
                .create_debug_location(self.context, line, 0, own, None);
            self.builder
                .insert_declare_before_instruction(*storage, Some(info), None, at, before);
            // A parameter is the caller's already. A `=>` function's variables are
            // part of the function around it, which is the point of it.
            // An optimized program is to be quick, as it is without debug information.
            let is_kept = self.keeps_variables && !func.inline;
            let own = storage.as_instruction().filter(|_| is_kept);
            if let Some(next) = own.and_then(InstructionValue::get_next_instruction) {
                self.keep_in_memory(*storage, next, at);
            }
        }
    }

    /// Keeps the variable at `storage` in memory: an empty line of assembly before
    /// `before` that is given its address, so that no pass puts it in a register, where a
    /// debugger could lose it. It is no instruction in the program.
    fn keep_in_memory(
        &self,
        storage: PointerValue<'ctx>,
        before: InstructionValue<'ctx>,
        at: inkwell::debug_info::DILocation<'ctx>,
    ) {
        let builder = self.context.create_builder();
        builder.position_before(&before);
        builder.set_current_debug_location(at);
        let ty = self
            .context
            .void_type()
            .fn_type(&[storage.get_type().into()], false);
        let nothing = self.context.create_inline_asm(
            ty,
            String::new(),
            "r".to_owned(),
            true,
            false,
            None,
            false,
        );
        crate::lower::checked(
            builder.build_indirect_call(ty, nothing, &[storage.into()], ""),
            "a variable's place",
        );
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
        let slots = self.slots(func);
        let signature = self
            .builder
            .create_subroutine_type(file, None, &slots, DIFlags::ZERO);
        let local = matches!(function.get_linkage(), Linkage::Internal | Linkage::Private);
        let subprogram = self.builder.create_function(
            file.as_debug_info_scope(),
            self.sources.name(func.name.as_str()),
            Some(&crate::elf::symbol(func, self.target)),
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
        let mut scope = FunctionDebug {
            subprogram,
            file: at.file,
            line: at.line,
            others: HashMap::default(),
            blocks: Vec::new(),
        };
        self.add_blocks(&mut scope, func, file);
        Some(scope)
    }

    /// The types that tell `func` from others of its name: `CodeView` knows an inlined function by
    /// its name and its type alone, so two that have both would have one place in the source. DWARF
    /// has an entry for each. Only hooks have overloads, and only closures have no name of their
    /// own, so a generic function of one shares its name with that of another: `run[closure]`. The type of any other function would only make the PDB larger.
    ///
    /// The outs are addresses, as LIR passes them. As the result, a debugger would look for one
    /// where C returns it.
    fn slots(&self, func: &LirFunc) -> Vec<DIType<'ctx>> {
        let symbol = func.name.as_str();
        let shares_name = symbol.contains('@') || symbol.contains("closure");
        if self.target.os != Os::Windows || !shares_name {
            return Vec::new();
        }
        let ins = func.ins.iter().map(|(_, ty)| self.slot(ty));
        let outs = func
            .outs
            .iter()
            .map(|(_, ty)| self.ty(&LirTy::Ref(Box::new(ty.clone()))));
        ins.chain(outs).collect()
    }

    /// The type of a parameter. An array is the address of its first element: Microsoft's reader
    /// ends with a crash on some of those in a function's type (rust-lang/rust#42800).
    fn slot(&self, ty: &LirTy) -> DIType<'ctx> {
        match ty {
            LirTy::Array(element, _) => self.ty(&LirTy::Ref(element.clone())),
            _ => self.ty(ty),
        }
    }

    /// Gives each block of `func` that holds variables a scope of its own,
    /// so two of one name are told apart.
    fn add_blocks(&self, scope: &mut FunctionDebug<'ctx>, func: &LirFunc, file: DIFile<'ctx>) {
        let variables = self.sources.variables(func.name.as_str());
        let mut spans: Vec<Span> = variables.iter().filter_map(|found| found.block).collect();
        // An outer one starts first, and ends last.
        spans.sort_by_key(|span| (span.lo, std::cmp::Reverse(span.hi)));
        spans.dedup();
        for span in spans {
            let at = self.sources.locate(span);
            let Some(at) = at.filter(|at| at.file == scope.file) else {
                continue;
            };
            let block = self
                .builder
                .create_lexical_block(scope.around(span), file, at.line, at.column)
                .as_debug_info_scope();
            scope.blocks.push((span, block));
        }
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
            scope.around(span)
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

    /// Where a function sets up its memory: its start. At the declaration of
    /// each local, a breakpoint there would stop before the function has run.
    pub(crate) fn entry_location(&self, scope: &FunctionDebug<'ctx>) -> DILocation<'ctx> {
        let own = scope.subprogram.as_debug_info_scope();
        self.builder
            .create_debug_location(self.context, scope.line, 0, own, None)
    }

    /// Ends the module's debug information, before it is checked.
    pub(crate) fn finish(&self) {
        let _ = self.unit;
        self.builder.finalize();
    }
}

/// The first span in `func`'s blocks that is not a dummy.
pub(crate) fn first_span(func: &LirFunc) -> Option<Span> {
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
