//! LLVM backend behind [`Backend`].
//!
//! Type/layout/data/place lowering, the value, memory, conversion, constant,
//! and arithmetic instruction bodies, calls (direct/indirect/builtin), and
//! control flow and terminators live in the `lower` module. The fixed
//! in-module builtin runtime is emitted by the `runtime` module. This crate is
//! the ONLY one allowed to link LLVM (enforced by CI grep gate).

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Barrier, Once};

use inkwell::context::Context;
use inkwell::module::Module;
use inkwell::passes::PassBuilderOptions;
use inkwell::targets::{
    CodeModel, FileType, InitializationConfig, RelocMode, TargetMachine, TargetTriple,
};
use inkwell::OptimizationLevel;

use lilac_codegen::{Backend, CodegenStep, Entry, HasObject, MadeFrom, Object, OptLevel, Origin};
use lilac_error::Emitter;
use lilac_ir::{LirFunc, LirModule, Symbol};
use lilac_span::hash::{Fingerprint, HashSet, QuickHasher};
use lilac_target::{Cpu, Os, Target};

mod abi;
mod address;
mod assembly;
mod debug;
mod elf;
mod float;
mod inlining;
mod library;
mod lower;
mod native;
mod parts;
mod reads;
mod runtime;
mod threads;

/// LLVM backend for a fixed target and optimization level.
#[derive(Debug)]
pub struct LlvmBackend {
    target: Target,
    optimize: OptLevel,
    code_model: Option<lilac_target::CodeModel>,
    frame_pointers: bool,
    cpu: Cpu,
    /// A shared library's visible names (`build.emit = "library"`), its
    /// own `export`s' C symbols; `None` for a program.
    library: Option<Vec<String>>,
    /// Whether to check the LLVM module before passes run (`with_verify`).
    verify: bool,
    /// How many parts to write a module in (`with_parts`); `None` decides
    /// by the module's size.
    parts: Option<usize>,
    /// Where the module's spans point, when it is written with debug
    /// information (`with_debug`).
    debug: Option<Arc<lilac_ir::debug::DebugSources>>,
}

/// Registers LLVM's targets once, before any thread builds a module.
static TARGETS: Once = Once::new();

impl LlvmBackend {
    /// Creates the backend for `target` at `optimize`.
    #[must_use]
    pub fn new(target: Target, optimize: OptLevel) -> Self {
        Self {
            target,
            optimize,
            code_model: None,
            frame_pointers: false,
            cpu: Cpu::Baseline,
            library: None,
            verify: true,
            parts: None,
            debug: None,
        }
    }

    /// The backend writing debug information from `sources`: lines for
    /// every function of the program (`crate::debug`).
    #[must_use]
    pub fn with_debug(mut self, sources: Option<Arc<lilac_ir::debug::DebugSources>>) -> Self {
        self.debug = sources;
        self
    }

    /// The backend writing an object in `parts` parts (`crate::parts`), or
    /// as many as the module's size asks for when `None`.
    #[must_use]
    pub fn with_parts(mut self, parts: Option<usize>) -> Self {
        self.parts = parts;
        self
    }

    /// How many parts [`Backend::emit_objects`] writes `lir` in. A shared
    /// library on ELF is one: its parts could not name each other's
    /// functions (`library::hide`).
    fn part_count(&self, lir: &LirModule) -> usize {
        if self.library.is_some() && elf::is_elf(self.target) {
            return 1;
        }
        match self.parts {
            Some(count) => count.max(1),
            None if self.optimize == OptLevel::O0 => parts::automatic_count(lir),
            // Each part's copies of the others' functions make a program larger.
            None if self.optimize == OptLevel::Os => 1,
            None => parts::optimized::automatic_count(lir),
        }
    }

    /// The backend checking its LLVM module (`Module::verify`) only when
    /// `verify` is set. The check finds the compiler's mistakes, so a
    /// release compiler skips it unless asked (`Config::verify_ir`).
    #[must_use]
    pub fn with_verify(mut self, verify: bool) -> Self {
        self.verify = verify;
        self
    }

    /// The backend for a shared library whose only visible names are
    /// `exports` (C symbols; `Session::exports`): every other definition
    /// is hidden, and thread-local slots take the model a library loaded
    /// at run time may use.
    #[must_use]
    pub fn as_library(mut self, exports: Vec<String>) -> Self {
        self.library = Some(exports);
        self
    }

    /// The backend with `model` as its code model (`build.code-model`);
    /// `None` is the target's default.
    #[must_use]
    pub fn with_code_model(mut self, model: Option<lilac_target::CodeModel>) -> Self {
        self.code_model = model;
        self
    }

    /// Whether every function keeps where its caller is
    /// (`build.frame-pointers`), so that who stops a thread can follow the
    /// calls with no table of the program.
    #[must_use]
    pub fn with_frame_pointers(mut self, keeps: bool) -> Self {
        self.frame_pointers = keeps;
        self
    }

    /// The backend writing code for `cpu` (`build.cpu`), which has to fit the
    /// target ([`Cpu::fits`]).
    #[must_use]
    pub fn with_cpu(mut self, cpu: Cpu) -> Self {
        self.cpu = cpu;
        self
    }

    /// LLVM's name for the processor to write code for, and the features to
    /// add to it.
    fn processor(&self) -> (String, String) {
        let ours = self.target.baseline_features();
        match self.cpu {
            Cpu::Baseline => (self.target.arch.baseline_cpu().to_owned(), ours.to_owned()),
            Cpu::Named(name) => (name.to_owned(), ours.to_owned()),
            Cpu::Native => {
                let text = |text: inkwell::support::LLVMString| text.to_string();
                let name = text(TargetMachine::get_host_cpu_name());
                let mut features = text(TargetMachine::get_host_cpu_features());
                if !ours.is_empty() {
                    features = format!("{features},{ours}");
                }
                (name, features)
            }
        }
    }

    /// The codegen [`OptLevel`]'s optimization level and new-pass-manager
    /// pipeline, together. `O0` inlines what is marked `alwaysinline` (`=>` functions
    /// and leaves such as `@spin_hint`), then puts temporaries in registers (`sroa`),
    /// which makes a program several times quicker and is paid for by the
    /// machine code there no longer is. That runs before the inlining too, so that
    /// what is copied is small already. Variables stay in memory, for a debugger
    /// (`crate::debug`). Every other level builds LLVM's `default<O*>` pipeline.
    fn optimize_settings(&self) -> (OptimizationLevel, &'static str) {
        match self.optimize {
            OptLevel::O0 => (
                OptimizationLevel::None,
                "function(sroa),always-inline,function(sroa)",
            ),
            OptLevel::O1 => (OptimizationLevel::Less, "default<O1>"),
            OptLevel::O2 => (OptimizationLevel::Default, "default<O2>"),
            OptLevel::O3 => (OptimizationLevel::Aggressive, "default<O3>"),
            OptLevel::Os => (OptimizationLevel::Default, "default<Os>"),
        }
    }

    /// How the pass pipeline runs. LLVM's pass that joins scalar operations
    /// into vector ones (SLP) is off: Lilac's functions pass structures in
    /// memory, where joining the writes of two fields makes the reads after
    /// them wait. Without it `bench/math` is 8% faster and a 4 by 4 matrix
    /// product 20% or more. Loops still become vector ones.
    fn pass_options() -> PassBuilderOptions {
        let options = PassBuilderOptions::create();
        options.set_loop_slp_vectorization(false);
        options
    }

    /// Builds an empty module carrying the target triple and data layout, and
    /// returns it with the target machine the pass pipeline needs. Lowering
    /// populates the module; [`Self::build_module`] verifies and optimizes it.
    fn prepare_module<'ctx>(
        &self,
        context: &'ctx Context,
        reloc: RelocMode,
    ) -> Result<(Module<'ctx>, TargetMachine), String> {
        let module = context.create_module("lilac");
        let triple = TargetTriple::create(&self.target.to_triple());
        module.set_triple(&triple);

        TARGETS.call_once(|| {
            inkwell::targets::Target::initialize_all(&InitializationConfig::default());
        });
        let llvm = inkwell::targets::Target::from_triple(&triple)
            .map_err(|e| format!("unknown target triple `{}`: {e}", self.target.to_triple()))?;
        let (optimize, _) = self.optimize_settings();
        let (cpu, features) = self.processor();
        let model = match self.code_model {
            None => CodeModel::Default,
            Some(lilac_target::CodeModel::Small) => CodeModel::Small,
            Some(lilac_target::CodeModel::Kernel) => CodeModel::Kernel,
            Some(lilac_target::CodeModel::Medium) => CodeModel::Medium,
            Some(lilac_target::CodeModel::Large) => CodeModel::Large,
        };
        let machine: TargetMachine = llvm
            .create_target_machine(&triple, &cpu, &features, optimize, reloc, model)
            .ok_or_else(|| {
                let triple = self.target.to_triple();
                format!("failed to create target machine for `{triple}`")
            })?;
        module.set_data_layout(&machine.get_target_data().get_data_layout());

        Ok((module, machine))
    }

    /// Lowers, verifies and optimizes `lir` into a fresh LLVM module, calling
    /// `on_step` before each step (`Optimize` at `O0` too, which only
    /// inlines). Shared by [`Backend::emit_llvm`], which shows every function,
    /// and [`Backend::emit_object`], whose functions are the program's own
    /// (`private`: [`keep_private`]).
    fn build_module<'ctx>(
        &self,
        context: &'ctx Context,
        lir: &LirModule,
        reloc: RelocMode,
        entry: Entry,
        private: bool,
        on_step: &mut dyn FnMut(CodegenStep),
    ) -> Result<(Module<'ctx>, TargetMachine), String> {
        let (module, machine) = self.lower_module(context, lir, reloc, entry, on_step)?;
        if private && self.optimize != OptLevel::O0 {
            keep_private(&module, lir);
        }
        if private {
            self.guide_inlining(context, &module, lir, &self.unlikely(lir));
        } else {
            inlining::set_aside_unlikely(context, &module, lir, &self.unlikely(lir));
        }
        let pipeline = self.optimize_settings().1;
        on_step(CodegenStep::Optimize);
        module
            .run_passes(pipeline, &machine, Self::pass_options())
            .map_err(|e| format!("optimization pipeline `{pipeline}` failed: {e}"))?;
        Ok((module, machine))
    }

    /// Lowers and verifies `lir`, before any pass.
    fn lower_module<'ctx>(
        &self,
        context: &'ctx Context,
        lir: &LirModule,
        reloc: RelocMode,
        entry: Entry,
        on_step: &mut dyn FnMut(CodegenStep),
    ) -> Result<(Module<'ctx>, TargetMachine), String> {
        on_step(CodegenStep::Lower);
        let index = lower::Index::of(lir);
        let (module, machine) = self.lowered(context, (lir, &index), reloc, entry, None)?;
        if self.verify {
            on_step(CodegenStep::Verify);
            verified(&module)?;
        }
        Ok((module, machine))
    }

    /// `lir` lowered into a fresh module, all of it or one `part`.
    fn lowered<'ctx, 'a>(
        &'a self,
        context: &'ctx Context,
        (lir, index): (&'a LirModule, &'a lower::Index<'a>),
        reloc: RelocMode,
        entry: Entry,
        part: Option<parts::Part<'a>>,
    ) -> Result<(Module<'ctx>, TargetMachine), String> {
        let (module, machine) = self.prepare_module(context, reloc)?;
        let first = part.as_ref().is_none_or(parts::Part::is_first);
        let mut lower = lower::Lower::new(context, module, lir, index, self.target)
            .with_features(self.cpu.features(self.target.arch));
        if self.optimize == OptLevel::O0 {
            lower = lower.zero_with_stores();
        }
        if self.library.is_some() {
            lower = lower.for_library();
        }
        if let Some(part) = part {
            lower = lower.for_part(part);
        }
        if let Some(sources) = self.debug.as_deref() {
            lower = lower.with_debug(sources, self.optimize == OptLevel::O0);
        }
        if let Err(diagnostic) = lower.run(entry) {
            return Err(lilac_error::EmitterHuman::new()
                .render(&diagnostic, &lilac_span::SourceMap::default()));
        }
        let native = lower.native_int();
        let module = lower.into_module();
        if first && entry == Entry::Native {
            native::define(context, &module, self.target, native);
        }
        if self.target.os == Os::None && self.target.arch == lilac_target::Arch::X86_64 {
            native::no_red_zone(context, &module);
        }
        if self.target.os == Os::Windows {
            native::say_how_to_unwind(context, &module);
        }
        if self.frame_pointers {
            native::keep_frame_pointers(context, &module);
        }
        if let Some(exports) = &self.library {
            library::hide(&module, self.target, lir, exports, first);
        }
        Ok((module, machine))
    }

    /// Writes `lir` in `count` parts on several threads (`crate::parts`), but
    /// those `has` has from before. The threads meet between the steps, so
    /// `on_step` (called here, on this thread) times each step across all of
    /// them.
    fn emit_parts(
        &self,
        lir: &LirModule,
        entry: Entry,
        count: usize,
        has: &HasObject<'_>,
        on_step: &mut dyn FnMut(CodegenStep),
    ) -> Result<Vec<Object>, String> {
        on_step(CodegenStep::Lower);
        let index = lower::Index::of(lir);
        let shares = parts::shares(self.plan(lir, count));
        let program = reads::Program {
            lir,
            index: &index,
            debug: self.debug.as_deref(),
            unlikely: &self.unlikely(lir),
        };
        let common = program.common(&self.settings(entry));
        let barrier = Barrier::new(shares.len() + 1);
        let steps = || parts::Steps::new(&barrier);
        let mut objects = std::thread::scope(|scope| {
            let threads: Vec<_> = shares
                .into_iter()
                .map(|share| {
                    let steps = steps();
                    let program = (program, common);
                    scope.spawn(move || self.emit_share(program, entry, share, has, steps))
                })
                .collect();
            let mut steps = steps();
            steps.meet();
            if self.verify {
                on_step(CodegenStep::Verify);
            }
            steps.meet();
            on_step(CodegenStep::Optimize);
            steps.meet();
            on_step(CodegenStep::Emit);

            let mut objects = Vec::new();
            for thread in threads {
                let panicked = |_| Err("a codegen thread panicked".to_owned());
                objects.extend(thread.join().unwrap_or_else(panicked)?);
            }
            Ok::<_, String>(objects)
        })?;
        objects.sort_by_key(|(index, _)| *index);
        Ok(objects.into_iter().map(|(_, object)| object).collect())
    }

    /// The functions an optimized build of `lir` keeps out of the way; a debug build
    /// inlines nothing it could keep them from.
    fn unlikely<'a>(&self, lir: &'a LirModule) -> HashSet<&'a Symbol> {
        if self.optimize == OptLevel::O0 {
            return HashSet::default();
        }
        inlining::called_only_unlikely(lir)
    }

    /// Tells LLVM what an optimized build inlines beyond its own rules.
    fn guide_inlining(
        &self,
        context: &Context,
        module: &Module<'_>,
        lir: &LirModule,
        unlikely: &HashSet<&Symbol>,
    ) {
        inlining::set_aside_unlikely(context, module, lir, unlikely);
        if matches!(self.optimize, OptLevel::O2 | OptLevel::O3) {
            inlining::inline_small_passers(context, module, lir);
        }
    }

    /// The `count` parts of `lir`, as the mode wants them.
    fn plan<'a>(&self, lir: &'a LirModule, count: usize) -> Vec<parts::Part<'a>> {
        if self.optimize == OptLevel::O0 {
            parts::plan(lir, count, |func| self.home(func))
        } else {
            parts::optimized::plan(lir, count)
        }
    }

    /// Which part `func` goes in: one answer for the functions of a source
    /// file, whatever else is in the program. Without debug information
    /// nothing says which file that is, and each function has its own.
    fn home(&self, func: &LirFunc) -> u64 {
        let sources = self.debug.as_deref();
        let file = sources.and_then(|sources| {
            let at = sources.locate(debug::first_span(func)?)?;
            sources.file(at.file)
        });
        let mut hasher = QuickHasher::default();
        match file {
            Some(file) => (&file.directory, &file.name).hash(&mut hasher),
            None => func.name.as_str().hash(&mut hasher),
        }
        hasher.finish()
    }

    /// The objects of one thread's `share`, with their numbers. It meets the
    /// other threads after lowering, checking and the passes
    /// ([`parts::Steps`]), even after an error.
    fn emit_share(
        &self,
        (program, common): (reads::Program<'_>, Fingerprint),
        entry: Entry,
        share: Vec<parts::Part<'_>>,
        has: &HasObject<'_>,
        mut steps: parts::Steps<'_>,
    ) -> Result<Vec<(usize, Object)>, String> {
        let contexts: Vec<Context> = share.iter().map(|_| Context::create()).collect();
        let mut kept = Vec::new();
        let mut made = Vec::new();
        for (part, context) in share.into_iter().zip(&contexts) {
            let index = part.index;
            let reads = (!part.is_first()).then(|| program.made_from(&part, common));
            let before = reads.and_then(|reads| has(index, MadeFrom::Reads(reads)));
            if let Some(origin) = before.filter(|_| !self.verify) {
                kept.push((index, Object::Kept(origin)));
                continue;
            }

            let from = (program.lir, program.index);
            let (module, machine) =
                self.lowered(context, from, self.object_reloc(), entry, Some(part))?;
            self.guide_inlining(context, &module, program.lir, program.unlikely);
            elf::spell_symbols(&module, program.lir, self.target);
            let code = self.code(&module, &machine);
            if before.is_some_and(|before| before.code != code) {
                return Err(format!(
                    "part {index} has other code, made from the same (`reads.rs` misses something)"
                ));
            }
            let origin = Origin { reads, code };
            if has(index, MadeFrom::Code(code)).is_some() {
                kept.push((index, Object::Kept(origin)));
            } else {
                made.push((index, origin, module, machine));
            }
        }
        steps.meet();

        if self.verify {
            for (_, _, module, _) in &made {
                verified(module)?;
            }
        }
        steps.meet();

        // Each part keeps the routines it may use; `globaldce` drops the ones
        // it does not.
        let pipeline = format!("{},globaldce", self.optimize_settings().1);
        for (_, _, module, machine) in &made {
            module
                .run_passes(&pipeline, machine, Self::pass_options())
                .map_err(|e| format!("optimization pipeline `{pipeline}` failed: {e}"))?;
        }
        steps.meet();

        let mut objects = kept;
        for (index, origin, module, machine) in made {
            if self.frame_pointers {
                native::set_frames_first(module.get_context(), &module);
            }
            let bytes = machine
                .write_to_memory_buffer(&module, FileType::Object)
                .map_err(|e| format!("object emission failed: {e}"))?;
            let bytes = bytes.as_slice().to_vec();
            objects.push((index, Object::Written(bytes, Some(origin))));
        }
        Ok(objects)
    }

    /// How it writes the code of a program entered through `entry`: all it was
    /// told but the program.
    fn settings(&self, entry: Entry) -> String {
        format!(
            "{} {:?} {:?} {} {:?} {:?} {:?} {:?} {}",
            self.target.to_triple(),
            self.optimize,
            self.code_model,
            self.frame_pointers,
            self.cpu,
            self.cpu.features(self.target.arch),
            self.library,
            entry,
            self.debug.is_some(),
        )
    }

    /// [`Origin::code`]: `module`'s code, before any pass, and how `machine` is
    /// told to write it.
    fn code(&self, module: &Module<'_>, machine: &TargetMachine) -> u128 {
        let settings = format!(
            "{:?} {} {} {:?} {:?} {} {:?}",
            machine.get_triple(),
            machine.get_cpu().to_string_lossy(),
            machine.get_feature_string().to_string_lossy(),
            self.optimize,
            self.code_model,
            self.frame_pointers,
            self.object_reloc(),
        );
        let code = module.write_bitcode_to_memory();
        let mut whole = Fingerprint::default();
        whole.add(settings.as_bytes());
        whole.add(code.as_slice());
        whole.finish()
    }

    /// The module assembly `lir`'s `assembly` functions make, and the
    /// source string of each of its lines (`None` for the directives
    /// around them): what [`Self::assemble`] checks.
    #[must_use]
    pub fn assembly_text(&self, lir: &LirModule) -> (String, Vec<Option<lilac_span::Span>>) {
        let mut text = String::new();
        let mut lines = Vec::new();
        for assembly in &lir.assembly {
            let own = assembly::text(self.target, assembly);
            let count = own.lines().count();
            lines.extend(std::iter::repeat_n(None, assembly::HEADER_LINES));
            lines.extend(assembly.lines.iter().map(|(_, span)| Some(*span)));
            lines.resize(
                lines.len() + count - assembly::HEADER_LINES - assembly.lines.len(),
                None,
            );
            text.push_str(&own);
        }
        (text, lines)
    }

    /// Assembles `text` on its own, in a fresh context. LLVM reports an
    /// assembler error through the context's handler, which here is its
    /// own: it prints `error: <inline asm>:LINE:COLUMN: …` and ends the
    /// process with 1, so run this in a process of its own
    /// (`lilac assemble-check`). In a context that has linked a module
    /// (`append_ir`) the error would not end it: inkwell's linking leaves
    /// its own handler installed.
    ///
    /// # Errors
    ///
    /// When no target machine or object can be made.
    pub fn assemble(&self, text: &str) -> Result<(), String> {
        let context = Context::create();
        let (module, machine) = self.prepare_module(&context, RelocMode::Default)?;
        module.set_inline_assembly(text);
        machine
            .write_to_memory_buffer(&module, FileType::Object)
            .map(|_| ())
            .map_err(|e| format!("object emission failed: {e}"))
    }

    /// The relocation model for object files: position-independent on ELF
    /// targets (PIE is the default executable kind there), else the default.
    /// Textual IR does not record it.
    fn object_reloc(&self) -> RelocMode {
        if self.target.os == Os::Linux {
            RelocMode::PIC
        } else {
            RelocMode::Default
        }
    }
}

