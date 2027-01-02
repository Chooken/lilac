//! The [`Checker`](crate::Checker)'s state, by what owns it.

use std::collections::VecDeque;

use lilac_error::{Diagnostic, ErrorGuaranteed};
use lilac_hir::FuncKey;
use lilac_resolve::{ArmId, DefId};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::Span;
use lilac_ty::{FuncSig, TypeId, TypeRef};

use crate::closures::Bound;
use crate::copying::CopyRules;
use crate::hooks::Hooks;
use crate::notes::NoteHooks;
use crate::ownership::Waiting;
use crate::{aliases, generics, reflect, Instance, TypeState};

/// What the program declares, as it is resolved.
#[derive(Clone, Default)]
pub(crate) struct Declarations {
    /// Declared signatures by definition (templates for generic ones).
    pub sigs: HashMap<DefId, FuncSig>,
    /// What each parameter that takes any function says of it, by the
    /// function and its hidden generic parameter's index
    /// (`closures.rs`).
    pub bounds: HashMap<(DefId, usize), Bound>,
    /// Definitions whose signature failed (callers stay silent).
    pub failed_sigs: HashSet<DefId>,
    /// The concrete hook table.
    pub hooks: Hooks,
    /// The program's `@note`s.
    pub notes: NoteHooks,
    /// Declared types of module constants.
    pub const_types: HashMap<DefId, TypeRef>,
    /// The type of the value each generic parameter takes that takes one, by
    /// its declaration and its place there (`value_args.rs`).
    pub value_types: HashMap<(DefId, usize), TypeRef>,
    /// Those being worked out, each because the one before needs it.
    pub open_value_types: Vec<(DefId, usize)>,
    /// The hooks nobody can call, which was reported: once, whatever instances
    /// their type has.
    pub misshapen: HashSet<DefId>,
    /// Each type alias met so far (`aliases::AliasState`).
    pub aliases: HashMap<DefId, aliases::AliasState>,
    /// The type conditions have (`condition_type.rs`), once
    /// `condition_known` is set.
    pub condition: Option<TypeId>,
    pub condition_known: bool,
    /// The aliases being resolved, innermost last (for `E074`'s chain).
    pub alias_stack: Vec<DefId>,
}

/// The function instances: which there are, which wait, and the limits on
/// how many there may be.
#[derive(Clone, Default)]
pub(crate) struct Worklist {
    /// Every requested function instance.
    pub instances: HashMap<FuncKey, Instance>,
    /// Instances whose bodies are still to be checked.
    pub queue: VecDeque<FuncKey>,
    /// Instances recursive requests put at the front of the queue while
    /// the current body is checked (`Checker::request`).
    pub front: usize,
    /// The checked bodies whose ownership is still to be settled.
    pub waiting: Vec<Waiting>,
    /// The constants with captures, whose ownership is still to be settled.
    pub waiting_constants: Vec<DefId>,
    /// Where each checked instance is in `out.funcs`.
    pub func_index: HashMap<FuncKey, usize>,
    /// Whether every hook is parked until something checked uses it, not
    /// only the non-RAII hooks of generic instances (`decide_conditions`).
    pub park_hooks: bool,
    /// Constants that waited for a use ([`Checker::waits_for_use`]) and got
    /// one, still to be checked.
    pub constants: Vec<DefId>,
    /// Checks only what these arms declare, and what it uses
    /// (`check_arms`).
    pub only: Option<HashSet<ArmId>>,
    /// Set when the `@entry` body being checked names a missing root item
    /// outside an executable, so the hook is dropped rather than reported.
    pub entry_unresolved: bool,
    /// What the `@entry` being checked calls through `@root`.
    pub entry_roots: Vec<DefId>,
    /// Generic instances built so far in this pass (`E068` past
    /// `MAX_INSTANCES`); the template pass counts its own.
    pub generic_instances: usize,
    /// The `E068` that stopped instantiating, once the budget ran out:
    /// every later new instance fails with it.
    pub instance_limit: Option<ErrorGuaranteed>,
    /// Each generic definition that recursed too deep (`E051`), with whether
    /// the chain was a template's: a later recursive request of it fails
    /// rather than starting the descent again.
    pub recursion_limited: HashSet<(DefId, bool)>,
    /// The first recursion `E051`, which those later failures carry.
    pub recursion_error: Option<ErrorGuaranteed>,
}

