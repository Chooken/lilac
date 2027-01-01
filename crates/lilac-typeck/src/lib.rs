//! Type checking: resolved definitions in, concrete typed HIR out.
//!
//! The checker works through a queue of function instances. Every non-generic
//! function and hook is queued up front; a generic function (or a method of a
//! generic type) is queued the first time a concrete instance is used, and its
//! body is then checked under that instance's arguments (duck typing:
//! requirements are proven per instance). A failure inside an instance body is
//! reported once as `E042` at the use that requested it (see `generics.rs`).
//!
//! Module map: `sigs` (signatures and the hook table), `types` (type syntax,
//! layouts, generic type instances), `body` (statements and scopes), `expr`
//! (expressions and places), `calls` (call and member resolution), `literals`
//! (number literals), `generics` (instance diagnostics).

#![forbid(unsafe_code)]

mod accesses;
mod aliases;
mod arrays;
mod body;
mod build;
mod calls;
mod closures;
mod condition_type;
mod conditional_hooks;
mod conditions;
mod constants;
mod copying;
mod docs;
mod equality;
mod expr;
mod failure;
mod fields;
mod fixpoint;
mod formats;
mod generics;
mod hooks;
mod infer;
mod layout;
mod leaves;
mod lengths;
mod listed;
mod literals;
mod liveness;
mod memory;
mod notes;
mod own;
mod ownership;
mod paths;
mod places;
mod races;
mod readonly;
mod recheck;
mod reflect;
mod renamed;
mod sigs;
mod sink;
mod state;
mod stays;
mod stored;
mod suggest;
mod tags;
mod testing;
mod threads;
mod tried;
mod types;
mod value_args;
mod vectors;

#[cfg(test)]
mod tests;

pub use conditions::decide_conditions;
pub use constants::BadConstant;
pub use lilac_span::parallel::COMPILE_STACK_BYTES;
pub use recheck::{is_used_in_blocks, recheck, Retained};

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use lilac_error::{codes, Diagnostic, Diags, ErrorGuaranteed};
use lilac_hir::{FuncKey, HirFunc, HirProgram};
use lilac_resolve::{ArmId, DefId, DefKind, Origin, Resolved};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::{FileId, SourceFile, Span};
use lilac_target::Target;
use lilac_ty::{Builtin, FuncSig, TypeId, TypeKind, TypeRef, Types};
use sink::{Pending, Sink};
use state::{Assumed, Declarations, GenericErrors, Lengths, TypeLayouts, Worklist};

/// The result of checking a unit.
#[derive(Clone, Debug, Default)]
pub struct Checked {
    /// Concrete typed HIR (usable only when no errors were emitted).
    pub hir: HirProgram,
    /// Declared signature of every function and hook (generic ones as
    /// templates), for editor hovers.
    pub sigs: HashMap<DefId, FuncSig>,
    /// Bodies of generic functions that no instance reached, checked with
    /// their parameters left abstract ([`Checker::check_templates`]). Never
    /// lowered; they exist for semantic tokens and hovers.
    pub templates: Vec<HirFunc>,
    /// What fails whenever it runs, for the driver to report with the
    /// calls that reach it.
    pub bad_constants: Vec<BadConstant>,
    /// What the next check may start from, with [`Options::retain`].
    pub retained: Option<Retained>,
    /// Which functions the checked code names ([`Checked::is_named`]).
    named: Named,
}

/// What of the program asked for each function, code that never runs and
/// generic functions nothing instantiates included.
#[derive(Clone, Debug, Default)]
struct Named {
    origins: HashMap<FuncKey, Vec<(Option<FuncKey>, Span)>>,
    /// The plain hooks that code other than their own uses.
    hooks: HashSet<DefId>,
}

impl Checked {
    /// Whether anything but itself names the plain function `def` of `res`, or
    /// uses it when it is a hook. One that runs where a value drops or is copied
    /// has no use to see, so it always counts. Nothing is known after a [`recheck`].
    #[must_use]
    pub fn is_named(&self, res: &Resolved, def: DefId) -> bool {
        let own = res.def(def).span;
        if hooks::is_raii_hook(&res.def(def).name) {
            return true;
        }
        let is_other = |(by, at): &(Option<FuncKey>, Span)| match by {
            Some(by) => by.def != def,
            // Outside of a function's body: its own declaration has it
            // checked, anything else is a global or a constant.
            None => at.file != own.file || at.lo < own.lo || own.hi < at.hi,
        };

        let origins = self.named.origins.get(&FuncKey::plain(def));
        origins.is_some_and(|origins| origins.iter().any(is_other))
            || self.named.hooks.contains(&def)
    }
}

/// What a unit is checked for.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // Settings, each by itself.
pub struct Options {
    /// The target: `@bit_native`'s width (its literal range) and every
    /// type's layout, which must fit it (`E067`).
    pub target: Target,
    /// Whether the unit is an executable (`lilac build`): a name `@entry`
    /// cannot find in the root namespace is then `E032`. Otherwise an
    /// `@entry` that names a missing root item is dropped silently, since
    /// nothing enters the program.
    pub require_entry: bool,
    /// Whether to check what a mounted library declares and nothing uses
    /// (`build.check-unused`). When not, a mistake in it goes unreported.
    pub check_unused: bool,
    /// The files whose functions call `@note` (`build.notes`), when the program
    /// has one.
    pub notes: HashMap<FileId, Arc<SourceFile>>,
    /// Set when one function is tried and nothing else is wanted.
    pub tried: Option<Tried>,
    /// Set when only the functions whose names are in these places are checked, with all
    /// that they use: whether some changes would do. An `E103` or `E101` may then be wrong, since
    /// all that is used doesn't say which functions a value may be: that needs the whole program.
    pub focus: Option<Vec<Span>>,
    /// Whether to keep what is known for the next check ([`recheck()`]).
    pub retain: bool,
    /// Whether to list what each value is and what its place wants
    /// ([`lilac_hir::Meaning`]).
    pub meaning: bool,
    /// Stops the check when set (a newer compile is due): the worklist
    /// checks it before each instance and the template pass before each
    /// template, and the output is then incomplete. `None`: never.
    pub cancel: Option<Arc<AtomicBool>>,
}

/// A program that is compiled to try one function.
#[derive(Clone, Debug)]
pub struct Tried {
    /// What runs in the place of the function that `@entry` calls. It takes nothing.
    pub call: DefId,
    /// The namespace whose `@note` is called, whatever others there are.
    pub notes: String,
}

impl Options {
    /// Whether everything waits until one of a few functions comes to it.
    #[must_use]
    pub fn is_partial(&self) -> bool {
        self.tried.is_some() || self.focus.is_some()
    }

    /// Whether [`Options::cancel`] is set.
    #[must_use]
    pub fn cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|cancel| cancel.load(Ordering::Relaxed))
    }
}