impl Backend for LlvmBackend {
    fn name(&self) -> &'static str {
        "llvm"
    }

    fn emit_object(
        &self,
        lir: &LirModule,
        entry: Entry,
        on_step: &mut dyn FnMut(CodegenStep),
    ) -> Result<Vec<u8>, String> {
        let context = Context::create();
        let (module, machine) =
            self.build_module(&context, lir, self.object_reloc(), entry, true, on_step)?;
        on_step(CodegenStep::Emit);
        elf::spell_symbols(&module, lir, self.target);
        if self.frame_pointers {
            native::set_frames_first(module.get_context(), &module);
        }
        let buffer = machine
            .write_to_memory_buffer(&module, FileType::Object)
            .map_err(|e| format!("object emission failed: {e}"))?;
        Ok(buffer.as_slice().to_vec())
    }

    fn emit_objects(
        &self,
        lir: &LirModule,
        entry: Entry,
        has: &HasObject<'_>,
        on_step: &mut dyn FnMut(CodegenStep),
    ) -> Result<Vec<Object>, String> {
        match self.part_count(lir) {
            1 => {
                let object = self.emit_object(lir, entry, on_step)?;
                Ok(vec![Object::Written(object, None)])
            }
            count => self.emit_parts(lir, entry, count, has, on_step),
        }
    }

    fn emit_llvm(&self, lir: &LirModule) -> Result<String, String> {
        let context = Context::create();
        let (module, _) = self.build_module(
            &context,
            lir,
            RelocMode::Default,
            Entry::CMain,
            false,
            &mut |_| {},
        )?;
        Ok(module.print_to_string().to_string())
    }
}

/// Makes each function of `lir` that `module` defines internal, so LLVM knows
/// every call of it: it inlines more, drops arguments nothing reads and
/// leaves out what nothing calls. What is called from outside is the
/// backend's own (the entry, an `export`'s C function, `memcpy`) and stays.
/// Only for a module that is a whole object: parts call each other's.
fn keep_private(module: &Module<'_>, lir: &LirModule) {
    for func in &lir.funcs {
        let defined = module
            .get_function(func.name.as_str())
            .filter(|function| function.count_basic_blocks() > 0);
        if let Some(function) = defined {
            function.set_linkage(inkwell::module::Linkage::Internal);
        }
    }
}

/// Checks `module` (`Module::verify`).
fn verified(module: &Module<'_>) -> Result<(), String> {
    module
        .verify()
        .map_err(|e| format!("module verification failed: {e}"))
}

#[cfg(test)]
mod tests {
    /// The target named `triple`.
    fn target(triple: &str) -> lilac_target::Target {
        lilac_target::Target::parse(triple).expect("a triple")
    }

    fn t(text: &str) -> lilac_ir::LirTy {
        lilac_ir::LirTy::parse(text).expect("type spelling")
    }

    use crate as lilac_codegen_llvm;
    use lilac_codegen::{
        Backend, CodegenStep, Entry, HasObject, MadeFrom, Object, OptLevel, Origin,
    };
    use lilac_ir::{
        ArithOp, ConvertOp, Leaf, LirAbi, LirBlock, LirCallee, LirConst, LirData, LirFunc, LirInst,
        LirModule, LirOperand, LirOrigin, LirTerm,
    };
    use lilac_span::Span;

    fn span() -> Span {
        Span::dummy()
    }

    /// A C struct of `(name, type)` fields on the tests' x86-64 targets.
    fn struct_layout(fields: &[(&str, &str)]) -> lilac_ir::LirLayout {
        lilac_ir::LirLayout::of_struct(
            fields
                .iter()
                .map(|(name, ty)| ((*name).to_owned(), t(ty)))
                .collect(),
            &lilac_span::hash::HashMap::<String, lilac_ir::LirLayout>::default(),
            &lilac_target::Target::default(),
        )
        .expect("a layout")
    }

    fn backend() -> lilac_codegen_llvm::LlvmBackend {
        lilac_codegen_llvm::LlvmBackend::new(target("x86_64-pc-windows-msvc"), OptLevel::O0)
    }

    /// The IR lowering writes, before any pass.
    fn emit(module: &LirModule) -> String {
        let context = inkwell::context::Context::create();
        let (module, _) = backend()
            .lower_module(
                &context,
                module,
                inkwell::targets::RelocMode::Default,
                Entry::CMain,
                &mut |_| {},
            )
            .expect("emits");
        module.print_to_string().to_string()
    }

    /// GNU `ld` reads an `@` in a symbol as a version, so an ELF object
    /// spells a hook's as `$`. A C function's is a version, and stays.
    #[test]
    fn elf_objects_spell_hooks_without_an_at_sign() {
        let mut module = all_leaves_module();
        module.funcs.push(func(
            "@add(mmEm)",
            &[],
            &[],
            vec![ret_block("entry", Vec::new())],
        ));
        let object = |triple: &str| {
            lilac_codegen_llvm::LlvmBackend::new(target(triple), OptLevel::O0)
                .emit_object(&module, Entry::CMain, &mut |_| {})
                .expect("emits")
        };
        let holds = |object: &[u8], symbol: &str| {
            object
                .windows(symbol.len())
                .any(|bytes| bytes == symbol.as_bytes())
        };

        let linux = object("x86_64-unknown-linux-gnu");
        assert!(holds(&linux, "$add(mmEm)"));
        assert!(!holds(&linux, "@add(mmEm)"));

        let windows = object("x86_64-pc-windows-msvc");
        assert!(holds(&windows, "@add(mmEm)"));

        let mut c = func("open@GLIBC_2.2.5", &[], &[], Vec::new());
        c.is_extern = true;
        c.abi = LirAbi::C;
        let linux = target("x86_64-unknown-linux-gnu");
        assert_eq!(crate::elf::symbol(&c, linux), "open@GLIBC_2.2.5");
    }

