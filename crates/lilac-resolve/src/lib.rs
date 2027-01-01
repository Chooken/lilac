//! Name resolution: the definition table, namespaces, and per-file scopes.
//!
//! Every declaration in the compilation unit becomes one [`Def`] in a single
//! table indexed by [`DefId`]: top-level items, object/enum members (fields,
//! methods, member hooks), and enum variants. Later passes look definitions up
//! by id instead of walking the AST, and each `Def` carries the AST it needs
//! (a function's declaration, a field's type, a constant's initializer).
//!
//! Each file gets a [`FileScope`]: the names it can see, already filtered by
//! visibility and namespace reach (spec §6). Hooks (`@name`) are not scoped:
//! they live in the unit-global [`Resolved::hooks`] list and typeck resolves
//! them by signature. Duplicate *names* are `E020` here; duplicate hook
//! *signatures* are `E020` in typeck, where types are known.

#![forbid(unsafe_code)]

mod conditions;

use std::collections::hash_map::Entry;
use std::hash::BuildHasherDefault;
use std::sync::Arc;

use lilac_ast::{ArmTest, Closure, Conditional, Expr, FuncDecl, Item, ItemKind, Type as AstType};
use lilac_error::{codes, Diagnostic, Diags};
pub use lilac_module::renames;
pub use lilac_module::Origin;
use lilac_module::{Project, Using};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::{Doc, FileId, Span};

pub use conditions::{Arm, ArmId, Condition, ConditionId, Decisions};

/// Identity of one namespace (`NsId(0)` is the root).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct NsId(pub u32);

/// Identity of one definition: an index into [`Resolved::defs`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct DefId(pub u32);

impl DefId {
    /// Placeholder for error-recovery poison.
    pub const ERROR: Self = Self(u32::MAX);
}

/// Declared visibility of a definition.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Visibility {
    /// Visible to importers (and, by namespace reach, to descendants).
    Public,
    /// Top level: excluded from `using`. Member: inaccessible outside the
    /// owning type's namespace and its descendants (`E026`).
    Private,
}

/// What a definition is, with the AST later passes need.
#[derive(Clone, Debug)]
pub enum DefKind {
    /// `name: function ...` (also `extern` and `=>` functions, and methods).
    Func(Arc<FuncDecl>),
    /// `@name: function ...` (operator, conversion, or RAII hook).
    Hook(Arc<FuncDecl>),
    /// `name: structure { ... }`.
    Object {
        /// A `scoped structure`: a view, held only by locals and parameters.
        scoped: bool,
        /// An `exclusive scoped structure`: a value has what it borrows to
        /// itself.
        exclusive: bool,
        /// Its fields, methods and hooks.
        body: TypeBody,
    },
    /// `name: either { ... }`.
    Enum {
        /// A `tagless either`: a C union, never matched.
        tagless: bool,
        /// The tag type, `either(@bit32)`.
        tag_type: Option<AstType>,
        /// Its variants, methods and hooks.
        body: TypeBody,
    },
    /// `name: alias Type`: another name for a type.
    Alias(AstType),
    /// `member: Type` inside an object.
    Field(AstType),
    /// `Variant` / `Variant: Type` inside an enum.
    Variant {
        /// What it holds, if anything.
        payload: Option<AstType>,
        /// Its explicit tag number, `QUIT = 0x100`.
        tag: Option<Arc<Expr>>,
    },
    /// `name: Type => expr` inline constant; in a type's body, `parent` is
    /// the type and it is named `Type.name`.
    Const {
        /// Declared type.
        ty: AstType,
        /// Initializer (inlined at every use).
        value: Arc<Expr>,
    },
    /// `name: Type = expr` / `name: Type` global variable.
    Global {
        /// Declared type.
        ty: AstType,
        /// Constant initializer (`None` starts zeroed).
        value: Option<Arc<Expr>>,
        /// Each thread has its own (`thread_local`).
        thread_local: bool,
    },
}

/// What a structure's or an either's braces hold.
#[derive(Clone, Debug, Default)]
pub struct TypeBody {
    /// Members by name: fields, methods, constants and variants (not hooks).
    pub members: HashMap<String, DefId>,
    /// Member hooks, in declaration order.
    pub hooks: Vec<DefId>,
    /// A structure's fields, or an either's variants, in declaration order.
    pub slots: Vec<DefId>,
}

/// One definition.
#[derive(Clone, Debug)]
pub struct Def {
    /// Local (unqualified) declared name (`@add` for hooks).
    pub name: String,
    /// What was defined.
    pub kind: DefKind,
    /// Owning object or enum, for members and variants.
    pub parent: Option<DefId>,
    /// Declaring namespace.
    pub ns: NsId,
    /// Declaring file.
    pub file: FileId,
    /// Whole-declaration span.
    pub span: Span,
    /// Span of the declared name token.
    pub name_span: Span,
    /// Declared visibility.
    pub vis: Visibility,
    /// The definition's own generic parameters (`T` in `Box[T]`, `f[T]`).
    pub generic_params: Vec<String>,
    /// Each generic parameter's name span, in order.
    pub generic_spans: Vec<Span>,
    /// For each generic parameter that takes a value, the type of that (`Int`
    /// in `[N: Int]`). Those past the end take a type.
    pub generic_types: Vec<Option<AstType>>,
    /// The doc comment on its declaration.
    pub doc: Option<Arc<Doc>>,
    /// The arm of a top-level conditional it is declared in: it exists only
    /// when that is live ([`Resolved::arm_is_live`]).
    pub arm: Option<ArmId>,
    /// The condition of the `if` a type's hook is declared in: the type has
    /// it only where that holds.
    pub condition: Option<Arc<Expr>>,
    /// Whether no declaration is behind it, so nothing that looks at what a
    /// program declares sees it: a closure's ([`ClosureIds`]), and
    /// [`Resolved::plain_function`].
    pub synthetic: bool,
}

/// The name of every closure's type and function.
pub const CLOSURE: &str = "closure";

/// The function of a type that makes one from values listed in braces: a
/// static function like any other, whose name no call can write.
pub const FROM_VALUES: &str = "@from_values";

/// What `@fields` calls for every type of field the visitor has no `@field`
/// hook for, when it is generic: `@field[T]` in the visitor's body.
pub const FIELD: &str = "@field";

/// What `@fields` calls for the variant that an either holds.
pub const VARIANT: &str = "@variant";

/// What `@build` calls for each field.
pub const READ_FIELD: &str = "@read_field";

/// What `@build` calls to know which variant of an either to make.
pub const READ_VARIANT: &str = "@read_variant";

/// Whether the function `name` in a type's body is no hook, though its name
/// begins with `@`: one that is found in that body alone, by what the
/// compiler writes out.
fn is_body_function(name: &str, is_generic: bool) -> bool {
    match name {
        FROM_VALUES | VARIANT | READ_FIELD | READ_VARIANT => true,
        FIELD => is_generic,
        _ => false,
    }
}

/// The hooks whose body is the condition under which they hold.
const HAS_CONDITION: [&str; 2] = ["@sendable", "@shareable"];

/// What the resolver defines for a closure.
#[derive(Clone, Copy, Debug)]
pub struct ClosureIds {
    /// Its place among the program's closures.
    pub index: usize,
    /// Its type when it owns what it uses.
    pub owning: DefId,
    /// Its type when it borrows what it uses, a scoped structure.
    pub scoped: DefId,
    /// Its function, whose first parameter is the closure itself.
    pub call: DefId,
}

impl Def {
    /// The function declaration of a function or hook.
    #[must_use]
    pub fn func(&self) -> Option<&Arc<FuncDecl>> {
        match &self.kind {
            DefKind::Func(decl) | DefKind::Hook(decl) => Some(decl),
            _ => None,
        }
    }

    /// Whether this is an object or an enum.
    #[must_use]
    pub fn is_type(&self) -> bool {
        self.body().is_some()
    }

    /// A type's members, hooks and slots.
    #[must_use]
    pub fn body(&self) -> Option<&TypeBody> {
        match &self.kind {
            DefKind::Object { body, .. } | DefKind::Enum { body, .. } => Some(body),
            _ => None,
        }
    }

    /// A type's named members, in no order (none for anything else).
    pub fn members(&self) -> impl Iterator<Item = (&str, DefId)> {
        let members = self.body().into_iter().flat_map(|body| &body.members);
        members.map(|(name, id)| (name.as_str(), *id))
    }

    /// A type's member hooks, in declaration order (none for anything else).
    #[must_use]
    pub fn hooks(&self) -> &[DefId] {
        self.body().map_or(&[], |body| &body.hooks)
    }

    /// A structure's fields or an either's variants, in declaration order
    /// (none for anything else).
    #[must_use]
    pub fn slots(&self) -> &[DefId] {
        self.body().map_or(&[], |body| &body.slots)
    }

    /// Whether it is a `scoped structure`.
    #[must_use]
    pub fn is_scoped(&self) -> bool {
        matches!(self.kind, DefKind::Object { scoped: true, .. })
    }

    /// Whether it is an `exclusive scoped structure`.
    #[must_use]
    pub fn is_exclusive(&self) -> bool {
        matches!(
            self.kind,
            DefKind::Object {
                exclusive: true,
                ..
            }
        )
    }

    /// An either's declared tag type.
    #[must_use]
    pub fn tag_type(&self) -> Option<&AstType> {
        match &self.kind {
            DefKind::Enum { tag_type, .. } => tag_type.as_ref(),
            _ => None,
        }
    }

    /// A variant's explicit tag number.
    #[must_use]
    pub fn tag(&self) -> Option<&Arc<Expr>> {
        match &self.kind {
            DefKind::Variant { tag, .. } => tag.as_ref(),
            _ => None,
        }
    }

    /// Whether it is a `tagless either`.
    #[must_use]
    pub fn is_tagless(&self) -> bool {
        matches!(self.kind, DefKind::Enum { tagless: true, .. })
    }

    /// Whether this member of a type is a bare name in the type's own
    /// bodies: a constant, or a static function (no receiver).
    #[must_use]
    pub fn is_own_name(&self) -> bool {
        match &self.kind {
            DefKind::Const { .. } => self.parent.is_some(),
            DefKind::Func(decl) => {
                self.parent.is_some()
                    && !decl
                        .params
                        .first()
                        .is_some_and(lilac_ast::Param::is_receiver)
            }
            _ => false,
        }
    }
}

