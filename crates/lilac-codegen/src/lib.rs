//! The `Backend` trait: the frontend never imports LLVM directly.
//!
//! Mirrors `rustc_codegen_ssa`: backends implement one trait, the driver picks
//! with `--backend=` (LLVM today).

#![forbid(unsafe_code)]

pub use lilac_ir::Entry;
use lilac_ir::LirModule;

/// Optimization level for the LLVM pipeline (LLVM's `O0`..`O3`, `Os`).
///
/// Defined here so backend crates can take an optimization level without
/// depending on the driver. The driver's user-facing `OptimizeMode` maps onto
/// these in the CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OptLevel {
    /// No optimization.
    #[default]
    O0,
    /// Light optimization.
    O1,
    /// Moderate optimization.
    O2,
    /// Aggressive optimization.
    O3,
    /// Optimize for size.
    Os,
}

/// A step of object emission, reported to [`Backend::emit_object`]'s
/// callback before it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodegenStep {
    /// LIR to backend IR.
    Lower,
    /// Verifying the backend IR.
    Verify,
    /// The optimization pipeline.
    Optimize,
    /// Writing machine code.
    Emit,
}

/// What an object file was made from, as numbers: two files that differ in
/// anything differ in both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Origin {
    /// What the backend read to write its code, when it can tell before it does.
    pub reads: Option<u128>,
    /// Its code, and how that was to be written. It may stay as it was when what
    /// was read did not.
    pub code: u128,
}

/// One of the numbers of an [`Origin`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MadeFrom {
    /// [`Origin::reads`].
    Reads(u128),
    /// [`Origin::code`].
    Code(u128),
}

/// One object file of a program.
#[derive(Debug)]
pub enum Object {
    /// Its bytes, and what they were made from, when the backend can say.
    Written(Vec<u8>, Option<Origin>),
    /// The caller has it from before, made from this.
    Kept(Origin),
}

/// The origin of object `index` of the program, when the caller still has the
/// one made from the [`MadeFrom`]. Asked on the backend's threads.
pub type HasObject<'a> = dyn Fn(usize, MadeFrom) -> Option<Origin> + Sync + 'a;

/// Code-generation backend over verified [`LirModule`]s.
pub trait Backend {
    /// Backend name for `--backend=` selection.
    fn name(&self) -> &'static str;

    /// Compiles a verified module to an object file for the target, entered
    /// through `entry`. `on_step` is called before each [`CodegenStep`].
    ///
    /// Backends that cannot write objects keep the default error.
    fn emit_object(
        &self,
        _module: &LirModule,
        _entry: Entry,
        _on_step: &mut dyn FnMut(CodegenStep),
    ) -> Result<Vec<u8>, String> {
        Err(format!(
            "backend `{}` cannot emit object files",
            self.name()
        ))
    }

    /// Compiles a verified module to one or more object files the linker
    /// takes together, so a backend may write parts of a large module on
    /// several threads, and leave out those `has` says the caller still
    /// has. The default is [`Backend::emit_object`]'s one.
    fn emit_objects(
        &self,
        module: &LirModule,
        entry: Entry,
        _has: &HasObject<'_>,
        on_step: &mut dyn FnMut(CodegenStep),
    ) -> Result<Vec<Object>, String> {
        let object = self.emit_object(module, entry, on_step)?;
        Ok(vec![Object::Written(object, None)])
    }

    /// Emits textual LLVM IR for a verified module.
    ///
    /// Backends that do not produce LLVM IR keep the default error, which names
    /// the backend so a `--backend=` mismatch is diagnosable.
    fn emit_llvm(&self, _module: &LirModule) -> Result<String, String> {
        Err(format!("backend `{}` cannot emit LLVM IR", self.name()))
    }
}