    /// A temporary of a debug build is in a register, not in memory.
    #[test]
    fn a_debug_build_keeps_no_temporaries_in_memory() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let mut insts = Vec::new();
        alloca(&mut insts, "temporary", "#bit32");
        for (src, dst) in [("in", "temporary"), ("temporary", "out")] {
            insts.push(LirInst::CopyPlace {
                src: lilac_ir::LirOperand::Place(src.into()),
                dst: dst.into(),
                span: span(),
            });
        }
        module.funcs.push(func(
            "copies",
            &[("in", "#bit32")],
            &[("out", "#bit32")],
            vec![ret_block("entry", insts)],
        ));
        let before = emit(&module);
        assert!(before.contains("%temporary = alloca"), "{before}");
        // It is written before it is read, so it isn't zeroed.
        assert!(!before.contains("store i32 0"), "{before}");
        let text = backend().emit_llvm(&module).expect("emits");
        assert!(!text.contains("alloca"), "{text}");
    }

    /// Debug builds run no optimizations, but a `=>` function is no call.
    #[test]
    fn a_debug_build_inlines_what_is_marked() {
        let mut quick = func("quick", &[], &[], vec![ret_block("entry", Vec::new())]);
        quick.inline = true;
        let mut module = all_leaves_module();
        let mut insts = Vec::new();
        call(&mut insts, LirCallee::Func("quick".into()), &[], &[]);
        module.funcs.push(quick);
        module
            .funcs
            .push(func("caller", &[], &[], vec![ret_block("entry", insts)]));
        assert!(emit(&module).contains("call void @quick("));
        let text = backend().emit_llvm(&module).expect("emits");
        assert!(!text.contains("call void @quick("), "{text}");
    }

    /// Without optimizations LLVM calls `memset` for the smallest
    /// `llvm.memset`, so a debug build zeroes small places with stores; an
    /// optimized one keeps the `memset`, whatever the size.
    #[test]
    fn a_debug_build_zeroes_small_places_with_stores() {
        let zeroed = |size: &str, optimize: OptLevel| {
            let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
            let mut insts = Vec::new();
            alloca(&mut insts, "place", size);
            insts.push(LirInst::Zero {
                place: "place".into(),
                span: span(),
            });
            module.funcs.push(func(
                ".root.main",
                &[],
                &[],
                vec![ret_block("entry", insts)],
            ));
            let context = inkwell::context::Context::create();
            let (module, _) =
                lilac_codegen_llvm::LlvmBackend::new(target("x86_64-pc-windows-msvc"), optimize)
                    .lower_module(
                        &context,
                        &module,
                        inkwell::targets::RelocMode::Default,
                        Entry::CMain,
                        &mut |_| {},
                    )
                    .expect("lowers");
            module.print_to_string().to_string()
        };
        let small = zeroed("[7 x #bit8]", OptLevel::O0);
        for store in [
            "store i32 0, ptr %place, align 1",
            "store i16 0, ptr %",
            "store i8 0, ptr %",
        ] {
            assert!(small.contains(store), "no `{store}` in:\n{small}");
        }
        assert!(!small.contains("llvm.memset"), "{small}");
        assert!(zeroed("[100 x #bit8]", OptLevel::O0).contains("llvm.memset"));
        assert!(zeroed("[7 x #bit8]", OptLevel::O2).contains("llvm.memset"));
    }

    /// One function whose signature covers every scalar type plus the two
    /// builtin aggregates, and whose body allocas every type (including the
    /// `#Pair` layout) so the stores are observable.
    fn type_module() -> LirModule {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.layouts.insert(
            "Pair".to_owned(),
            struct_layout(&[("a", "#bit32"), ("b", "#bit8")]),
        );
        let allocas = [
            ("p8", "#bit8"),
            ("p16", "#bit16"),
            ("p32", "#bit32"),
            ("p64", "#bit64"),
            ("pn", "#bit_native"),
            ("pr", "ref #bit32"),
            ("pbb", "#byte_buffer"),
            ("pfa", "#format_args"),
            ("ppair", "#Pair"),
        ];
        let insts = allocas
            .iter()
            .map(|(place, ty)| LirInst::Alloca {
                ty: t(ty),
                place: (*place).into(),
                span: span(),
            })
            .collect();
        module.funcs.push(LirFunc {
            name: "f".into(),
            ins: vec![
                ("a".into(), t("#bit8")),
                ("b".into(), t("#bit16")),
                ("c".into(), t("#bit32")),
                ("d".into(), t("#bit64")),
                ("e".into(), t("#bit_native")),
                ("r".into(), t("ref #bit32")),
                ("bb".into(), t("#byte_buffer")),
                ("fa".into(), t("#format_args")),
            ],
            outs: vec![("out".into(), t("#bit32"))],
            is_extern: false,
            abi: LirAbi::Places,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: vec![LirBlock {
                label: "entry".into(),
                insts,
                term: LirTerm::Return { span: span() },
                span: span(),
            }],
        });
        module
    }

    /// Aggregates are their bytes to LLVM, `[size x i8]` at the layout's
    /// alignment, and are zeroed with `llvm.memset`; scalars keep their LLVM
    /// types and are zeroed with an aligned store.
    #[test]
    fn lowers_types_layouts_and_zero_init() {
        let text = emit(&type_module());
        assert!(
            !text.contains("type {"),
            "no struct type is defined:\n{text}"
        );
        for needle in [
            "%ppair = alloca [8 x i8], align 4",
            "%pbb = alloca [16 x i8], align 8",
            "%pfa = alloca [16 x i8], align 8",
            "store i8 0, ptr %p8, align 1",
            "store i16 0, ptr %p16, align 2",
            "store i32 0, ptr %p32, align 4",
            "store i64 0, ptr %p64, align 8",
            "store ptr null, ptr %pr, align 8",
            "store i64 0, ptr %ppair, align 4",
            "store i64 0, ptr %pbb, align 8",
            "store i64 0, ptr %pfa, align 8",
        ] {
            assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
        }
    }

    /// Scalars and aggregates of one or two go in registers, and an out comes back
    /// in one.
    #[test]
    fn small_places_are_passed_in_registers() {
        let text = emit(&type_module());
        assert!(
            text.contains(
                "define i32 @f(i8 %in0, i16 %in1, i32 %in2, i64 %in3, i64 %in4, ptr %in5, \
                 i64 %in6, ptr %in61, ptr %in7, ptr %in72)"
            ),
            "{text}"
        );
    }

    /// A module with `f`, which gives back a `#bit64` and a flag from two
    /// `return`s and takes a `Large` in memory, and a caller of it by its address.
    fn two_result_module() -> LirModule {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let fields = [("a", "#bit64"), ("b", "#bit64"), ("c", "#bit64")];
        module
            .layouts
            .insert("Large".to_owned(), struct_layout(&fields));
        let insts = vec![LirInst::CopyReg {
            src: LirOperand::Place("found".into()),
            dst: "c".into(),
            ty: t("#bit8"),
            span: span(),
        }];
        let branch = LirBlock {
            label: "entry".into(),
            insts,
            term: LirTerm::BranchIf {
                cond: "c".into(),
                then: "yes".into(),
                els: Some("no".into()),
                span: span(),
            },
            span: span(),
        };
        let blocks = vec![
            branch,
            ret_block("yes", Vec::new()),
            ret_block("no", Vec::new()),
        ];
        let outs = [("value", "#bit64"), ("found", "#bit8")];
        module
            .funcs
            .push(func("f", &[("large", "#Large")], &outs, blocks));

        let mut insts = Vec::new();
        alloca(&mut insts, "large", "#Large");
        alloca(&mut insts, "value", "#bit64");
        alloca(&mut insts, "found", "#bit8");
        insts.push(LirInst::AddrFunc {
            func: "f".into(),
            dst: "1".into(),
            ty: t("ref #unknown"),
            span: span(),
        });
        let callee = LirCallee::Reg("1".into());
        call(&mut insts, callee, &["large"], &["value", "found"]);
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        module
    }

    #[test]
    fn a_large_place_stays_in_memory_and_two_outs_come_back_together() {
        let text = emit(&two_result_module());
        assert!(text.contains("define { i64, i8 } @f(ptr %in0)"), "{text}");
        assert!(text.contains("call { i64, i8 } @f(ptr %large)"), "{text}");
        assert!(text.contains("extractvalue { i64, i8 }"), "{text}");
    }

    /// 32-bit x86 returns a float in its x87 unit, which changes a signaling NaN.
    #[test]
    fn a_float_comes_back_as_it_was() {
        for (triple, signature) in [
            (
                "i686-pc-windows-msvc",
                "define void @f(double %in0, ptr %out0)",
            ),
            ("x86_64-pc-windows-msvc", "define double @f(double %in0)"),
        ] {
            let mut module = LirModule::new(target(triple));
            let slots = |name| [(name, "#fbit64")];
            module.funcs.push(func(
                "f",
                &slots("x"),
                &slots("r"),
                vec![ret_block("entry", Vec::new())],
            ));
            let backend = lilac_codegen_llvm::LlvmBackend::new(target(triple), OptLevel::O0);
            let text = backend.emit_llvm(&module).expect("emits");
            assert!(text.contains(signature), "{triple}: {text}");
        }
    }

    /// LLVM would join two `return`s of a pair into one it can't take apart.
    #[test]
    fn an_optimized_function_with_two_outs_has_one_exit() {
        let returns = |optimize: OptLevel| {
            let context = inkwell::context::Context::create();
            let (module, _) = backend_with(optimize)
                .lower_module(
                    &context,
                    &two_result_module(),
                    inkwell::targets::RelocMode::Default,
                    Entry::CMain,
                    &mut |_| {},
                )
                .expect("lowers");
            let text = module.print_to_string().to_string();
            text.matches("ret { i64, i8 }").count()
        };
        assert_eq!(returns(OptLevel::O2), 1);
        assert_eq!(returns(OptLevel::O0), 2);
    }

    /// An `extern` function is declared with the platform C ABI — scalars by
    /// value, `ref T` as `ptr`, the single out as the return type — instead of
    /// the pointer-place ABI internal functions use, and emits no body.
    #[test]
    fn extern_decl_uses_c_signature() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.funcs.push(LirFunc {
            name: "write".into(),
            ins: vec![
                ("fd".into(), t("#bit32")),
                ("buf".into(), t("ref #bit8")),
                ("n".into(), t("#bit_native")),
            ],
            outs: vec![("written".into(), t("#bit_native"))],
            is_extern: true,
            abi: LirAbi::C,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: Vec::new(),
        });
        let text = emit(&module);
        assert!(text.contains("declare i64 @write(i32, ptr, i64)"), "{text}");
        assert!(!text.contains("define i64 @write"), "{text}");
    }

    /// An `extern` with float parameter/return types uses the platform C ABI
    /// float types (`double`/`float`); the float types are in the accept-set.
    /// An aggregate parameter is still `E028`.
    #[test]
    fn extern_float_types_use_c_signature() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.funcs.push(LirFunc {
            name: "scale".into(),
            ins: vec![("x".into(), t("#fbit64"))],
            outs: vec![("out".into(), t("#fbit32"))],
            is_extern: true,
            abi: LirAbi::C,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: Vec::new(),
        });
        let text = emit(&module);
        assert!(text.contains("declare float @scale(double)"), "{text}");

        let mut bad = LirModule::new(target("x86_64-pc-windows-msvc"));
        bad.funcs.push(LirFunc {
            name: "puts".into(),
            ins: vec![("s".into(), t("[4 x #bit8]"))],
            outs: Vec::new(),
            is_extern: true,
            abi: LirAbi::C,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: Vec::new(),
        });
        let err = backend()
            .emit_llvm(&bad)
            .expect_err("aggregate parameter must stay E028");
        assert!(err.contains("error[E028]"), "{err}");
    }

    /// A call to an `extern` uses the platform C ABI: scalar `in` places are
    /// loaded and passed by value, `ref T` places pass their pointer, and the
    /// single return is stored into the out place — not the internal
    /// pointer-place ABI.
    #[test]
    fn extern_call_uses_c_abi() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.data.push(LirData {
            name: "data".into(),
            bytes: "hi".as_bytes().to_vec(),
            span: span(),
        });
        module.funcs.push(LirFunc {
            name: "write".into(),
            ins: vec![
                ("fd".into(), t("#bit32")),
                ("buf".into(), t("ref #bit8")),
                ("n".into(), t("#bit_native")),
            ],
            outs: vec![("written".into(), t("#bit_native"))],
            is_extern: true,
            abi: LirAbi::C,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: Vec::new(),
        });
        let mut insts = Vec::new();
        for (place, ty) in [
            ("fd", "#bit32"),
            ("buf", "ref #bit8"),
            ("n", "#bit_native"),
            ("written", "#bit_native"),
        ] {
            alloca(&mut insts, place, ty);
        }
        insts.push(LirInst::Const {
            dst: "1".into(),
            value: LirConst::Int(1),
            ty: t("#bit32"),
            span: span(),
        });
        copy_place(&mut insts, LirOperand::Reg("1".into()), "fd");
        insts.push(LirInst::Const {
            dst: "2".into(),
            value: LirConst::Data("data".into()),
            ty: t("ref #bit8"),
            span: span(),
        });
        copy_place(&mut insts, LirOperand::Reg("2".into()), "buf");
        insts.push(LirInst::Const {
            dst: "3".into(),
            value: LirConst::Int(2),
            ty: t("#bit_native"),
            span: span(),
        });
        copy_place(&mut insts, LirOperand::Reg("3".into()), "n");
        call(
            &mut insts,
            LirCallee::Func("write".into()),
            &["fd", "buf", "n"],
            &["written"],
        );
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        let text = emit(&module);
        // The values `(fd=1, buf=@data, n=2)` are materialized into their
        // places; at O0 their loads pass as SSA values, not folded literals.
        assert!(text.contains("store i32 1"), "{text}");
        assert!(text.contains("store ptr @data"), "{text}");
        assert!(text.contains("store i64 2"), "{text}");
        // The C ABI call, exactly: the scalar/pointer places are loaded and
        // passed by value (`i32 %0`, `ptr %1`, `i64 %2`), the single i64 return
        // is `%3`, and it is stored into the `written` out place — never the
        // internal all-`ptr` place ABI.
        assert_eq!(
            text.matches("call i64 @write").count(),
            1,
            "expected exactly one extern call:\n{text}"
        );
        let call = text
            .lines()
            .find(|line| line.contains("call i64 @write"))
            .expect("extern write call");
        assert_eq!(
            call.trim(),
            "%3 = call i64 @write(i32 %0, ptr %1, i64 %2)",
            "{text}"
        );
        assert!(text.contains("store i64 %3, ptr %written"), "{text}");
    }

    /// A variadic `extern` gets a `...` prototype, and a call passes its extra
    /// places by value after the fixed ones.
    #[test]
    fn variadic_extern_call_passes_extras() {
        let mut module = LirModule::new(target("x86_64-unknown-linux-gnu"));
        module.funcs.push(LirFunc {
            name: "open".into(),
            ins: vec![
                ("path".into(), t("ref #bit8")),
                ("flags".into(), t("#bit32")),
            ],
            outs: vec![("fd".into(), t("#bit32"))],
            is_extern: true,
            abi: LirAbi::C,
            origin: LirOrigin::Program,
            export: None,
            variadic: true,
            inline: false,
            blocks: Vec::new(),
        });
        let mut insts = Vec::new();
        for (place, ty) in [
            ("path", "ref #bit8"),
            ("flags", "#bit32"),
            ("mode", "#bit32"),
            ("fd", "#bit32"),
        ] {
            alloca(&mut insts, place, ty);
        }
        call(
            &mut insts,
            LirCallee::Func("open".into()),
            &["path", "flags", "mode"],
            &["fd"],
        );
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        let text = emit(&module);
        assert!(text.contains("declare i32 @open(ptr, i32, ...)"), "{text}");
        let call = text
            .lines()
            .find(|line| line.contains("call") && line.contains("@open("))
            .expect("variadic call");
        assert_eq!(
            call.trim(),
            "%3 = call i32 (ptr, i32, ...) @open(ptr %0, i32 %1, i32 %2)",
            "{text}"
        );
    }

    /// An `extern` parameter C cannot take (an array by value) is `E028`, not
    /// a mis-compiled pointer.
    #[test]
    fn extern_array_param_is_e028() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.funcs.push(LirFunc {
            name: "puts".into(),
            ins: vec![("s".into(), t("[4 x #bit8]"))],
            outs: Vec::new(),
            is_extern: true,
            abi: LirAbi::C,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: Vec::new(),
        });
        let err = backend()
            .emit_llvm(&module)
            .expect_err("array parameter must be E028");
        assert!(err.contains("error[E028]"), "{err}");
    }

    /// An `extern` declaring more than one out place is `E028`.
    #[test]
    fn extern_multi_out_is_e028() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.funcs.push(LirFunc {
            name: "pair".into(),
            ins: Vec::new(),
            outs: vec![("a".into(), t("#bit32")), ("b".into(), t("#bit32"))],
            is_extern: true,
            abi: LirAbi::C,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: Vec::new(),
        });
        let err = backend()
            .emit_llvm(&module)
            .expect_err("multiple outs must be E028");
        assert!(err.contains("error[E028]"), "{err}");
    }

    /// An `extern` named `main` keeps the unmangled C symbol `main`, and a
    /// module with no entry stub gets no wrapper to clash with it.
    #[test]
    fn extern_main_does_not_ice() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.funcs.push(LirFunc {
            name: "main".into(),
            ins: Vec::new(),
            outs: Vec::new(),
            is_extern: true,
            abi: LirAbi::C,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: Vec::new(),
        });
        let text = emit(&module);
        assert!(text.contains("declare void @main()"), "{text}");
        assert!(!text.contains("define i32 @main()"), "{text}");
    }

    #[test]
    fn lowers_data_globals_in_order() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.data.push(LirData {
            name: "c0".into(),
            bytes: "hi".as_bytes().to_vec(),
            span: span(),
        });
        module.data.push(LirData {
            name: "c1".into(),
            bytes: "10.5".as_bytes().to_vec(),
            span: span(),
        });
        let text = emit(&module);
        let first = text
            .find("@c0 = private unnamed_addr constant [3 x i8]")
            .expect("c0 global");
        let second = text
            .find("@c1 = private unnamed_addr constant [5 x i8]")
            .expect("c1 global");
        assert!(first < second, "{text}");
    }

    /// A `main` that formats `%x: #bit32` through `!fmt0: format "a" {@show}
    /// "" ` and then, in a second block, `!fmt1: format "none"`.
    fn format_module(triple: &str) -> LirModule {
        let mut module = LirModule::new(target(triple));
        module.formats.push(lilac_ir::LirFormat {
            name: "fmt0".into(),
            pieces: vec![b"a".to_vec(), Vec::new()],
            formats: vec!["show".into()],
            span: span(),
        });
        module.formats.push(lilac_ir::LirFormat {
            name: "fmt1".into(),
            pieces: vec![b"none".to_vec()],
            formats: Vec::new(),
            span: span(),
        });
        let mut entry = Vec::new();
        alloca(&mut entry, "x", "#bit32");
        alloca(&mut entry, "f", "#format_args");
        alloca(&mut entry, "g", "#format_args");
        let next = vec![
            LirInst::Addr {
                place: "x".into(),
                dst: "1".into(),
                ty: t("ref #bit32"),
                span: span(),
            },
            LirInst::Format {
                template: "fmt0".into(),
                holes: vec!["1".into()],
                dst: "f".into(),
                span: span(),
            },
            LirInst::Format {
                template: "fmt1".into(),
                holes: Vec::new(),
                dst: "g".into(),
                span: span(),
            },
        ];
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![
                LirBlock {
                    label: "entry".into(),
                    insts: entry,
                    term: LirTerm::Branch {
                        target: "next".into(),
                        span: span(),
                    },
                    span: span(),
                },
                ret_block("next", next),
            ],
        ));
        module.funcs.push(func(
            "show",
            &[("value", "ref #bit32"), ("out", "ref #byte_buffer")],
            &[],
            vec![ret_block("entry", Vec::new())],
        ));
        module
    }

    /// A template is a constant in its C layout pointing at its pieces and
    /// formatters; `format` stores the hole addresses in an entry-block
    /// array and the two pointers in the place, with no call.
    #[test]
    fn lowers_format_templates_and_instructions() {
        let module = format_module("x86_64-pc-windows-msvc");
        let mut diags = lilac_error::Diags::new();
        assert!(lilac_ir::verify(&module, &mut diags).is_ok(), "{diags:?}");
        let text = emit(&module);
        assert!(
            text.contains("@fmt0 = private unnamed_addr constant <{ i64, i64, ptr, ptr, i64, ptr, ptr }> <{ i64 1, i64 1, ptr @0, ptr @show, i64 0, ptr @1, ptr null }>, align 8"),
            "{text}"
        );
        assert!(
            text.contains("@fmt1 = private unnamed_addr constant <{ i64, i64, ptr, ptr }> <{ i64 0, i64 4, ptr @2, ptr null }>, align 8"),
            "{text}"
        );
        assert!(
            text.contains("@1 = private unnamed_addr constant [0 x i8] zeroinitializer"),
            "{text}"
        );
        let main = &text[text.find("define void @.root.main").expect("main")..];
        let entry = &main[..main.find("next:").expect("next block")];
        assert!(entry.contains("alloca [8 x i8], align 8"), "{main}");
        assert!(main.contains("store ptr @fmt0"), "{main}");
        assert!(main.contains("store ptr @fmt1"), "{main}");
        assert!(main.contains("store ptr null"), "{main}");
        assert!(!main.contains("call void @show"), "{main}");
    }

    /// The template's 32-bit layout: four-byte counts and pointers.
    #[test]
    fn lowers_format_templates_on_32_bit_targets() {
        let text = backend_for("i686-unknown-linux-gnu")
            .emit_llvm(&format_module("i686-unknown-linux-gnu"))
            .expect("emits");
        assert!(
            text.contains("@fmt0 = private unnamed_addr constant <{ i32, i32, ptr, ptr, i32, ptr, ptr }> <{ i32 1, i32 1, ptr @0, ptr @show, i32 0, ptr @1, ptr null }>, align 4"),
            "{text}"
        );
    }

    fn backend_for(triple: &str) -> lilac_codegen_llvm::LlvmBackend {
        lilac_codegen_llvm::LlvmBackend::new(target(triple), OptLevel::O0)
    }

    fn alloca(insts: &mut Vec<LirInst>, place: &str, ty: &str) {
        insts.push(LirInst::Alloca {
            ty: t(ty),
            place: place.into(),
            span: span(),
        });
    }

    fn copy_place(insts: &mut Vec<LirInst>, src: LirOperand, dst: &str) {
        insts.push(LirInst::CopyPlace {
            src,
            dst: dst.into(),
            span: span(),
        });
    }

    fn arith(insts: &mut Vec<LirInst>, op: ArithOp, lhs: &str, rhs: &str, dst: &str, ty: &str) {
        insts.push(LirInst::Arith {
            op,
            lhs: lhs.into(),
            rhs: rhs.into(),
            dst: dst.into(),
            ty: t(ty),
            span: span(),
        });
    }

    fn func(
        name: &str,
        ins: &[(&str, &str)],
        outs: &[(&str, &str)],
        blocks: Vec<LirBlock>,
    ) -> LirFunc {
        LirFunc {
            name: name.into(),
            ins: ins
                .iter()
                .map(|(place, ty)| ((*place).into(), t(ty)))
                .collect(),
            outs: outs
                .iter()
                .map(|(place, ty)| ((*place).into(), t(ty)))
                .collect(),
            is_extern: false,
            abi: LirAbi::Places,
            origin: if name.starts_with(".lilac.") {
                LirOrigin::Compiler
            } else {
                LirOrigin::Program
            },
            export: None,
            variadic: false,
            inline: false,
            blocks,
        }
    }

    fn ret_block(label: &str, insts: Vec<LirInst>) -> LirBlock {
        LirBlock {
            label: label.into(),
            insts,
            term: LirTerm::Return { span: span() },
            span: span(),
        }
    }

    fn call(insts: &mut Vec<LirInst>, func: LirCallee, ins: &[&str], outs: &[&str]) {
        insts.push(LirInst::Call {
            func,
            ins: ins.iter().map(|place| (*place).into()).collect(),
            outs: outs.iter().map(|place| (*place).into()).collect(),
            span: span(),
        });
    }

    /// A `main` calling all three leaf builtins, so every leaf must be emitted.
    fn all_leaves_module() -> LirModule {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let mut insts = Vec::new();
        for (place, ty) in [
            ("dest", "ref #bit8"),
            ("src", "ref #bit8"),
            ("len", "#bit_native"),
            ("base", "ref #bit8"),
            ("off", "#bit_native"),
            ("out", "ref #bit8"),
        ] {
            alloca(&mut insts, place, ty);
        }
        call(
            &mut insts,
            LirCallee::Builtin(Leaf::Memcpy),
            &["dest", "src", "len"],
            &[],
        );
        call(
            &mut insts,
            LirCallee::Builtin(Leaf::PtrAdd),
            &["base", "off"],
            &["out"],
        );
        call(&mut insts, LirCallee::Builtin(Leaf::Abort), &[], &[]);
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        module
    }

    /// One function exercising every Task-3 instruction family so the printed
    /// IR shows each opcode. Arithmetic operands are loaded (not constants) so
    /// LLVM's builder cannot fold the opcodes away.
    #[allow(clippy::too_many_lines)]
    fn inst_module() -> LirModule {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.layouts.insert(
            "Pair".to_owned(),
            struct_layout(&[("a", "#bit32"), ("b", "#bit8")]),
        );
        module.data.push(LirData {
            name: "c0".into(),
            bytes: "hi".as_bytes().to_vec(),
            span: span(),
        });

        let mut insts = Vec::new();
        for (place, ty) in [
            ("pair", "#Pair"),
            ("pair2", "#Pair"),
            ("rpair", "ref #Pair"),
            ("x", "#bit32"),
            ("x2", "#bit32"),
            ("b", "#bit8"),
            ("r", "ref #bit32"),
            ("bpslot", "ref #bit8"),
            ("adslot", "ref #bit32"),
            ("afslot", "#bit64"),
            ("fslot", "#fbit32"),
        ] {
            alloca(&mut insts, place, ty);
        }

        insts.push(LirInst::Const {
            dst: "c".into(),
            value: LirConst::Int(42),
            ty: t("#bit32"),
            span: span(),
        });
        insts.push(LirInst::Const {
            dst: "dec".into(),
            value: LirConst::Int(7),
            ty: t("#bit8"),
            span: span(),
        });

        insts.push(LirInst::Const {
            dst: "bp".into(),
            value: LirConst::Data("c0".into()),
            ty: t("ref #bit8"),
            span: span(),
        });
        insts.push(LirInst::Addr {
            place: "x".into(),
            dst: "ad".into(),
            ty: t("ref #bit32"),
            span: span(),
        });
        insts.push(LirInst::AddrFunc {
            func: "f".into(),
            dst: "af".into(),
            ty: t("#bit64"),
            span: span(),
        });

        copy_place(&mut insts, LirOperand::Reg("c".into()), "x");
        copy_place(&mut insts, LirOperand::Place("x".into()), "x2");
        copy_place(&mut insts, LirOperand::Reg("dec".into()), "b");
        copy_place(&mut insts, LirOperand::Reg("bp".into()), "bpslot");
        copy_place(&mut insts, LirOperand::Place("pair".into()), "pair2");
        insts.push(LirInst::CopyDeref {
            src: "rpair".into(),
            dst: "pair2".into(),
            span: span(),
        });
        insts.push(LirInst::Field {
            obj: "pair".into(),
            name: "b".to_owned(),
            idx: 1,
            dst: "fb".into(),
            ty: t("#bit8"),
            span: span(),
        });
        copy_place(&mut insts, LirOperand::Reg("ad".into()), "adslot");
        copy_place(&mut insts, LirOperand::Reg("af".into()), "afslot");
        insts.push(LirInst::CopyReg {
            src: LirOperand::Place("x".into()),
            dst: "cr".into(),
            ty: t("#bit32"),
            span: span(),
        });
        insts.push(LirInst::Load {
            src: "r".into(),
            dst: "ld".into(),
            ty: t("ref #bit32"),
            span: span(),
        });
        insts.push(LirInst::Load {
            src: "fslot".into(),
            dst: "fcr".into(),
            ty: t("#fbit32"),
            span: span(),
        });
        insts.push(LirInst::Field {
            obj: "pair".into(),
            name: "a".to_owned(),
            idx: 0,
            dst: "fa".into(),
            ty: t("#bit32"),
            span: span(),
        });
        insts.push(LirInst::FieldAddr {
            obj: "pair".into(),
            name: "a".to_owned(),
            idx: 0,
            dst: "fad".into(),
            ty: t("ref #bit32"),
            span: span(),
        });
        insts.push(LirInst::StoreField {
            value: LirOperand::Reg("c".into()),
            obj: "pair".into(),
            name: "a".to_owned(),
            idx: 0,
            span: span(),
        });
        insts.push(LirInst::Store {
            src: LirOperand::Reg("c".into()),
            dst: "r".into(),
            span: span(),
        });
        insts.push(LirInst::Convert {
            op: ConvertOp::Trunc,
            src: "cr".into(),
            dst: "t".into(),
            ty: t("#bit8"),
            span: span(),
        });
        insts.push(LirInst::Convert {
            op: ConvertOp::ExtendZero,
            src: "t".into(),
            dst: "z".into(),
            ty: t("#bit64"),
            span: span(),
        });

        for (op, dst) in [
            (ArithOp::IAdd, "ia"),
            (ArithOp::ISub, "is"),
            (ArithOp::IMul, "im"),
            (ArithOp::IDiv, "id"),
            (ArithOp::IDivU, "idu"),
            (ArithOp::IMod, "ir"),
            (ArithOp::IModU, "iru"),
            (ArithOp::And, "band"),
            (ArithOp::Or, "bor"),
            (ArithOp::Xor, "bxor"),
            (ArithOp::Shl, "shl"),
            (ArithOp::Shr, "shr"),
            (ArithOp::ShrU, "shru"),
        ] {
            arith(&mut insts, op, "cr", "cr", dst, "#bit32");
        }
        for (op, dst) in [
            (ArithOp::Eq, "eq"),
            (ArithOp::ILt, "lt"),
            (ArithOp::ILtU, "ltu"),
            (ArithOp::IGt, "gt"),
            (ArithOp::IGtU, "gtu"),
        ] {
            arith(&mut insts, op, "cr", "cr", dst, "#bit8");
        }
        for (op, dst) in [
            (ArithOp::FAdd, "fa1"),
            (ArithOp::FSub, "fs"),
            (ArithOp::FMul, "fm"),
            (ArithOp::FDiv, "fd"),
            (ArithOp::FMod, "fr"),
        ] {
            arith(&mut insts, op, "fcr", "fcr", dst, "#fbit32");
        }
        for (op, dst) in [(ArithOp::FLt, "fl"), (ArithOp::FGt, "fg")] {
            arith(&mut insts, op, "fcr", "fcr", dst, "#bit8");
        }

        module.funcs.push(LirFunc {
            name: "f".into(),
            ins: vec![("p".into(), t("ref #bit32"))],
            outs: vec![("o".into(), t("#bit32"))],
            is_extern: false,
            abi: LirAbi::Places,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: vec![LirBlock {
                label: "entry".into(),
                insts,
                term: LirTerm::Return { span: span() },
                span: span(),
            }],
        });
        module
    }

    #[test]
    fn lowers_memory_arith_convert_and_const() {
        let text = emit(&inst_module());
        for needle in [
            "store i32 42",
            "i8 7",
            "load i32, ptr %x",
            "load ptr, ptr %r",
            "ptr @f",
            "@c0",
            "store ptr @c0, ptr %bpslot, align 8",
            "store ptr %x, ptr %adslot, align 8",
            "%pair = alloca [8 x i8], align 4",
            "store i64 0, ptr %pair, align 4",
            "call void @llvm.memcpy.p0.p0.i64(ptr align 4 %pair2, ptr align 4 %pair, i64 8, i1 false)",
            "getelementptr inbounds i8, ptr %pair, i64 4",
            "trunc i32",
            "zext i8",
            "add i32",
            "sub i32",
            "mul i32",
            "sdiv i32",
            "udiv i32",
            "srem i32",
            "urem i32",
            "icmp eq i32",
            "icmp slt i32",
            "icmp ult i32",
            "icmp sgt i32",
            "icmp ugt i32",
            "fadd float",
            "fsub float",
            "fmul float",
            "fdiv float",
            "call float @.lilac.fmod.32(float",
            "fcmp olt float",
            "fcmp ogt float",
        ] {
            assert!(text.contains(needle), "missing `{needle}` in:\n{text}");
        }
    }

    /// `field %instance` on an `in ref #Pair` place must load the reference
    /// out of the place before adding the field's offset (the pointer ABI
    /// passes the address of the caller's reference slot).
    #[test]
    fn field_through_ref_loads_reference_first() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.layouts.insert(
            "Pair".to_owned(),
            struct_layout(&[("a", "#bit32"), ("b", "#bit8")]),
        );
        let insts = vec![
            LirInst::Field {
                obj: "rp".into(),
                name: "b".to_owned(),
                idx: 1,
                dst: "v".into(),
                ty: t("#bit8"),
                span: span(),
            },
            LirInst::CopyPlace {
                src: LirOperand::Reg("v".into()),
                dst: "o".into(),
                span: span(),
            },
        ];
        module.funcs.push(LirFunc {
            name: "g".into(),
            ins: vec![("rp".into(), t("ref #Pair"))],
            outs: vec![("o".into(), t("#bit8"))],
            is_extern: false,
            abi: LirAbi::Places,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: vec![LirBlock {
                label: "entry".into(),
                insts,
                term: LirTerm::Return { span: span() },
                span: span(),
            }],
        });
        let text = emit(&module);
        assert!(text.contains("load ptr, ptr %rp"), "{text}");
        assert!(
            text.contains("getelementptr inbounds i8, ptr %0, i64 4"),
            "{text}"
        );
    }

    /// A direct call loads what goes in a register from its place and puts what
    /// comes back in the out's.
    #[test]
    fn lowers_direct_call_with_values() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.funcs.push(func(
            "g",
            &[("a", "#bit32")],
            &[("o", "#bit32")],
            vec![ret_block("entry", Vec::new())],
        ));
        let mut insts = Vec::new();
        alloca(&mut insts, "a", "#bit32");
        alloca(&mut insts, "o", "#bit32");
        call(&mut insts, LirCallee::Func("g".into()), &["a"], &["o"]);
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        let text = emit(&module);
        assert!(text.contains("call i32 @g(i32 %0)"), "{text}");
        assert!(text.contains("store i32 %1, ptr %o"), "{text}");
    }

    /// A call to a `nothing` function (no places) is `call void @g()` followed
    /// by the block's single `ret void` — no phantom out argument.
    #[test]
    fn lowers_void_call_with_no_places() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module
            .funcs
            .push(func("g", &[], &[], vec![ret_block("entry", Vec::new())]));
        let mut insts = Vec::new();
        call(&mut insts, LirCallee::Func("g".into()), &[], &[]);
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        let text = emit(&module);
        assert!(text.contains("call void @g()\n  ret void"), "{text}");
    }

    /// The caller is listed *before* its callee, so this passes only because
    /// every function is declared up front: both the direct call and
    /// `addr.func` resolve a function whose body is lowered later. `emit`
    /// verifies the module.
    #[test]
    fn lowers_forward_referenced_callee() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let mut insts = Vec::new();
        alloca(&mut insts, "x", "#bit32");
        alloca(&mut insts, "y", "#bit32");
        alloca(&mut insts, "fptr", "#bit64");
        call(&mut insts, LirCallee::Func("later".into()), &["x"], &["y"]);
        insts.push(LirInst::AddrFunc {
            func: "later".into(),
            dst: "1".into(),
            ty: t("#bit64"),
            span: span(),
        });
        copy_place(&mut insts, LirOperand::Reg("1".into()), "fptr");
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        module.funcs.push(func(
            "later",
            &[("a", "#bit32")],
            &[("o", "#bit32")],
            vec![ret_block("entry", Vec::new())],
        ));
        let text = emit(&module);
        assert!(text.contains("call i32 @later(i32 %0)"), "{text}");
        assert!(text.contains("ptrtoint (ptr @later to i64)"), "{text}");
    }

    /// An indirect call through an `addr.func` register round-trips the
    /// function pointer through its declared integer type (`ptrtoint` at the
    /// address, `inttoptr` at the call) and passes what a direct one would.
    #[test]
    fn lowers_indirect_call_through_addr_func() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.funcs.push(func(
            "addOne",
            &[("v", "#bit32")],
            &[("r", "#bit32")],
            vec![ret_block("entry", Vec::new())],
        ));
        let mut insts = Vec::new();
        alloca(&mut insts, "add", "#bit64");
        alloca(&mut insts, "value", "#bit32");
        alloca(&mut insts, "out", "#bit32");
        insts.push(LirInst::AddrFunc {
            func: "addOne".into(),
            dst: "1".into(),
            ty: t("#bit64"),
            span: span(),
        });
        copy_place(&mut insts, LirOperand::Reg("1".into()), "add");
        insts.push(LirInst::CopyReg {
            src: LirOperand::Place("add".into()),
            dst: "3".into(),
            ty: t("#bit64"),
            span: span(),
        });
        call(&mut insts, LirCallee::Reg("3".into()), &["value"], &["out"]);
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        let text = emit(&module);
        assert!(text.contains("ptrtoint (ptr @addOne to i64)"), "{text}");
        assert!(text.contains("inttoptr i64"), "{text}");
        assert!(text.contains("call i32 %1(i32 %2)"), "{text}");
        assert!(text.contains("store i32 %3, ptr %out"), "{text}");
    }

    /// `@ptr_add` is an address computed in place from the loaded inputs: a
    /// plain `getelementptr i8`, which keeps the base pointer's provenance
    /// (no integer arithmetic, and no `inbounds`: the result may leave the
    /// object), and no call.
    #[test]
    fn ptr_add_is_an_instruction() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let mut insts = Vec::new();
        alloca(&mut insts, "base", "ref #bit8");
        alloca(&mut insts, "off", "#bit_native");
        alloca(&mut insts, "out", "ref #bit8");
        call(
            &mut insts,
            LirCallee::Builtin(Leaf::PtrAdd),
            &["base", "off"],
            &["out"],
        );
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        let text = emit(&module);
        assert!(
            text.contains("= getelementptr i8, ptr %0, i64 %1"),
            "{text}"
        );
        assert!(text.contains("store ptr %2, ptr %out"), "{text}");
        for needle in ["ptrtoint", "inttoptr", "call "] {
            assert!(!text.contains(needle), "{text}");
        }
    }

    /// After the runtime moved into LIR, codegen defines only the leaf
    /// intrinsics (once each), and only when the module calls them; the moved
    /// functions are ordinary LIR now.
    #[test]
    fn emits_each_runtime_leaf_once_with_value_signature() {
        let text = emit(&all_leaves_module());
        for needle in [
            "define void @.lilac.memcpy(ptr %dest, ptr %src, i64 %len)",
            "define void @.lilac.abort()",
        ] {
            assert_eq!(
                text.matches(needle).count(),
                1,
                "`{needle}` must be defined exactly once in:\n{text}"
            );
        }
        for moved in [
            "byte_buffer_from",
            "byte_buffer_ptr",
            "byte_buffer_len",
            "load_u8",
            "store_u8",
            "format_args_holes",
            "format_args_piece",
            "format_args_hole",
        ] {
            assert!(
                !text.contains(moved),
                "`{moved}` must no longer be emitted by the backend:\n{text}"
            );
        }
    }

    /// A module that calls no leaf builtin emits none of the
    /// leaf definitions and never declares `llvm.trap`.
    #[test]
    fn culls_all_unused_leaf_builtins() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", Vec::new())],
        ));
        let text = emit(&module);
        for needle in [
            "define void @.lilac.memcpy",
            "define void @.lilac.abort",
            "declare void @llvm.trap",
        ] {
            assert!(
                !text.contains(needle),
                "unused leaf `{needle}` was emitted in:\n{text}"
            );
        }
    }

    /// Only the leaves a module calls are emitted: a `@memcpy` call emits
    /// `.lilac.memcpy` alone, with no `.lilac.abort` and no
    /// `llvm.trap` declaration.
    #[test]
    fn emits_only_the_called_leaf_builtin() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let mut insts = Vec::new();
        for (place, ty) in [
            ("dest", "ref #bit8"),
            ("src", "ref #bit8"),
            ("len", "#bit_native"),
        ] {
            alloca(&mut insts, place, ty);
        }
        call(
            &mut insts,
            LirCallee::Builtin(Leaf::Memcpy),
            &["dest", "src", "len"],
            &[],
        );
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        let text = emit(&module);
        assert!(text.contains("define void @.lilac.memcpy"), "{text}");
        assert!(!text.contains("define void @.lilac.abort"), "{text}");
        assert!(!text.contains("declare void @llvm.trap"), "{text}");
    }

    /// The `@lilac_abort` builtin resolves to the already-emitted
    /// `.lilac.abort` runtime definition, not an undefined `@lilac_abort`.
    #[test]
    fn lilac_abort_builtin_calls_runtime_definition() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let mut insts = Vec::new();
        call(&mut insts, LirCallee::Builtin(Leaf::Abort), &[], &[]);
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        let text = emit(&module);
        assert!(text.contains("call void @.lilac.abort()"), "{text}");
        assert!(!text.contains("@lilac_abort"), "{text}");
    }

    /// `@trace_head` resolves to the emitted `.lilac.trace_head`, which
    /// returns a zeroed internal pointer global.
    #[test]
    fn trace_head_builtin_returns_the_slot() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let mut insts = vec![LirInst::Alloca {
            ty: lilac_ir::LirTy::trace_frame().to_ref().to_ref(),
            place: "head".into(),
            span: span(),
        }];
        call(
            &mut insts,
            LirCallee::Builtin(Leaf::TraceHead),
            &[],
            &["head"],
        );
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        let text = emit(&module);
        assert!(
            text.contains("@.lilac.trace_head.slot = internal thread_local global ptr null"),
            "{text}"
        );
        assert!(text.contains("define ptr @.lilac.trace_head()"), "{text}");
        assert!(text.contains("call ptr @.lilac.trace_head()"), "{text}");
    }

    /// The panic handler (its shadow-stack walk included) lowers to LLVM.
    #[test]
    fn panic_handler_lowers() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.funcs = lilac_ir::build_runtime(&module.target);
        module.funcs.extend(lilac_ir::hook_externs());
        lilac_ir::panic_runtime(lilac_ir::PanicMessage::Bytes, false).add_to(&mut module);
        let text = emit(&module);
        assert!(text.contains("define void @.lilac.panic("), "{text}");
        assert!(text.contains("@.lilac.panic.head = private"), "{text}");
        assert!(
            text.contains("@.lilac.panic_depth.slot = internal thread_local global i64 0"),
            "{text}"
        );
    }

    /// A handler whose `@compiler_print` takes a format writes templates,
    /// and a trace site through a template on its stack.
    #[test]
    fn format_panic_handler_lowers() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.funcs = lilac_ir::build_runtime(&module.target);
        let [exit, mut print] = lilac_ir::hook_externs();
        print.ins[0].1 = lilac_ir::LirTy::format_args();
        module.funcs.extend([exit, print]);
        assert_eq!(
            lilac_ir::PanicMessage::of(&module),
            lilac_ir::PanicMessage::Format
        );
        lilac_ir::panic_runtime(lilac_ir::PanicMessage::Format, false).add_to(&mut module);
        let mut diags = lilac_error::Diags::new();
        assert!(
            lilac_ir::verify(&module, &mut diags).is_ok(),
            "{:?}",
            diags.diagnostics()
        );
        let text = emit(&module);
        assert!(text.contains("define void @.lilac.panic("), "{text}");
        assert!(text.contains("@.lilac.panic.head = private"), "{text}");
    }

    /// The builtin aggregates are their `builtin_layout` bytes on each
    /// target: `#byte_buffer` is a pointer-sized count and a pointer,
    /// `#format_args` two pointers.
    #[test]
    fn builtin_aggregates_follow_builtin_layout() {
        let text = emit(&type_module());
        assert!(text.contains("%pbb = alloca [16 x i8], align 8"), "{text}");
        assert!(text.contains("%pfa = alloca [16 x i8], align 8"), "{text}");
        let triple = "i686-unknown-linux-gnu";
        let mut module = LirModule::new(target(triple));
        let mut insts = Vec::new();
        alloca(&mut insts, "bb", "#byte_buffer");
        alloca(&mut insts, "fa", "#format_args");
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        let context = inkwell::context::Context::create();
        let (lowered, _) = lilac_codegen_llvm::LlvmBackend::new(target(triple), OptLevel::O0)
            .lower_module(
                &context,
                &module,
                inkwell::targets::RelocMode::Default,
                Entry::CMain,
                &mut |_| {},
            )
            .expect("lowers");
        let text = lowered.print_to_string().to_string();
        assert!(text.contains("%bb = alloca [8 x i8], align 4"), "{text}");
        assert!(text.contains("%fa = alloca [8 x i8], align 4"), "{text}");
    }

    /// The backend still declares and defines the `llvm.trap`-backed abort
    /// leaf when a module calls `@lilac_abort`; the moved
    /// `format_args`/`byte_buffer` runtime is gone.
    #[test]
    fn keeps_only_the_trap_backed_leaf_runtime() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let mut insts = Vec::new();
        call(&mut insts, LirCallee::Builtin(Leaf::Abort), &[], &[]);
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        let text = emit(&module);
        assert!(text.contains("declare void @llvm.trap()"), "{text}");
        assert!(text.contains("call void @llvm.trap()"), "{text}");
        assert!(text.contains("define void @.lilac.abort()"), "{text}");
    }

    /// The f-string readers lower: a hole calls its formatter through the
    /// template's pointer.
    #[test]
    fn format_readers_lower() {
        let target = target("x86_64-pc-windows-msvc");
        let mut module = LirModule::new(target);
        module.funcs = lilac_ir::runtime::build_runtime(&target);
        let text = emit(&module);
        let body = text
            .split("\ndefine ")
            .find(|segment| segment.starts_with("void @.lilac.format_args_hole("))
            .expect("the hole reader");
        assert!(body.contains("call void %"), "{body}");
    }

    /// `branch` is an unconditional `br`; `branch.if` is a conditional `br`
    /// with explicit then/else edges.
    #[test]
    fn lowers_branch_and_branch_if() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let mut entry = Vec::new();
        alloca(&mut entry, "c", "#bit8");
        entry.push(LirInst::CopyReg {
            src: LirOperand::Place("c".into()),
            dst: "1".into(),
            ty: t("#bit8"),
            span: span(),
        });
        let entry = LirBlock {
            label: "entry".into(),
            insts: entry,
            term: LirTerm::BranchIf {
                cond: "1".into(),
                then: "then".into(),
                els: Some("els".into()),
                span: span(),
            },
            span: span(),
        };
        let then = LirBlock {
            label: "then".into(),
            insts: Vec::new(),
            term: LirTerm::Branch {
                target: "join".into(),
                span: span(),
            },
            span: span(),
        };
        let els = LirBlock {
            label: "els".into(),
            insts: Vec::new(),
            term: LirTerm::Branch {
                target: "join".into(),
                span: span(),
            },
            span: span(),
        };
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![entry, then, els, ret_block("join", Vec::new())],
        ));
        let text = emit(&module);
        assert!(text.contains("br i1"), "{text}");
        assert!(text.contains(", label %then, label %els"), "{text}");
        assert!(text.contains("br label %join"), "{text}");
    }

    /// `branch.if` with no `els` branches to the next block in layout order on
    /// the false edge.
    #[test]
    fn lowers_branch_if_fallthrough() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let mut entry = Vec::new();
        alloca(&mut entry, "c", "#bit8");
        entry.push(LirInst::CopyReg {
            src: LirOperand::Place("c".into()),
            dst: "1".into(),
            ty: t("#bit8"),
            span: span(),
        });
        let entry = LirBlock {
            label: "entry".into(),
            insts: entry,
            term: LirTerm::BranchIf {
                cond: "1".into(),
                then: "then".into(),
                els: None,
                span: span(),
            },
            span: span(),
        };
        let then = LirBlock {
            label: "then".into(),
            insts: Vec::new(),
            term: LirTerm::Branch {
                target: "join".into(),
                span: span(),
            },
            span: span(),
        };
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![entry, ret_block("join", Vec::new()), then],
        ));
        let text = emit(&module);
        assert!(text.contains("br i1"), "{text}");
        assert!(text.contains(", label %then, label %join"), "{text}");
    }

    /// `return` → `ret void`, `unreachable` → `unreachable`, and `drop` emits
    /// nothing.
    #[test]
    fn lowers_terminators_and_drop() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module
            .funcs
            .push(func("ret", &[], &[], vec![ret_block("entry", Vec::new())]));
        let unreachable = LirBlock {
            label: "entry".into(),
            insts: Vec::new(),
            term: LirTerm::Unreachable { span: span() },
            span: span(),
        };
        module.funcs.push(func("dead", &[], &[], vec![unreachable]));
        let mut drop_insts = Vec::new();
        alloca(&mut drop_insts, "p", "#bit32");
        drop_insts.push(LirInst::Drop {
            place: "p".into(),
            span: span(),
        });
        module.funcs.push(func(
            "plain",
            &[],
            &[],
            vec![ret_block("entry", drop_insts)],
        ));
        let text = emit(&module);
        assert!(text.contains("ret void"), "{text}");
        assert!(text.contains("unreachable"), "{text}");
        assert!(!text.contains("drop"), "drop must not lower:\n{text}");
    }

    /// A data-symbol `const` is its address: the verifier rejects one of an
    /// aggregate type (registers hold scalars), and the backend, given one
    /// anyway, raises an ICE rather than build an aggregate value.
    #[test]
    #[should_panic(expected = "cannot be a")]
    fn aggregate_data_const_is_ice() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module.data.push(LirData {
            name: "c0".into(),
            bytes: "hi".as_bytes().to_vec(),
            span: span(),
        });
        module.funcs.push(LirFunc {
            name: "f".into(),
            ins: Vec::new(),
            outs: Vec::new(),
            is_extern: false,
            abi: LirAbi::Places,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: vec![LirBlock {
                label: "entry".into(),
                insts: vec![LirInst::Const {
                    dst: "x".into(),
                    value: LirConst::Data("c0".into()),
                    ty: t("#format_args"),
                    span: span(),
                }],
                term: LirTerm::Return { span: span() },
                span: span(),
            }],
        });
        let _ = emit(&module);
    }

    #[test]
    #[should_panic(expected = "unknown LIR type")]
    fn unknown_type_is_ice() {
        let context = inkwell::context::Context::create();
        let module = context.create_module("ice");
        let lir = LirModule::new(target("x86_64-pc-windows-msvc"));
        let index = crate::lower::Index::of(&lir);
        let lower = crate::lower::Lower::new(
            &context,
            module,
            &lir,
            &index,
            target("x86_64-pc-windows-msvc"),
        );
        let _ = lower.lir_type(&t("#bogus"));
    }

    #[test]
    fn lir_type_maps_fbit_types() {
        let context = inkwell::context::Context::create();
        let module = context.create_module("fbits");
        let lir = LirModule::new(target("x86_64-pc-windows-msvc"));
        let index = crate::lower::Index::of(&lir);
        let lower = crate::lower::Lower::new(
            &context,
            module,
            &lir,
            &index,
            target("x86_64-pc-windows-msvc"),
        );
        for (ty, expected) in [
            ("#fbit16", "half"),
            ("#fbit32", "float"),
            ("#fbit64", "double"),
            ("#fbit128", "fp128"),
        ] {
            assert_eq!(
                lower.lir_type(&t(ty)).print_to_string().to_string(),
                expected,
                "{ty}"
            );
        }
    }

    #[test]
    fn lowers_fbit_bitcast() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let insts = vec![
            LirInst::CopyReg {
                src: LirOperand::Place("x".into()),
                dst: "r0".into(),
                ty: t("#bit32"),
                span: span(),
            },
            LirInst::Convert {
                op: ConvertOp::Bitcast,
                src: "r0".into(),
                dst: "r1".into(),
                ty: t("#fbit32"),
                span: span(),
            },
            LirInst::CopyPlace {
                src: LirOperand::Reg("r1".into()),
                dst: "out".into(),
                span: span(),
            },
        ];
        module.funcs.push(LirFunc {
            name: "cast".into(),
            ins: vec![("x".into(), t("#bit32"))],
            outs: vec![("out".into(), t("#fbit32"))],
            is_extern: false,
            abi: LirAbi::Places,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: vec![LirBlock {
                label: "entry".into(),
                insts,
                term: LirTerm::Return { span: span() },
                span: span(),
            }],
        });
        let text = emit(&module);
        assert!(text.contains("bitcast i32"), "{text}");
        assert!(text.contains("to float"), "{text}");
    }

    /// `==` on two `@fbit32` operands is strict bit-equality: the operands are
    /// bitcast to `i32` and compared with `icmp`, never `fcmp`.
    #[test]
    fn lowers_float_eq_as_bit_equality() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let insts = vec![
            LirInst::CopyReg {
                src: LirOperand::Place("a".into()),
                dst: "r0".into(),
                ty: t("#fbit32"),
                span: span(),
            },
            LirInst::CopyReg {
                src: LirOperand::Place("b".into()),
                dst: "r1".into(),
                ty: t("#fbit32"),
                span: span(),
            },
            LirInst::Arith {
                op: ArithOp::Eq,
                lhs: "r0".into(),
                rhs: "r1".into(),
                dst: "r2".into(),
                ty: t("#bit8"),
                span: span(),
            },
            LirInst::CopyPlace {
                src: LirOperand::Reg("r2".into()),
                dst: "out".into(),
                span: span(),
            },
        ];
        module.funcs.push(LirFunc {
            name: "feq".into(),
            ins: vec![("a".into(), t("#fbit32")), ("b".into(), t("#fbit32"))],
            outs: vec![("out".into(), t("#bit8"))],
            is_extern: false,
            abi: LirAbi::Places,
            origin: LirOrigin::Program,
            export: None,
            variadic: false,
            inline: false,
            blocks: vec![LirBlock {
                label: "entry".into(),
                insts,
                term: LirTerm::Return { span: span() },
                span: span(),
            }],
        });
        let text = emit(&module);
        assert!(text.contains("bitcast float"), "{text}");
        assert!(text.contains("icmp eq i32"), "{text}");
        assert!(!text.contains("fcmp"), "{text}");
    }

    #[test]
    fn default_emit_llvm_is_unsupported() {
        struct Noop;
        impl lilac_codegen::Backend for Noop {
            fn name(&self) -> &'static str {
                "noop"
            }
        }
        let m = lilac_ir::LirModule::new(target("x86_64-pc-windows-msvc"));
        let err = Noop.emit_llvm(&m).expect_err("noop cannot emit LLVM IR");
        assert!(err.contains("noop"), "error must name the backend: {err}");
        let err = Noop
            .emit_object(&m, Entry::CMain, &mut |_| {})
            .expect_err("noop cannot emit objects");
        assert!(err.contains("noop"), "error must name the backend: {err}");
    }

    fn main_module(triple: &str) -> LirModule {
        let mut module = LirModule::new(target(triple));
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", Vec::new())],
        ));
        module
    }

    /// An executable: `main` with `insts`, an `@entry` hook (`.lilac.entry`)
    /// calling it, the other two hooks declared, and the entry stub.
    fn executable_module(triple: &str, insts: Vec<LirInst>) -> LirModule {
        let mut module = LirModule::new(target(triple));
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        let mut entry = Vec::new();
        call(&mut entry, LirCallee::Func(".root.main".into()), &[], &[]);
        module.funcs.push(func(
            ".lilac.entry",
            &[
                ("count", "#bit_native"),
                ("arguments", "ref #unknown"),
                ("environment", "ref #unknown"),
            ],
            &[],
            vec![ret_block("entry", entry)],
        ));
        module.funcs.extend(lilac_ir::hook_externs());
        module.funcs.push(lilac_ir::entry_point());
        module
            .funcs
            .extend(lilac_ir::build_runtime(&target(triple)));
        module.roots = lilac_ir::entry_roots(Entry::Native, target(triple))
            .into_iter()
            .map(Into::into)
            .collect();
        lilac_ir::prune_unreachable(&mut module);
        module
    }

    /// A COFF x86-64 object starts with the AMD64 machine field, and the
    /// steps fire in order (`Optimize` at O0 too: the inlining).
    #[test]
    fn emits_coff_object_with_steps() {
        let mut steps = Vec::new();
        let bytes = backend()
            .emit_object(
                &main_module("x86_64-pc-windows-msvc"),
                Entry::CMain,
                &mut |step| steps.push(step),
            )
            .expect("object");
        assert_eq!(&bytes[..2], &[0x64, 0x86]);
        assert_eq!(
            steps,
            [
                CodegenStep::Lower,
                CodegenStep::Verify,
                CodegenStep::Optimize,
                CodegenStep::Emit
            ]
        );
    }

    /// A module of callers of one `=>` function: each part owns its share
    /// once, and every part that calls it and does not own it copies it.
    #[test]
    fn parts_split_functions_and_copy_what_inlines() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let mut inlined = func(
            ".root.small",
            &[],
            &[],
            vec![ret_block("entry", Vec::new())],
        );
        inlined.inline = true;
        module.funcs.push(inlined);
        for name in ["a", "b", "c", "d", "e"] {
            let mut insts = Vec::new();
            call(&mut insts, LirCallee::Func(".root.small".into()), &[], &[]);
            module.funcs.push(func(
                &format!(".root.{name}"),
                &[],
                &[],
                vec![ret_block("entry", insts)],
            ));
        }
        let home = |func: &LirFunc| func.name.as_str().bytes().map(u64::from).sum();
        let named = |part: &crate::parts::Part<'_>, wanted_copy: bool| -> Vec<String> {
            let funcs = part.funcs.iter();
            let funcs =
                funcs.filter(|(_, held)| (*held == crate::parts::Held::Copy) == wanted_copy);
            funcs
                .map(|(func, _)| func.name.as_str().to_owned())
                .collect()
        };
        let plan = crate::parts::plan(&module, 3, home);
        for func in &module.funcs {
            let name = func.name.as_str().to_owned();
            let owners = plan
                .iter()
                .filter(|part| named(part, false).contains(&name));
            assert_eq!(owners.count(), 1, "{name}");
        }
        for part in &plan {
            let small = ".root.small".to_owned();
            let owns = named(part, false).contains(&small);
            let copies = named(part, true).contains(&small);
            assert!(owns != copies, "part {}: {part:?}", part.index);
        }

        // The order they come in, and a new one, move none of the others.
        let before: Vec<Vec<String>> = plan.iter().map(|part| named(part, false)).collect();
        module.funcs.reverse();
        let new = func(".root.new", &[], &[], vec![ret_block("entry", Vec::new())]);
        module.funcs.push(new);
        for (first, second) in before.iter().zip(crate::parts::plan(&module, 3, home)) {
            let mut after = named(&second, false);
            after.retain(|name| name != ".root.new");
            assert_eq!(first, &after);
        }
    }

    /// Asked for three parts, an executable is written as three objects.
    /// The caller has every object: only the first part, which reads the whole
    /// program, is looked at again, and it is the same.
    #[test]
    fn objects_the_caller_has_are_not_made_again() {
        let triple = "x86_64-pc-windows-msvc";
        let lir = executable_module(triple, Vec::new());
        let emit = |has: &HasObject<'_>| {
            lilac_codegen_llvm::LlvmBackend::new(target(triple), OptLevel::O0)
                .with_parts(Some(3))
                .with_verify(false)
                .emit_objects(&lir, Entry::Native, has, &mut |_| {})
                .expect("objects")
        };
        let made = emit(&|_, _| None).into_iter().map(|object| match object {
            Object::Written(_, Some(origin)) => origin,
            other => panic!("{other:?}"),
        });
        let made: Vec<Origin> = made.collect();
        assert!(made[0].reads.is_none());
        assert!(made[1..].iter().all(|origin| origin.reads.is_some()));

        let asked = std::sync::Mutex::new(Vec::new());
        let again = emit(&|index, from| {
            if matches!(from, MadeFrom::Code(_)) {
                asked.lock().expect("no panic").push(index);
            }
            let origin = made[index];
            let is_same = from == MadeFrom::Code(origin.code)
                || origin.reads.map(MadeFrom::Reads) == Some(from);
            is_same.then_some(origin)
        });
        for (object, origin) in again.iter().zip(&made) {
            assert!(matches!(object, Object::Kept(kept) if kept == origin));
        }
        assert_eq!(asked.into_inner().expect("no panic"), [0]);
    }

    #[test]
    fn a_program_is_written_in_parts() {
        let triple = "x86_64-pc-windows-msvc";
        let backend =
            lilac_codegen_llvm::LlvmBackend::new(target(triple), OptLevel::O0).with_parts(Some(3));
        let mut steps = Vec::new();
        let objects = backend
            .emit_objects(
                &executable_module(triple, Vec::new()),
                Entry::Native,
                &|_, _| None,
                &mut |step| {
                    steps.push(step);
                },
            )
            .expect("objects");
        assert_eq!(objects.len(), 3);
        for object in &objects {
            let Object::Written(bytes, Some(_)) = object else {
                panic!("{object:?}");
            };
            assert_eq!(&bytes[..2], &[0x64, 0x86]);
        }
        assert_eq!(
            steps,
            [
                CodegenStep::Lower,
                CodegenStep::Verify,
                CodegenStep::Optimize,
                CodegenStep::Emit
            ]
        );
    }

    /// An ELF target gets an ELF object; `Optimize` fires above O0.
    #[test]
    fn emits_elf_object_when_optimizing() {
        let backend =
            lilac_codegen_llvm::LlvmBackend::new(target("x86_64-unknown-linux-gnu"), OptLevel::O2);
        let mut steps = Vec::new();
        let bytes = backend
            .emit_object(
                &main_module("x86_64-unknown-linux-gnu"),
                Entry::CMain,
                &mut |step| steps.push(step),
            )
            .expect("object");
        assert_eq!(&bytes[..4], b"\x7fELF");
        assert!(steps.contains(&CodegenStep::Optimize));
    }

    /// The native IR for `triple`, as `emit_object` builds it.
    fn native_ir(triple: &str) -> String {
        let backend = lilac_codegen_llvm::LlvmBackend::new(target(triple), OptLevel::O0);
        let context = inkwell::context::Context::create();
        let (module, _) = backend
            .build_module(
                &context,
                &main_module(triple),
                inkwell::targets::RelocMode::Default,
                Entry::Native,
                false,
                &mut |_| {},
            )
            .expect("builds");
        module.print_to_string().to_string()
    }

    /// An optimized object's functions are its own, so LLVM knows every call,
    /// but not the entry and what LLVM itself calls.
    #[test]
    fn an_optimized_objects_functions_are_internal() {
        let triple = "x86_64-pc-windows-msvc";
        let backend = lilac_codegen_llvm::LlvmBackend::new(target(triple), OptLevel::O2);
        let context = inkwell::context::Context::create();
        let lir = main_module(triple);
        let reloc = inkwell::targets::RelocMode::Default;
        let (module, _) = backend
            .lower_module(&context, &lir, reloc, Entry::Native, &mut |_| {})
            .expect("builds");
        super::keep_private(&module, &lir);
        let visible = |name: &str| {
            let function = module.get_function(name).expect("is there");
            function.get_linkage() != inkwell::module::Linkage::Internal
        };
        for func in &lir.funcs {
            assert!(!visible(func.name.as_str()), "{}", func.name);
        }
        assert!(visible("memcpy"));
    }

    /// A native object has no C `main` wrapper and defines what LLVM may call
    /// in place of the C runtime; Windows adds `_fltused` and `__chkstk`. All
    /// are weak, so a static library's own definitions win.
    #[test]
    fn native_entry_defines_its_own_support() {
        let windows = native_ir("x86_64-pc-windows-msvc");
        assert!(!windows.contains("define i32 @main()"), "{windows}");
        for symbol in ["@memcpy(", "@memmove(", "@memset("] {
            assert!(
                windows.contains(&format!("define weak ptr {symbol}")),
                "{symbol}"
            );
        }
        assert!(windows.contains("define weak i32 @memcmp("), "{windows}");
        assert!(windows.contains("\"no-builtins\""), "{windows}");
        assert!(
            !windows.contains("inttoptr"),
            "native support addresses bytes with `getelementptr`:\n{windows}"
        );
        assert!(
            windows.contains("@_fltused = weak global i32 0"),
            "{windows}"
        );
        assert!(windows.contains(".weak __chkstk"), "{windows}");
        assert!(windows.contains("__chkstk:"), "{windows}");
        let arm = native_ir("aarch64-pc-windows-msvc");
        assert!(arm.contains("ldr xzr"), "{arm}");
        let linux = native_ir("x86_64-unknown-linux-gnu");
        assert!(
            !linux.contains("_fltused") && !linux.contains("__chkstk"),
            "{linux}"
        );
        assert!(linux.contains("define weak ptr @memcpy("), "{linux}");
    }

    /// A Linux process is entered through the assembly
    /// `.lilac.native_entry`, which calls `.lilac.native_main` with the
    /// arguments from the stack.
    #[test]
    fn linux_entry() {
        for (triple, entry) in [
            ("x86_64-unknown-linux-gnu", "leaq 16(%rsp,%rdi,8), %rdx"),
            ("aarch64-unknown-linux-gnu", "add x2, x1, x0, lsl #3"),
        ] {
            let module = executable_module(triple, Vec::new());
            let backend = lilac_codegen_llvm::LlvmBackend::new(target(triple), OptLevel::O0);
            let context = inkwell::context::Context::create();
            let (built, _) = backend
                .build_module(
                    &context,
                    &module,
                    inkwell::targets::RelocMode::PIC,
                    Entry::Native,
                    false,
                    &mut |_| {},
                )
                .expect("builds");
            let text = built.print_to_string().to_string();
            assert!(text.contains(entry), "{triple}: {text}");
            assert!(
                text.contains("define void @.lilac.native_main(i64"),
                "{triple}: {text}"
            );
        }
    }

    /// The native module text of an executable whose `main` runs `insts`.
    fn native_text(triple: &str, insts: Vec<LirInst>) -> String {
        let module = executable_module(triple, insts);
        let backend = lilac_codegen_llvm::LlvmBackend::new(target(triple), OptLevel::O0);
        let context = inkwell::context::Context::create();
        let (built, _) = backend
            .build_module(
                &context,
                &module,
                inkwell::targets::RelocMode::PIC,
                Entry::Native,
                false,
                &mut |_| {},
            )
            .expect("builds");
        built.print_to_string().to_string()
    }

    /// A use of the trace head, a thread-local.
    fn thread_insts() -> Vec<LirInst> {
        let mut insts = Vec::new();
        alloca(&mut insts, "head", "ref ref #.lilac.frame");
        call(
            &mut insts,
            LirCallee::Builtin(Leaf::TraceHead),
            &[],
            &["head"],
        );
        insts
    }

    /// Linux thread-locals: the trace head is a local-exec one, so
    /// `.lilac.native_main` first has the runtime set up the main thread's
    /// block, from the program's own ELF header.
    #[test]
    fn linux_thread_locals() {
        for (triple, entry) in [
            ("x86_64-unknown-linux-gnu", "leaq 16(%rsp,%rdi,8), %rdx"),
            ("aarch64-unknown-linux-gnu", "add x2, x1, x0, lsl #3"),
        ] {
            let text = native_text(triple, thread_insts());
            for want in [
                "@.lilac.trace_head.slot = internal thread_local(localexec) global ptr null",
                "@__ehdr_start = external hidden global i8",
                "define ptr @.lilac.thread_local_setup(ptr %in0, i64 %in1)",
                "call void @.lilac.main_tls()",
                entry,
            ] {
                assert!(text.contains(want), "{triple}: {want}: {text}");
            }
        }
    }

    /// Native Windows: the thread-local trace head brings the TLS directory
    /// a C runtime would define, beside `__chkstk`.
    #[test]
    fn windows_thread_locals() {
        let text = native_text("x86_64-pc-windows-msvc", thread_insts());
        for want in [
            "@.lilac.trace_head.slot = internal thread_local global ptr null",
            "@_tls_used = constant",
            "@_tls_index = global i32 0",
            "__chkstk:",
        ] {
            assert!(text.contains(want), "{want}: {text}");
        }
    }

    /// With no OS the program is entered at `.lilac.native_entry` with
    /// nothing, the trace head is one global (no thread-locals), the memory
    /// functions are the object's own, and on x86-64 nothing uses the red
    /// zone, which an interrupt would overwrite.
    #[test]
    fn no_os_enters_with_nothing() {
        let text = native_text("x86_64-unknown-none", thread_insts());
        for want in [
            "define void @.lilac.native_entry()",
            "@.lilac.trace_head.slot = internal global ptr null",
            "define weak ptr @memcpy(",
        ] {
            assert!(text.contains(want), "{want}: {text}");
        }
        let groups: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("attributes #"))
            .collect();
        let defined = text
            .lines()
            .filter(|line| line.starts_with("define "))
            .count();
        assert!(defined > 0);
        for line in text.lines().filter(|line| line.starts_with("define ")) {
            let group = line
                .rsplit_once('#')
                .map_or("", |(_, rest)| rest.split_whitespace().next().unwrap_or(""));
            let attributes = groups
                .iter()
                .find(|g| g.starts_with(&format!("attributes #{group} ")))
                .unwrap_or_else(|| panic!("no attributes: {line}"));
            assert!(attributes.contains("noredzone"), "{line}: {attributes}");
        }
        let arm = native_text("aarch64-unknown-none", thread_insts());
        assert!(arm.contains("define void @.lilac.native_entry()"), "{arm}");
        assert!(!arm.contains("noredzone"), "{arm}");
    }

    /// The attributes of each function that `text` defines, with its line.
    fn attributes_of(text: &str) -> Vec<(String, String)> {
        let group = |line: &str| {
            let (_, rest) = line.rsplit_once('#')?;
            let start = format!("attributes #{} ", rest.split_whitespace().next()?);
            text.lines().find(|line| line.starts_with(&start))
        };
        text.lines()
            .filter(|line| line.starts_with("define "))
            .map(|line| {
                let attributes = group(line).unwrap_or_default();
                (line.to_owned(), attributes.to_owned())
            })
            .collect()
    }

    /// Each function of a Windows program says how to find its caller, the
    /// backend's own too: a profiler and a debugger go no further than one that
    /// doesn't.
    #[test]
    fn every_windows_function_says_how_to_unwind() {
        let text = native_text("x86_64-pc-windows-msvc", thread_insts());
        let defined = attributes_of(&text);
        assert!(text.contains("@memset("), "{text}");
        for (line, attributes) in defined {
            assert!(attributes.contains("uwtable"), "{line}: {attributes}");
        }
    }

    /// Frame pointers are kept in every function, and only when asked for.
    #[test]
    fn frame_pointers_are_kept_when_asked_for() {
        let triple = "x86_64-unknown-linux-gnu";
        let module = executable_module(triple, thread_insts());
        for keeps in [false, true] {
            let backend = lilac_codegen_llvm::LlvmBackend::new(target(triple), OptLevel::O2)
                .with_frame_pointers(keeps);
            let text = backend.emit_llvm(&module).expect("lowers");
            let defined = attributes_of(&text);
            assert!(!defined.is_empty());
            for (line, attributes) in defined {
                let has = attributes.contains("\"frame-pointer\"=\"all\"");
                assert_eq!(has, keeps, "{line}: {attributes}");
            }
        }
    }

    /// A code model reaches the target machine, which emits the object.
    #[test]
    fn a_code_model_reaches_the_machine() {
        let triple = "x86_64-unknown-none";
        let backend = lilac_codegen_llvm::LlvmBackend::new(target(triple), OptLevel::O0)
            .with_code_model(Some(lilac_target::CodeModel::Kernel));
        let module = executable_module(triple, thread_insts());
        backend
            .emit_object(&module, Entry::Native, &mut |_| {})
            .expect("a kernel-model object");
    }

    /// A native macOS module defines none of the C-runtime replacements: it
    /// links `libSystem`, which has them.
    #[test]
    fn macos_native_uses_libsystem() {
        let triple = "aarch64-apple-darwin";
        let module = executable_module(triple, Vec::new());
        let backend = lilac_codegen_llvm::LlvmBackend::new(target(triple), OptLevel::O0);
        let context = inkwell::context::Context::create();
        let (built, _) = backend
            .build_module(
                &context,
                &module,
                inkwell::targets::RelocMode::PIC,
                Entry::Native,
                false,
                &mut |_| {},
            )
            .expect("builds");
        let text = built.print_to_string().to_string();
        assert!(text.contains("define void @.lilac.start("), "{text}");
        assert!(
            text.contains("define i32 @.lilac.native_entry(i32"),
            "{text}"
        );
        for symbol in ["@memcpy(", "@memmove(", "@memset("] {
            assert!(!text.contains(symbol), "{symbol}: {text}");
        }
    }

    /// `Entry::Native` emits a COFF object (linking and running it is covered
    /// by the CLI's build and run tests).
    #[test]
    fn native_entry_emits_an_object() {
        let bytes = backend()
            .emit_object(
                &main_module("x86_64-pc-windows-msvc"),
                Entry::Native,
                &mut |_| {},
            )
            .expect("native object");
        assert_eq!(bytes.get(..2), Some(&[0x64, 0x86][..]));
    }

    /// Every target is initialized, not just the host: emitting for a triple
    /// that is not the build host's architecture must succeed. `aarch64-apple-
    /// darwin` is deliberately neither `x86_64` nor Windows.
    #[test]
    fn emits_for_non_native_triple() {
        let backend =
            lilac_codegen_llvm::LlvmBackend::new(target("aarch64-apple-darwin"), OptLevel::O0);
        let module = lilac_ir::LirModule::new(target("aarch64-apple-darwin"));
        let text = backend.emit_llvm(&module).expect("non-native target emits");
        assert!(
            text.contains("target triple = \"aarch64-apple-darwin\""),
            "{text}"
        );
    }

    #[test]
    fn empty_module_emits_verifyable_ir() {
        let backend = lilac_codegen_llvm::LlvmBackend::new(
            target("x86_64-pc-windows-msvc"),
            lilac_codegen::OptLevel::O0,
        );
        let module = lilac_ir::LirModule::new(target("x86_64-pc-windows-msvc"));
        let text = backend.emit_llvm(&module).expect("emits");
        assert!(
            text.contains("target triple = \"x86_64-pc-windows-msvc\""),
            "{text}"
        );
    }

    fn backend_with(optimize: OptLevel) -> lilac_codegen_llvm::LlvmBackend {
        lilac_codegen_llvm::LlvmBackend::new(target("x86_64-pc-windows-msvc"), optimize)
    }

    /// A LIR function keeps its name, and an executable gains an
    /// `i32 @main(argc, argv, envp)` wrapper that calls the entry stub, which
    /// never returns.
    #[test]
    fn emits_main_entry_wrapper() {
        let text = emit(&executable_module("x86_64-pc-windows-msvc", Vec::new()));
        assert!(text.contains("define void @.root.main()"), "{text}");
        assert!(text.contains("define i32 @main(i32"), "{text}");
        assert!(text.contains("call void @.lilac.start(i64"), "{text}");
        assert!(text.contains("call void @.root.main()"), "{text}");
    }

    /// A value place passed to a `ref` parameter is passed as its own address: that
    /// is the reference.
    #[test]
    fn coerces_value_argument_to_ref_parameter() {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        module
            .layouts
            .insert("Pair".to_owned(), struct_layout(&[("a", "#bit32")]));
        module.funcs.push(func(
            "hook",
            &[("from", "ref #Pair")],
            &[],
            vec![ret_block("entry", Vec::new())],
        ));
        let mut insts = Vec::new();
        alloca(&mut insts, "p", "#Pair");
        call(&mut insts, LirCallee::Func("hook".into()), &["p"], &[]);
        module.funcs.push(func(
            ".root.main",
            &[],
            &[],
            vec![ret_block("entry", insts)],
        ));
        let text = emit(&module);
        assert!(text.contains("define void @hook(ptr %in0)"), "{text}");
        assert!(text.contains("store ptr %p, ptr %0"), "{text}");
        assert!(text.contains("%1 = load ptr, ptr %0"), "{text}");
        assert!(text.contains("call void @hook(ptr %1)"), "{text}");
    }

    /// A module without the entry stub (not an executable) gets no C entry
    /// wrapper, even with a `main`.
    #[test]
    fn omits_entry_wrapper_without_the_stub() {
        let text = emit(&LirModule::new(target("x86_64-pc-windows-msvc")));
        assert!(!text.contains(".root.main"), "{text}");
        assert!(!text.contains("define i32 @main"), "{text}");
        let text = emit(&main_module("x86_64-pc-windows-msvc"));
        assert!(text.contains("define void @.root.main()"), "{text}");
        assert!(!text.contains("define i32 @main"), "{text}");
    }

    /// A function whose arithmetic is redundant under a loaded value: `-O0`
    /// keeps the `add`/`mul`, `-O2` folds them away, so the two printouts
    /// differ (the pass pipeline ran).
    fn redundant_arith_module() -> LirModule {
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let mut insts = Vec::new();
        alloca(&mut insts, "a", "#bit32");
        insts.push(LirInst::Const {
            dst: "one".into(),
            value: LirConst::Int(1),
            ty: t("#bit32"),
            span: span(),
        });
        copy_place(&mut insts, LirOperand::Reg("one".into()), "a");
        insts.push(LirInst::CopyReg {
            src: LirOperand::Place("a".into()),
            dst: "ra".into(),
            ty: t("#bit32"),
            span: span(),
        });
        insts.push(LirInst::CopyReg {
            src: LirOperand::Place("a".into()),
            dst: "rb".into(),
            ty: t("#bit32"),
            span: span(),
        });
        arith(&mut insts, ArithOp::IAdd, "ra", "rb", "sum", "#bit32");
        arith(&mut insts, ArithOp::IMul, "sum", "ra", "prod", "#bit32");
        copy_place(&mut insts, LirOperand::Reg("prod".into()), "a");
        module
            .funcs
            .push(func("f", &[], &[], vec![ret_block("entry", insts)]));
        module
    }

    #[test]
    fn o2_runs_pass_pipeline() {
        let module = redundant_arith_module();
        let o0 = backend_with(OptLevel::O0)
            .emit_llvm(&module)
            .expect("O0 emits");
        let o2 = backend_with(OptLevel::O2)
            .emit_llvm(&module)
            .expect("O2 emits");
        assert_ne!(o0, o2, "the -O2 pipeline must change the IR");
    }

    /// The ICE message lowering `module` raises.
    fn ice_of(module: &LirModule) -> String {
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = backend().emit_llvm(module);
        }))
        .expect_err("lowering raises an ICE");
        panic.downcast_ref::<String>().cloned().unwrap_or_default()
    }

    /// A backend ICE points at the LIR instruction it was lowering.
    #[test]
    fn instruction_ice_carries_its_span() {
        let at = Span::new(7, 9, lilac_span::FileId(3));
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let insts = vec![LirInst::CopyReg {
            src: LirOperand::Reg("missing".into()),
            dst: "x".into(),
            ty: t("#bit32"),
            span: at,
        }];
        module
            .funcs
            .push(func("f", &[], &[], vec![ret_block("entry", insts)]));
        let message = ice_of(&module);
        assert!(
            message.starts_with(&format!("ICE at {at:?}: use of undefined register")),
            "{message}"
        );
    }

    /// A backend ICE points at the terminator it was lowering.
    #[test]
    fn terminator_ice_carries_its_span() {
        let at = Span::new(11, 20, lilac_span::FileId(2));
        let mut module = LirModule::new(target("x86_64-pc-windows-msvc"));
        let block = LirBlock {
            label: "entry".into(),
            insts: Vec::new(),
            term: LirTerm::BranchIf {
                cond: "missing".into(),
                then: "entry".into(),
                els: Some("entry".into()),
                span: at,
            },
            span: at,
        };
        module.funcs.push(func("f", &[], &[], vec![block]));
        let message = ice_of(&module);
        assert!(
            message.starts_with(&format!("ICE at {at:?}: branch on undefined register")),
            "{message}"
        );
    }
}

