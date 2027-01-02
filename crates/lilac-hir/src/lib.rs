//! Typed HIR: concrete, checked functions.
//!
//! Every expression carries its type and span. Locals are numbered per
//! function ([`LocalId`]); calls name their callee by identity
//! ([`FuncKey`]: a definition plus its generic arguments). Generic templates
//! never appear: each used `(definition, arguments)` pair is its own
//! [`HirFunc`]. Blocks are scopes: a `Let` inside a block is dropped when the
//! block exits (lowering emits the drops).
//!
//! Places are [`HirExprKind::Local`], [`HirExprKind::Field`] and
//! [`HirExprKind::Deref`]. Ownership is decided in typeck: a read that
//! moves a place is wrapped in [`HirExprKind::Move`], and every other read
//! of a place into a new owner copies it (running copy hooks); every other
//! expression is a fresh value that moves. Locals are dropped only where a
//! [`HirStmt::Drop`] says, and an assignment says what happens to the old
//! value ([`HirOld`]).

#![forbid(unsafe_code)]

mod constant;
pub mod intrinsics;

pub use constant::{Known, Value};

use std::collections::BTreeSet;

use lilac_float::FloatBits;
use lilac_resolve::DefId;
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::Span;
use lilac_ty::{TypeId, TypeRef};

pub use intrinsics::Intrinsic;

/// The platform hooks the compiler calls on the program's behalf, with the
/// fixed symbols they are emitted under: the entry stub calls `@entry` (in
/// a test build `@test_entry`, which runs the tests) then `@exit(0)`, and
/// the panic handler writes through `@compiler_print` then calls
/// `@exit(101)`. A shared library exports `@connect` and `@disconnect`, when
/// the program defines them, as [`LIBRARY_HOOKS`]' C symbols, for the
/// program loading it to call. Each is top-level and defined at most once.
pub const PLATFORM_HOOKS: [(&str, &str); 7] = [
    ("@entry", ".lilac.entry"),
    ("@test_entry", ".lilac.test_entry"),
    ("@exit", ".lilac.exit"),
    ("@compiler_print", ".lilac.compiler_print"),
    ("@panic_head", ".lilac.panic_head"),
    ("@connect", ".lilac.connect"),
    ("@disconnect", ".lilac.disconnect"),
];

/// The optional platform hook that writes what a panic message starts with,
/// in place of `panic: `: which thread it is, for one.
pub const PANIC_HEAD_HOOK: &str = ".lilac.panic_head";

/// The hook a build with `build.notes` calls as a function or a statement of the
/// files it names begins, and with what a statement made. That one is generic,
/// as no other top-level hook may be: there is one `@note`, which is never
/// looked up by a type.
pub const NOTE_HOOK: &str = "@note";

/// The optional platform hooks a shared library exports, by their fixed
/// symbol, with the C symbol each is exported as.
pub const LIBRARY_HOOKS: [(&str, &str); 2] = [
    (".lilac.connect", "lilac_connect"),
    (".lilac.disconnect", "lilac_disconnect"),
];

/// The fixed symbol of platform hook `name`, if it is one.
#[must_use]
pub fn platform_hook_symbol(name: &str) -> Option<&'static str> {
    PLATFORM_HOOKS
        .iter()
        .find(|(hook, _)| *hook == name)
        .map(|(_, symbol)| *symbol)
}

/// A function instance: a definition plus its generic arguments (empty for
/// non-generic functions; for a method of a generic type, the type's
/// arguments come first, then the method's own).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct FuncKey {
    /// The function or hook definition.
    pub def: DefId,
    /// Concrete generic arguments.
    pub args: Vec<TypeRef>,
}

impl FuncKey {
    /// A non-generic function.
    #[must_use]
    pub fn plain(def: DefId) -> Self {
        Self {
            def,
            args: Vec::new(),
        }
    }
}

/// A checked program.
#[derive(Clone, Debug, Default)]
pub struct HirProgram {
    /// Every concrete function instance.
    pub funcs: Vec<HirFunc>,
    /// Checked module constants (lowering inlines them at each use).
    pub consts: HashMap<DefId, HirExpr>,
    /// The locals in those that have any, what a `match` in one captures, and their drop flags: a
    /// function with no body.
    pub const_frames: HashMap<DefId, HirFunc>,
    /// Checked global variables.
    pub globals: HashMap<DefId, HirGlobal>,
    /// Layout of every concrete object/enum type that occurs in the program.
    pub layouts: HashMap<TypeId, Layout>,
    /// RAII hooks per concrete type.
    pub hooks: HashMap<TypeId, TypeHooks>,
    /// The `@eql` of each type a [`HirExprKind::PartsEq`] meets inside the
    /// types it compares.
    pub equality: HashMap<TypeId, EqualityHook>,
    /// Resolved item uses (editor hover / go-to-definition).
    pub uses: Vec<NameSite>,
    /// Non-item semantic-token sites.
    pub semantics: Vec<SemanticSite>,
    /// Every named local's declaration and uses, each linked to its
    /// declaration (editor references and rename).
    pub locals: Vec<LocalSite>,
    /// Every path head that names a `using … as` alias, linked to the
    /// alias's declaration (editor definition, references and rename).
    pub alias_uses: Vec<AliasSite>,
    /// Every f-string hole with its `@format` hook (editor hover,
    /// definition and references). A hole in a generic body is listed
    /// once per instance.
    pub holes: Vec<HoleSite>,
    /// Every closure, with what it uses (editor hover), once per instance of
    /// a generic function around it.
    pub closures: Vec<ClosureSite>,
    /// Statements no path reaches: the rest of a block after a `return`,
    /// `break`, `continue`, `@panic` or `@trap`, one span per block (an
    /// editor hint; they are still checked and lowered).
    pub unreachable: Vec<Span>,
    /// Each `else break` that ends a `loop`'s `if` chain, from the end of
    /// the block before it: the loop ends there without one (an editor
    /// hint).
    pub needless_breaks: Vec<Span>,
    /// Each variable that a function of its own type or a structure literal sets,
    /// `x: T = T.new()`: the type's span and the value's. The declaration may say
    /// the type once (an editor hint).
    pub repeated_types: Vec<(Span, Span)>,
    /// The calls that `@fields` and `@build` wrote out, by who calls whom,
    /// with the fields they are for ("`Player.name`, a `String`"), for traces.
    pub field_calls: HashMap<(FuncKey, FuncKey), Vec<String>>,
    /// Expression statements whose value has no effect (no call anywhere
    /// in them, like `5 + 5`): an editor hint; they are still lowered.
    pub no_effect: Vec<Span>,
    /// Every tag (`.Name`, a `.` mid-edit) with the variants it may name
    /// (editor completion).
    pub tags: Vec<TagSite>,
    /// Every `match` statement with no `else` that leaves out variants
    /// (editor: "add the missing arms").
    pub matches: Vec<MatchSite>,
    /// Every member name after a `.` (`x.field`, `Type.method`,
    /// `Ns.item`, a `.` mid-edit) with what it is looked up in (editor
    /// completion).
    pub members: Vec<MemberSite>,
    /// What `@panic` takes: the `@compiler_print` hook's parameter type
    /// (`@byte_buffer` or an `@format_args(W)`), `None` (a `@byte_buffer`)
    /// when the program defines no hook.
    pub panic_message: Option<TypeId>,
    /// The `@format` hook that writes a `@bit_native` into a panic's
    /// message, where there is one: a bounds panic says the index with it.
    pub index_format: Option<FuncKey>,
    /// What the top-level `@entry` calls through `@root` (the program's
    /// `main`): the compile's roots when nothing else is.
    pub roots: Vec<DefId>,
    /// What each function does to its parameters, over all its instances;
    /// empty for a program with errors.
    pub effects: HashMap<DefId, Effects>,
    /// What only programs that work on code ask for (`lilac/meaning`).
    pub meaning: Meaning,
}