/// What one segment of a qualified path names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Segment {
    /// A namespace (`A.B`).
    Ns(NsId),
    /// A definition (an item, or a member of a type).
    Def(DefId),
}

/// The result of resolving one name in a file.
#[derive(Clone, Debug)]
pub enum Lookup {
    /// Exactly one visible binding.
    One(DefId),
    /// Import-vs-import collision (`E029` on use); the spans are the competing
    /// `using` directives.
    Ambiguous(Vec<Span>),
}

/// One namespace: a folder.
#[derive(Clone, Debug)]
pub struct Namespace {
    /// Dotted path from the root (`""` for the root).
    pub path: String,
    /// Whether it is the project's, a library's or the compiler's.
    pub origin: Origin,
    /// Nearest loaded ancestor (`None` for the root).
    pub parent: Option<NsId>,
    /// Top-level non-hook definitions by name.
    pub items: HashMap<Arc<str>, DefId>,
}

/// Names, and what each leads to.
pub type Visible = HashMap<Arc<str>, Lookup>;

/// One file's namespace and the names it can see.
#[derive(Clone, Debug)]
pub struct FileScope {
    /// The file.
    pub file: FileId,
    /// Its namespace.
    pub ns: NsId,
    /// Visible names, already filtered by visibility and reach. Files of one
    /// namespace that import the same share them.
    pub visible: Arc<Visible>,
    /// `using A.B as Name` aliases: the namespace and the alias name's span.
    /// An alias shadows namespaces and names reached from ancestors or other
    /// `using`s; one that clashes with the file's own namespace is `E054`.
    pub aliases: HashMap<String, (NsId, Span)>,
    /// Where a `using` can be added (`None` in an empty file).
    pub using_site: Option<UsingSite>,
}

/// Where a file takes another `using`: an empty span.
#[derive(Clone, Copy, Debug)]
pub enum UsingSite {
    /// After the last of the `using`s the file starts with.
    After(Span),
    /// Before the file's first declaration (and its doc comment), in a file
    /// that starts with no `using`.
    Before(Span),
}

impl UsingSite {
    fn of(items: &[Item]) -> Option<Self> {
        let usings = items
            .iter()
            .take_while(|item| matches!(item.kind, ItemKind::Using { .. }));
        if let Some(last) = usings.last() {
            let end = last.span.hi.0;
            return Some(Self::After(Span::new(end, end, last.span.file)));
        }
        let first = items.first()?;
        let span = first.doc.as_ref().map_or(first.span, |doc| doc.span);
        Some(Self::Before(Span::new(span.lo.0, span.lo.0, span.file)))
    }
}

/// A resolved compilation unit.
#[derive(Clone, Debug, Default)]
pub struct Resolved {
    /// Every definition, indexed by [`DefId`], those of every conditional's
    /// arms included ([`Resolved::ids`] lists the live ones).
    pub defs: Vec<Def>,
    /// Every namespace, indexed by [`NsId`].
    pub namespaces: Vec<Namespace>,
    /// One scope per file.
    pub files: HashMap<FileId, FileScope>,
    /// Every hook definition (top-level and member), in declaration order.
    pub hooks: Vec<DefId>,
    /// Every `@condition: alias Type`, which names the type of conditions.
    pub condition_types: Vec<DefId>,
    /// Namespaces by dotted path.
    pub ns_by_path: HashMap<String, NsId>,
    /// Every name a `using` writes that is a namespace: each segment of
    /// its path that names a loaded one, and each alias name. The editor
    /// colors these.
    pub namespace_sites: Vec<Span>,
    /// Every `test "name" { … }`, in declaration order.
    pub tests: Vec<Test>,
    /// Every file an `@embed_file` names, by its path literal's span.
    pub embedded: HashMap<Span, lilac_module::Embedded>,
    /// What the libraries, and the project itself, say was renamed.
    pub renames: renames::Renames,
    /// Every top-level conditional, an outer one before those in its arms.
    pub conditions: Vec<Condition>,
    /// The arms of `conditions`.
    arms: Vec<Arm>,
    /// What the files declare, live or not.
    declared: Declared,
    /// What is defined for each closure, by the closure's span.
    closures: HashMap<Span, ClosureIds>,
    /// The closure each of those definitions belongs to.
    closure_ids: HashMap<DefId, ClosureIds>,
    plain_function: Option<DefId>,
}

/// What the files declare, in every arm of their conditionals:
/// [`Resolved::bind`] fills the tables from what of it is live.
#[derive(Clone, Debug, Default)]
struct Declared {
    /// Top-level named items, in order.
    items: Vec<DefId>,
    hooks: Vec<DefId>,
    condition_types: Vec<DefId>,
    tests: Vec<Test>,
    files: Vec<DeclaredFile>,
    /// The project's global `using`s.
    globals: Vec<Using>,
}

#[derive(Clone, Debug)]
struct DeclaredFile {
    file: FileId,
    ns: NsId,
    /// Its `using`s in order, each with the arm it is in.
    usings: Vec<(Using, Option<ArmId>)>,
    using_site: Option<UsingSite>,
}

/// One `test "name" { … }`: a function with no parameters or outs that no
/// name reaches. `lilac test` runs the tests with [`Test::run`] set.
#[derive(Clone, Debug)]
pub struct Test {
    /// Its function definition, named `test "name"`.
    pub def: DefId,
    /// The test's name, the string's text.
    pub name: String,
    /// Whether it is in the run set: the driver clears it for a mounted
    /// library's tests, so a project runs its own.
    pub run: bool,
}

impl Resolved {
    /// The definition `id` names.
    #[must_use]
    pub fn def(&self, id: DefId) -> &Def {
        &self.defs[id.0 as usize]
    }