/// The target table against LLVM: every target `Target::parse` accepts
/// builds a `TargetMachine` (2.5), and LLVM's data layout agrees with
/// `Target::scalar_layout` on every scalar (2.6) and with `lilac-layout` on
/// a struct of them, so the table cannot drift from what LLVM emits.
#[cfg(test)]
mod target_tests {
    use inkwell::context::Context;
    use inkwell::targets::{
        CodeModel, InitializationConfig, RelocMode, Target as LlvmTarget, TargetMachine,
        TargetTriple,
    };
    use inkwell::types::BasicTypeEnum;
    use inkwell::{AddressSpace, OptimizationLevel};
    use lilac_codegen::{Backend, OptLevel};
    use lilac_ir::{LirLayout, LirModule, LirTy};
    use lilac_target::{Abi, Arch, Os, Scalar, Target, Vendor};

    /// Every four-component triple `Target::parse` accepts.
    fn accepted() -> Vec<Target> {
        let mut targets = Vec::new();
        for arch in Arch::ALL {
            for vendor in Vendor::ALL {
                for os in Os::ALL {
                    for abi in Abi::ALL {
                        let triple = format!(
                            "{}-{}-{}-{}",
                            arch.as_str(),
                            vendor.as_str(),
                            os.as_str(),
                            abi.as_str()
                        );
                        if let Ok(target) = Target::parse(&triple) {
                            targets.push(target);
                        }
                    }
                }
            }
        }
        targets
    }