/// What the checker knows about values and their places, by where they are
/// written. It is only kept for who asks (`lilac_typeck::Options::meaning`). Code in a
/// generic function is listed once per instance.
#[derive(Clone, Debug, Default)]
pub struct Meaning {
    /// The type of every value, as it is before it is changed to what its place
    /// wants.
    pub values: Vec<ValueSite>,
    /// What the place of a value wants.
    pub slots: Vec<SlotSite>,
    /// The conversions, casts and operators there are.
    pub rules: Vec<HookRule>,
    /// Every change to a variable or a global, also one that is made through a
    /// reference to it. Empty for a program with errors.
    pub changes: Vec<ChangeSite>,
}

/// One value.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ValueSite {
    /// Where it is written.
    pub span: Span,
    /// Its type; the error type when it has a mistake.
    pub ty: TypeRef,
}

/// What is wanted where a value is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct SlotSite {
    /// The value that is there now.
    pub span: Span,
    /// The type a value there has to have, or can be changed to.
    pub want: TypeRef,
    /// Whether this is what a parameter, a field or a variable says. Else it is only
    /// what helps to read the value.
    pub is_declared: bool,
}

/// A `@conversion`, a `@cast` or an operator.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct HookRule {
    /// Its name, such as `@add`.
    pub name: String,
    /// What it takes.
    pub params: Vec<TypeRef>,
    /// What it gives.
    pub out: TypeRef,
}

/// A change to a variable.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ChangeSite {
    /// The place that is set, or the call that changes it.
    pub at: Span,
    /// The variable.
    pub of: Changed,
}

/// What a [`ChangeSite`] is about.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Changed {
    /// A local, by its declaration.
    Local(Span),
    /// A global.
    Global(DefId),
}

impl HirProgram {
    /// Takes the editor's sites out, the program they lie in aside.
    #[must_use]
    pub fn take_sites(&mut self) -> Self {
        Self {
            uses: std::mem::take(&mut self.uses),
            semantics: std::mem::take(&mut self.semantics),
            locals: std::mem::take(&mut self.locals),
            alias_uses: std::mem::take(&mut self.alias_uses),
            holes: std::mem::take(&mut self.holes),
            tags: std::mem::take(&mut self.tags),
            matches: std::mem::take(&mut self.matches),
            members: std::mem::take(&mut self.members),
            ..Self::default()
        }
    }

    /// Adds the sites [`HirProgram::take_sites`] took from another program
    /// over the same definitions and types.
    pub fn add_sites(&mut self, sites: Self) {
        self.uses.extend(sites.uses);
        self.semantics.extend(sites.semantics);
        self.locals.extend(sites.locals);
        self.alias_uses.extend(sites.alias_uses);
        self.holes.extend(sites.holes);
        self.tags.extend(sites.tags);
        self.matches.extend(sites.matches);
        self.members.extend(sites.members);
    }
}

impl HirExpr {
    /// Whether evaluating this has no effect: it calls nothing (operator
    /// hooks and intrinsics are calls too), moves nothing (a moved value
    /// drops) and is not a `@compile_error`.
    #[must_use]
    pub fn has_no_effect(&self) -> bool {
        let mut effect = false;
        self.walk(&mut |e| {
            effect |= matches!(
                e.kind,
                HirExprKind::Call { .. }
                    | HirExprKind::CompileError { .. }
                    | HirExprKind::Move(_)
                    | HirExprKind::FromTag(_)
                    | HirExprKind::Poison
            );
        });
        !effect
    }
}