    /// Every live definition's id, in declaration order.
    pub fn ids(&self) -> impl Iterator<Item = DefId> + '_ {
        self.defs
            .iter()
            .enumerate()
            .filter(|(_, def)| !def.synthetic && self.arm_is_live(def.arm))
            .map(|(index, _)| DefId(u32::try_from(index).unwrap_or(u32::MAX)))
    }

    /// What is defined for the closure written at `span`.
    #[must_use]
    pub fn closure(&self, span: Span) -> Option<ClosureIds> {
        self.closures.get(&span).copied()
    }

    /// The closure `def`, one of its types or its function, belongs to.
    #[must_use]
    pub fn closure_of(&self, def: DefId) -> Option<ClosureIds> {
        self.closure_ids.get(&def).copied()
    }

    /// The type a plain function has as a value that is no address
    /// (`list.sort_by(by_age)`): a structure over its function type, of one
    /// field, the function's address.
    #[must_use]
    pub fn plain_function(&self) -> Option<DefId> {
        self.plain_function
    }

    /// The binding `name` denotes in `file`, if any.
    #[must_use]
    pub fn lookup(&self, file: FileId, name: &str) -> Option<&Lookup> {
        self.files.get(&file)?.visible.get(name)
    }

    /// The namespace `name` aliases in `file` (`using A.B as name`), if any.
    #[must_use]
    pub fn alias(&self, file: FileId, name: &str) -> Option<NsId> {
        self.files.get(&file)?.aliases.get(name).map(|(ns, _)| *ns)
    }

    /// The declaration span of the alias `name` in `file`, if any.
    #[must_use]
    pub fn alias_span(&self, file: FileId, name: &str) -> Option<Span> {
        self.files
            .get(&file)?
            .aliases
            .get(name)
            .map(|(_, span)| *span)
    }

    /// The direct child namespaces of `ns`, by their last segment.
    pub fn child_namespaces(&self, ns: NsId) -> impl Iterator<Item = (&str, NsId)> {
        let parent = self.namespace_path(ns).to_owned();
        self.namespaces
            .iter()
            .enumerate()
            .filter_map(move |(index, data)| {
                let name = if parent.is_empty() {
                    data.path.as_str()
                } else {
                    data.path.strip_prefix(parent.as_str())?.strip_prefix('.')?
                };
                (!name.is_empty() && !name.contains('.')).then_some((name, ns_id(index)))
            })
    }

    /// The public top-level item a qualified name (`@builtin.Target.os`)
    /// denotes: the namespace path, then the item name.
    #[must_use]
    pub fn lookup_path(&self, path: &str) -> Option<DefId> {
        let (ns, name) = path.rsplit_once('.')?;
        let ns = self.namespaces.iter().find(|data| data.path == ns)?;
        let id = *ns.items.get(name)?;
        (self.def(id).vis == Visibility::Public).then_some(id)
    }

    /// What the path `path` from the root names: a namespace, a public item, or
    /// a public member of one.
    #[must_use]
    pub fn find(&self, path: &str) -> Option<Segment> {
        if let Some(ns) = self.ns_by_path.get(path) {
            return Some(Segment::Ns(*ns));
        }
        let (holder, name) = renames::split(path);
        let id = match self.find(holder)? {
            Segment::Ns(ns) => *self.namespaces.get(ns.0 as usize)?.items.get(name)?,
            Segment::Def(owner) => self.member(owner, name)?,
        };
        (self.def(id).vis == Visibility::Public).then_some(Segment::Def(id))
    }

    /// The namespaces a bare name in `file` is looked for in: those its live `using`s
    /// import, then its own and the ones around that.
    #[must_use]
    pub fn searched(&self, file: FileId) -> Vec<NsId> {
        let mut declared = self.declared.files.iter();
        let Some(declared) = declared.find(|declared| declared.file == file) else {
            return Vec::new();
        };
        let globals = match self.origin(declared.ns) {
            Origin::Project => self.declared.globals.as_slice(),
            _ => &[],
        };
        let own = declared.usings.iter();
        let own = own.filter(|(_, arm)| self.arm_is_live(*arm));
        let usings = own.map(|(using, _)| using).chain(globals);
        let mut found: Vec<NsId> = usings
            .filter(|using| using.alias.is_none())
            .filter_map(|using| self.ns_by_path.get(&using.path).copied())
            .collect();
        let mut around = Some(declared.ns);
        while let Some(ns) = around {
            found.push(ns);
            around = self
                .namespaces
                .get(ns.0 as usize)
                .and_then(|data| data.parent);
        }
        found
    }

    /// The namespace a path's first segment `name` names from namespace
    /// `from`: a child of `from`, else of its nearest ancestor that has one.
    /// The root is every namespace's ancestor, so a top-level namespace is
    /// reachable from anywhere unless a closer one shadows it.
    #[must_use]
    pub fn namespace_named(&self, from: NsId, name: &str) -> Option<NsId> {
        let mut current = Some(from);
        while let Some(ns) = current {
            if let Some(child) = self.child_namespace(ns, name) {
                return Some(child);
            }
            current = self.namespaces.get(ns.0 as usize)?.parent;
        }
        None
    }

    /// The direct child namespace `name` of `ns`.
    #[must_use]
    pub fn child_namespace(&self, ns: NsId, name: &str) -> Option<NsId> {
        let parent = self.namespace_path(ns);
        let path = if parent.is_empty() {
            name.to_owned()
        } else {
            format!("{parent}.{name}")
        };
        self.ns_by_path.get(&path).copied()
    }

    /// What `name` names inside namespace `ns`, seen from namespace `from`:
    /// an item first (a `private` one only within reach), else a child
    /// namespace.
    #[must_use]
    pub fn ns_member(&self, ns: NsId, name: &str, from: NsId) -> Option<Segment> {
        let item = self.namespaces.get(ns.0 as usize)?.items.get(name);
        if let Some(&id) = item {
            if self.def(id).vis == Visibility::Public || self.reaches(from, ns) {
                return Some(Segment::Def(id));
            }
        }
        self.child_namespace(ns, name).map(Segment::Ns)
    }

    /// Whether code in `from` reaches `to`'s private items: `to` is `from`
    /// or one of its ancestors. A mounted library is under the root, but it is
    /// no part of the project, so it reaches nothing private there.
    #[must_use]
    pub fn reaches(&self, from: NsId, to: NsId) -> bool {
        let mut current = Some(from);
        while let Some(ns) = current {
            if ns == to {
                return self.origin(from) == self.origin(to);
            }
            current = self
                .namespaces
                .get(ns.0 as usize)
                .and_then(|data| data.parent);
        }
        false
    }

    /// The root namespace: the program's, which `@root` names.
    #[must_use]
    pub fn root_namespace(&self) -> Option<NsId> {
        let index = self
            .namespaces
            .iter()
            .position(|data| data.path.is_empty())?;
        Some(NsId(u32::try_from(index).ok()?))
    }

    /// The dotted path of `ns` (`""` for the root).
    #[must_use]
    pub fn namespace_path(&self, ns: NsId) -> &str {
        self.namespaces
            .get(ns.0 as usize)
            .map_or("", |data| data.path.as_str())
    }

    /// Where `ns` comes from.
    #[must_use]
    pub fn origin(&self, ns: NsId) -> Origin {
        self.namespaces[ns.0 as usize].origin
    }

    /// The fully qualified source name: namespace path, owning types, then the
    /// local name (`A.B.Object.method`; root items stay bare).
    #[must_use]
    pub fn qualified_name(&self, id: DefId) -> String {
        let def = self.def(id);
        if let Some(closure) = self.closure_of(id) {
            // Many have the one name, so each has its number: `A.closure.3`.
            let path = self.namespace_path(def.ns);
            let dot = if path.is_empty() { "" } else { "." };
            return format!("{path}{dot}{CLOSURE}.{}", closure.index);
        }
        let prefix = match def.parent {
            Some(parent) => self.qualified_name(parent),
            None => self.namespace_path(def.ns).to_owned(),
        };
        if prefix.is_empty() {
            def.name.clone()
        } else {
            format!("{prefix}.{}", def.name)
        }
    }

    /// The index in [`Resolved::tests`] of the test `def` is, if it is one.
    #[must_use]
    pub fn test_index(&self, def: DefId) -> Option<usize> {
        // Only a test's name holds a `"`.
        if !self.def(def).name.starts_with("test \"") {
            return None;
        }
        self.tests.iter().position(|test| test.def == def)
    }

    /// A member of type `owner` by name (fields, methods, variants).
    #[must_use]
    pub fn member(&self, owner: DefId, name: &str) -> Option<DefId> {
        self.def(owner).body()?.members.get(name).copied()
    }

    /// What a link `[path]` in `def`'s doc comment names (`[List.add]`,
    /// `[Io.print]`, `[add]`): the head is a member of the type the doc is
    /// in (`def` itself, or its owner), else what the head names in `def`'s
    /// file (an alias, a visible name, a namespace by reach), and each
    /// later segment a member of the type or namespace before it. A
    /// namespace may be the answer; a hook or a generic argument never is.
    #[must_use]
    pub fn doc_link(&self, def: DefId, path: &str) -> Option<Segment> {
        let data = self.def(def);
        let mut segments = path.split('.');
        let head = segments.next()?;
        let owner = if data.is_type() {
            Some(def)
        } else {
            data.parent
        };
        let mut at = if let Some(member) = owner.and_then(|owner| self.member(owner, head)) {
            Segment::Def(member)
        } else if let Some(ns) = self.alias(data.file, head) {
            Segment::Ns(ns)
        } else if let Some(Lookup::One(id)) = self.lookup(data.file, head) {
            Segment::Def(*id)
        } else {
            Segment::Ns(self.namespace_named(data.ns, head)?)
        };
        for segment in segments {
            at = match at {
                Segment::Ns(ns) => self.ns_member(ns, segment, data.ns)?,
                Segment::Def(id) if self.def(id).is_type() => {
                    Segment::Def(self.member(id, segment)?)
                }
                Segment::Def(_) => return None,
            };
        }
        Some(at)
    }
}

/// Resolves a loaded project. Call it once: deciding its top-level
/// conditionals ([`Resolved::decide`]) updates the result in place.
pub fn resolve(project: &Project, diags: &mut Diags) -> Resolved {
    let mut resolved = collect(project, diags);
    resolved.settle(diags);
    resolved
}

/// [`resolve`] for a project whose conditionals are decided as in an earlier
/// one that declared the same ([`Resolved::decisions`]).
#[must_use]
pub fn resolve_as(project: &Project, decisions: &Decisions, diags: &mut Diags) -> Resolved {
    let mut resolved = collect(project, diags);
    resolved.take_decisions(decisions);
    resolved.settle(diags);
    resolved
}

/// Defines all that `project` declares.
fn collect(project: &Project, diags: &mut Diags) -> Resolved {
    let mut resolved = Resolved {
        namespaces: project
            .namespaces
            .iter()
            .map(|ns| Namespace {
                path: ns.path.clone(),
                origin: ns.origin,
                parent: None,
                items: HashMap::default(),
            })
            .collect(),
        ..Resolved::default()
    };
    let by_path: HashMap<String, NsId> = resolved
        .namespaces
        .iter()
        .enumerate()
        .map(|(index, ns)| (ns.path.clone(), ns_id(index)))
        .collect();
    for ns in &mut resolved.namespaces {
        ns.parent = nearest_ancestor(&ns.path, &by_path);
    }
    resolved.ns_by_path = by_path;
    resolved.declared.globals.clone_from(&project.usings);
    resolved.renames.clone_from(&project.renames);

    for unit in &project.files {
        let embedded = unit.embedded.iter().map(|file| (file.span, file.clone()));
        resolved.embedded.extend(embedded);
        let usings = unit.usings.iter().map(|using| (using.clone(), None));
        let mut collector = Collector {
            usings: usings.collect(),
            resolved: &mut resolved,
            diags,
            ns: ns_id(unit.ns),
            file: unit.file,
            arm: None,
        };
        collector.top_level(&unit.program.items, Visibility::Public);
        let mut usings = collector.usings;
        usings.sort_by_key(|(using, _)| using.span.lo);
        resolved.declared.files.push(DeclaredFile {
            file: unit.file,
            ns: ns_id(unit.ns),
            usings,
            using_site: UsingSite::of(&unit.program.items),
        });
    }
    if let Some(unit) = project.files.first() {
        let mut collector = Collector {
            usings: Vec::new(),
            resolved: &mut resolved,
            diags,
            ns: ns_id(unit.ns),
            file: unit.file,
            arm: None,
        };
        let kind = DefKind::Object {
            scoped: false,
            exclusive: false,
            body: TypeBody::default(),
        };
        let mut def = collector.new_def("function", kind, Span::dummy(), Visibility::Private);
        def.name_span = Span::dummy();
        def.synthetic = true;
        let id = collector.push(def);
        resolved.plain_function = Some(id);
    }
    resolved
}

impl Resolved {
    /// Fills the names every file sees, the hooks and the tests from the live
    /// declarations, and reports the clashes among them.
    fn bind(&mut self, diags: &mut Diags) {
        let declared = std::mem::take(&mut self.declared);
        let live = |id: &DefId| self.arm_is_live(self.def(*id).arm);
        let items: Vec<DefId> = declared.items.iter().copied().filter(live).collect();
        let hooks = declared.hooks.iter().copied().filter(live).collect();
        let condition_types = declared.condition_types.iter().copied();
        let condition_types = condition_types.filter(live).collect();
        let live = |test: &&Test| self.arm_is_live(self.def(test.def).arm);
        let tests = declared.tests.iter().filter(live).cloned().collect();
        self.hooks = hooks;
        self.condition_types = condition_types;
        self.tests = tests;
        for namespace in &mut self.namespaces {
            namespace.items.clear();
        }
        for id in items {
            let def = &self.defs[id.0 as usize];
            let items = &mut self.namespaces[def.ns.0 as usize].items;
            if let Some(previous) = items.get(def.name.as_str()) {
                let previous = self.defs[previous.0 as usize].span;
                duplicate(diags, &def.name, def.span, previous);
            } else {
                items.insert(def.name.as_str().into(), id);
            }
        }
        check_exports(self, diags);
        check_tests(self, diags);

        let by_path = std::mem::take(&mut self.ns_by_path);
        self.namespace_sites.clear();
        self.files.clear();
        let mut shared = HashMap::default();
        for file in &declared.files {
            let ns = file.ns;
            let usings: Vec<&Using> = file
                .usings
                .iter()
                .filter(|(_, arm)| self.arm_is_live(*arm))
                .map(|(using, _)| using)
                .collect();
            let globals: &[Using] = if self.origin(ns) == Origin::Project {
                &declared.globals
            } else {
                &[]
            };
            let mut visible = compute_visible(self, ns, &usings, globals, &by_path, &mut shared);
            let mut aliases = collect_aliases(self, ns, &usings, &by_path, diags);
            let sites = using_namespace_sites(&usings, &by_path, &aliases);
            self.namespace_sites.extend(sites);
            global_aliases(self, ns, globals, &by_path, &mut aliases);
            for name in aliases.keys() {
                if visible.contains_key(name.as_str()) {
                    Arc::make_mut(&mut visible).remove(name.as_str());
                }
            }
            self.files.insert(
                file.file,
                FileScope {
                    file: file.file,
                    ns,
                    visible,
                    aliases,
                    using_site: file.using_site,
                },
            );
        }
        self.ns_by_path = by_path;
        self.declared = declared;
    }
}

