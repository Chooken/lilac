//! Constant expressions (SPEC "Constant conditions"): a structural evaluator
//! over HIR, the one place that says what is constant and what its value
//! is. Typeck runs it once a program has checked: a walk over each body
//! ([`Evaluator::answers`]) records which arm of an `if`, `and`/`or` or
//! `match` is live ([`lilac_hir::Known`]), which lowering reads, and finds
//! the constant mistakes (`E037`, `E085`). Everything else about constants
//! (arithmetic on runtime values, inlining) is the backend's job.
//!
//! The evaluator walks the expression tree with an environment of `=>`
//! parameters and `match` captures. It has no memory model, no loops and no
//! fuel: a `=>` call whose definition is already being expanded is not
//! constant, so evaluation always terminates. `None` means "not constant",
//! which is never an error by itself; when the reason is a division or a
//! `@panic` that panics, the evaluator says so ([`ConstantPanic`], `E085`).
//!
//! What it needs to know about the program comes through [`Facts`].

#![forbid(unsafe_code)]

mod answers;
mod eval;
mod float;
mod int;

use lilac_hir::{EqualityHook, FuncKey, HirExpr, HirFunc, Layout};
use lilac_layout::SizeAlign;
use lilac_resolve::DefId;
use lilac_target::Target;
use lilac_ty::{TypeId, TypeRef, Types};

pub use answers::{Answers, Bad, BadKind};
pub use eval::{Choice, Evaluator};
pub use int::mask_of;
pub use lilac_hir::Value;

/// What an evaluation reads from the program. Typeck implements it.
pub trait Facts {
    /// The type table.
    fn types(&self) -> &Types;
    /// The target, which fixes `@bit_native`'s width.
    fn target(&self) -> &Target;
    /// The checked instance `key`.
    fn func(&self, key: &FuncKey) -> Option<&HirFunc>;
    /// The checked value of the constant `def`.
    fn constant(&self, def: DefId) -> Option<&HirExpr>;
    /// The layout of the structure or either `id`.
    fn layout(&self, id: TypeId) -> Option<&Layout>;
    /// The size and alignment of `ty` on the target.
    fn size_align(&self, ty: TypeRef) -> Option<SizeAlign>;
    /// The `@eql` of `id` ([`lilac_hir::HirProgram::equality`]).
    fn equality(&self, id: TypeId) -> Option<&EqualityHook>;
    /// Whether the type `id` itself has an `@on_drop` or an `@on_copy`.
    fn has_own_hook(&self, id: TypeId) -> bool;
}

/// Why an operation with constant operands panics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConstantPanic {
    /// An integer division's divisor is zero.
    ByZero,
    /// A signed `MIN` divided by `-1`: the quotient does not fit.
    Overflow,
    /// A `=>` body reaches a `@panic` with this literal message
    /// (`Standard`'s overflow checks).
    Message(String),
}

impl ConstantPanic {
    /// The panic message, also the `E085` message.
    #[must_use]
    pub fn message(&self) -> &str {
        match self {
            Self::ByZero => "division by zero",
            Self::Overflow => "division overflow",
            Self::Message(message) => message,
        }
    }

    /// The `E085` label at the operation.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::ByZero => "the divisor is zero",
            Self::Overflow => "the minimum signed value divided by -1 does not fit",
            Self::Message(_) => "this panics with these constant operands",
        }
    }
}