/// A concrete type's layout.
#[derive(Clone, Debug)]
pub enum Layout {
    /// Object fields in declaration order.
    Object {
        /// `(name, type)` per field.
        fields: Vec<(String, TypeRef)>,
    },
    /// Enum variants in declaration order and the tag container.
    Enum {
        /// `(name, payload)` per variant.
        variants: Vec<(String, Option<TypeRef>)>,
        /// The tag's bit container: the declared tag type's integer
        /// (`either(Uint32)` has a `@bit32` tag), else the smallest `@bitN`
        /// holding every variant's number.
        tag: TypeId,
        /// The declared tag type (`either(T)`), else `tag`: what `@tag`
        /// reads and `@from_tag` takes.
        tag_type: TypeRef,
        /// Each variant's tag number, at the tag's width (a negative one
        /// in two's complement): the `= n` written, else the previous
        /// variant's plus one, from 0.
        numbers: Vec<u64>,
    },
    /// A `tagless either`: the C union of its payloads, every one at
    /// offset 0 and no tag. Its payloads read as fields (`event.key`) and
    /// build as variants (`Event.key(k)`); it is never matched.
    Union {
        /// `(name, payload)` per variant, in declaration order.
        variants: Vec<(String, TypeRef)>,
    },
}

impl Layout {
    /// What the type holds in memory, in order: an object's fields, laid
    /// out as a C struct; an enum's tag (named `tag`), then each payload by
    /// its variant's name, laid out as a tagged union (the C
    /// `struct { tag; union { payloads… } payload; }`, so every payload
    /// starts at one offset); a union's payloads by name, laid out as the
    /// C union. Typeck sizes types from this and lowering
    /// lays them out from it, so the two agree.
    #[must_use]
    pub fn slots(&self) -> Vec<(String, TypeRef)> {
        match self {
            Self::Object { fields } | Self::Union { variants: fields } => fields.clone(),
            Self::Enum { variants, tag, .. } => {
                std::iter::once(("tag".to_owned(), TypeRef::value(*tag)))
                    .chain(
                        variants
                            .iter()
                            .filter_map(|(name, payload)| Some((name.clone(), (*payload)?))),
                    )
                    .collect()
            }
        }
    }

    /// The tag number of an either's variant `index` (the index itself
    /// for an object, which has none).
    #[must_use]
    pub fn tag_number(&self, index: u32) -> u64 {
        match self {
            Self::Enum { numbers, .. } => numbers
                .get(index as usize)
                .copied()
                .unwrap_or(u64::from(index)),
            Self::Object { .. } | Self::Union { .. } => u64::from(index),
        }
    }
}

/// One checked global variable.
#[derive(Clone, Debug)]
pub struct HirGlobal {
    /// Declared type.
    pub ty: TypeRef,
    /// Initializer (`None` starts zeroed).
    pub value: Option<HirExpr>,
    /// The initializer's value, once the constant walk has found it;
    /// `None` starts zeroed (one that has no value is `E038` or `E085`).
    pub constant: Option<Value>,
    /// Each thread has its own (`thread_local`).
    pub thread_local: bool,
    /// Declaration span.
    pub span: Span,
}

/// The RAII hooks bound to one concrete type.
#[derive(Clone, Debug, Default)]
pub struct TypeHooks {
    /// `@on_drop(ref T)`.
    pub drop: Option<FuncKey>,
    /// `@on_copy(ref T) -> T`.
    pub copy: Option<FuncKey>,
    /// `@on_override(ref T, ref T)`.
    pub override_: Option<FuncKey>,
}

/// The `@eql` of two values of one type.
#[derive(Clone, Debug)]
pub struct EqualityHook {
    /// The hook.
    pub key: FuncKey,
    /// The `@conversion` of its out to a `@bit8`, when it is another type.
    pub condition: Option<FuncKey>,
}

/// What a non-item semantic-token site names.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SemanticKind {
    /// A local binding (declaration and each use).
    Local,
    /// A parameter (declaration name and each use).
    Param,
    /// A user object/enum name in type position.
    UserType,
    /// An enum variant (declaration name and each use).
    Variant,
    /// A builtin type name (`@bit8`, `unknown`, ...).
    BuiltinType,
    /// A compiler intrinsic call name (`@i_add_8`, `@load_u8`, ...).
    BuiltinFunc,
    /// A namespace in a path or a `using` (`Os` in `Os.write`), or a
    /// `using … as` alias.
    Namespace,
    /// A generic parameter that takes a value (`N` in `[N: Int]`).
    Constant,
}

/// One semantic-token site.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct SemanticSite {
    /// The name token's span.
    pub span: Span,
    /// What the name is.
    pub kind: SemanticKind,
}

/// One tag position: a `.Name` value or pattern, or a bare `.` mid-edit.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TagSite {
    /// The tag, from its `.` through its name.
    pub span: Span,
    /// The variants it may name, each with its payload type displayed:
    /// the expected enum's, empty when no enum is expected. In a `match`
    /// pattern, the variants other arms name are left out.
    pub variants: Vec<(String, Option<String>)>,
    /// The expected type of a value, whose own functions it may call too
    /// (`.new()`).
    pub owner: Option<DefId>,
}

/// One member name after a `.` and what it is looked up in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MemberSite {
    /// The name (empty, just after the `.`, mid-edit).
    pub span: Span,
    /// What the name is a member of.
    pub receiver: MemberReceiver,
}

/// What a member name after a `.` is looked up in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemberReceiver {
    /// A value: its fields and methods.
    Value(TypeRef),
    /// An object or enum written as a type: its static functions and
    /// variants.
    Type(DefId),
    /// An object or enum written as a declaration's type (`name: Type.`):
    /// its static functions, for the declaration shorthand.
    Constructor(DefId),
    /// A namespace: its items and child namespaces.
    Namespace(lilac_resolve::NsId),
}

/// One local or parameter name: its declaration, or a use of it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct LocalSite {
    /// The name token.
    pub span: Span,
    /// The declaration's name token (`span` itself at the declaration).
    pub decl: Span,
    /// The local's type.
    pub ty: TypeRef,
    /// Where the name is in scope: its block (the function for a
    /// parameter); the name is visible from `decl` to the scope's end.
    pub scope: Span,
    /// What declares it.
    pub kind: LocalKind,
    /// Whether nothing changes it once it is set (`limit: Int => 5`).
    pub is_fixed: bool,
}