/// Checks every definition in `res`, generic functions nothing instantiates
/// included (as templates).
pub fn check(res: &Resolved, types: &mut Types, diags: &mut Diags, options: Options) -> Checked {
    let mut checker = Checker::new(res, types, diags, options);
    checker.check_program();
    checker.note_rules();
    let before = checker.before_templates();
    let templates = checker.check_templates();
    checker.emit_failures();
    let sigs = checker.decls.sigs.clone();
    let retained = checker.retain(before);
    let named = Named {
        origins: std::mem::take(&mut checker.generics.origins),
        hooks: std::mem::take(&mut checker.generics.used_hooks),
    };
    Checked {
        hir: std::mem::take(&mut checker.out),
        sigs,
        templates,
        bad_constants: std::mem::take(&mut checker.bad_constants),
        retained,
        named,
    }
}

/// Checks `res` as a whole for what only a whole program shows: globals
/// across threads (`E103`) and calls that use what is lent (`E101`). It
/// reports those alone, and none when the program has any other error.
pub fn check_globals(res: &Resolved, options: Options) -> Vec<Diagnostic> {
    let mut types = Types::new();
    let mut diags = Diags::new();
    let mut checker = Checker::new(res, &mut types, &mut diags, options);

    if checker.check_program() {
        diags.diagnostics().to_vec()
    } else {
        Vec::new()
    }
}

/// Checks what `arms` (live in `res`) declare, and what it uses, for errors
/// alone. Constants are all checked, since any may decide one.
pub fn check_arms(
    res: &Resolved,
    types: &mut Types,
    diags: &mut Diags,
    options: Options,
    arms: &[ArmId],
) {
    let mut checker = Checker::new(res, types, diags, options);
    checker.work.only = Some(arms.iter().copied().collect());
    checker.work.park_hooks = true;
    checker.run();
    if !checker.cancelled() {
        if checker.diags.error_count() == 0 && checker.generics.failures.is_empty() {
            checker.check_stays();
        }
        checker.check_constants();
    }
    checker.check_templates();
    checker.emit_failures();
    for bad in std::mem::take(&mut checker.bad_constants) {
        checker.diags.emit(bad.diagnostic());
    }
}

/// One entry of the concrete hook table.
#[derive(Clone, Debug)]
pub(crate) struct Hook {
    /// The instance implementing it.
    pub key: FuncKey,
    /// Its concrete signature.
    pub sig: FuncSig,
    /// Declaration span (for `E020`).
    pub span: Span,
}

/// Progress of one function instance.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum State {
    /// Queued; body not checked yet.
    Queued,
    /// Signature registered; the body waits for its first use
    /// ([`Checker::use_hook`], [`Checker::request_call`]), which queues it.
    Parked,
    /// Body checked successfully.
    Done,
    /// Body has an error. Callers are still checked against the signature,
    /// so their own errors are reported too.
    BodyFailed,
    /// The instance cannot be called at all (a signature type failed, its
    /// definition recursed too deep (`E051`), the instance budget ran out
    /// (`E068`)); later uses fail with the same error and stay silent.
    Unusable(ErrorGuaranteed),
    /// `@entry` outside an executable, naming through `@root` an item the
    /// program does not have: nothing enters the program, so the hook is
    /// left out of lowering, and nothing is reported.
    Dropped,
}

/// One function instance.
#[derive(Clone, Debug)]
pub(crate) struct Instance {
    /// Concrete signature.
    pub sig: FuncSig,
    /// The instance whose body requested this one, and the use site.
    pub origin: Option<(Option<FuncKey>, Span)>,
    /// How many times each generic definition appears on the instance's
    /// first-origin chain, its own included (`E051` past
    /// [`MAX_RECURSION`]). Empty for a non-generic instance: a chain
    /// starts again at one.
    pub recursion: Vec<(DefId, u32)>,
    /// How many generic instances the pass had built before this one (the
    /// order `E068` names them in).
    pub serial: usize,
    /// Progress.
    pub state: State,
}

/// Progress of one concrete type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TypeState {
    /// Layout being computed (a by-value cycle if reached again).
    Active,
    /// Layout and hooks registered.
    Done,
    /// Failed; later uses stay silent.
    Failed,
}

/// A generic parameter in scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GenericParam {
    /// The definition that declares it: a member's own, or its type.
    pub owner: DefId,
    /// Its place among those.
    pub position: usize,
    /// Its name.
    pub name: String,
}

/// The environment a body or signature is checked in.
#[derive(Clone, Debug, Default)]
pub(crate) struct Env {
    /// File whose scope resolves names.
    pub file: Option<FileId>,
    /// Generic parameters in scope (owning type's first).
    pub params: Vec<GenericParam>,
    /// Their concrete arguments (empty for templates).
    pub args: Vec<TypeRef>,
    /// The type whose member is being checked (private-member access).
    pub owner: Option<DefId>,
    /// The instance being checked.
    pub key: Option<FuncKey>,
}

impl Env {
    /// The index of the generic parameter `name`, when one is in scope.
    pub(crate) fn param(&self, name: &str) -> Option<usize> {
        self.params.iter().position(|param| param.name == name)
    }
}

/// A duck-typing requirement failure recorded alongside its diagnostic, so
/// `E042` can be assembled without re-reading message text.
#[derive(Clone, Debug)]
pub(crate) enum Requirement {
    /// `value.member` / `T.member` found nothing.
    Missing {
        /// Method (call) or member (field read).
        method: bool,
        /// Member name.
        name: String,
        /// Display of the receiver type.
        owner: String,
        /// The receiver's base definition, for did-you-mean.
        owner_def: Option<DefId>,
    },
    /// A one-step conversion was missing.
    Conversion {
        /// The source type.
        from: TypeId,
    },
    /// Wrong argument count.
    Arity {
        /// Expected count.
        expected: usize,
        /// Supplied count.
        found: usize,
    },
    /// Any other type mismatch.
    Mismatch {
        /// Whether a `ref` was expected (the help suggests passing one).
        expected_ref: bool,
    },
    /// An ownership error (`E063`, `E064`): a type that cannot be copied
    /// was moved where it may not be.
    Ownership,
    /// A type the instance lays out is larger than the target allows
    /// (`E067`).
    Size,
    /// A hole has no `@format` for its type and the format's `W` (`E071`).
    Format,
    /// A type may not be sent to or shared between threads (`E100`).
    Threads {
        /// What to do about it, which the `E042` repeats.
        help: Option<String>,
    },
    /// `@fields` met a type it cannot walk, or a field the visitor has no
    /// `@field` for (`E098`).
    Field,
    /// A format or scoped structure where only locals and parameters may
    /// hold one (`E072`).
    ScopedPlace {
        /// The format or scoped structure.
        ty: TypeId,
    },
}