    fn machine(target: Target) -> TargetMachine {
        LlvmTarget::initialize_all(&InitializationConfig::default());
        let triple = TargetTriple::create(&target.to_triple());
        let llvm = LlvmTarget::from_triple(&triple)
            .unwrap_or_else(|error| panic!("LLVM has no target `{target}`: {error}"));
        llvm.create_target_machine(
            &triple,
            target.arch.baseline_cpu(),
            target.baseline_features(),
            OptimizationLevel::None,
            RelocMode::Default,
            CodeModel::Default,
        )
        .unwrap_or_else(|| panic!("no target machine for `{target}`"))
    }

    #[test]
    fn every_accepted_target_builds_a_target_machine() {
        let targets = accepted();
        assert!(targets.len() > 300, "{} targets", targets.len());
        for target in &targets {
            machine(*target);
        }
    }

    /// Every supported target makes an object, in debug and optimized:
    /// LLVM refuses (or crashes on) a machine whose features its system
    /// does not run, such as Arm code on Windows, which is Thumb only.
    #[test]
    fn every_supported_target_makes_an_object() {
        for target in Target::supported() {
            for optimize in [OptLevel::O0, OptLevel::O2] {
                let context = Context::create();
                let (module, machine) = super::LlvmBackend::new(target, optimize)
                    .prepare_module(&context, RelocMode::Default)
                    .unwrap_or_else(|error| panic!("{target}: {error}"));
                let ty = context.void_type().fn_type(&[], false);
                let builder = context.create_builder();
                let [inlined, caller] = ["inlined", "caller"].map(|name| {
                    let function = module.add_function(name, ty, None);
                    builder.position_at_end(context.append_basic_block(function, "entry"));
                    builder.build_return(None).expect("a return");
                    function
                });
                let first = caller
                    .get_first_basic_block()
                    .and_then(inkwell::basic_block::BasicBlock::get_terminator);
                builder.position_before(&first.expect("the return"));
                builder.build_call(inlined, &[], "").expect("a call");
                let kind = inkwell::attributes::Attribute::get_named_enum_kind_id("alwaysinline");
                inlined.add_attribute(
                    inkwell::attributes::AttributeLoc::Function,
                    context.create_enum_attribute(kind, 0),
                );
                let backend = super::LlvmBackend::new(target, optimize);
                module
                    .run_passes(
                        backend.optimize_settings().1,
                        &machine,
                        inkwell::passes::PassBuilderOptions::create(),
                    )
                    .unwrap_or_else(|error| panic!("{target}: {error}"));
                machine
                    .write_to_memory_buffer(&module, inkwell::targets::FileType::Object)
                    .unwrap_or_else(|error| panic!("{target}: {error}"));
            }
        }
    }