/// What declares a local name.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum LocalKind {
    /// A `let`, a capture or a binding in a body.
    Local,
    /// A parameter of a function with a body.
    Param,
    /// A named result, or a parameter of a function without a body
    /// (`extern`): a name that is part of the signature only.
    Signature,
}

/// One use of a `using … as` alias: the head of a path.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct AliasSite {
    /// The name token.
    pub span: Span,
    /// The alias's name token in its `using` directive.
    pub decl: Span,
}

/// A `match` statement with no `else`, and the variants it leaves out.
#[derive(Clone, Debug)]
pub struct MatchSite {
    /// The statement, to its closing `}`.
    pub span: Span,
    /// The variants with no arm, in declaration order.
    pub missing: Vec<String>,
}

/// One closure and the variables around it that it uses.
#[derive(Clone, Debug)]
pub struct ClosureSite {
    /// Its word `function`.
    pub keyword: Span,
    /// Whether it borrows them; else it owns a copy of each.
    pub borrows: bool,
    /// Each variable's name, and whether it changes it.
    pub uses: Vec<(String, bool)>,
}

/// One f-string hole and the `@format` hook that formats it.
#[derive(Clone, Copy, Debug)]
pub struct HoleSite {
    /// The hole, from its `{` to its `}`.
    pub span: Span,
    /// The value inside it.
    pub value: Span,
    /// The type it formats (a `ref T` hole formats `T`).
    pub ty: TypeId,
    /// The hook (for a generic one, its definition).
    pub hook: DefId,
}

/// One resolved item use.
#[derive(Clone, Copy, Debug)]
pub struct NameSite {
    /// The name token.
    pub span: Span,
    /// The definition it resolved to.
    pub def: DefId,
}

/// Local slot identity within one function.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct LocalId(pub u32);

/// One local slot: parameter, return slot, `let` binding, or hidden temp.
#[derive(Clone, Debug)]
pub struct HirLocal {
    /// Source name (`""` for anonymous slots and hidden temps).
    pub name: String,
    /// Slot type.
    pub ty: TypeRef,
    /// Declaration span.
    pub span: Span,
}

/// What a function may do to what its parameters point at, as the compiler
/// worked it out from its body (editor hover): parameter names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    /// Those whose value it may replace or take out.
    pub replaces: BTreeSet<String>,
    /// Those that are something else afterwards, a number too: more than `replaces`, which is
    /// about references. Empty but for who asks for [`Meaning`].
    pub writes: BTreeSet<String>,
    /// Those a reference it hands back may point into.
    pub hands_back: BTreeSet<String>,
}

/// One concrete function.
#[derive(Clone, Debug)]
pub struct HirFunc {
    /// Identity (definition plus generic arguments).
    pub key: FuncKey,
    /// Parameter locals, in order.
    pub params: Vec<LocalId>,
    /// Return-slot locals, in order: for a function that can fail, the
    /// success outs, the failure outs, then its flag (see
    /// [`HirFunc::failure`]).
    pub returns: Vec<LocalId>,
    /// How a function that can fail reports it; `None` when it cannot.
    pub failure: Option<HirFailure>,
    /// Every local, indexed by [`LocalId`].
    pub locals: Vec<HirLocal>,
    /// Body; `None` for `extern` declarations.
    pub body: Option<HirBlock>,
    /// `=>` function: always inlined by the backend.
    pub inline: bool,
    /// Drop flags: each place that may be full or empty where it drops,
    /// with its hidden `@bit8` local. Initializing a place sets the flags
    /// of it and every place inside it; moving it clears them.
    pub flags: Vec<(HirPath, LocalId)>,
    /// Hidden locals the whole body shares, zeroed at entry: what the
    /// access hooks are called with ([`HirExprKind::Then`]). They never
    /// drop.
    pub slots: Vec<LocalId>,
    /// The conditions, by span, of the `if`s whose rest of the block relies on
    /// a test that is false of this instance's types. One side of each leaves,
    /// so what follows never runs and is not lowered.
    pub ruled_out: HashSet<Span>,
    /// Whole-declaration span.
    pub span: Span,
}

/// An owned place: a local, or a field path inside it (`a.b.c`).
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct HirPath {
    /// The local.
    pub local: LocalId,
    /// Field indices from the local inward.
    pub fields: Vec<u32>,
}

impl HirPath {
    /// The local `local` itself.
    #[must_use]
    pub fn local(local: LocalId) -> HirPath {
        HirPath {
            local,
            fields: Vec::new(),
        }
    }

    /// Whether `self` is `other` or a place inside it.
    #[must_use]
    pub fn within(&self, other: &HirPath) -> bool {
        self.local == other.local && self.fields.starts_with(&other.fields)
    }

    /// The owned place `expr` names: a local, or fields of one (never
    /// through a `ref`).
    #[must_use]
    pub fn of(expr: &HirExpr) -> Option<HirPath> {
        match &expr.kind {
            HirExprKind::Local(local) => Some(HirPath {
                local: *local,
                fields: Vec::new(),
            }),
            HirExprKind::Field { base, index } if !base.ty.is_ref => {
                let mut path = Self::of(base)?;
                path.fields.push(*index);
                Some(path)
            }
            _ => None,
        }
    }
}

/// One owned place to drop.
#[derive(Clone, Debug)]
pub struct HirDrop {
    /// The place.
    pub path: HirPath,
    /// Its type.
    pub ty: TypeRef,
    /// When set, the place drops only when this flag is set (it may be
    /// empty).
    pub flag: Option<LocalId>,
}

/// What an assignment does with the value its place holds.
#[derive(Clone, Debug)]
pub enum HirOld {
    /// The place is full (or is memory behind a `ref`, or a global):
    /// `@on_override` runs, then the old value drops.
    Full,
    /// The place may be full: as [`HirOld::Full`] when the flag is set.
    Maybe(LocalId),
    /// The place is empty, or partly moved: what is left drops, then the
    /// write fills it (no `@on_override`).
    Empty(Vec<HirDrop>),
    /// The value is an operator's call whose first argument is this same
    /// place, full: it takes the value there and not a copy, so there is no
    /// old one left. The second argument is worked out first.
    Taken {
        /// Whether the second argument, a reference, may point into the
        /// place. Where it does, the first is copied as written, and the
        /// old value drops.
        may_overlap: bool,
    },
}