/// `E020`: two tests of one namespace share a name.
fn check_tests(resolved: &Resolved, diags: &mut Diags) {
    let mut seen: HashMap<(NsId, &str), Span> = HashMap::default();
    for test in &resolved.tests {
        let def = resolved.def(test.def);
        if let Some(previous) = seen.get(&(def.ns, test.name.as_str())) {
            diags.emit(
                Diagnostic::error(codes::E020, format!("duplicate test \"{}\"", test.name))
                    .label(def.name_span, true, "redefined here")
                    .label(*previous, false, "first defined here")
                    .help("give each test of a namespace its own name"),
            );
        } else {
            seen.insert((def.ns, test.name.as_str()), def.name_span);
        }
    }
}

/// `E055`: an `export` or `assembly` function is a top-level, non-generic
/// function whose C symbol no other `export` or `extern` takes (an
/// `assembly` function defines its symbol, like an `export`).
fn check_exports(resolved: &Resolved, diags: &mut Diags) {
    // C symbol -> (whether an export takes it, the first declaration).
    let mut symbols: HashMap<&str, (bool, Span)> = HashMap::default();
    for id in resolved.ids() {
        let def = resolved.def(id);
        let (DefKind::Func(decl) | DefKind::Hook(decl)) = &def.kind else {
            continue;
        };
        if !decl.is_export && !decl.is_extern {
            continue;
        }
        let symbol = decl.link_name.as_deref().unwrap_or(&def.name);
        let name_span = def.name_span;
        let defines = decl.is_export || decl.assembly.is_some();
        if defines {
            let kind = if decl.is_export {
                "an `export`"
            } else {
                "an `assembly` function"
            };
            let wrong = if def.parent.is_some() || matches!(def.kind, DefKind::Hook(_)) {
                Some((
                    format!("{kind} must be a top-level function"),
                    "not a top-level function",
                ))
            } else if !def.generic_params.is_empty() {
                Some((
                    format!("{kind} cannot be generic"),
                    "C has one symbol per function",
                ))
            } else {
                None
            };
            if let Some((message, label)) = wrong {
                let help = if decl.is_export {
                    "export a top-level function that calls this one, under another name"
                } else {
                    "declare it at the top level, once per type it would take"
                };
                diags.emit(
                    Diagnostic::error(codes::E055, message)
                        .label(name_span, true, label)
                        .help(help),
                );
                continue;
            }
        }
        match symbols.get(symbol) {
            Some((first_export, first)) if defines || *first_export => {
                diags.emit(
                    Diagnostic::error(
                        codes::E055,
                        format!("two functions take the C symbol `{symbol}`"),
                    )
                    .label(name_span, true, "declared here")
                    .label(*first, false, "first declared here")
                    .help(
                        "an `export` or `assembly` function defines its symbol: no other \
                         `export` or `extern` may name it",
                    ),
                );
            }
            Some(_) => {}
            None => {
                symbols.insert(symbol, (defines, name_span));
            }
        }
    }
}

fn ns_id(index: usize) -> NsId {
    NsId(u32::try_from(index).unwrap_or(u32::MAX))
}

fn duplicate(diags: &mut Diags, name: &str, span: Span, previous: Span) {
    diags.emit(
        Diagnostic::error(codes::E020, format!("duplicate definition of `{name}`"))
            .label(span, true, "redefined here")
            .label(previous, false, "first defined here"),
    );
}

/// The leading `len(name)` bytes of a declaration span (declarations start at
/// their name).
fn leading_name_span(span: Span, name: &str) -> Span {
    let len = u32::try_from(name.len()).unwrap_or(u32::MAX);
    Span::new(span.lo.0, span.lo.0.saturating_add(len), span.file)
}

struct Collector<'a> {
    resolved: &'a mut Resolved,
    diags: &'a mut Diags,
    ns: NsId,
    file: FileId,
    /// The conditional arm being collected.
    arm: Option<ArmId>,
    /// The file's `using`s so far.
    usings: Vec<(Using, Option<ArmId>)>,
}