    /// 32-bit x86 computes floats in SSE2 (`Arch::baseline_cpu`), never on
    /// the x87 stack, whose 80-bit registers round each result twice.
    #[test]
    fn x86_floats_use_sse2() {
        let context = Context::create();
        let backend = super::LlvmBackend::new(
            Target::parse("i686-unknown-linux-gnu").expect("a triple"),
            OptLevel::O0,
        );
        let (module, machine) = backend
            .prepare_module(&context, RelocMode::Default)
            .expect("an i686 machine");
        let double = context.f64_type();
        let function = module.add_function(
            "add",
            double.fn_type(&[double.into(), double.into()], false),
            None,
        );
        let builder = context.create_builder();
        builder.position_at_end(context.append_basic_block(function, "entry"));
        let sum = builder
            .build_float_add(
                function.get_nth_param(0).expect("a").into_float_value(),
                function.get_nth_param(1).expect("b").into_float_value(),
                "sum",
            )
            .expect("an add");
        builder.build_return(Some(&sum)).expect("a return");
        let assembly = machine
            .write_to_memory_buffer(&module, inkwell::targets::FileType::Assembly)
            .expect("assembly");
        let text = String::from_utf8_lossy(assembly.as_slice());
        assert!(text.contains("addsd"), "{text}");
        assert!(!text.contains("%st"), "{text}");
    }