/// The concrete types laid out, and what is known of each.
#[derive(Clone, Default)]
pub(crate) struct TypeLayouts {
    /// Concrete object/enum types seen so far.
    pub type_states: HashMap<TypeId, TypeState>,
    /// The size and alignment of each concrete object, enum and array type
    /// laid out so far (`layout.rs`).
    pub sizes: HashMap<TypeId, lilac_layout::SizeAlign>,
    /// Function and array types `ensure_type` has made sure of (objects and
    /// enums are in [`TypeLayouts::type_states`]).
    pub ensured: HashSet<TypeId>,
    /// Types whose layout is being computed (innermost last).
    pub type_stack: Vec<TypeId>,
    /// How many times each definition is on [`TypeLayouts::type_stack`].
    pub type_counts: HashMap<DefId, u32>,
    /// Each definition whose layout recursed too deep (`E051`): a later
    /// layout of it inside itself fails.
    pub type_recursion_limited: HashSet<DefId>,
    /// Where the program names the outermost type being laid out.
    pub named_at: Option<Span>,
    /// Referents of `ref`s and what the hooks of its parts name, laid out once it
    /// is (`Checker::ensure_type`).
    pub deferred_refs: Vec<DeferredType>,
    /// Concrete `tagless either` types laid out so far, with their
    /// definitions, for the payload hook check.
    pub unions: Vec<(TypeId, DefId)>,
    /// The hooks of the types laid out whose `if` is not decided yet, with
    /// where the type is named (`conditional_hooks.rs`).
    pub undecided_hooks: Vec<(FuncKey, Span)>,
    /// Whether every hook is known, so that a condition may ask for one, and
    /// none is being decided.
    pub decides_hooks: bool,
    /// Whether each laid-out type copies, and runs hooks.
    pub copying: CopyRules,
    /// The declarations already reported for storing a `ref` (`E072`,
    /// `stored.rs`), by the type's span.
    pub stored_refs: HashSet<lilac_span::Span>,
    /// The variants already reported for having no payload (`E088`).
    pub failed_variants: HashSet<DefId>,
    /// The eithers already reported for their tag numbers (`E091`, `E020`).
    pub failed_tags: HashSet<DefId>,
    /// The eithers that say their tag's type, whose hooks are looked at once
    /// all are known.
    pub tagged: Vec<(DefId, TypeRef, Span)>,
}

/// What computed array lengths need (`lengths.rs`).
#[derive(Clone, Default)]
pub(crate) struct Lengths {
    /// Each computed array length that is the same everywhere, by the span of
    /// its expression (`Checker::array_length`); `None` after its error.
    pub known: HashMap<Span, Option<u64>>,
    /// Where the declaration being resolved last wrote a value worked out from
    /// a generic parameter (`Checker::open_value`).
    pub open: Option<Span>,
    /// The constants and functions being checked, outermost first.
    pub checking: Vec<DefId>,
    /// The constants and globals whose types are being worked out, outermost first.
    pub stating: Vec<DefId>,
    /// The one of `stating` that the length being worked out needs the type of.
    pub circle: Option<DefId>,
    /// The names of the locals the body being checked has declared so far.
    pub body_locals: HashSet<String>,
}

/// What `E042` is made from (`generics.rs`): who asked for each instance, and
/// which failed.
#[derive(Clone, Default)]
pub(crate) struct GenericErrors {
    /// Generic functions with a concrete instance, whose errors that
    /// instance reports (so a template check of them stays silent).
    pub instantiated: HashSet<DefId>,
    /// `E042`s already reported, by instance (one per instance).
    pub reported: HashSet<FuncKey>,
    /// Every site that requested each instance: the requesting instance
    /// (`None` outside a function body) and the use. `E042` traces them.
    pub origins: HashMap<FuncKey, Vec<(Option<FuncKey>, Span)>>,
    /// The hooks without type arguments that code other than their own uses, whose
    /// `origins` nothing keeps.
    pub used_hooks: HashSet<DefId>,
    /// Failed generic instances, reported once every template that can
    /// tell their own errors from their requirements has been checked
    /// (`Checker::emit_failures`).
    pub failures: Vec<generics::Failure>,
    /// Each checked template's errors about no parameter, by code and
    /// primary span: an instance failing one has an error of its own, not
    /// of its arguments. By span, not by [`lilac_hir::ExprId`]: the two
    /// are separate checks of one source text, with trees of their own.
    pub template_errors: HashMap<DefId, HashMap<(&'static str, Span), Diagnostic>>,
}

/// What reflection tests let the code they guard assume.
#[derive(Default)]
pub(crate) struct Assumed {
    /// The hooks a `@has_hook` test assumes over the code being checked
    /// (`reflect.rs`), kept here rather than on the `FnCx` since a
    /// conversion or a format slot finds its hook with none at hand.
    pub hooks: Vec<reflect::Assumption>,
    /// How many of the facts assumed over the code being checked are false of
    /// its types: that code is never compiled, so what it calls is not built
    /// for them (`Checker::request_call`).
    pub ruled_out: usize,
    /// The functions a condition is being read through
    /// (`Checker::read_through`), so that one calling itself ends.
    pub reading: Vec<FuncKey>,
}

/// A type that waits for the one being laid out, and where it is named.
#[derive(Clone, Debug)]
pub(crate) struct DeferredType {
    pub ty: TypeRef,
    pub span: Span,
    /// What is written there, for an array: each length has a place of its own.
    pub syntax: Option<lilac_ast::Type>,
}

impl DeferredType {
    pub fn new(ty: TypeRef, span: Span) -> Self {
        Self {
            ty,
            span,
            syntax: None,
        }
    }
}