/// A function that can fail: a hidden `@bit8` out after its other outs,
/// set at entry and cleared by `fail`, tells the caller which outs it set.
#[derive(Clone, Copy, Debug)]
pub struct HirFailure {
    /// How many of the outs are success outs (the failure outs follow).
    pub success: usize,
    /// The flag: the last out.
    pub flag: LocalId,
}

impl HirFunc {
    /// The local `id` names.
    #[must_use]
    pub fn local(&self, id: LocalId) -> &HirLocal {
        &self.locals[id.0 as usize]
    }
}

/// A statement sequence and scope.
#[derive(Clone, Debug)]
pub struct HirBlock {
    /// Statements in order.
    pub stmts: Vec<HirStmt>,
    /// Whole-block span.
    pub span: Span,
}

/// Checked statements.
#[derive(Clone, Debug)]
pub enum HirStmt {
    /// `name: T = value`: initializes a fresh local owned by this block, or with
    /// [`HirExprKind::Unset`] one that gets its value later.
    Let {
        /// The local.
        local: LocalId,
        /// Initializer (already converted to the local's type).
        value: HirExpr,
    },
    /// `a: T, b: U = f()`: the call writes its outs straight into the locals.
    MultiLet {
        /// One local per bound out slot, in order (a prefix of the outs; the
        /// call's other outs are dropped at the end of the statement).
        locals: Vec<LocalId>,
        /// The call (an [`HirExprKind::Call`]).
        call: HirExpr,
    },
    /// `place = value`: the value is evaluated, then the old value is
    /// handled as `old` says, then the new one moves in.
    Assign {
        /// Target place.
        place: HirExpr,
        /// New value (already converted to the place's type).
        value: HirExpr,
        /// What happens to the old value (decided by typeck's ownership
        /// pass).
        old: HirOld,
    },
    /// Drops owned places (scope ends and early exits), in order.
    Drop {
        /// The places.
        drops: Vec<HirDrop>,
        /// Where they drop: a block's closing `}`, or the exit leaving it.
        span: Span,
    },
    /// An expression evaluated for its effects.
    Expr(HirExpr),
    /// `return`.
    Return(Span),
    /// `fail`: like `return`, after typeck cleared the success flag (see
    /// [`HirFunc::failure`]).
    Fail(Span),
    /// `break`.
    Break(Span),
    /// `continue`.
    Continue(Span),
    /// `if cond { } else { }`.
    If {
        /// A `@bit8` condition.
        cond: HirExpr,
        /// Taken branch.
        then: HirBlock,
        /// Other branch (empty when absent).
        els: HirBlock,
    },
    /// `loop { }`.
    Loop(HirBlock),
    /// `match`.
    Match {
        /// Inspected value (a place, or a value lowering spills).
        scrutinee: HirExpr,
        /// Arms in order.
        arms: Vec<HirArm>,
        /// `else` block (empty when absent).
        els: HirBlock,
    },
    /// A nested `{ }` scope.
    Block(HirBlock),
    /// A call of the program's `@note` (`build.notes`). The ownership pass
    /// passes it by, so moves, drops and borrows are those of a build without
    /// it; what follows references and threads takes it as the call it is.
    Note(HirExpr),
}

/// One statement `match` arm.
#[derive(Clone, Debug)]
pub struct HirArm {
    /// Tested pattern.
    pub pattern: HirPattern,
    /// Payload capture (a local initialized from the payload).
    pub capture: Option<LocalId>,
    /// Whether the capture moves the payload out, which uses up the
    /// matched value (else it copies).
    pub moves: bool,
    /// Whether the capture is the address of the payload's slot inside
    /// the matched value (`-> v: ref P` on a `P` payload): nothing moves
    /// or copies, and the matched value is a place. Typeck decides it.
    pub by_ref: bool,
    /// Arm body.
    pub body: HirBlock,
}

/// A checked f-string: its template (the pieces and each hole's
/// formatter) and the values its holes borrow.
#[derive(Clone, Debug)]
pub struct HirFormat {
    /// `W`: the type every formatter writes into.
    pub writer: TypeId,
    /// The literal pieces, one more than the holes: piece `i` comes before
    /// hole `i`.
    pub pieces: Vec<Vec<u8>>,
    /// The holes, in order.
    pub holes: Vec<HirHole>,
}

/// One f-string hole.
#[derive(Clone, Debug)]
pub struct HirHole {
    /// A `ref T` to the value it formats (evaluated where the f-string
    /// is).
    pub value: HirExpr,
    /// The `@format(ref T, ref W)` hook that formats it: a function, or a
    /// stand-in a `@has_hook` assumes ([`HirCallee::Assumed`], never
    /// lowered).
    pub format: HirCallee,
}

/// One value `match` arm.
#[derive(Clone, Debug)]
pub struct HirValueArm {
    /// Tested pattern.
    pub pattern: HirPattern,
    /// Payload capture.
    pub capture: Option<LocalId>,
    /// Whether the capture moves the payload out ([`HirArm::moves`]).
    pub moves: bool,
    /// Whether the capture is the payload's address ([`HirArm::by_ref`]).
    pub by_ref: bool,
    /// Arm value.
    pub value: HirExpr,
    /// What drops once the value is taken (the capture, if still full).
    pub drops: Vec<HirDrop>,
}