    /// Only a rare way in this function calls anything. LLVM alone sets its frame
    /// there, so the loop has none, and a profiler would miss who called it.
    #[test]
    fn a_function_that_calls_nothing_sets_its_frame_first() {
        let text = "
            define i64 @f(i64 %n) {
            entry:
              %none = icmp slt i64 %n, 1
              br i1 %none, label %rare, label %loop, !prof !0
            rare:
              call void @g()
              ret i64 0
            loop:
              %i = phi i64 [ 0, %entry ], [ %next, %loop ]
              %x = phi i64 [ 7, %entry ], [ %mixed, %loop ]
              %times = mul i64 %x, 31
              %mixed = xor i64 %times, %i
              %next = add i64 %i, 1
              %done = icmp eq i64 %next, %n
              br i1 %done, label %out, label %loop
            out:
              ret i64 %mixed
            }
            declare void @g()
            !0 = !{!\"branch_weights\", i32 1, i32 1000000}";
        let first_instruction = |sets_first: bool| {
            let context = Context::create();
            let target = Target::parse("x86_64-unknown-linux-gnu").expect("a triple");
            let backend = super::LlvmBackend::new(target, OptLevel::O2);
            let (_, machine) = backend
                .prepare_module(&context, RelocMode::PIC)
                .expect("a machine");
            let buffer = inkwell::memory_buffer::MemoryBuffer::create_from_memory_range_copy(
                text.as_bytes(),
                "f",
            );
            let module = context.create_module_from_ir(buffer).expect("parses");
            super::native::keep_frame_pointers(&context, &module);
            if sets_first {
                super::native::set_frames_first(module.get_context(), &module);
            }
            let assembly = machine
                .write_to_memory_buffer(&module, inkwell::targets::FileType::Assembly)
                .expect("assembly");
            let assembly = String::from_utf8_lossy(assembly.as_slice()).into_owned();
            let (_, body) = assembly.split_once("\nf:").expect("the function");
            body.lines()
                .map(str::trim)
                .find(|line| !line.is_empty() && !line.starts_with(['.', '#']))
                .expect("an instruction")
                .to_owned()
        };
        assert_eq!(first_instruction(true), "pushq\t%rbp");
        // Otherwise the mark isn't needed any more.
        assert_ne!(first_instruction(false), "pushq\t%rbp");
    }

    #[test]
    fn scalar_layouts_match_llvm() {
        let context = Context::create();
        for target in accepted() {
            let data = machine(target).get_target_data();
            for scalar in Scalar::ALL {
                let ty: BasicTypeEnum = match scalar {
                    Scalar::Bit8 => context.i8_type().into(),
                    Scalar::Bit16 => context.i16_type().into(),
                    Scalar::Bit32 => context.i32_type().into(),
                    Scalar::Bit64 => context.i64_type().into(),
                    Scalar::Float16 => context.f16_type().into(),
                    Scalar::Float32 => context.f32_type().into(),
                    Scalar::Float64 => context.f64_type().into(),
                    Scalar::Float128 => context.f128_type().into(),
                    Scalar::Pointer => context.ptr_type(AddressSpace::default()).into(),
                };
                let llvm = (
                    data.get_abi_size(&ty),
                    u64::from(data.get_abi_alignment(&ty)),
                );
                assert_eq!(target.scalar_layout(scalar), llvm, "{target} {scalar:?}");
            }
            // `@bit_native` is LLVM's pointer-sized integer.
            let native = context.ptr_sized_int_type(&data, None);
            assert_eq!(
                target.scalar_layout(Scalar::Pointer),
                (
                    data.get_abi_size(&native),
                    u64::from(data.get_abi_alignment(&native))
                ),
                "{target} @bit_native"
            );
        }
    }

    /// A template ([`lilac_ir::format_template_layout`]) is laid out as
    /// LLVM lays out the C struct `{ iN holes; { { iN, ptr }, ptr } parts[3];
    /// }` on every accepted target.
    #[test]
    fn template_layouts_match_llvm() {
        let context = Context::create();
        for target in accepted() {
            let data = machine(target).get_target_data();
            let native = context.ptr_sized_int_type(&data, None);
            let ptr = context.ptr_type(AddressSpace::default());
            let text = context.struct_type(&[native.into(), ptr.into()], false);
            let part = context.struct_type(&[text.into(), ptr.into()], false);
            let template = context.struct_type(&[native.into(), part.array_type(3).into()], false);
            let ours = lilac_ir::format_template_layout(2, &target).expect("fits");
            let theirs = (
                data.get_abi_size(&template),
                u64::from(data.get_abi_alignment(&template)),
                data.offset_of_element(&template, 1),
            );
            assert_eq!(
                (ours.size, ours.align, Some(ours.fields[1].offset)),
                theirs,
                "{target}"
            );
            let our_part =
                lilac_ir::builtin_layout(&LirTy::format_part(), &target).expect("a part");
            assert_eq!(
                (our_part.size, Some(our_part.fields[1].offset)),
                (data.get_abi_size(&part), data.offset_of_element(&part, 1)),
                "{target}"
            );
        }
    }

    /// The backend checks every layout against LLVM's placement; a struct of
    /// every scalar, an array and a nested struct lowers on every supported
    /// target.
    #[test]
    fn layouts_lower_on_every_supported_target() {
        let t = |text: &str| LirTy::parse(text).expect("type spelling");
        for target in Target::supported() {
            let mut module = LirModule::new(target);
            let inner = LirLayout::of_struct(
                vec![("a".to_owned(), t("#bit8")), ("b".to_owned(), t("#fbit64"))],
                &module.layouts,
                &target,
            )
            .expect("fits");
            module.layouts.insert("Inner".to_owned(), inner);
            let fields = [
                "#bit8",
                "#bit64",
                "#bit16",
                "#fbit128",
                "#bit8",
                "#fbit16",
                "#bit32",
                "ref #Inner",
                "#fbit32",
                "#bit_native",
                "#Inner",
                "[3 x #Inner]",
                "#byte_buffer",
            ]
            .iter()
            .enumerate()
            .map(|(index, ty)| (format!("f{index}"), t(ty)))
            .collect();
            let outer = LirLayout::of_struct(fields, &module.layouts, &target).expect("fits");
            module.layouts.insert("Outer".to_owned(), outer);
            let backend = crate::LlvmBackend::new(target, OptLevel::O0);
            backend
                .emit_llvm(&module)
                .unwrap_or_else(|error| panic!("{target}: {error}"));
        }
    }
}