impl Collector<'_> {
    fn push(&mut self, def: Def) -> DefId {
        let id = DefId(u32::try_from(self.resolved.defs.len()).unwrap_or(u32::MAX));
        if matches!(def.kind, DefKind::Hook(_)) {
            self.resolved.declared.hooks.push(id);
        }
        self.resolved.defs.push(def);
        id
    }

    fn new_def(&self, name: &str, kind: DefKind, span: Span, vis: Visibility) -> Def {
        Def {
            name: name.to_owned(),
            kind,
            parent: None,
            ns: self.ns,
            file: self.file,
            span,
            name_span: leading_name_span(span, name),
            vis,
            generic_params: Vec::new(),
            generic_spans: Vec::new(),
            generic_types: Vec::new(),
            doc: None,
            arm: self.arm,
            condition: None,
            synthetic: false,
        }
    }

    /// Collects a file's top level; `private { }` marks its items private
    /// (top-level hooks stay public: `private` never gates hooks).
    fn top_level(&mut self, items: &[Item], vis: Visibility) {
        for item in items {
            if let ItemKind::Private { items } = &item.kind {
                self.top_level(items, Visibility::Private);
                continue;
            }
            if let ItemKind::Test {
                name_span,
                body,
                closures,
            } = &item.kind
            {
                self.test(item, *name_span, body, closures);
                continue;
            }
            if let ItemKind::Conditional(conditional) = &item.kind {
                self.conditional(item.span, conditional, vis);
                continue;
            }
            let is_hook = item.name.starts_with('@');
            let vis = if is_hook { Visibility::Public } else { vis };
            let Some(id) = self.item(item, vis, None) else {
                continue;
            };
            let declared = &mut self.resolved.declared;
            if !is_hook {
                declared.items.push(id);
            } else if matches!(item.kind, ItemKind::Alias { .. }) {
                declared.condition_types.push(id);
            }
        }
    }

    /// Collects the items of every arm, each marked with its arm.
    fn conditional(&mut self, span: Span, conditional: &Conditional, vis: Visibility) {
        let parent = self.arm;
        let index = self.resolved.conditions.len();
        self.resolved.conditions.push(Condition {
            file: self.file,
            span,
            parent,
            selector: conditions::selector(conditional, span),
            tests: conditional.test_spans(),
            arms: Vec::new(),
            decided: false,
        });
        let arms = conditional.arms.iter().map(|arm| &arm.items);
        for items in arms.chain(&conditional.els) {
            let arm = ArmId(self.resolved.arms.len());
            self.resolved.arms.push(Arm {
                condition: ConditionId(index),
                span: items
                    .first()
                    .zip(items.last())
                    .map(|(first, last)| Span::new(first.span.lo.0, last.span.hi.0, self.file)),
                live: false,
            });
            self.resolved.conditions[index].arms.push(arm);
            self.arm = Some(arm);
            let usings =
                lilac_module::usings_of(items, &self.resolved.namespaces[self.ns.0 as usize].path);
            self.usings
                .extend(usings.into_iter().map(|using| (using, Some(arm))));
            self.top_level(items, vis);
        }
        self.arm = parent;
    }

    /// Collects a test: a function definition no namespace names.
    fn test(
        &mut self,
        item: &Item,
        name_span: Span,
        body: &lilac_ast::Block,
        closures: &[Closure],
    ) {
        let decl = FuncDecl {
            generic_params: Vec::new(),
            generic_spans: Vec::new(),
            generic_types: Vec::new(),
            params: Vec::new(),
            returns: Vec::new(),
            failures: None,
            never: false,
            body: Some(lilac_ast::FuncBody::Block(body.clone())),
            is_extern: false,
            is_export: false,
            link_name: None,
            variadic: false,
            assembly: None,
            implicit: 0,
            closures: closures.to_vec(),
        };
        let name = format!("test \"{}\"", item.name);
        let mut def = self.new_def(
            &name,
            DefKind::Func(Arc::new(decl)),
            item.span,
            Visibility::Private,
        );
        def.name_span = name_span;
        def.doc.clone_from(&item.doc);
        let id = self.push(def);
        self.closures(id);
        self.resolved.declared.tests.push(Test {
            def: id,
            name: item.name.clone(),
            run: true,
        });
    }

    /// Collects one item (and its members); `None` for non-definitions.
    #[allow(clippy::too_many_lines)]
    fn item(&mut self, item: &Item, vis: Visibility, parent: Option<DefId>) -> Option<DefId> {
        let kind = match &item.kind {
            ItemKind::Func(decl)
                if item.name.starts_with('@')
                    && !(parent.is_some()
                        && is_body_function(&item.name, !decl.generic_params.is_empty())) =>
            {
                DefKind::Hook(decl.clone())
            }
            ItemKind::Func(decl) => DefKind::Func(decl.clone()),
            ItemKind::Object {
                scoped, exclusive, ..
            } => DefKind::Object {
                scoped: *scoped,
                exclusive: *exclusive,
                body: TypeBody::default(),
            },
            ItemKind::Enum {
                tag_type, tagless, ..
            } => DefKind::Enum {
                tagless: *tagless,
                tag_type: tag_type.clone(),
                body: TypeBody::default(),
            },
            ItemKind::Alias { ty, .. } => DefKind::Alias(ty.clone()),
            ItemKind::Field { ty } => DefKind::Field(ty.clone()),
            ItemKind::Const { ty, value } => DefKind::Const {
                ty: ty.clone(),
                value: value.clone(),
            },
            ItemKind::Global {
                ty,
                value,
                thread_local,
            } => DefKind::Global {
                ty: ty.clone(),
                value: value.clone(),
                thread_local: *thread_local,
            },
            ItemKind::Using { .. }
            | ItemKind::Private { .. }
            | ItemKind::Conditional(_)
            | ItemKind::Test { .. }
            | ItemKind::Error { .. } => return None,
        };
        let mut def = self.new_def(&item.name, kind, item.span, vis);
        def.parent = parent;
        def.doc.clone_from(&item.doc);
        if let ItemKind::Func(decl) = &item.kind {
            def.generic_params.clone_from(&decl.generic_params);
            def.generic_spans.clone_from(&decl.generic_spans);
            def.generic_types.clone_from(&decl.generic_types);
        }
        if let ItemKind::Object {
            generic_params,
            generic_spans,
            generic_types,
            ..
        }
        | ItemKind::Enum {
            generic_params,
            generic_spans,
            generic_types,
            ..
        }
        | ItemKind::Alias {
            generic_params,
            generic_spans,
            generic_types,
            ..
        } = &item.kind
        {
            def.generic_params.clone_from(generic_params);
            def.generic_spans.clone_from(generic_spans);
            def.generic_types.clone_from(generic_types);
        }
        let id = self.push(def);
        self.closures(id);
        match &item.kind {
            ItemKind::Object { members, .. } => self.members(id, members, Visibility::Public),
            ItemKind::Enum {
                variants, members, ..
            } => {
                for variant in variants {
                    let mut def = self.new_def(
                        &variant.name,
                        DefKind::Variant {
                            payload: variant.payload.clone(),
                            tag: variant.tag.clone(),
                        },
                        variant.span,
                        Visibility::Public,
                    );
                    def.name_span = variant.name_span;
                    def.doc.clone_from(&variant.doc);
                    def.parent = Some(id);
                    let variant_id = self.push(def);
                    self.add_member(id, &variant.name, variant_id, variant.span);
                    self.body_mut(id).slots.push(variant_id);
                }
                self.members(id, members, Visibility::Public);
            }
            _ => {}
        }
        Some(id)
    }

    /// Defines the types and the functions of the closures written in the
    /// function `def`.
    fn closures(&mut self, def: DefId) {
        let owner = &self.resolved.defs[def.0 as usize];
        let Some(decl) = owner.func().filter(|decl| !decl.closures.is_empty()) else {
            return;
        };
        let decl = decl.clone();
        let mut generic_params = Vec::new();
        let mut generic_types = Vec::new();
        for owner in owner.parent.into_iter().chain([def]) {
            let owner = &self.resolved.defs[owner.0 as usize];
            generic_params.extend(owner.generic_params.iter().cloned());
            generic_types.extend(owner.generic_types.iter().cloned());
            generic_types.resize(generic_params.len(), None);
        }
        for closure in &decl.closures {
            let mut define = |kind: DefKind| {
                let mut def = self.new_def(CLOSURE, kind, closure.span, Visibility::Private);
                def.name_span = closure.keyword;
                def.generic_params.clone_from(&generic_params);
                def.generic_types.clone_from(&generic_types);
                def.synthetic = true;
                self.push(def)
            };
            let mut structure = |scoped: bool| {
                define(DefKind::Object {
                    scoped,
                    exclusive: false,
                    body: TypeBody::default(),
                })
            };
            let (owning, scoped) = (structure(false), structure(true));
            let call = define(DefKind::Func(closure.decl.clone()));
            let ids = ClosureIds {
                index: self.resolved.closures.len(),
                owning,
                scoped,
                call,
            };
            self.resolved.closures.insert(closure.span, ids);
            for id in [owning, scoped, call] {
                self.resolved.closure_ids.insert(id, ids);
            }
        }
    }

    /// Collects a type's members, flattening `private { }` blocks.
    fn members(&mut self, owner: DefId, items: &[Item], vis: Visibility) {
        for item in items {
            if let ItemKind::Private { items } = &item.kind {
                self.members(owner, items, Visibility::Private);
                continue;
            }
            if let ItemKind::Conditional(conditional) = &item.kind {
                self.conditional_hooks(owner, conditional);
                continue;
            }
            if matches!(
                item.kind,
                ItemKind::Object { .. } | ItemKind::Enum { .. } | ItemKind::Alias { .. }
            ) {
                self.nested_type(owner, item);
                continue;
            }
            let Some(id) = self.item(item, vis, Some(owner)) else {
                continue;
            };
            match self.resolved.def(id).kind {
                DefKind::Hook(_) => self.body_mut(owner).hooks.push(id),
                DefKind::Field(_) => {
                    self.body_mut(owner).slots.push(id);
                    self.add_member(owner, &item.name, id, item.span);
                }
                _ => self.add_member(owner, &item.name, id, item.span),
            }
        }
    }

    /// Collects the hooks of an `if` in the body of `owner`, the only things
    /// that go there.
    fn conditional_hooks(&mut self, owner: DefId, conditional: &Conditional) {
        for arm in &conditional.arms {
            let ArmTest::If(condition) = &arm.test else {
                continue;
            };
            let condition = Arc::new(condition.clone());

            for item in &arm.items {
                if matches!(item.kind, ItemKind::Error { .. }) {
                    continue;
                }
                let is_hook = matches!(&item.kind, ItemKind::Func(decl)
                    if item.name.starts_with('@')
                        && !is_body_function(&item.name, !decl.generic_params.is_empty()));
                if !is_hook || HAS_CONDITION.contains(&item.name.as_str()) {
                    self.not_a_hook(item);
                    continue;
                }
                if let Some(id) = self.item(item, Visibility::Public, Some(owner)) {
                    self.resolved.defs[id.0 as usize].condition = Some(condition.clone());
                    self.body_mut(owner).hooks.push(id);
                }
            }
        }
    }

    /// `E022` for what is no hook, or needs no `if`, in one in a type.
    fn not_a_hook(&mut self, item: &Item) {
        let span = if item.name.is_empty() {
            item.span
        } else {
            leading_name_span(item.span, &item.name)
        };
        let mut diagnostic = Diagnostic::error(
            codes::E022,
            "only a hook may be declared in an `if` in a type",
        );
        diagnostic = if HAS_CONDITION.contains(&item.name.as_str()) {
            let text = format!("`{}` is a condition itself", item.name);
            diagnostic
                .label(span, true, text)
                .help("write the test in its body, with `and`")
        } else {
            diagnostic
                .label(span, true, "declare this outside the `if`")
                .note("a type has the same fields and functions whatever its arguments are")
        };
        self.diags.emit(diagnostic);
    }

    /// `E036`: types are declared only at the top level of a file.
    fn nested_type(&mut self, owner: DefId, item: &Item) {
        let kind = match item.kind {
            ItemKind::Object { .. } => "a structure",
            ItemKind::Enum { .. } => "an either",
            _ => "an alias",
        };
        let owner = self.resolved.def(owner);
        let (owner_name, owner_span) = (owner.name.clone(), owner.name_span);
        self.diags.emit(
            Diagnostic::error(
                codes::E036,
                format!("`{}` is {kind} declared inside `{owner_name}`", item.name),
            )
            .label(
                leading_name_span(item.span, &item.name),
                true,
                "types are declared only at the top level",
            )
            .label(owner_span, false, format!("inside `{owner_name}`"))
            .help(format!(
                "move `{}` to the top level of the file, or into a folder namespace",
                item.name
            )),
        );
    }

    /// The body of the type `owner`, whose members are being collected.
    fn body_mut(&mut self, owner: DefId) -> &mut TypeBody {
        let def = &mut self.resolved.defs[owner.0 as usize];
        match &mut def.kind {
            DefKind::Object { body, .. } | DefKind::Enum { body, .. } => body,
            _ => lilac_error::bug!(def.span, "`{}` has no members", def.name),
        }
    }

    fn add_member(&mut self, owner: DefId, name: &str, id: DefId, span: Span) {
        if let Some(previous) = self.resolved.member(owner, name) {
            let previous = self.resolved.def(previous).span;
            duplicate(self.diags, name, span, previous);
            return;
        }
        self.body_mut(owner).members.insert(name.to_owned(), id);
    }
}

/// The dotted path of the enclosing folder (`""` for a top-level namespace),
/// or `None` for the root itself.
fn parent_path(path: &str) -> Option<&str> {
    if path.is_empty() {
        return None;
    }
    Some(path.rfind('.').map_or("", |index| &path[..index]))
}

/// The nearest ancestor folder present in the unit; `None` only for the root.
fn nearest_ancestor(path: &str, by_path: &HashMap<String, NsId>) -> Option<NsId> {
    let mut candidate = parent_path(path);
    while let Some(candidate_path) = candidate {
        if let Some(&ns) = by_path.get(candidate_path) {
            return Some(ns);
        }
        candidate = parent_path(candidate_path);
    }
    None
}

/// Builds a file's visible names: its ancestors' and its own namespace's items
/// (any visibility; descendant reach), then each unaliased `using`d
/// namespace's public items. Local names shadow imports; two imports of one
/// name are ambiguous. `globals` are the project's global `using`s, after
/// the file's own.
fn compute_visible(
    resolved: &Resolved,
    ns: NsId,
    usings: &[&Using],
    globals: &[Using],
    by_path: &HashMap<String, NsId>,
    shared: &mut HashMap<(NsId, Vec<NsId>), Arc<Visible>>,
) -> Arc<Visible> {
    let mut targets = Vec::new();
    for using in usings.iter().copied().chain(globals) {
        let target = by_path.get(using.path.as_str());
        let Some(&target) = target.filter(|_| using.alias.is_none()) else {
            continue;
        };
        if !targets.iter().any(|(known, _)| *known == target) {
            targets.push((target, using.span));
        }
    }

    let mut key: Vec<NsId> = targets.iter().map(|(target, _)| *target).collect();
    key.sort_unstable_by_key(|target| target.0);
    let key = (ns, key);
    if let Some(known) = shared.get(&key) {
        return Arc::clone(known);
    }

    let chain = ancestry(resolved, ns);
    let items = |ns: NsId| &resolved.namespaces[ns.0 as usize].items;
    let imports = targets.iter().map(|(target, _)| *target);
    let most = chain.iter().copied().chain(imports);
    let most = most.map(|ns| items(ns).len()).sum();
    let mut visible = HashMap::with_capacity_and_hasher(most, BuildHasherDefault::default());
    for ns in chain.iter().rev() {
        let names = items(*ns).iter();
        visible.extend(names.map(|(name, id)| (Arc::clone(name), Lookup::One(*id))));
    }

    let mut clashing = HashSet::default();
    for (target, _) in &targets {
        for (name, id) in items(*target) {
            if resolved.def(*id).vis != Visibility::Public {
                continue;
            }
            match visible.entry(Arc::clone(name)) {
                Entry::Vacant(entry) => {
                    entry.insert(Lookup::One(*id));
                }
                Entry::Occupied(entry) => {
                    let known = match entry.get() {
                        Lookup::One(known) => resolved.def(*known).ns,
                        Lookup::Ambiguous(_) => continue,
                    };
                    if !chain.contains(&known) {
                        clashing.insert(Arc::clone(name));
                    }
                }
            }
        }
    }

    // Such a name says where this file's `using`s are, in the order that they are written in.
    let is_shared = clashing.is_empty();
    for name in clashing {
        let sites = targets.iter().filter_map(|(target, site)| {
            let id = *items(*target).get(&name)?;
            (resolved.def(id).vis == Visibility::Public).then_some(*site)
        });
        let sites = sites.collect();
        visible.insert(name, Lookup::Ambiguous(sites));
    }
    let visible = Arc::new(visible);
    if is_shared {
        shared.insert(key, Arc::clone(&visible));
    }
    visible
}