/// A match pattern.
#[derive(Clone, Debug)]
pub enum HirPattern {
    /// An enum variant, by declaration index.
    Variant(u32),
    /// A stand-in for the variant `name` a `@has_variant` test assumes
    /// ([`HirExprKind::AssumedVariant`]). Never lowered.
    Assumed(String),
    /// An integer or character literal, compared with the scrutinee's
    /// bits (the value typeck read, at the scrutinee's width).
    Int(u64),
    /// A literal the scrutinee is compared with by `==`.
    Eql {
        /// A hidden `ref` local holding the scrutinee's address, which
        /// `test` reads through.
        subject: LocalId,
        /// `scrutinee == literal`, as a condition.
        test: Box<HirExpr>,
    },
}

/// An expression's number in its function's body ([`HirBlock::number`]).
/// Two expressions may share a span (a desugaring builds several from one
/// piece of source), never a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExprId(u32);

impl ExprId {
    /// Not numbered: made since the walk, or in no body.
    pub const NONE: Self = Self(u32::MAX);
}

/// One checked expression.
#[derive(Clone, Debug)]
pub struct HirExpr {
    /// Its number, once its body is finished; [`ExprId::NONE`] until then.
    pub id: ExprId,
    /// Type (with its `ref` flag).
    pub ty: TypeRef,
    /// Source span.
    pub span: Span,
    /// Shape.
    pub kind: HirExprKind,
    /// `T`, when this is the answer of an `@is_copyable(T)` that is not
    /// known true: the ownership pass takes `T` to copy where it holds.
    pub copy_test: Option<TypeId>,
    /// Whether it names a fixed local (`limit: T => value`), which nothing
    /// changes.
    pub fixed: bool,
    /// What the constant walk found out about it, where lowering asks:
    /// conditions, scrutinees, array indexes and division operands.
    pub known: Option<Known>,
    /// Through how many arms of value `if`s and `match`es around it (or what
    /// binds a capture) the temporary this makes lives on, when it has to be
    /// dropped: the arm's value points into it, so it drops with the scope around
    /// them. The ownership pass says so (`places/lasting.rs` in `lilac-typeck`).
    pub lasts: u16,
}

/// A call target.
#[derive(Clone, Debug)]
pub enum HirCallee {
    /// A function instance.
    Func(FuncKey),
    /// A function reference (`ref function (…)`): any expression of that
    /// type. It is evaluated before the arguments, and passes no `self`.
    Value(Box<HirExpr>),
    /// A compiler intrinsic.
    Intrinsic(Intrinsic),
    /// A stand-in for the method, static function or hook `name` a
    /// reflection test assumes where it holds and is not known true: its
    /// function type `ty` (a `TypeKind::Func`) is the test's. Code a test
    /// guards is never lowered, so lowering never meets one.
    Assumed {
        /// The member's name.
        name: String,
        /// The stated function type.
        ty: TypeId,
    },
}

/// Checked expression shapes.
#[derive(Clone, Debug)]
pub enum HirExprKind {
    /// A local (place).
    Local(LocalId),
    /// Field `index` of an object place (place).
    Field {
        /// The object place.
        base: Box<HirExpr>,
        /// Field index in layout order.
        index: u32,
    },
    /// The place a `ref T` value points at (place of type `T`).
    Deref(Box<HirExpr>),
    /// A read that moves an owned place out (no copy hook runs; the place
    /// is empty after). `@move(a)` writes one; typeck's ownership pass adds
    /// the rest.
    Move(Box<HirExpr>),
    /// An integer literal's bits, at the width of `ty` (a negative one in
    /// two's complement).
    Int(u64),
    /// A float literal's exact bit pattern, of the width of `ty`.
    Float(FloatBits),
    /// String literal bytes (`@byte_buffer`).
    Str(Vec<u8>),
    /// Object literal: one value per field, in layout order.
    Struct(Vec<HirExpr>),
    /// Enum variant value.
    Variant {
        /// Variant index.
        index: u32,
        /// Payload value.
        payload: Option<Box<HirExpr>>,
    },
    /// A call (the inner expression, with no outs) of a function that never
    /// returns, as a value of whatever type is expected.
    Never(Box<HirExpr>),
    /// A call: its type is its first out's type (the error type for none).
    Call {
        /// Target.
        callee: HirCallee,
        /// Arguments (already converted to parameter types).
        args: Vec<HirExpr>,
        /// The types of the outs after the first. Nothing binds them, so
        /// they are dropped at the end of the statement.
        rest: Vec<TypeRef>,
    },
    /// A function's address (`ref f`), typed `ref function (…)`.
    FuncRef(FuncKey),
    /// `ref place`.
    RefOf(Box<HirExpr>),
    /// A pointer reinterpretation (`as ref unknown` / `as ref T`).
    Retype(Box<HirExpr>),
    /// `@tag(value)`: an either's tag number, as its tag type.
    Tag(Box<HirExpr>),
    /// `@from_tag(T, number)`: the payload-less variant of `T` (the
    /// expression's type) whose tag number is `number`; it panics when no
    /// variant has it.
    FromTag(Box<HirExpr>),
    /// `@is_tag(T, number)` (`@bit8`): whether a variant of `either` has
    /// the tag number `number`.
    IsTag {
        /// The tag number, as the either's tag type.
        number: Box<HirExpr>,
        /// The either.
        either: TypeId,
    },
    /// `lhs == rhs` (bit equality, `@bit8`).
    Eq(Box<HirExpr>, Box<HirExpr>),
    /// `lhs == rhs` of a type with no `@eql`, a part of which has one: each
    /// field, live payload or element by its own `==` (`@bit8`).
    PartsEq(Box<HirExpr>, Box<HirExpr>),
    /// The `@bit8` negation of a condition: 1 when it is 0, else 0 (`not c`;
    /// `a != b` is `Not(Eq(a, b))`).
    Not(Box<HirExpr>),
    /// `if c then x else y`.
    If {
        /// `@bit8` condition.
        cond: Box<HirExpr>,
        /// Value when true.
        then: Box<HirExpr>,
        /// Value when false.
        els: Box<HirExpr>,
    },
    /// `body`, with `locals` bound first: to the outs of the call `value`,
    /// or one to `value` itself. They are in scope in `body` only
    /// (`if f() -> v: T then v else w`).
    Bind {
        /// What is bound.
        locals: Vec<LocalId>,
        /// What they are bound to.
        value: Box<HirExpr>,
        /// The whole expression's value.
        body: Box<HirExpr>,
        /// What drops once the value is taken.
        drops: Vec<HirDrop>,
    },
    /// `value`, then `effects` before anything uses it: the calls of the
    /// access hooks (`@on_borrow` and the rest). Typeck's last step writes
    /// them, so only lowering meets one, and the walks over a body's
    /// expressions leave `effects` out: they are not the program's.
    Then {
        /// The hidden slot ([`HirFunc::slots`]) that holds the value
        /// meanwhile, for the effects to read.
        slot: LocalId,
        /// The value.
        value: Box<HirExpr>,
        /// What runs after it.
        effects: Vec<HirStmt>,
    },
    /// `match` used as a value.
    Match {
        /// Inspected value.
        scrutinee: Box<HirExpr>,
        /// Arms.
        arms: Vec<HirValueArm>,
        /// Fallback value.
        els: Box<HirExpr>,
    },
    /// Short-circuit `and` (`true`) / `or` (`false`) over `@bit8`.
    Logic {
        /// `and` when true, `or` when false.
        and: bool,
        /// Left operand.
        lhs: Box<HirExpr>,
        /// Right operand.
        rhs: Box<HirExpr>,
    },
    /// `$"..."`: an `@format_args(W)` of static pieces and borrowed holes.
    Format(HirFormat),
    /// A module constant (inlined by lowering).
    Const(DefId),
    /// A global variable (place).
    Global(DefId),
    /// `@size_of(T)`.
    SizeOf(TypeRef),
    /// `@align_of(T)`.
    AlignOf(TypeRef),
    /// A reflection test (`@has_method`, `@is_same`, ...) a template
    /// cannot answer, since the answer depends on its arguments: a
    /// `@bit8` only templates hold, never lowered.
    Unanswered,
    /// No value yet: what a [`HirStmt::Let`] begins a local with that is assigned
    /// later. Nowhere else, and only in what the checker writes itself.
    Unset,
    /// A stand-in for the field or constant `name` a reflection test
    /// assumes where it holds and is not known true, of the test's type:
    /// a field of the object place `base` (a place, read and written as
    /// one behind a `ref`), or a constant (no `base`, a value). Never
    /// lowered, like [`HirCallee::Assumed`].
    Assumed {
        /// The object a field is of.
        base: Option<Box<HirExpr>>,
        /// The member's name.
        name: String,
    },
    /// A stand-in for the variant `name` a `@has_variant` test assumes
    /// where it holds and is not known true: a value of the tested either
    /// with the stated payload. Never lowered, like [`HirCallee::Assumed`].
    AssumedVariant {
        /// The variant's name.
        name: String,
        /// Payload value.
        payload: Option<Box<HirExpr>>,
    },
    /// A `@compile_error` site (`E031` if lowered in a reachable function).
    CompileError {
        /// Message.
        msg: String,
        /// Message literal span.
        msg_span: Span,
    },
    /// Error recovery (never lowered).
    Poison,
}