pub(crate) struct Checker<'a> {
    pub res: &'a Resolved,
    pub types: &'a mut Types,
    pub diags: Sink<'a>,
    /// What the unit is checked for.
    pub options: Options,
    /// What the program declares, as it is resolved.
    pub decls: Declarations,
    /// The function instances: which there are, which wait, and the limits on
    /// how many there may be.
    pub work: Worklist,
    /// The concrete types laid out, and what is known of each.
    pub layouts: TypeLayouts,
    /// What computed array lengths need (`lengths.rs`).
    pub lengths: Lengths,
    /// What is known of each type across threads (`threads.rs`).
    pub threads: threads::Threads,
    /// What `E042` is made from (`generics.rs`): who asked for each instance, and
    /// which failed.
    pub generics: GenericErrors,
    /// Whether some code reads a `///` comment (`docs.rs`): then one is part
    /// of the program.
    pub reads_docs: bool,
    /// What reflection tests let the code they guard assume.
    pub assumed: Assumed,
    /// [`Checked::bad_constants`].
    pub bad_constants: Vec<BadConstant>,
    /// [`Retained::originals`], with [`Options::retain`].
    pub originals: Vec<(usize, HirFunc)>,
    /// The globals exclusive values have during calls, by function.
    pub(crate) lent: HashMap<FuncKey, Vec<places::loans::Lent>>,
    /// Output being built.
    pub out: HirProgram,
    /// Current environment.
    pub env: Env,
    /// How many tags and members with no name (a `.` mid-edit, which the
    /// parser reported) were met; a selector that meets one is not decided.
    pub empty_names: usize,
    /// The argument of a parameter that takes any function, when it is a
    /// name: a function's there needs no `ref`.
    pub(crate) bare_function: Option<Span>,
}

/// How many times one generic definition may appear on an instantiation
/// chain (a function instance's first-origin chain, or the types being laid
/// out): past it is `E051`. As rustc does, recursion is counted per
/// definition, so a chain of distinct generics is never too deep.
pub(crate) const MAX_RECURSION: u32 = 64;

/// How deep types may nest while one is laid out (`E051` past it), whatever
/// they are: laying out recurses into each field's type, so this bounds the
/// native stack. Far above real programs (the limit was 16 before recursion
/// was counted per definition) and far below what
/// `lilac_driver::COMPILE_STACK_BYTES` covers in a debug build (it
/// overflows near 19,000 levels).
pub(crate) const MAX_TYPE_NESTING: usize = 1024;

/// How many generic function instances one pass of a check builds at most
/// (`E068` past it). `lib/Standard` and the test suite need at most 9 (18
/// in the template pass), and a release build reaches it in about 0.5 s
/// (1.3 s with ten-statement bodies); `docs/errors/E068.md` has the
/// measurements.
pub(crate) const MAX_INSTANCES: usize = 50_000;

impl<'a> Checker<'a> {
    fn new(
        res: &'a Resolved,
        types: &'a mut Types,
        diags: &'a mut Diags,
        options: Options,
    ) -> Self {
        Self {
            res,
            types,
            diags: Sink::new(diags),
            options,
            decls: Declarations::default(),
            work: Worklist::default(),
            layouts: TypeLayouts::default(),
            lengths: Lengths::default(),
            threads: threads::Threads::default(),
            generics: GenericErrors::default(),
            reads_docs: false,
            assumed: Assumed::default(),
            bad_constants: Vec::new(),
            originals: Vec::new(),
            lent: HashMap::default(),
            out: HirProgram::default(),
            env: Env::default(),
            empty_names: 0,
            bare_function: None,
        }
    }
}