/// `ns` and its ancestors, nearest first. A mounted library is under the root,
/// but the project's names are not its own: a program may call a type `List`.
fn ancestry(resolved: &Resolved, ns: NsId) -> Vec<NsId> {
    let mut chain = vec![ns];
    let mut current = resolved.namespaces[ns.0 as usize].parent;
    while let Some(ancestor) = current {
        if chain.contains(&ancestor) || resolved.origin(ancestor) != resolved.origin(ns) {
            break;
        }
        chain.push(ancestor);
        current = resolved.namespaces[ancestor.0 as usize].parent;
    }
    chain
}

/// The namespace names a file's `usings` write (see
/// [`Resolved::namespace_sites`]). A written segment is the tail of the
/// joined path, so segment `i` of `n` ends the path's first
/// `path_len - n + i + 1` segments.
fn using_namespace_sites(
    usings: &[&Using],
    by_path: &HashMap<String, NsId>,
    aliases: &HashMap<String, (NsId, Span)>,
) -> Vec<Span> {
    let mut sites = Vec::new();
    for using in usings {
        let parts: Vec<&str> = using.path.split('.').collect();
        let Some(skipped) = parts.len().checked_sub(using.segments.len()) else {
            continue;
        };
        for (index, span) in using.segments.iter().enumerate() {
            let prefix = parts[..=skipped + index].join(".");
            if by_path.contains_key(&prefix) {
                sites.push(*span);
            }
        }
    }
    sites.extend(aliases.values().map(|(_, span)| *span));
    sites
}

/// A file's `using … as Name` aliases. An alias named like an item of the
/// file's own namespace (any of its files, `private` included), or like an
/// earlier alias in the file, is `E054`; the first binding is kept.
fn collect_aliases(
    resolved: &Resolved,
    ns: NsId,
    usings: &[&Using],
    by_path: &HashMap<String, NsId>,
    diags: &mut Diags,
) -> HashMap<String, (NsId, Span)> {
    let mut aliases: HashMap<String, (NsId, Span)> = HashMap::default();
    for using in usings {
        let Some((name, span)) = &using.alias else {
            continue;
        };
        if let Some(&item) = resolved.namespaces[ns.0 as usize].items.get(name.as_str()) {
            diags.emit(
                Diagnostic::error(
                    codes::E054,
                    format!("alias `{name}` collides with a declaration of the same name"),
                )
                .label(*span, true, "alias declared here")
                .label(
                    resolved.def(item).name_span,
                    false,
                    format!("`{name}` declared here"),
                )
                .help(
                    "an alias may shadow a namespace, but not a declaration in \
                     its own namespace; rename one of them",
                ),
            );
            continue;
        }
        if let Some((_, previous)) = aliases.get(name) {
            diags.emit(
                Diagnostic::error(codes::E054, format!("alias `{name}` is declared twice"))
                    .label(*span, true, "aliased again here")
                    .label(*previous, false, "first aliased here"),
            );
            continue;
        }
        // A missing target is already `E025` from the loader.
        let Some(&target) = by_path.get(&using.path) else {
            continue;
        };
        aliases.insert(name.clone(), (target, *span));
    }
    aliases
}