impl HirExpr {
    /// An expression of type `ty`, not numbered yet.
    #[must_use]
    pub fn new(ty: TypeRef, span: Span, kind: HirExprKind) -> Self {
        Self {
            id: ExprId::NONE,
            ty,
            span,
            kind,
            copy_test: None,
            fixed: false,
            known: None,
            lasts: 0,
        }
    }

    /// A poison expression (error recovery; never lowered).
    #[must_use]
    pub fn poison(span: Span) -> Self {
        Self::new(TypeRef::ERROR, span, HirExprKind::Poison)
    }

    /// Whether evaluating this as a statement or a value never finishes,
    /// so the path ends there: a call of `@panic`, `@trap` or a function
    /// whose out is `never`, or a `@compile_error`, which fails the build where it is reached.
    #[must_use]
    pub fn ends_path(&self) -> bool {
        matches!(
            self.kind,
            HirExprKind::Call {
                callee: HirCallee::Intrinsic(
                    Intrinsic::Panic | Intrinsic::CheckFailed | Intrinsic::Trap
                ),
                ..
            } | HirExprKind::Never(_)
                | HirExprKind::CompileError { .. }
        )
    }

    /// Whether this expression denotes a place.
    #[must_use]
    pub fn is_place(&self) -> bool {
        matches!(
            self.kind,
            HirExprKind::Local(_)
                | HirExprKind::Field { .. }
                | HirExprKind::Deref(_)
                | HirExprKind::Global(_)
                | HirExprKind::Assumed { base: Some(_), .. }
        )
    }
}