impl Checker<'_> {
    /// The definitions to check, used or not: every live one, or those in
    /// [`Worklist::only`]. What [`Self::waits_for_use`] is left out.
    pub(crate) fn checked_ids(&self) -> Vec<DefId> {
        let wanted = |id: &DefId| {
            self.work.only.as_ref().is_none_or(|only| {
                let arm = self.res.def(*id).arm;
                arm.is_some_and(|arm| only.contains(&arm))
            })
        };
        let ids = self.res.ids().filter(wanted);
        ids.filter(|id| !self.waits_for_use(*id)).collect()
    }

    /// Whether `id` is checked only once something uses it: what a library
    /// declares, without [`Options::check_unused`]. An `export` or `assembly`
    /// function is used from outside (C, a linker script), and a global's
    /// place is made whether or not it is named. All waits when one function is tried.
    pub(crate) fn waits_for_use(&self, id: DefId) -> bool {
        let def = self.res.def(id);
        if self.options.is_partial() {
            return !self.is_in_focus(id);
        }
        let is_library = self.res.origin(def.ns) == Origin::Library;
        if self.options.check_unused || !is_library {
            return false;
        }

        let func = def.func();
        let is_symbol = func.is_some_and(|func| func.is_export || func.assembly.is_some());
        !is_symbol && !matches!(def.kind, DefKind::Global { .. })
    }

    /// Checks everything but the generics nothing uses. Whether the check
    /// for races ran, last: a program with another error gets none, and an
    /// arm a constant rules out is not walked.
    fn check_program(&mut self) -> bool {
        self.run();
        !self.cancelled() && self.check_whole()
    }

    /// The checks that look at the whole program, over its finished bodies.
    /// Whether it is sound.
    pub(crate) fn check_whole(&mut self) -> bool {
        if self.diags.error_count() == 0 && self.generics.failures.is_empty() {
            self.check_stays();
        }
        self.check_constants();

        let is_sound = !self.cancelled()
            && self.diags.error_count() == 0
            && self.generics.failures.is_empty()
            && self.bad_constants.is_empty();
        // One that is tried starts no thread.
        if is_sound && self.options.tried.is_none() {
            self.check_races();
        }

        is_sound
    }

    fn run(&mut self) {
        self.collect_hooks();
        self.out.panic_message = self.panic_hook_message();
        self.out.index_format = self.panic_index_format();
        if let Some(key) = self.out.index_format.clone() {
            self.use_hook(&key, Span::dummy());
        }
        self.check_condition_type();
        self.check_types();
        self.check_consts();
        for id in self.checked_ids() {
            let def = self.res.def(id);
            let generic = !def.generic_params.is_empty()
                || def
                    .parent
                    .is_some_and(|parent| !self.res.def(parent).generic_params.is_empty());
            // Under `only`, hooks are parked, so the arms' own are asked for.
            let wanted = matches!(def.kind, DefKind::Func(_))
                || (self.work.only.is_some() && matches!(def.kind, DefKind::Hook(_)));
            if wanted && !generic {
                let span = def.span;
                let _ = self.request(FuncKey::plain(id), span);
                if self.options.focus.is_some() {
                    self.out.roots.push(id);
                }
            }
        }
        self.finish_bodies();
    }

    /// Checks every queued body, and what is known once all are.
    pub(crate) fn finish_bodies(&mut self) {
        self.drain_queue();
        if self.options.is_partial() {
            self.use_glue();
        }
        if self.cancelled() {
            return;
        }
        self.finish_type_hooks();
        self.check_union_hooks();
        self.check_tag_hooks();
        self.check_value_types();
        self.check_thread_locals();
        self.drain_queue();
        if !self.options.check_unused {
            self.check_constant_cycles();
        }
    }

    /// Checks every queued instance, then emits the `E042`s they produced.
    /// A recursive request goes to the front of the queue ([`Self::request`]),
    /// so recursion is followed depth first and meets `E051` after
    /// [`MAX_RECURSION`] bodies, however many calls each level makes.
    /// A cancelled check ([`Options::cancel`]) drops the rest of the queue.
    fn drain_queue(&mut self) {
        loop {
            if let Some(def) = self.work.constants.pop() {
                self.ensure_const(def);
                continue;
            }
            let Some(key) = self.work.queue.pop_front() else {
                break;
            };
            if self.cancelled() {
                self.work.queue.clear();
                self.work.waiting.clear();
                return;
            }
            self.work.front = 0;
            self.check_instance(&key);
        }
        self.decide_ownership();
        self.close_failures();
    }

    /// Whether [`Options::cancel`] is set: the check stops, incomplete.
    pub(crate) fn cancelled(&self) -> bool {
        self.options.cancelled()
    }

    /// Checks each generic function no instance reached, with its generic
    /// parameters as abstract `T`s: a best-effort check of code nothing
    /// uses yet, which also gives the editor its locals, uses and expression
    /// types. An error about a type containing a parameter is dropped (a
    /// duck-typed `T.member` cannot be proven without arguments); every
    /// other error is reported ([`Self::template_failure`]). The output is
    /// kept apart from the lowered program.
    fn check_templates(&mut self) -> Vec<HirFunc> {
        let funcs = self.out.funcs.len();
        let layouts: HashSet<TypeId> = self.out.layouts.keys().copied().collect();
        // A parked hook's body was never checked, so it leaves its template
        // to be.
        self.generics.instantiated = self.instantiated();
        // A budget of its own: what the program leaves unused never takes
        // instances from what it uses, and the reverse.
        self.work.generic_instances = 0;
        self.work.instance_limit = None;
        for id in self.checked_ids() {
            if self.cancelled() {
                break;
            }
            let def = self.res.def(id);
            if def.condition.is_some() {
                self.check_hook_condition(id);
            }
            // A member hook of a generic type too: its instances are parked
            // until used, so one no instance used is checked here.
            let member_hook = matches!(def.kind, DefKind::Hook(_))
                && def.generic_params.is_empty()
                && def
                    .parent
                    .is_some_and(|parent| !self.res.def(parent).generic_params.is_empty());
            let is_checked =
                matches!(def.kind, DefKind::Func(_)) || member_hook || self.is_note_hook(id);
            if !is_checked || self.generics.instantiated.contains(&id) {
                continue;
            }
            let args = self.template_args(id);
            if args.is_empty() {
                continue;
            }
            let span = def.span;
            let _ = self.request(FuncKey { def: id, args }, span);
            self.drain_queue();
        }
        self.check_failed_templates();
        self.out.layouts.retain(|ty, _| layouts.contains(ty));
        let templates = self.out.funcs.split_off(funcs);
        for func in &templates {
            if self.reports_template(&func.key) {
                self.check_template_constants(func);
            }
        }
        templates
    }

    /// Checks the template of each generic with a failed instance, so
    /// [`Self::emit_failures`] can tell the body's own errors (ones its
    /// template has too, about no parameter) from its arguments'. A template
    /// may fail another instance, whose generic is then checked in turn.
    fn check_failed_templates(&mut self) {
        let mut tried = HashSet::default();
        loop {
            let defs: Vec<DefId> = self
                .generics
                .failures
                .iter()
                .map(|failure| failure.key.def)
                .filter(|def| {
                    !self.generics.template_errors.contains_key(def) && tried.insert(*def)
                })
                .collect();
            if defs.is_empty() || self.cancelled() {
                return;
            }
            for def in defs {
                let args = self.template_args(def);
                if args.is_empty() {
                    continue;
                }
                let span = self.res.def(def).span;
                let _ = self.request(FuncKey { def, args }, span);
                self.drain_queue();
            }
        }
    }

    /// Whether template instance `key` reports its errors: it is the
    /// template instance of a generic nothing instantiates. An instance at
    /// other parameters (another template's call), or of an instantiated
    /// generic, would repeat errors reported elsewhere.
    pub(crate) fn reports_template(&mut self, key: &FuncKey) -> bool {
        !key.args.is_empty()
            && !self.generics.instantiated.contains(&key.def)
            && key.args == self.template_args(key.def)
    }

    /// `def`'s generic parameters as abstract types: the arguments of its
    /// template instance (empty when `def` is not generic).
    pub(crate) fn template_args(&mut self, def: DefId) -> Vec<TypeRef> {
        self.abstract_params(&self.scope_of(def))
    }

    /// `params`, a whole scope, as abstract types.
    pub(crate) fn abstract_params(&mut self, params: &[GenericParam]) -> Vec<TypeRef> {
        params
            .iter()
            .zip(0u32..)
            .map(|(param, index)| {
                TypeRef::value(self.types.intern_param(param.owner, index, &param.name))
            })
            .collect()
    }

    /// Generic parameter `index` of the current scope, as an abstract type.
    pub(crate) fn env_param(&mut self, index: usize) -> TypeRef {
        let param = &self.env.params[index];
        let index = u32::try_from(index).unwrap_or(u32::MAX);
        TypeRef::value(self.types.intern_param(param.owner, index, &param.name))
    }

    // ---- environment ---------------------------------------------------

    /// The file the current environment resolves names in.
    pub(crate) fn file(&self) -> FileId {
        self.env.file.unwrap_or(FileId(u32::MAX))
    }

    /// Runs `f` in `env`, restoring the previous environment after.
    pub(crate) fn with_env<T>(&mut self, env: Env, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = std::mem::replace(&mut self.env, env);
        // Another body assumes none of this one's hooks.
        let hooks = std::mem::take(&mut self.assumed.hooks);
        let ruled_out = std::mem::take(&mut self.assumed.ruled_out);
        let result = f(self);
        self.env = saved;
        self.assumed.hooks = hooks;
        self.assumed.ruled_out = ruled_out;
        result
    }

    /// The environment of definition `def` instantiated at `args`.
    pub(crate) fn env_of(&self, def: DefId, args: Vec<TypeRef>, key: Option<FuncKey>) -> Env {
        let d = self.res.def(def);
        let owner = if d.is_type() { Some(def) } else { d.parent };
        Env {
            file: Some(d.file),
            params: self.scope_of(def),
            args,
            owner,
            key,
        }
    }

    /// The generic parameters in scope for `def`: its owning type's,
    /// then its own.
    pub(crate) fn scope_of(&self, def: DefId) -> Vec<GenericParam> {
        let d = self.res.def(def);
        let parent = d.parent.filter(|_| !d.is_type());
        parent
            .into_iter()
            .chain([def])
            .flat_map(|owner| {
                let names = &self.res.def(owner).generic_params;
                let names = names.iter().enumerate();
                names.map(move |(position, name)| GenericParam {
                    owner,
                    position,
                    name: name.clone(),
                })
            })
            .collect()
    }

    // ---- instances -----------------------------------------------------

    /// Requests instance `key` (from the instance being checked, at
    /// `use_span`): computes its concrete signature and queues its body.
    /// `Err` when the signature failed, now (reported) or before (silent: it
    /// was reported then); a body that failed still gives its signature.
    ///
    /// Two limits keep instantiation finite and fast. A generic definition
    /// may appear [`MAX_RECURSION`] times on an instance's chain (`E051`),
    /// and a recursive instance (its definition already on the chain) is
    /// checked next, so recursion is followed depth first: it meets `E051`
    /// after [`MAX_RECURSION`] bodies even when each level requests several
    /// instances, and every later recursive request of that definition
    /// fails with the same error. A pass builds at most [`MAX_INSTANCES`]
    /// generic instances (`E068`), which bounds wide fan-out that never
    /// recurses.
    pub(crate) fn request(
        &mut self,
        key: FuncKey,
        use_span: Span,
    ) -> Result<FuncSig, ErrorGuaranteed> {
        self.instantiate(key, use_span, false)
    }

    /// Registers hook instance `key` (met at `span`) with its body
    /// [`State::Parked`]: the signature is known, so lookups find it, and
    /// the body is checked on its first use ([`Self::use_hook`]). That use,
    /// not `span`, is the instance's origin, so a body that fails is
    /// `E042` there.
    pub(crate) fn park(&mut self, key: FuncKey, span: Span) -> Result<FuncSig, ErrorGuaranteed> {
        self.instantiate(key, span, true)
    }

    /// A use of hook instance `key` at `span` (a hook call, an operator, a
    /// conversion): queues its body if it was parked, and records the use as
    /// an origin of a generic instance, or of any when the next check has to
    /// know what each body uses ([`Options::retain`]).
    pub(crate) fn use_hook(&mut self, key: &FuncKey, span: Span) {
        let parked = self
            .work
            .instances
            .get(key)
            .is_some_and(|instance| instance.state == State::Parked);
        if parked || !key.args.is_empty() || self.options.retain {
            let _ = self.request_call(key.clone(), span);
        } else if self.env.key.as_ref() != Some(key) {
            self.generics.used_hooks.insert(key.def);
        }
    }

    /// [`Self::request`] for a function the body being checked calls or
    /// names. Behind a test that is false of its types it is parked: the code
    /// is checked, but never compiled, and what the function asks of a type
    /// the test rules out is no mistake.
    pub(crate) fn request_call(
        &mut self,
        key: FuncKey,
        use_span: Span,
    ) -> Result<FuncSig, ErrorGuaranteed> {
        let is_ruled_out = self.assumed.ruled_out > 0 && !key.args.is_empty();
        self.instantiate(key, use_span, is_ruled_out)
    }

    /// [`Self::request`], or [`Self::park`] when `park` is set.
    fn instantiate(
        &mut self,
        key: FuncKey,
        use_span: Span,
        park: bool,
    ) -> Result<FuncSig, ErrorGuaranteed> {
        if !park {
            let origin = (self.env.key.clone(), use_span);
            let origins = self.generics.origins.entry(key.clone()).or_default();
            if !origins.contains(&origin) {
                origins.push(origin);
            }
        }
        if let Some(found) = self.existing(&key, use_span, park) {
            return found;
        }
        let template = self.sig_of(key.def)?;
        let sig = FuncSig {
            params: template
                .params
                .iter()
                .map(|ty| self.types.substitute(*ty, &key.args))
                .collect(),
            returns: template
                .returns
                .iter()
                .map(|ty| self.types.substitute(*ty, &key.args))
                .collect(),
        };
        let origin_key = self.env.key.clone();
        let recursion = if key.args.is_empty() {
            Vec::new()
        } else {
            let mut counts = origin_key
                .as_ref()
                .and_then(|parent| self.work.instances.get(parent))
                .map(|parent| parent.recursion.clone())
                .unwrap_or_default();
            match counts.iter_mut().find(|(def, _)| *def == key.def) {
                Some((_, count)) => *count += 1,
                None => counts.push((key.def, 1)),
            }
            counts
        };
        let count = recursion
            .iter()
            .find(|(def, _)| *def == key.def)
            .map_or(0, |(_, count)| *count);
        let mut instance = Instance {
            sig: sig.clone(),
            origin: Some((origin_key, use_span)),
            recursion,
            serial: self.work.generic_instances,
            state: State::Queued,
        };
        if !key.args.is_empty() {
            if let Some(error) = self.instance_budget(&key, use_span) {
                instance.state = State::Unusable(error);
                self.work.instances.insert(key, instance);
                return Err(error);
            }
            self.work.generic_instances += 1;
        }
        let template_chain = key.args.iter().any(|arg| self.types.contains_param(arg.id));
        if count > 1
            && self
                .work
                .recursion_limited
                .contains(&(key.def, template_chain))
        {
            // The descent this definition started already reported `E051`.
            if let Some(error) = self.work.recursion_error {
                instance.state = State::Unusable(error);
                self.work.instances.insert(key, instance);
                return Err(error);
            }
        }
        if count > MAX_RECURSION {
            let parent = self.env.key.clone();
            let error = self.recursion_error(&key, parent.as_ref(), use_span);
            instance.state = State::Unusable(error);
            self.work.instances.insert(key.clone(), instance);
            self.work
                .recursion_limited
                .insert((key.def, template_chain));
            self.work.recursion_error.get_or_insert(error);
            return Err(error);
        }
        if let Err(error) = self.ensure_slots(&sig, use_span) {
            instance.state = State::Unusable(error);
            self.work.instances.insert(key, instance);
            return Err(error);
        }
        if park {
            instance.state = State::Parked;
            self.work.instances.insert(key, instance);
            return Ok(sig);
        }
        self.work.instances.insert(key.clone(), instance);
        self.enqueue(key, count);
        Ok(sig)
    }

    /// Every type a signature mentions has to exist before the body is checked.
    fn ensure_slots(&mut self, sig: &FuncSig, use_span: Span) -> Result<(), ErrorGuaranteed> {
        for ty in sig.params.iter().chain(sig.returns.iter()) {
            // A hook of a type inside one that isn't laid out yet may name that one.
            if self.layouts.type_stack.is_empty() {
                self.ensure_type(*ty, use_span)?;
            } else {
                let waiting = state::DeferredType::new(*ty, use_span);
                self.layouts.deferred_refs.push(waiting);
            }
        }
        Ok(())
    }

    /// What [`Self::instantiate`] gives for an instance already built
    /// (`None` when there is none): its signature, after queuing it when
    /// it was parked and this is a use.
    fn existing(
        &mut self,
        key: &FuncKey,
        use_span: Span,
        park: bool,
    ) -> Option<Result<FuncSig, ErrorGuaranteed>> {
        let origin = self.env.key.clone();
        let instance = self.work.instances.get_mut(key)?;
        Some(match instance.state {
            State::Unusable(error) => Err(error),
            State::Dropped => Err(self.diags.emit(
                Diagnostic::error(codes::E032, "`@entry` is left out of this compile")
                    .label(use_span, true, "called here")
                    .note("`@entry` names an item through `@root` that the program does not have"),
            )),
            State::Parked if !park => {
                instance.state = State::Queued;
                instance.origin = Some((origin, use_span));
                let sig = instance.sig.clone();
                let count = instance
                    .recursion
                    .iter()
                    .find(|(def, _)| *def == key.def)
                    .map_or(0, |(_, count)| *count);
                self.enqueue(key.clone(), count);
                Ok(sig)
            }
            _ => Ok(instance.sig.clone()),
        })
    }

    /// Queues `key`'s body: next when its definition is already on its
    /// chain (`count > 1`), so recursion runs depth first, else last.
    fn enqueue(&mut self, key: FuncKey, count: u32) {
        if count > 1 {
            self.work
                .queue
                .insert(self.work.front.min(self.work.queue.len()), key);
            self.work.front += 1;
        } else {
            self.work.queue.push_back(key);
        }
    }

    /// The declared signature of a function or hook (a template when generic).
    pub(crate) fn sig_of(&mut self, def: DefId) -> Result<FuncSig, ErrorGuaranteed> {
        if let Some(sig) = self.decls.sigs.get(&def) {
            return Ok(sig.clone());
        }
        if self.decls.failed_sigs.contains(&def) {
            // Reported when it first failed.
            return Err(self.diags.already_reported());
        }
        if let Some(sig) = self.collect_sig(def) {
            self.decls.sigs.insert(def, sig.clone());
            Ok(sig)
        } else {
            // `collect_sig` reported each unresolved type.
            self.decls.failed_sigs.insert(def);
            Err(self.diags.already_reported())
        }
    }

    // ---- name lookup ---------------------------------------------------

    /// Whether the body being checked is the top-level `@entry` hook, which
    /// reaches the program through `@root`.
    pub(crate) fn in_entry(&self) -> bool {
        self.env.key.as_ref().is_some_and(|key| {
            let def = self.res.def(key.def);
            def.name == "@entry" && def.parent.is_none() && matches!(def.kind, DefKind::Hook(_))
        })
    }

    /// The error for an item `@entry` names through `@root` that the
    /// program lacks: `E032` in an executable. Anywhere else nothing enters
    /// the program, so the hook is [`State::Dropped`] and the diagnostic
    /// is dropped with it ([`Options::require_entry`]).
    pub(crate) fn entry_unresolved(&mut self, name: &str, span: Span) -> ErrorGuaranteed {
        let item = name.strip_prefix("@root.").unwrap_or(name);
        let diagnostic = Diagnostic::error(
            codes::E032,
            format!("the program has no `{item}`, which `@entry` calls"),
        )
        .label(span, true, format!("`@entry` calls `{item}` here"))
        .note(format!(
            "`@root.{item}` is an item of the program's root namespace; define `{item}` in a file at the project root"
        ));
        if !self.options.require_entry {
            self.work.entry_unresolved = true;
            return ErrorGuaranteed::held(&diagnostic);
        }
        self.diags.emit(diagnostic)
    }

    /// Checks the item `def` that `@entry` calls through `@root` at
    /// `span` (`@root.main(...)`) with `args` against the call, at the
    /// program's declaration: a function, not generic, that cannot fail
    /// and takes what it is given. It is a root of the compile.
    pub(crate) fn entry_root(
        &mut self,
        fcx: &mut crate::body::FnCx,
        def: DefId,
        span: Span,
        generic_args: &[lilac_ast::Type],
        args: &[lilac_ast::Expr],
    ) -> Result<(), ErrorGuaranteed> {
        let probed = args
            .iter()
            .map(|arg| self.probe_type(fcx, arg))
            .collect::<Vec<_>>();
        let decl = self.res.def(def);
        let fits = decl.func().is_some_and(|func| {
            func.failures.is_none() && !func.is_extern && func.params.len() == args.len()
        }) && decl.generic_params.is_empty()
            && generic_args.is_empty()
            && match self.sig_of(def) {
                Ok(sig) => sig.params.iter().zip(&probed).all(|(param, found)| {
                    found.is_none_or(|found| {
                        param.id == found.id && (param.is_ref == found.is_ref || param.is_readonly)
                    })
                }),
                // `sig_of` reported it.
                Err(_) => true,
            };
        if fits {
            self.work.entry_roots.push(def);
            return Ok(());
        }
        let name = decl.name.clone();
        let name_span = decl.name_span;
        let params: Vec<String> = probed
            .iter()
            .map(|found| found.map_or_else(|| "…".to_owned(), |found| self.show(found)))
            .collect();
        let shape = format!("function ({}) nothing", params.join(", "));
        Err(self.diags.emit(
            Diagnostic::error(codes::E022, format!("`{name}` must be `{shape}`"))
                .label(name_span, true, "declared here")
                .label(span, false, format!("`@entry` calls `{name}` here"))
                .help(format!("declare it `{name}: {shape} {{ … }}`")),
        ))
    }

    // ---- diagnostics ---------------------------------------------------

    /// Emits a diagnostic that also records a duck-typing requirement.
    /// `involved` are the types the failure is about ([`Self::emit_involving`]).
    pub(crate) fn emit_requirement(
        &mut self,
        diagnostic: Diagnostic,
        requirement: Requirement,
        involved: &[TypeId],
    ) -> ErrorGuaranteed {
        let dependent = self.involves_param(involved);
        let varies = dependent && self.could_vary(&requirement, involved);
        self.diags.push(Pending {
            diagnostic,
            requirement: Some(requirement),
            dependent,
            varies,
        })
    }

    /// Emits a diagnostic about `involved` types, marked dependent when one
    /// contains a generic parameter (so a template check, which cannot know
    /// the parameter, drops it).
    pub(crate) fn emit_involving(
        &mut self,
        diagnostic: Diagnostic,
        involved: &[TypeId],
    ) -> ErrorGuaranteed {
        let dependent = self.involves_param(involved);
        self.diags.push(Pending {
            diagnostic,
            requirement: None,
            dependent,
            varies: dependent,
        })
    }

    fn involves_param(&self, involved: &[TypeId]) -> bool {
        involved.iter().any(|ty| self.types.contains_param(*ty))
    }

    /// Whether some generic arguments could make the failed `requirement`
    /// about `involved` types pass. A mismatch passes only when the two
    /// types can become one, and a conversion also when either is a bare
    /// parameter (any type, any `@conversion`) or a registered
    /// `@conversion` or `@cast` could fit both. `Memory[T]` is never `UnsafeSlice[T]`,
    /// whatever `T` is. Any other requirement may.
    fn could_vary(&self, requirement: &Requirement, involved: &[TypeId]) -> bool {
        let [a, b] = involved else {
            return true;
        };
        match requirement {
            Requirement::Mismatch { .. } => self.could_match(*a, *b),
            Requirement::Conversion { .. } => {
                let is_param = |ty: TypeId| matches!(self.types.kind(ty), TypeKind::Param { .. });
                is_param(*a)
                    || is_param(*b)
                    || self.could_match(*a, *b)
                    || self
                        .conversion_pairs()
                        .into_iter()
                        .chain(self.hook_pairs(sigs::CAST_HOOK))
                        .any(|(from, to)| self.could_match(from, *a) && self.could_match(to, *b))
            }
            _ => true,
        }
    }

    /// Whether `a` and `b` can be the same type once their generic
    /// parameters are substituted (each parameter matched on its own, so
    /// this may say yes too often, never too rarely).
    pub(crate) fn could_match(&self, a: TypeId, b: TypeId) -> bool {
        self.could_match_in(a, b, &mut HashSet::default())
    }

    /// [`Self::could_match`], remembering pairs already found to match, so
    /// a type nested `n` deep is walked once per distinct pair.
    fn could_match_in(
        &self,
        a: TypeId,
        b: TypeId,
        matched: &mut HashSet<(TypeId, TypeId)>,
    ) -> bool {
        if a == b || matched.contains(&(a, b)) {
            return true;
        }
        let refs = |x: &[TypeRef], y: &[TypeRef], matched: &mut HashSet<(TypeId, TypeId)>| {
            x.len() == y.len()
                && x.iter().zip(y).all(|(x, y)| {
                    let param =
                        |ty: TypeRef| matches!(self.types.kind(ty.id), TypeKind::Param { .. });
                    (x.is_ref == y.is_ref || param(*x) || param(*y))
                        && self.could_match_in(x.id, y.id, matched)
                })
        };
        let fits = match (self.types.kind(a), self.types.kind(b)) {
            (TypeKind::Param { .. }, _) | (_, TypeKind::Param { .. }) => true,
            (
                TypeKind::Instance { base, args },
                TypeKind::Instance {
                    base: other,
                    args: other_args,
                },
            ) => base == other && refs(args, other_args, matched),
            (
                TypeKind::Array { elem, len },
                TypeKind::Array {
                    elem: other,
                    len: other_len,
                },
            ) => {
                let lengths = len.known().zip(other_len.known());
                lengths.is_none_or(|(len, other)| len == other)
                    && self.could_match_in(*elem, *other, matched)
            }
            (
                TypeKind::Vector { elem, len },
                TypeKind::Vector {
                    elem: other,
                    len: other_len,
                },
            ) => len == other_len && self.could_match_in(*elem, *other, matched),
            (
                TypeKind::Func {
                    params,
                    returns,
                    failures,
                    c_abi,
                },
                TypeKind::Func {
                    params: other_params,
                    returns: other_returns,
                    failures: other_failures,
                    c_abi: other_c_abi,
                },
            ) => {
                c_abi == other_c_abi
                    && refs(params, other_params, matched)
                    && refs(returns, other_returns, matched)
                    && match (failures, other_failures) {
                        (Some(failures), Some(other)) => refs(failures, other, matched),
                        (None, None) => true,
                        _ => false,
                    }
            }
            (TypeKind::FormatArgs { writer }, TypeKind::FormatArgs { writer: other }) => {
                self.could_match_in(*writer, *other, matched)
            }
            _ => false,
        };
        if fits {
            matched.insert((a, b));
        }
        fits
    }

    /// `E010` with both sides labelled.
    pub(crate) fn mismatch(
        &mut self,
        expected: TypeRef,
        found: TypeRef,
        expected_span: Span,
        found_span: Span,
    ) -> ErrorGuaranteed {
        let diagnostic = self.mismatch_diagnostic(expected, found, expected_span, found_span);
        self.emit_mismatch(diagnostic, expected, found)
    }

    /// The `E010` [`Checker::mismatch`] reports, to add to.
    pub(crate) fn mismatch_diagnostic(
        &mut self,
        expected: TypeRef,
        found: TypeRef,
        expected_span: Span,
        found_span: Span,
    ) -> Diagnostic {
        let exp = self.show(expected);
        let got = self.show(found);
        Diagnostic::error(
            codes::E010,
            format!("mismatched types: expected {exp}, found {got}"),
        )
        .label(expected_span, false, format!("expected `{exp}` here"))
        .label(found_span, true, format!("found `{got}` here"))
    }

    /// Reports a [`Checker::mismatch_diagnostic`].
    pub(crate) fn emit_mismatch(
        &mut self,
        diagnostic: Diagnostic,
        expected: TypeRef,
        found: TypeRef,
    ) -> ErrorGuaranteed {
        self.emit_requirement(
            diagnostic,
            Requirement::Mismatch {
                expected_ref: expected.is_ref,
            },
            &[expected.id, found.id],
        )
    }

    /// Lists the conversions, casts and operators, now that all are known.
    fn note_rules(&mut self) {
        if !self.options.meaning {
            return;
        }
        let is_rule = |name: &str| {
            [sigs::CONVERSION_HOOK, sigs::CAST_HOOK].contains(&name) || sigs::is_operator_hook(name)
        };
        let mut rules: Vec<lilac_hir::HookRule> = Vec::new();
        for (name, hook) in self.decls.hooks.iter().filter(|(name, _)| is_rule(name)) {
            let Some(out) = hook.sig.returns.first() else {
                continue;
            };
            rules.push(lilac_hir::HookRule {
                name: name.to_owned(),
                params: hook.sig.params.clone(),
                out: *out,
            });
        }
        let by = |ty: &TypeRef| (ty.id.0, ty.is_ref);
        rules.sort_by_cached_key(|rule| {
            let params: Vec<_> = rule.params.iter().map(by).collect();
            (rule.name.clone(), params, by(&rule.out))
        });
        rules.dedup();
        self.out.meaning.rules = rules;
    }

    /// Notes what the place of the value at `span` wants.
    pub(crate) fn note_slot(&mut self, span: Span, want: TypeRef, is_declared: bool) {
        if self.options.meaning && !span.is_dummy() && !want.is_error() {
            self.out.meaning.slots.push(lilac_hir::SlotSite {
                span,
                want,
                is_declared,
            });
        }
    }

    /// Records an item use for the editor.
    pub(crate) fn record_use(&mut self, span: Span, def: DefId) {
        if def != DefId::ERROR && !span.is_dummy() {
            self.out.uses.push(lilac_hir::NameSite { span, def });
        }
    }

    /// Records a use of `ty`'s variant `name`, which is one of the either too.
    pub(crate) fn record_variant_use(&mut self, ty: TypeId, name: &str, span: Span) {
        let Some((def, _)) = self.type_parts(ty) else {
            return;
        };
        self.record_use(span, def);
        if let Some(variant) = self.res.member(def, name) {
            self.record_use(span, variant);
        }
    }

    /// Records an f-string hole (`span`, braces included) and the hook that
    /// formats it, for the editor.
    pub(crate) fn record_hole(&mut self, span: Span, hole: &lilac_hir::HirHole) {
        if !span.is_dummy() {
            // A stand-in hook has no definition to go to.
            if let lilac_hir::HirCallee::Func(key) = &hole.format {
                self.out.holes.push(lilac_hir::HoleSite {
                    span,
                    value: hole.value.span,
                    ty: hole.value.ty.id,
                    hook: key.def,
                });
            }
        }
    }

    /// Records a use of a `using … as` alias for the editor: the path head at
    /// `span`, declared at `decl`.
    pub(crate) fn record_alias_use(&mut self, span: Span, decl: Span) {
        if !span.is_dummy() && !decl.is_dummy() {
            self.out
                .alias_uses
                .push(lilac_hir::AliasSite { span, decl });
        }
    }

    /// Records a semantic-token site for the editor.
    pub(crate) fn record_semantic(&mut self, span: Span, kind: lilac_hir::SemanticKind) {
        if !span.is_dummy() {
            self.out
                .semantics
                .push(lilac_hir::SemanticSite { span, kind });
        }
    }

    /// Records a tag at `span` for the editor: the variants of `expected`
    /// (when it is an enum), and in a pattern only those that no other arm of the
    /// `match` has `taken`.
    pub(crate) fn record_tag(
        &mut self,
        span: Span,
        expected: Option<TypeId>,
        taken: Option<&[&str]>,
    ) {
        if span.is_dummy() {
            return;
        }
        let variants = expected
            .and_then(|ty| self.variants_of(ty))
            .unwrap_or_default()
            .into_iter()
            .filter(|(name, _)| !taken.is_some_and(|taken| taken.contains(&name.as_str())))
            .map(|(name, payload)| (name, payload.map(|payload| self.show(payload))))
            .collect();
        // A pattern calls nothing.
        let owner = expected.filter(|_| taken.is_none());
        let owner = owner.and_then(|ty| self.type_parts(ty)).map(|(def, _)| def);
        self.out.tags.push(lilac_hir::TagSite {
            span,
            variants,
            owner,
        });
    }

    /// Records the member name `field` ending `access` for the editor,
    /// with what it is looked up in (`None`: nothing completion lists).
    /// `Err` when the name is empty (a `.` mid-edit, which the parser
    /// reported): the access goes no further.
    pub(crate) fn record_member(
        &mut self,
        access: Span,
        field: &str,
        receiver: Option<lilac_hir::MemberReceiver>,
    ) -> Result<(), ErrorGuaranteed> {
        if let Some(receiver) = receiver.filter(|_| !access.is_dummy()) {
            self.out.members.push(lilac_hir::MemberSite {
                span: crate::expr::tail_span(access, field),
                receiver,
            });
        }
        if field.is_empty() {
            // The parser reported the `.` with no name.
            self.empty_names += 1;
            return Err(self.diags.already_reported());
        }
        Ok(())
    }

    /// Records a local name for the editor: a use at `span` of `local`
    /// (its declaration when `span` is the declared name).
    pub(crate) fn record_local(
        &mut self,
        fcx: &crate::body::FnCx,
        local: lilac_hir::LocalId,
        span: Span,
    ) {
        let decl = fcx.decl_span(local);
        let name = &fcx.locals[local.0 as usize].name;
        if span == decl && !self.lengths.body_locals.contains(name) {
            self.lengths.body_locals.insert(name.clone());
        }
        if !span.is_dummy() && !decl.is_dummy() {
            self.out.locals.push(lilac_hir::LocalSite {
                span,
                decl,
                ty: fcx.captured.get(&local).copied().unwrap_or(fcx.ty(local)),
                scope: fcx.scope_of(local),
                kind: fcx.kind_of(local),
                is_fixed: fcx.fixed.contains(&local),
            });
        }
    }

    // ---- small type helpers --------------------------------------------

    pub(crate) fn is_bit(&self, id: TypeId) -> bool {
        matches!(
            self.types.kind(id),
            TypeKind::Bit8
                | TypeKind::Bit16
                | TypeKind::Bit32
                | TypeKind::Bit64
                | TypeKind::BitNative
        )
    }

    pub(crate) fn is_float(&self, id: TypeId) -> bool {
        matches!(
            self.types.kind(id),
            TypeKind::FBit16 | TypeKind::FBit32 | TypeKind::FBit64 | TypeKind::FBit128
        )
    }

    pub(crate) fn bit_width(&self, id: TypeId) -> u32 {
        match self.types.kind(id) {
            TypeKind::Bit8 => 8,
            TypeKind::Bit16 => 16,
            TypeKind::Bit32 => 32,
            TypeKind::Bit64 => 64,
            TypeKind::BitNative => self.options.target.bit_native_width(),
            _ => lilac_error::bug!(Span::dummy(), "bit width of a non-bit type"),
        }
    }

    /// The IEEE format of float type `id`.
    pub(crate) fn float_format(&self, id: TypeId) -> lilac_float::FloatWidth {
        match self.types.kind(id) {
            TypeKind::FBit16 => lilac_float::FloatWidth::W16,
            TypeKind::FBit32 => lilac_float::FloatWidth::W32,
            TypeKind::FBit64 => lilac_float::FloatWidth::W64,
            TypeKind::FBit128 => lilac_float::FloatWidth::W128,
            _ => lilac_error::bug!(Span::dummy(), "float format of a non-float type"),
        }
    }

    pub(crate) fn bit_of_width(width: u32) -> TypeId {
        match width {
            8 => Builtin::Bit8,
            16 => Builtin::Bit16,
            32 => Builtin::Bit32,
            _ => Builtin::Bit64,
        }
        .id()
    }

    /// Every concrete `@conversion` as `(from, to)`.
    pub(crate) fn conversion_pairs(&self) -> Vec<(TypeId, TypeId)> {
        self.hook_pairs(sigs::CONVERSION_HOOK)
    }

    /// Every concrete `hook`, a conversion, as `(from, to)`.
    fn hook_pairs(&self, hook: &str) -> Vec<(TypeId, TypeId)> {
        self.overloads(hook)
            .iter()
            .filter(|hook| hook.sig.params.len() == 1 && hook.sig.returns.len() == 1)
            .map(|hook| (hook.sig.params[0].id, hook.sig.returns[0].id))
            .collect()
    }
}