/// Adds the global `using … as` aliases to a file's `aliases`. One yields,
/// with no error, to the file's own alias of its name and to an item of
/// the file's namespace or an ancestor's: a manifest cannot know every
/// file's names. Two global aliases of one name are the manifest's `E076`.
fn global_aliases(
    resolved: &Resolved,
    ns: NsId,
    globals: &[Using],
    by_path: &HashMap<String, NsId>,
    aliases: &mut HashMap<String, (NsId, Span)>,
) {
    let chain = ancestry(resolved, ns);
    for using in globals {
        let Some((name, span)) = &using.alias else {
            continue;
        };
        let declared = chain.iter().any(|ns| {
            resolved.namespaces[ns.0 as usize]
                .items
                .contains_key(name.as_str())
        });
        if declared || aliases.contains_key(name) {
            continue;
        }
        // A missing target is already `E025` from the loader.
        if let Some(&target) = by_path.get(&using.path) {
            aliases.insert(name.clone(), (target, *span));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lilac_module::{FileUnit, Namespace as LoadedNs};
    use lilac_span::SourceMap;
    use std::path::{Path, PathBuf};

    struct Spec {
        ns: usize,
        src: &'static str,
        usings: &'static [&'static str],
    }

    /// A `using` as a spec writes it: `A.B`, or `A.B as Name`.
    fn using(text: &str) -> Using {
        Using {
            path: text.split(" as ").next().unwrap_or(text).to_owned(),
            span: Span::dummy(),
            alias: text
                .split_once(" as ")
                .map(|(_, alias)| (alias.to_owned(), Span::dummy())),
            segments: Vec::new(),
        }
    }

    fn resolve_files(paths: &[&str], specs: &[Spec]) -> (Resolved, Vec<FileId>, Diags) {
        resolve_with_globals(paths, specs, &[])
    }

    /// Like [`resolve_files`], with the project's global `using`s; a file
    /// of a namespace whose head is `Lib` is a library's.
    fn resolve_with_globals(
        paths: &[&str],
        specs: &[Spec],
        globals: &[&str],
    ) -> (Resolved, Vec<FileId>, Diags) {
        let mut sm = SourceMap::new();
        let mut diags = Diags::new();
        let mut namespaces: Vec<LoadedNs> = paths
            .iter()
            .map(|path| LoadedNs {
                path: (*path).to_owned(),
                dir: PathBuf::from(path),
                files: Vec::new(),
                origin: if path.starts_with("Lib") {
                    Origin::Library
                } else {
                    Origin::Project
                },
            })
            .collect();
        let mut files = Vec::new();
        for (index, spec) in specs.iter().enumerate() {
            let name = format!("f{index}.lilac");
            namespaces[spec.ns].files.push(index);
            let mut unit = FileUnit::parse(
                &name,
                &name,
                Path::new(&name),
                spec.ns,
                paths[spec.ns],
                spec.src,
                &mut sm,
            );
            unit.usings = spec.usings.iter().map(|u| using(u)).collect();
            files.push(unit);
        }
        let ids = files.iter().map(|f| f.file).collect();
        let mut project = Project {
            root: PathBuf::from("."),
            namespaces,
            files,
            usings: globals.iter().map(|u| using(u)).collect(),
            renames: renames::Renames::default(),
        };
        project.report_syntax(&mut diags, false);
        let resolved = resolve(&project, &mut diags);
        (resolved, ids, diags)
    }

    fn resolve_one(src: &'static str) -> (Resolved, FileId, Diags) {
        let (resolved, files, diags) = resolve_files(
            &[""],
            &[Spec {
                ns: 0,
                src,
                usings: &[],
            }],
        );
        (resolved, files[0], diags)
    }

    fn e020(diags: &Diags) -> usize {
        diags
            .diagnostics()
            .iter()
            .filter(|d| d.code == "E020")
            .count()
    }

    fn one(resolved: &Resolved, file: FileId, name: &str) -> DefId {
        match resolved.lookup(file, name) {
            Some(Lookup::One(id)) => *id,
            other => panic!("`{name}`: {other:?}"),
        }
    }

    #[test]
    fn top_level_items_are_visible() {
        let (resolved, file, diags) = resolve_one("main: function () nothing {}\n");
        assert!(!diags.has_errors(), "{diags:?}");
        let main = one(&resolved, file, "main");
        assert_eq!(resolved.def(main).name, "main");
        assert_eq!(resolved.qualified_name(main), "main");
    }

    #[test]
    fn duplicate_names_are_e020() {
        let (_, _, diags) =
            resolve_one("get: function () nothing {}\nget: function () nothing {}\n");
        assert_eq!(e020(&diags), 1);
    }

    #[test]
    fn tests_are_listed_but_not_named() {
        let (resolved, file, diags) = resolve_one(
            "test \"adds\" {
}

test \"subtracts\" {
}

test: function () nothing {}
",
        );
        assert!(!diags.has_errors(), "{diags:?}");
        let names: Vec<&str> = resolved.tests.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["adds", "subtracts"]);
        let first = resolved.tests[0].def;
        assert_eq!(resolved.def(first).name, "test \"adds\"");
        assert_eq!(resolved.test_index(first), Some(0));
        assert!(resolved.lookup(file, "test \"adds\"").is_none());
        // A function named `test` is an ordinary item.
        let function = one(&resolved, file, "test");
        assert_eq!(resolved.test_index(function), None);
    }

    #[test]
    fn duplicate_tests_are_e020_per_namespace() {
        let (_, _, diags) = resolve_one(
            "test \"a\" {
}

test \"a\" {
}
",
        );
        assert_eq!(e020(&diags), 1);
        let (resolved, _, diags) = resolve_files(
            &["", "Other"],
            &[
                Spec {
                    ns: 0,
                    src: "test \"a\" {
}
",
                    usings: &[],
                },
                Spec {
                    ns: 1,
                    src: "test \"a\" {
}
",
                    usings: &[],
                },
            ],
        );
        assert!(!diags.has_errors(), "{diags:?}");
        assert_eq!(resolved.tests.len(), 2);
    }

    #[test]
    fn hooks_are_unit_global_and_unscoped() {
        let (resolved, file, diags) = resolve_one(
            "@add: function (a: @bit8, b: @bit8) r: @bit8 => a\n@add: function (a: @bit32, b: @bit32) r: @bit32 => a\nNum: structure {\n    d: @bit8\n    @negate: function (v: Num) r: Num => v\n}\n",
        );
        assert!(!diags.has_errors(), "{diags:?}");
        assert_eq!(resolved.hooks.len(), 3);
        assert!(resolved.lookup(file, "@add").is_none());
        let num = one(&resolved, file, "Num");
        assert_eq!(resolved.def(num).hooks().len(), 1);
        let negate = resolved.def(num).hooks()[0];
        assert_eq!(resolved.def(negate).parent, Some(num));
        assert_eq!(resolved.qualified_name(negate), "Num.@negate");
    }

    #[test]
    fn members_fields_and_private() {
        let (resolved, file, diags) = resolve_one(
            "Object: structure {\n    a: @bit8\n    private {\n        b: @bit8\n        hidden: function () nothing {}\n    }\n    get: function (self) nothing {}\n}\n",
        );
        assert!(!diags.has_errors(), "{diags:?}");
        let object = one(&resolved, file, "Object");
        let def = resolved.def(object);
        let fields: Vec<_> = def
            .slots()
            .iter()
            .map(|id| resolved.def(*id).name.as_str())
            .collect();
        assert_eq!(fields, ["a", "b"]);
        let b = resolved.member(object, "b").expect("b");
        assert_eq!(resolved.def(b).vis, Visibility::Private);
        let hidden = resolved.member(object, "hidden").expect("hidden");
        assert_eq!(resolved.def(hidden).vis, Visibility::Private);
        assert!(resolved.member(object, "get").is_some());
    }

    #[test]
    fn enum_variants_and_members() {
        let (resolved, file, diags) = resolve_one(
            "Opt[T]: either {\n    Some: T\n    None\n    get: function (self) v: T {}\n}\n",
        );
        assert!(!diags.has_errors(), "{diags:?}");
        let opt = one(&resolved, file, "Opt");
        assert_eq!(resolved.def(opt).generic_params, ["T"]);
        let variants: Vec<_> = resolved
            .def(opt)
            .slots()
            .iter()
            .map(|id| resolved.def(*id).name.as_str())
            .collect();
        assert_eq!(variants, ["Some", "None"]);
        assert!(resolved.member(opt, "get").is_some());
    }

    #[test]
    fn variant_and_method_clash_is_e020() {
        let (_, _, diags) = resolve_one("E: either {\n    A\n    A: function () nothing {}\n}\n");
        assert_eq!(e020(&diags), 1, "{diags:?}");
    }

    #[test]
    fn namespaces_reach_and_privacy() {
        let (resolved, files, diags) = resolve_files(
            &["", "a", "a.b"],
            &[
                Spec {
                    ns: 0,
                    src: "root_fn: function () nothing {}\nprivate {\n    secret: function () nothing {}\n}\n",
                    usings: &["a"],
                },
                Spec {
                    ns: 1,
                    src: "a_fn: function () nothing {}\nprivate {\n    a_secret: function () nothing {}\n}\n",
                    usings: &[],
                },
                Spec {
                    ns: 2,
                    src: "b_fn: function () nothing {}\n",
                    usings: &[],
                },
            ],
        );
        assert!(!diags.has_errors(), "{diags:?}");
        // The root imports `a`'s public items only.
        assert!(resolved.lookup(files[0], "a_fn").is_some());
        assert!(resolved.lookup(files[0], "a_secret").is_none());
        // A descendant sees its ancestors' items, private ones included.
        assert!(resolved.lookup(files[2], "a_secret").is_some());
        assert!(resolved.lookup(files[2], "secret").is_some());
        // An ancestor does not see its descendants without importing them.
        assert!(resolved.lookup(files[1], "b_fn").is_none());
        let a_fn = one(&resolved, files[0], "a_fn");
        assert_eq!(resolved.qualified_name(a_fn), "a.a_fn");
    }

    #[test]
    fn namespace_paths_resolve_relative_then_absolute() {
        let (resolved, _, diags) = resolve_files(
            &["", "a", "a.b", "b", "c"],
            &[
                Spec {
                    ns: 0,
                    src: "main: function () nothing {}
",
                    usings: &[],
                },
                Spec {
                    ns: 1,
                    src: "private {
    hidden: function () nothing {}
}
shown: function () nothing {}
",
                    usings: &[],
                },
                Spec {
                    ns: 2,
                    src: "inner: function () nothing {}
",
                    usings: &[],
                },
                Spec {
                    ns: 3,
                    src: "top: function () nothing {}
",
                    usings: &[],
                },
                Spec {
                    ns: 4,
                    src: "other: function () nothing {}
",
                    usings: &[],
                },
            ],
        );
        assert!(!diags.has_errors(), "{diags:?}");
        let (root, a, a_b, b, c) = (NsId(0), NsId(1), NsId(2), NsId(3), NsId(4));
        // From `a`, `b` is the closer `a.b`; from the root it is `b`.
        assert_eq!(resolved.namespace_named(a, "b"), Some(a_b));
        assert_eq!(resolved.namespace_named(root, "b"), Some(b));
        assert_eq!(resolved.namespace_named(c, "b"), Some(b));
        assert_eq!(resolved.namespace_named(a_b, "a"), Some(a));
        assert_eq!(resolved.namespace_named(root, "missing"), None);
        // A step into a namespace finds items, then child namespaces.
        assert!(matches!(
            resolved.ns_member(a, "shown", c),
            Some(Segment::Def(_))
        ));
        assert_eq!(resolved.ns_member(a, "b", c), Some(Segment::Ns(a_b)));
        // A private item is found only within reach.
        assert_eq!(resolved.ns_member(a, "hidden", c), None);
        assert!(resolved.ns_member(a, "hidden", a).is_some());
        assert!(resolved.ns_member(a, "hidden", a_b).is_some());
    }

    #[test]
    fn colliding_imports_are_ambiguous_and_locals_shadow() {
        let (resolved, files, diags) = resolve_files(
            &["", "a", "b"],
            &[
                Spec {
                    ns: 0,
                    src: "local: function () nothing {}\n",
                    usings: &["a", "b"],
                },
                Spec {
                    ns: 1,
                    src: "shared: function () nothing {}\nlocal: function () nothing {}\n",
                    usings: &[],
                },
                Spec {
                    ns: 2,
                    src: "shared: function () nothing {}\n",
                    usings: &[],
                },
            ],
        );
        assert!(!diags.has_errors(), "{diags:?}");
        assert!(matches!(
            resolved.lookup(files[0], "shared"),
            Some(Lookup::Ambiguous(sites)) if sites.len() == 2
        ));
        let local = one(&resolved, files[0], "local");
        assert_eq!(resolved.def(local).ns, NsId(0));
    }

    #[test]
    fn files_that_import_the_same_share_their_names() {
        let own = |src: &'static str, usings: &'static [&'static str]| Spec { ns: 0, src, usings };
        let empty = |ns, src| Spec {
            ns,
            src,
            usings: &[],
        };
        let (resolved, files, diags) = resolve_files(
            &["", "a", "b", "c"],
            &[
                own("one: function () nothing {}\n", &["a", "b"]),
                own("two: function () nothing {}\n", &["b", "a"]),
                own("three: function () nothing {}\n", &["a"]),
                own("four: function () nothing {}\n", &["a", "b", "c as shared"]),
                own("five: function () nothing {}\n", &["a", "c"]),
                own("six: function () nothing {}\n", &["c", "a"]),
                empty(1, "shared: function () nothing {}\n"),
                empty(2, "other: function () nothing {}\n"),
                empty(3, "shared: function () nothing {}\n"),
            ],
        );
        assert!(!diags.has_errors(), "{diags:?}");
        let names = |file: usize| &resolved.files[&files[file]].visible;
        assert!(Arc::ptr_eq(names(0), names(1)));
        assert!(!Arc::ptr_eq(names(0), names(2)));
        // An alias hides a name in its own file alone.
        assert!(names(3).get("shared").is_none() && names(0).get("shared").is_some());
        // What is ambiguous says where the file's own `using`s are.
        assert!(matches!(
            names(4).get("shared"),
            Some(Lookup::Ambiguous(sites)) if sites.len() == 2
        ));
        assert!(!Arc::ptr_eq(names(4), names(5)));
    }

    fn e054(diags: &Diags) -> usize {
        diags
            .diagnostics()
            .iter()
            .filter(|d| d.code == "E054")
            .count()
    }

    #[test]
    fn alias_binds_namespace_without_importing() {
        let (resolved, files, diags) = resolve_files(
            &["", "a", "a.m"],
            &[
                Spec {
                    ns: 0,
                    src: "main: function () nothing {}\n",
                    usings: &["a.m as M"],
                },
                Spec {
                    ns: 1,
                    src: "outer: function () nothing {}\n",
                    usings: &[],
                },
                Spec {
                    ns: 2,
                    src: "pow: function () nothing {}\n",
                    usings: &[],
                },
            ],
        );
        assert!(!diags.has_errors(), "{diags:?}");
        assert_eq!(resolved.alias(files[0], "M"), Some(NsId(2)));
        assert!(resolved.lookup(files[0], "pow").is_none());
        // Aliases are per file.
        assert_eq!(resolved.alias(files[1], "M"), None);
    }

    #[test]
    fn alias_shadows_ancestor_and_imported_names() {
        let (resolved, files, diags) = resolve_files(
            &["", "a", "b", "c"],
            &[
                Spec {
                    ns: 0,
                    src: "M: function () nothing {}\n",
                    usings: &[],
                },
                Spec {
                    ns: 1,
                    src: "user: function () nothing {}\n",
                    usings: &["c", "b as M"],
                },
                Spec {
                    ns: 2,
                    src: "f: function () nothing {}\n",
                    usings: &[],
                },
                Spec {
                    ns: 3,
                    src: "M: function () nothing {}\n",
                    usings: &[],
                },
            ],
        );
        assert_eq!(e054(&diags), 0, "{diags:?}");
        assert_eq!(resolved.alias(files[1], "M"), Some(NsId(2)));
        assert!(resolved.lookup(files[1], "M").is_none());
    }

    #[test]
    fn alias_colliding_with_own_namespace_is_e054() {
        let (resolved, files, diags) = resolve_files(
            &["", "b"],
            &[
                Spec {
                    ns: 0,
                    src: "main: function () nothing {}\n",
                    usings: &["b as M"],
                },
                Spec {
                    ns: 0,
                    src: "private {\n    M: function () nothing {}\n}\n",
                    usings: &[],
                },
                Spec {
                    ns: 1,
                    src: "f: function () nothing {}\n",
                    usings: &[],
                },
            ],
        );
        assert_eq!(e054(&diags), 1, "{diags:?}");
        assert_eq!(resolved.alias(files[0], "M"), None);
        assert!(resolved.lookup(files[0], "M").is_some());
    }

    #[test]
    fn duplicate_alias_is_e054() {
        let (resolved, files, diags) = resolve_files(
            &["", "a", "b"],
            &[
                Spec {
                    ns: 0,
                    src: "main: function () nothing {}\n",
                    usings: &["a as M", "b as M", "a as A"],
                },
                Spec {
                    ns: 1,
                    src: "f: function () nothing {}\n",
                    usings: &[],
                },
                Spec {
                    ns: 2,
                    src: "g: function () nothing {}\n",
                    usings: &[],
                },
            ],
        );
        assert_eq!(e054(&diags), 1, "{diags:?}");
        assert_eq!(resolved.alias(files[0], "M"), Some(NsId(1)));
        assert_eq!(resolved.alias(files[0], "A"), Some(NsId(1)));
    }

    /// The project's global `using`s reach every project file after its
    /// own, and no library file.
    #[test]
    fn global_usings_import_into_project_files() {
        let (resolved, files, diags) = resolve_with_globals(
            &["", "a", "Lib", "b"],
            &[
                Spec {
                    ns: 0,
                    src: "main: function () nothing {}\n",
                    usings: &[],
                },
                Spec {
                    ns: 1,
                    src: "shared: function () nothing {}\n",
                    usings: &[],
                },
                Spec {
                    ns: 2,
                    src: "helper: function () nothing {}\n",
                    usings: &[],
                },
                Spec {
                    ns: 3,
                    src: "shared: function () nothing {}\n",
                    usings: &["a"],
                },
            ],
            &["Lib", "b", "a as A"],
        );
        assert!(!diags.has_errors(), "{diags:?}");
        let helper = one(&resolved, files[0], "helper");
        assert_eq!(resolved.def(one(&resolved, files[0], "shared")).ns, NsId(3));
        assert_eq!(resolved.def(helper).ns, NsId(2));
        assert_eq!(resolved.alias(files[0], "A"), Some(NsId(1)));
        assert_eq!(one(&resolved, files[1], "helper"), helper);
        // A library file takes none.
        assert_eq!(resolved.alias(files[2], "A"), None);
        assert!(resolved.lookup(files[2], "shared").is_none());
        // A file's own `using a` of what a global also imports is one
        // import, and its own `shared` wins.
        assert_eq!(resolved.def(one(&resolved, files[3], "shared")).ns, NsId(3));
    }

    /// A global alias yields, with no error, to the file's own alias of
    /// its name and to a declaration its file reaches.
    #[test]
    fn global_aliases_yield() {
        let (resolved, files, diags) = resolve_with_globals(
            &["", "a", "b", "c"],
            &[
                Spec {
                    ns: 0,
                    src: "main: function () nothing {}\n",
                    usings: &["b as M"],
                },
                Spec {
                    ns: 1,
                    src: "M: function () nothing {}\n",
                    usings: &[],
                },
                Spec {
                    ns: 2,
                    src: "f: function () nothing {}\n",
                    usings: &[],
                },
                Spec {
                    ns: 3,
                    src: "g: function () nothing {}\n",
                    usings: &[],
                },
            ],
            &["c as M"],
        );
        assert_eq!(e054(&diags), 0, "{diags:?}");
        assert_eq!(resolved.alias(files[0], "M"), Some(NsId(2)));
        assert_eq!(resolved.alias(files[1], "M"), None);
        assert!(resolved.lookup(files[1], "M").is_some());
        assert_eq!(resolved.alias(files[2], "M"), Some(NsId(3)));
    }

    #[test]
    fn same_namespace_files_merge_and_clash() {
        let (_, _, diags) = resolve_files(
            &[""],
            &[
                Spec {
                    ns: 0,
                    src: "x: function () nothing {}\n",
                    usings: &[],
                },
                Spec {
                    ns: 0,
                    src: "x: function () nothing {}\n",
                    usings: &[],
                },
            ],
        );
        assert_eq!(e020(&diags), 1);
    }

    #[test]
    fn error_items_define_nothing() {
        let mut sm = SourceMap::new();
        let src = "broken: function ( {\n}\nok: function () nothing {}\n";
        let mut project = lilac_module::single_file("t.lilac", src, &mut sm);
        let mut diags = Diags::new();
        assert!(project.report_syntax(&mut diags, false));
        let resolved = resolve(&project, &mut diags);
        let names: Vec<&str> = resolved
            .ids()
            .map(|id| resolved.def(id).name.as_str())
            .collect();
        assert_eq!(names, ["ok"]);
    }

    #[test]
    fn aliases_are_items() {
        let (resolved, file, diags) =
            resolve_one("Byte: alias @bit8\nprivate {\n    Word: alias @bit32\n}\n");
        assert!(!diags.has_errors(), "{diags:?}");
        let byte = one(&resolved, file, "Byte");
        assert!(matches!(resolved.def(byte).kind, DefKind::Alias(_)));
        assert!(!resolved.def(byte).is_type());
        let word = one(&resolved, file, "Word");
        assert_eq!(resolved.def(word).vis, Visibility::Private);
    }

    #[test]
    fn alias_names_clash_like_any_item() {
        let (_, _, diags) = resolve_one("Thing: alias @bit8\nThing: structure {}\n");
        assert_eq!(e020(&diags), 1);
    }

    #[test]
    fn aliases_inside_types_are_e036() {
        let (resolved, file, diags) = resolve_one(
            "Thing: structure {\n    Inner: alias @bit8\n}\nKind: either {\n    One\n    Inner: alias @bit8\n}\n",
        );
        let codes: Vec<_> = diags.diagnostics().iter().map(|d| d.code).collect();
        assert_eq!(codes, ["E036", "E036"]);
        let thing = one(&resolved, file, "Thing");
        assert!(resolved.member(thing, "Inner").is_none());
    }

    #[test]
    fn definitions_carry_their_doc_comments() {
        let (resolved, file, diags) = resolve_one(
            "/// A point.\nPoint: structure {\n    /// Across.\n    x: @bit8\n}\n\
             Shape: either {\n    /// A dot.\n    Dot\n    Line: @bit8\n}\n",
        );
        assert!(!diags.has_errors(), "{diags:?}");
        let doc = |id: DefId| resolved.def(id).doc.as_ref().map(|doc| doc.text.clone());
        let point = one(&resolved, file, "Point");
        assert_eq!(doc(point).as_deref(), Some("A point."));
        let x = resolved.member(point, "x").expect("x");
        assert_eq!(doc(x).as_deref(), Some("Across."));
        let shape = one(&resolved, file, "Shape");
        assert_eq!(doc(shape), None);
        let dot = resolved.member(shape, "Dot").expect("Dot");
        assert_eq!(doc(dot).as_deref(), Some("A dot."));
        let line = resolved.member(shape, "Line").expect("Line");
        assert_eq!(doc(line), None);
    }

    /// Two arms may declare one name. An item exists once its arm is picked,
    /// and only then do clashes with it count.
    #[test]
    fn an_arms_items_exist_once_it_is_picked() {
        let (mut resolved, file, diags) = resolve_one(
            "if 0x1 {
    first: function () nothing {}
    same: function () nothing {}
} else {
    same: function () nothing {}
    if 0x1 {
        inner: function () nothing {}
        main: function () nothing {}
    }
}
main: function () nothing {}
",
        );
        assert!(!diags.has_errors(), "{diags:?}");
        assert!(resolved.lookup(file, "same").is_none());
        assert_eq!(resolved.ids().count(), 1, "only `main` is live");
        let outer = resolved.open_conditions();
        assert_eq!(outer, [ConditionId(0)], "the inner one waits");

        let mut diags = Diags::new();
        resolved.decide(&HashMap::from_iter([(outer[0], Some(1))]), &mut diags);
        assert!(resolved.lookup(file, "first").is_none());
        let same = one(&resolved, file, "same");
        assert_eq!(resolved.def(same).span.lo.0, 89, "the `else`'s");
        assert!(resolved.lookup(file, "inner").is_none());
        assert_eq!(e020(&diags), 0);

        let inner = resolved.open_conditions();
        assert_eq!(inner, [ConditionId(1)]);
        resolved.decide(&HashMap::from_iter([(inner[0], Some(0))]), &mut diags);
        one(&resolved, file, "inner");
        assert_eq!(e020(&diags), 1, "two `main`s: {diags:?}");
        assert!(resolved.open_conditions().is_empty());
    }

    /// A `using` in an arm imports nothing until the arm is picked, and a
    /// conditional no arm of which is picked defines nothing.
    #[test]
    fn an_arms_usings_wait_for_it() {
        let source = "if 0x1 {\n    using Lib\n}\nif 0x0 {\n    gone: alias @bit8\n}\n";
        let (mut resolved, files, _) = resolve_files(
            &["", "Lib"],
            &[
                Spec {
                    ns: 0,
                    src: source,
                    usings: &[],
                },
                Spec {
                    ns: 1,
                    src: "helper: function () nothing {}\n",
                    usings: &[],
                },
            ],
        );
        assert!(resolved.lookup(files[0], "helper").is_none());
        let decisions = HashMap::from_iter([(ConditionId(0), Some(0)), (ConditionId(1), None)]);
        let mut diags = Diags::new();
        resolved.decide(&decisions, &mut diags);
        one(&resolved, files[0], "helper");
        assert!(resolved.lookup(files[0], "gone").is_none());
        assert!(!diags.has_errors(), "{diags:?}");
    }
}