/// The walks over every expression of a body, by `&` and by `&mut`: one
/// list of each shape's parts.
macro_rules! walkers {
    ($walk:ident, $parts:ident, $walk_exprs:ident $(, $mut:tt)?) => {
        impl HirExpr {
            /// Calls `f` on this expression, then on every sub-expression,
            /// depth-first.
            pub fn $walk(& $($mut)? self, f: &mut dyn FnMut(& $($mut)? HirExpr)) {
                f(self);
                self.$parts(&mut |part| part.$walk(f));
            }

            /// Calls `f` on each expression directly inside this one, in
            /// the order it is written.
            pub fn $parts(& $($mut)? self, f: &mut dyn FnMut(& $($mut)? HirExpr)) {
            match & $($mut)? self.kind {
                HirExprKind::Field { base, .. }
                | HirExprKind::Deref(base)
                | HirExprKind::Move(base)
                | HirExprKind::RefOf(base)
                | HirExprKind::Not(base)
                | HirExprKind::Never(base)
                | HirExprKind::Retype(base)
                | HirExprKind::Tag(base)
                | HirExprKind::FromTag(base)
                | HirExprKind::IsTag { number: base, .. }
                | HirExprKind::Then { value: base, .. }
                | HirExprKind::Assumed {
                    base: Some(base), ..
                } => f(base),
                HirExprKind::Format(format) => {
                    for hole in & $($mut)? format.holes {
                        f(& $($mut)? hole.value);
                    }
                }
                HirExprKind::Struct(values) => {
                    for value in values {
                        f(value);
                    }
                }
                HirExprKind::Variant { payload, .. } | HirExprKind::AssumedVariant { payload, .. } => {
                    if let Some(payload) = payload {
                        f(payload);
                    }
                }
                HirExprKind::Call { callee, args, .. } => {
                    if let HirCallee::Value(callee) = callee {
                        f(callee);
                    }
                    for arg in args {
                        f(arg);
                    }
                }
                HirExprKind::Eq(lhs, rhs)
                | HirExprKind::PartsEq(lhs, rhs)
                | HirExprKind::Logic { lhs, rhs, .. } => {
                    f(lhs);
                    f(rhs);
                }
                HirExprKind::Bind { value, body, .. } => {
                    f(value);
                    f(body);
                }
                HirExprKind::If { cond, then, els } => {
                    f(cond);
                    f(then);
                    f(els);
                }
                HirExprKind::Match {
                    scrutinee,
                    arms,
                    els,
                } => {
                    f(scrutinee);
                    for arm in arms {
                        arm.pattern.$parts(f);
                        f(& $($mut)? arm.value);
                    }
                    f(els);
                }
                HirExprKind::Local(_)
                | HirExprKind::Int(_)
                | HirExprKind::Float(_)
                | HirExprKind::Str(_)
                | HirExprKind::FuncRef(_)
                | HirExprKind::Const(_)
                | HirExprKind::Global(_)
                | HirExprKind::SizeOf(_)
                | HirExprKind::AlignOf(_)
                | HirExprKind::Unanswered
                | HirExprKind::Unset
                | HirExprKind::Assumed { base: None, .. }
                | HirExprKind::CompileError { .. }
                | HirExprKind::Poison => {}
            }
            }
        }

        impl HirPattern {
            /// The condition an [`HirPattern::Eql`] tests.
            pub fn $parts(& $($mut)? self, f: &mut dyn FnMut(& $($mut)? HirExpr)) {
                if let Self::Eql { test, .. } = self {
                    f(test);
                }
            }
        }

        impl HirBlock {
            /// Calls `f` on every expression in this block, depth-first.
            pub fn $walk_exprs(& $($mut)? self, f: &mut dyn FnMut(& $($mut)? HirExpr)) {
            for stmt in & $($mut)? self.stmts {
                match stmt {
                    HirStmt::Let { value, .. }
                    | HirStmt::Expr(value)
                    | HirStmt::Note(value) => value.$walk(f),
                    HirStmt::MultiLet { call, .. } => call.$walk(f),
                    HirStmt::Assign { place, value, .. } => {
                        place.$walk(f);
                        value.$walk(f);
                    }
                    HirStmt::Return(_)
                    | HirStmt::Fail(_)
                    | HirStmt::Break(_)
                    | HirStmt::Continue(_)
                    | HirStmt::Drop { .. } => {}
                    HirStmt::If { cond, then, els } => {
                        cond.$walk(f);
                        then.$walk_exprs(f);
                        els.$walk_exprs(f);
                    }
                    HirStmt::Loop(body) | HirStmt::Block(body) => body.$walk_exprs(f),
                    HirStmt::Match {
                        scrutinee,
                        arms,
                        els,
                    } => {
                        scrutinee.$walk(f);
                        for arm in arms {
                            arm.pattern.$parts(&mut |test| test.$walk(f));
                            arm.body.$walk_exprs(f);
                        }
                        els.$walk_exprs(f);
                    }
                }
            }
            }
        }
    };
}

impl HirStmt {
    /// Whether the block never goes on after this statement alone: it
    /// leaves, or its expression ends the path ([`HirExpr::ends_path`]).
    #[must_use]
    pub fn ends_path(&self) -> bool {
        match self {
            Self::Return(_) | Self::Fail(_) | Self::Break(_) | Self::Continue(_) => true,
            Self::Expr(expr) => expr.ends_path(),
            _ => false,
        }
    }

    /// Whether no way through this statement reaches its end: it ends the
    /// path, or every branch of it does. (A `match` with no `else` counts
    /// as one that can finish, though its arms may name every variant.)
    #[must_use]
    pub fn never_finishes(&self) -> bool {
        match self {
            Self::Block(block) => block.never_finishes(),
            Self::If { then, els, .. } => then.never_finishes() && els.never_finishes(),
            Self::Match { arms, els, .. } => {
                arms.iter().all(|arm| arm.body.never_finishes()) && els.never_finishes()
            }
            _ => self.ends_path(),
        }
    }
}

impl HirBlock {
    /// A block of `stmts`, with no room to spare: most have one or two, and the first alone makes room for
    /// four.
    #[must_use]
    pub fn new(mut stmts: Vec<HirStmt>, span: Span) -> Self {
        stmts.shrink_to_fit();
        Self { stmts, span }
    }

    /// Whether running the block never reaches its end.
    #[must_use]
    pub fn never_finishes(&self) -> bool {
        self.stmts.iter().any(HirStmt::never_finishes)
    }
}

walkers!(walk, parts, walk_exprs);
walkers!(walk_mut, parts_mut, walk_exprs_mut, mut);

impl HirBlock {
    /// Numbers every expression of this finished body, from 0, and says
    /// how many there are.
    pub fn number(&mut self) -> u32 {
        let mut next = 0;
        self.walk_exprs_mut(&mut |expr| expr.take_number(&mut next));
        next
    }
}

impl HirExpr {
    /// Numbers this expression that is a body of its own (a constant's
    /// value) and everything in it, from 0.
    pub fn number(&mut self) {
        let mut next = 0;
        self.walk_mut(&mut |expr| expr.take_number(&mut next));
    }

    fn take_number(&mut self, next: &mut u32) {
        self.id = ExprId(*next);
        *next += 1;
    }
}
