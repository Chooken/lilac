//! What a file's code means, for programs that show code as something else than text:
//! `lilac/meaning` and the questions beside it.
//!
//! An answer is about the text that the last check read, which is not always that of now. So
//! it says which one: it names nodes by their numbers in the tree of that text, and says
//! whether something changed since. A node has the same number in every text it is in, so whoever
//! asks about one of today's gets the answer for what it was then, or that it wasn't there.
//!
//! All of it is read from what the check left behind ([`lilac_hir::Meaning`], its sites and its
//! bodies). Nothing here works anything out again that the compiler knows.

mod fits;
mod uses;

pub(crate) use uses::Taken;

use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};

use lilac_driver::Analysis;
use lilac_hir::intrinsics::Intrinsic;
use lilac_hir::{HirCallee, HirExprKind, LocalKind, LocalSite, SlotSite, ValueSite};
use lilac_resolve::{DefId, DefKind, NsId};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::{FileId, Span};
use lilac_tree::{NodeKind, Part, PieceKind, Tree};
use lilac_ty::{TypeId, TypeKind, TypeRef};
use serde_json::{json, Value};

use crate::index::{place, Retained};
use crate::trees::{put, View};
use crate::{navigate, render};

/// What a namespace may name of a type.
type Members = HashMap<(NsId, TypeId), Arc<[Member]>>;

/// What the questions look up, made of a check when the first one comes.
pub struct Index {
    /// By place, and each once.
    values: Vec<ValueSite>,
    /// By place, the declared ones before those that only help.
    slots: Vec<SlotSite>,
    /// The functions that start a thread, by themselves or through others.
    starters: HashSet<DefId>,
    /// The types by their names, with and without where they are. None when several have one.
    types: HashMap<String, Option<TypeId>>,
    /// What is declared, by its name's place.
    names: HashMap<(u32, u32, u32), DefId>,
    /// The types that change into others: whether only `as` does it.
    changes: HashMap<(TypeId, TypeId), bool>,
    /// How often each declaration is named.
    counts: HashMap<DefId, u32>,
    /// What a namespace may name of a type, once someone asked.
    members: Mutex<Members>,
    /// How each name is used, by where it ends.
    touches: HashMap<(FileId, u32), uses::Touch>,
}

impl Index {
    /// Sorts what the check of `analysis` noted.
    #[must_use]
    pub fn new(retained: &Retained, analysis: &mut Analysis) -> Self {
        let mut values = std::mem::take(&mut analysis.hir.meaning.values);
        values.sort_unstable_by_key(|site| {
            let ty = site.ty;
            (place(site.span), ty.id.0, ty.is_ref, ty.is_readonly)
        });
        values.dedup();
        values.shrink_to_fit();
        let mut slots = std::mem::take(&mut analysis.hir.meaning.slots);
        // The first of a place is what is written there. What it is changed to on the way comes
        // after it, so the order they came in stays.
        slots.sort_by_key(|site| (place(site.span), !site.is_declared));
        slots.dedup();
        slots.shrink_to_fit();
        let analysis = &*analysis;
        let mut types = HashMap::default();
        let mut shorts: HashMap<String, Option<TypeId>> = HashMap::default();
        for id in analysis.types.ids() {
            let full = analysis.types.display(id);
            let known = shorts.entry(short(&full)).or_insert(Some(id));
            if *known != Some(id) {
                *known = None;
            }
            types.insert(full, Some(id));
        }
        for (text, id) in shorts {
            types.entry(text).or_insert(id);
        }
        let mut changes = HashMap::default();
        for rule in &analysis.hir.meaning.rules {
            let is_cast = match rule.name.as_str() {
                "@conversion" => false,
                "@cast" => true,
                _ => continue,
            };
            if let [from] = rule.params[..] {
                let known = changes.entry((from.id, rule.out.id)).or_insert(is_cast);
                *known &= is_cast;
            }
        }
        let mut counts = HashMap::default();
        for site in &retained.index.uses {
            *counts.entry(site.def).or_default() += 1;
        }
        let names = retained.index.defs.iter();
        let names = names.filter(|(_, info)| !info.name_span.is_dummy());
        let touches = uses::touches(analysis);
        let starters = starters(analysis);
        Self {
            values,
            slots,
            starters,
            types,
            names: names
                .map(|(id, info)| (place(info.name_span), *id))
                .collect(),
            changes,
            counts,
            members: Mutex::default(),
            touches,
        }
    }

    pub(crate) fn values_at(&self, span: Span) -> &[ValueSite] {
        let first = self
            .values
            .partition_point(|site| place(site.span) < place(span));
        let rest = &self.values[first..];
        &rest[..rest.partition_point(|site| site.span == span)]
    }

    fn slot_at(&self, span: Span) -> Option<SlotSite> {
        let first = self
            .slots
            .partition_point(|site| place(site.span) < place(span));
        self.slots
            .get(first)
            .copied()
            .filter(|site| site.span == span)
    }
}

/// The functions whose bodies come to an `@starts_thread`, over all their instances.
fn starters(analysis: &Analysis) -> HashSet<DefId> {
    let mut callers: HashMap<DefId, Vec<DefId>> = HashMap::default();
    let mut next = Vec::new();
    for func in analysis.hir.funcs.iter().chain(&analysis.templates) {
        let Some(body) = &func.body else { continue };
        let own = func.key.def;
        body.walk_exprs(&mut |expr| {
            if let HirExprKind::Call { callee, .. } = &expr.kind {
                match callee {
                    HirCallee::Func(key) => callers.entry(key.def).or_default().push(own),
                    HirCallee::Intrinsic(Intrinsic::StartsThread) => next.push(own),
                    _ => {}
                }
            }
        });
    }
    let mut found = HashSet::default();
    while let Some(def) = next.pop() {
        if found.insert(def) {
            next.extend(callers.get(&def).into_iter().flatten());
        }
    }
    found
}

/// A file as the last check saw it.
pub struct Asked<'a> {
    pub(crate) retained: &'a Retained,
    pub(crate) analysis: &'a Analysis,
    index: &'a Index,
    pub(crate) file: FileId,
    pub(crate) ns: NsId,
    pub(crate) view: &'a View,
    /// Whether it still is what the project says.
    pub(crate) is_current: bool,
    types: RefCell<Rows<TypeRef>>,
    declarations: RefCell<Rows<Target>>,
}

/// What a name means.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Target {
    /// Something declared.
    Item(DefId),
    /// A local, by its declaration.
    Local(Span),
    /// A function of the compiler's own.
    Builtin(Intrinsic),
}

/// Things that an answer names by their row.
struct Rows<K> {
    rows: Vec<Value>,
    of: HashMap<K, usize>,
}

impl<K> Default for Rows<K> {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            of: HashMap::default(),
        }
    }
}

/// Whether nodes of `kind` stand for a value.
pub(crate) fn is_value(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::Name
            | NodeKind::Number
            | NodeKind::Text
            | NodeKind::Character
            | NodeKind::Format
            | NodeKind::Group
            | NodeKind::Member
            | NodeKind::Tag
            | NodeKind::Call
            | NodeKind::Instance
            | NodeKind::Build
            | NodeKind::Binary
            | NodeKind::Cast
            | NodeKind::Negate
            | NodeKind::Not
            | NodeKind::Reference
            | NodeKind::IfValue
            | NodeKind::MatchValue
            | NodeKind::Closure
    )
}

/// What an answer says of a file that no check has read.
pub const NOT_CHECKED: &str = "No check has read this file yet";
const NOT_SEEN: &str = "The last check was before this was written";

impl<'a> Asked<'a> {
    /// `None` when the check kept nothing of the file, or not what is asked here.
    #[must_use]
    pub fn new(
        retained: &'a Retained,
        file: FileId,
        view: &'a View,
        is_current: bool,
    ) -> Option<Self> {
        let analysis = retained.session.analysis()?;
        Some(Self {
            retained,
            analysis,
            index: retained.meaning.as_ref()?,
            file,
            ns: analysis.resolved.files.get(&file)?.ns,
            view,
            is_current,
            types: RefCell::default(),
            declarations: RefCell::default(),
        })
    }

    /// The reply to the question `method`.
    #[must_use]
    pub fn answer(&self, method: &str, params: &Value) -> Value {
        let mut reply = match method {
            "lilac/meaning" => self.whole(),
            "lilac/membersOf" => self.members(params["type"].as_str().unwrap_or_default()),
            "lilac/slots" => self.slots(params["type"].as_str().unwrap_or_default()),
            _ => {
                let ids = params["nodes"].as_array().into_iter().flatten();
                let ids = ids.filter_map(|id| u32::try_from(id.as_u64()?).ok());
                let nodes: Vec<Option<usize>> = ids.map(|id| self.node(id)).collect();
                match nodes[..] {
                    [Some(first), .., Some(last)] if method == "lilac/flow" => {
                        self.flow(first, last)
                    }
                    [Some(node)] => match method {
                        "lilac/values" => self.values(node),
                        "lilac/fits" => self.fits(node, params["most"].as_u64()),
                        "lilac/uses" => self.uses(node),
                        "lilac/flow" => self.flow(node, node),
                        _ => json!({}),
                    },
                    _ => json!({ "why": NOT_SEEN }),
                }
            }
        };
        reply["current"] = json!(self.is_current);
        reply["types"] = json!(self.types.take().rows);
        reply["declarations"] = json!(self.declarations.take().rows);
        reply
    }

    pub(crate) fn tree(&self) -> &'a Tree {
        &self.view.tree
    }

    pub(crate) fn node(&self, id: u32) -> Option<usize> {
        self.view.ids.iter().position(|own| *own == id)
    }

    /// The rows of the nodes with the numbers in `ids`.
    pub(crate) fn nodes(&self, ids: &Value) -> Result<Vec<usize>, String> {
        let ids = ids.as_array().into_iter().flatten();
        let ids = ids.filter_map(|id| u32::try_from(id.as_u64()?).ok());
        let nodes: Option<Vec<usize>> = ids.map(|id| self.node(id)).collect();
        nodes.ok_or_else(|| "That isn't in the code any more".to_owned())
    }

    pub(crate) fn span(&self, node: usize) -> Span {
        let (start, end) = self.tree().place(node);
        let at = |byte: usize| u32::try_from(byte).unwrap_or(u32::MAX);
        Span::new(at(start), at(end), self.file)
    }

    pub(crate) fn text(&self, node: usize) -> &'a str {
        let (start, end) = self.tree().place(node);
        &self.view.text[start..end]
    }

    pub(crate) fn kind(&self, node: usize) -> NodeKind {
        self.tree().nodes[node].kind
    }

    pub(crate) fn part(&self, node: usize) -> Part {
        self.tree().nodes[node].part
    }

    pub(crate) fn parent(&self, node: usize) -> usize {
        self.tree().nodes[node].parent as usize
    }

    pub(crate) fn child(&self, node: usize, part: Part) -> Option<usize> {
        let mut children = self.tree().children(node);
        children.find(|child| self.part(*child) == part)
    }

    /// The value inside of brackets.
    fn unwrapped(&self, mut node: usize) -> usize {
        while self.kind(node) == NodeKind::Group {
            let Some(inner) = self.child(node, Part::Value) else {
                break;
            };
            node = inner;
        }
        node
    }

    /// Where the parser says that `node` is: brackets at its edges are outside of it.
    fn read_span(&self, node: usize) -> Span {
        let mut span = self.span(node);
        let mut first = node;
        while let Some(child) = self.tree().children(first).next() {
            if self.span(child).lo != self.span(first).lo {
                break;
            }
            first = self.unwrapped(child);
            span.lo = self.span(first).lo;
        }
        let mut last = node;
        while let Some(child) = self.tree().children(last).last() {
            if self.span(child).hi != self.span(last).hi {
                break;
            }
            last = self.unwrapped(child);
            span.hi = self.span(last).hi;
        }
        span
    }

    /// The node of the name at `span`, or what it is the name of.
    fn node_of(&self, span: Span) -> Option<u32> {
        if span.file != self.file {
            return None;
        }
        let (start, end) = (span.lo.0 as usize, span.hi.0 as usize);
        let mut node = 0;
        while let Some(inner) = self.tree().children(node).find(|child| {
            let (first, last) = self.tree().place(*child);
            first <= start && end <= last
        }) {
            node = inner;
        }
        if self.part(node) == Part::Name {
            node = self.parent(node);
        }
        Some(self.view.ids[node])
    }

    // ---- what is in the rows ----

    fn type_row(&self, ty: TypeRef) -> usize {
        if let Some(row) = self.types.borrow().of.get(&ty) {
            return *row;
        }
        let types = &self.analysis.types;
        let resolved = &self.analysis.resolved;
        let (kind, def, arguments) = match types.kind(ty.id) {
            TypeKind::Object(def) => (None, Some(*def), &[][..]),
            TypeKind::Instance { base, args } => (None, Some(*base), &args[..]),
            TypeKind::Func { .. } => (Some("function"), None, &[][..]),
            TypeKind::Param { .. } => (Some("parameter"), None, &[][..]),
            TypeKind::Value { .. } => (Some("value"), None, &[][..]),
            _ => (Some("builtin"), None, &[][..]),
        };
        let kind = kind.unwrap_or_else(|| {
            let kind = def.map(|def| &resolved.def(def).kind);
            if matches!(kind, Some(DefKind::Enum { .. })) {
                "either"
            } else {
                "structure"
            }
        });
        let arguments: Vec<usize> = arguments.iter().map(|arg| self.type_row(*arg)).collect();
        let full = types.display(ty.id);
        let text = short(&full);
        let name = text.split('[').next().unwrap_or(&text);
        let row = json!({
            "text": text,
            "full": full,
            "name": name,
            "namespace": def.map_or("", |def| resolved.namespace_path(resolved.def(def).ns)),
            "kind": kind,
            "arguments": arguments,
            "reference": ty.is_ref,
            "readonly": ty.is_readonly,
        });
        let mut rows = self.types.borrow_mut();
        rows.rows.push(row);
        let row = rows.rows.len() - 1;
        rows.of.insert(ty, row);
        row
    }

    fn declaration_row(&self, target: Target) -> usize {
        if let Some(row) = self.declarations.borrow().of.get(&target) {
            return *row;
        }
        let row = match target {
            Target::Item(def) => self.item(def),
            Target::Local(decl) => self.local(decl),
            Target::Builtin(intrinsic) => {
                let mut names = Intrinsic::names().into_iter();
                let name = names.find(|name| Intrinsic::lookup(name) == Some(intrinsic));
                let name = name.unwrap_or_default();
                json!({
                    "name": name,
                    "kind": "function",
                    "declaration": render::intrinsic(&name, intrinsic).text,
                    "documentation": intrinsic.doc(),
                })
            }
        };
        let mut rows = self.declarations.borrow_mut();
        rows.rows.push(row);
        let row = rows.rows.len() - 1;
        rows.of.insert(target, row);
        row
    }

    /// Where something is, from its name to its end.
    fn put_place(&self, row: &mut Value, name: Span, end: Span) {
        let span = Span::new(name.lo.0, end.hi.0.max(name.hi.0), name.file);
        if let Some(place) = navigate::location(self.retained, span) {
            row["uri"] = json!(place.uri);
            row["range"] = json!(place.range);
        }
        if let Some(id) = self.node_of(name) {
            row["node"] = json!(id);
        }
    }

    fn local(&self, decl: Span) -> Value {
        let Some(site) = self.local_site(decl) else {
            return json!({});
        };
        let name = self.source(decl);
        let mut row = json!({
            "name": name,
            "kind": if site.kind == LocalKind::Local { "local" } else { "parameter" },
            "declaration": format!("{name}: {}", short(&self.analysis.types.display_ref(site.ty))),
            "type": self.type_row(site.ty),
        });
        self.put_place(&mut row, decl, decl);
        row
    }

    /// The local declared at `decl`. In a generic function it has a type for each instance.
    fn local_site(&self, decl: Span) -> Option<&'a LocalSite> {
        let all = &self.retained.index.locals;
        let first = all.partition_point(|site| place(site.span) < place(decl));
        all.get(first).filter(|site| site.span == decl)
    }

    pub(crate) fn source(&self, span: Span) -> &'a str {
        let sources = &self.retained.session.source_map;
        sources.span_text(span).unwrap_or_default()
    }

    fn item(&self, def: DefId) -> Value {
        let resolved = &self.analysis.resolved;
        let data = resolved.def(def);
        let mut row = json!({
            "name": data.name,
            "kind": match &data.kind {
                DefKind::Func(_) | DefKind::Hook(_) => "function",
                DefKind::Object { .. } | DefKind::Enum { .. } | DefKind::Alias(_) => "type",
                DefKind::Const { .. } => "constant",
                DefKind::Global { .. } => "global",
                DefKind::Field(_) => "field",
                DefKind::Variant { .. } => "variant",
            },
            "owner": data.parent.map(|parent| resolved.def(parent).name.as_str()),
            "namespace": resolved.namespace_path(data.ns),
            "declaration": render::declaration(resolved, def, 0).text,
            "documentation": data.doc.as_ref().map(|doc| doc.text.as_str()),
        });
        self.put_place(&mut row, data.name_span, data.span);
        let (DefKind::Func(decl) | DefKind::Hook(decl)) = &data.kind else {
            row["type"] = json!(self.declared_type(def).map(|ty| self.type_row(ty)));
            return row;
        };
        let sig = self.analysis.sigs.get(&def);
        let effects = self.analysis.hir.effects.get(&def);
        let slot = |param: &lilac_ast::Param, ty: Option<&TypeRef>| {
            json!({
                "name": name_of(param),
                "type": ty.map(|ty| self.type_row(*ty)),
                "text": render::type_text(&param.ty),
                "self": param.is_receiver(),
            })
        };
        let parameters = decl.params.iter().enumerate().map(|(at, param)| {
            let ty = sig.and_then(|sig| sig.params.get(at));
            let mut row = slot(param, ty);
            let may_change = ty.is_some_and(|ty| ty.is_ref && !ty.is_readonly);
            // In a program with errors nobody knows, but what can't change doesn't.
            row["changes"] = match effects {
                _ if !may_change => json!(false),
                Some(effects) => json!(effects.writes.contains(name_of(param))),
                None => Value::Null,
            };
            row
        });
        row["parameters"] = parameters.collect();
        let returns = sig.map_or(&[][..], |sig| &sig.returns);
        let outs = decl.returns.iter().enumerate();
        row["outs"] = outs.map(|(at, out)| slot(out, returns.get(at))).collect();
        if let Some(failures) = &decl.failures {
            let first = decl.returns.len();
            let outs = failures.iter().enumerate();
            row["failure"] = outs
                .map(|(at, out)| slot(out, returns.get(first + at)))
                .collect();
        }
        row["never"] = json!(decl.never);
        row["startsThread"] = json!(self.index.starters.contains(&def));
        if let Some(effects) = effects {
            let is_own = |name: &&String| decl.params.iter().any(|param| name_of(param) == **name);
            let globals = effects.writes.iter().filter(|name| !is_own(name));
            row["changesGlobals"] = json!(globals.collect::<Vec<_>>());
        }
        row
    }

    /// The type of a field, a global or a constant. A generic type's field has none of its own.
    fn declared_type(&self, def: DefId) -> Option<TypeRef> {
        let data = self.analysis.resolved.def(def);
        let (DefKind::Field(_), Some(owner)) = (&data.kind, data.parent) else {
            return self.shared_type(def);
        };
        let members = self.find_members(self.analysis.types.object(owner)?);
        members.iter().find(|member| member.def == def)?.ty
    }

    // ---- lilac/meaning ----

    fn whole(&self) -> Value {
        let mut rows = String::new();
        let mut reasons: Rows<String> = Rows::default();
        let mut last = 0;
        for node in 0..self.tree().nodes.len() {
            let known = self.known_type(node);
            let wanted = self.wanted(node);
            let wanted = match &wanted.types[..] {
                [only] => Some(self.type_row(*only)),
                _ => None,
            };
            let target = self.target(node).map(|target| self.declaration_row(target));
            let (ty, why) = match known {
                Some(Ok(row)) => (Some(row), None),
                Some(Err(why)) => {
                    let row = *reasons.of.entry(why.clone()).or_insert_with(|| {
                        reasons.rows.push(json!(why));
                        reasons.rows.len() - 1
                    });
                    (None, Some(row))
                }
                None => (None, None),
            };
            let columns = [ty, wanted, target, why];
            if columns.iter().all(Option::is_none) {
                continue;
            }
            put(&mut rows, i64::try_from(node - last).unwrap_or(0));
            for column in columns {
                let number = column.map_or(0, |row| row + 1);
                put(&mut rows, i64::try_from(number).unwrap_or(0));
            }
            last = node;
        }
        json!({
            "tree": self.view.written(),
            "nodes": rows,
            "reasons": reasons.rows,
        })
    }

    /// The type of the value that `node` is, or why it isn't known. `None` for what is no value.
    fn known_type(&self, node: usize) -> Option<Result<usize, String>> {
        if let Some(ty) = self.type_of(node) {
            return Some(ty.map(|ty| self.type_row(ty)));
        }
        if self.kind(node) == NodeKind::Call {
            // One whose value nobody takes.
            if let Some(Target::Item(def)) = self.target(node) {
                if let DefKind::Func(decl) = &self.analysis.resolved.def(def).kind {
                    let sig = self.analysis.sigs.get(&def);
                    let first = sig.and_then(|sig| sig.returns.first());
                    if !decl.returns.is_empty() {
                        let known = first.filter(|ty| !self.analysis.types.contains_param(ty.id));
                        return known.map(|ty| Ok(self.type_row(*ty)));
                    }
                    return None;
                }
            }
        }
        if !self.is_place_of_value(node) {
            return None;
        }
        Some(Err(self.reason(node)))
    }

    /// Whether a value has to be where `node` is.
    fn is_place_of_value(&self, node: usize) -> bool {
        let part = self.part(node);
        let is_other = matches!(
            part,
            Part::Name
                | Part::Type
                | Part::Callee
                | Part::Owner
                | Part::GenericArgument
                | Part::Alias
        );
        if is_other || !is_value(self.kind(node)) || self.target(node).is_some() {
            return false;
        }
        // The name in a `@has_field` and the like is none either.
        !(part == Part::Argument && self.kind(node) == NodeKind::Name)
            || self.error_at(node).is_some()
    }

    /// How the type of the value `node` may be written: without namespaces, and with them.
    pub(crate) fn type_texts(&self, node: usize) -> Result<Vec<String>, String> {
        const UNKNOWN: &str = "It isn't known what type it has";
        let ty = self.type_of(node).ok_or(UNKNOWN)??;
        let full = self.analysis.types.display(ty.id);
        let mut texts = vec![short(&full)];
        if texts[0] != full {
            texts.push(full);
        }
        Ok(texts)
    }

    fn type_of(&self, node: usize) -> Option<Result<TypeRef, String>> {
        if !is_value(self.kind(node)) || matches!(self.part(node), Part::Name | Part::Type) {
            return None;
        }
        let value = self.unwrapped(node);
        let sites = self.index.values_at(self.read_span(value));
        let is_folded = matches!(
            self.kind(value),
            NodeKind::Number | NodeKind::Negate | NodeKind::Binary
        );
        if sites.is_empty() && is_folded {
            // The compiler works `1.0 / 2.4` and `-1` out as one number.
            let mut around = self.parent(value);
            while self.kind(around) == NodeKind::Group {
                around = self.parent(around);
            }
            let is_number = matches!(self.kind(around), NodeKind::Negate | NodeKind::Binary);
            return is_number.then(|| self.type_of(around)).flatten();
        }
        let known: Vec<TypeRef> = sites
            .iter()
            .map(|site| site.ty)
            .filter(|ty| !ty.is_error())
            .collect();
        let is_literal = matches!(
            self.kind(value),
            NodeKind::Number | NodeKind::Text | NodeKind::Character
        );
        if is_literal {
            // It becomes what its place wants.
            let slot = self.index.slot_at(self.read_span(value));
            let slot = slot.filter(|slot| slot.is_declared && !slot.want.is_ref);
            let types = &self.analysis.types;
            let is_format = |id| matches!(types.kind(id), TypeKind::FormatArgs { .. });
            if let Some(slot) = slot.filter(|slot| !is_format(slot.want.id)) {
                return Some(Ok(slot.want));
            }
            // A number beside a mistake: nothing says which one it is.
            let around = self.parent(value);
            let is_raw = known.first().is_some_and(|ty| self.is_raw(*ty));
            if is_raw && self.kind(around) == NodeKind::Binary {
                if let Some(Err(why)) = self.type_of(around) {
                    return Some(Err(why));
                }
            }
        }
        match known[..] {
            [] => (!sites.is_empty()).then(|| Err(self.reason(node))),
            [only] => Some(Ok(only)),
            [..] => {
                // The generic function itself has a parameter there.
                let types = &self.analysis.types;
                if let Some(open) = known.iter().find(|ty| types.contains_param(ty.id)) {
                    return Some(Ok(*open));
                }
                let mut shown: Vec<String> = known
                    .iter()
                    .take(3)
                    .map(|ty| format!("`{}`", short(&types.display_ref(*ty))))
                    .collect();
                if known.len() > 3 {
                    shown.push("others".to_owned());
                }
                let last = shown.pop().unwrap_or_default();
                let shown = shown.join(", ");
                Some(Err(format!(
                    "It depends on what the function is used with: {shown} or {last}"
                )))
            }
        }
    }

    fn is_raw(&self, ty: TypeRef) -> bool {
        self.analysis.types.display(ty.id).starts_with('@')
    }

    /// The error closest to `node`: at it, or in it.
    fn error_at(&self, node: usize) -> Option<&'a str> {
        let span = self.span(node);
        let errors = self.retained.session.diags.diagnostics().iter();
        errors
            .filter(|error| error.level == lilac_error::Level::Error)
            .filter_map(|error| {
                let label = error.labels.iter().find(|label| label.primary)?;
                let at = label.span;
                let is_near = at.file == span.file && at.lo < span.hi && span.lo < at.hi;
                is_near.then_some((at.hi.0 - at.lo.0, &*error.msg))
            })
            .min_by_key(|(size, _)| *size)
            .map(|(_, message)| message)
    }

    /// Why nobody knows what `node` is.
    fn reason(&self, node: usize) -> String {
        if let Some(message) = self.error_at(node) {
            return message.to_owned();
        }
        let mut around = node;
        while around != 0 {
            if self.kind(around) == NodeKind::Error {
                return "The code around it can't be read".to_owned();
            }
            around = self.parent(around);
        }
        let span = self.span(node);
        let resolved = &self.analysis.resolved;
        let is_around = |def: &lilac_resolve::Def| {
            def.file == span.file && def.span.lo <= span.lo && span.hi <= def.span.hi
        };
        let is_live = resolved.ids().any(|id| is_around(resolved.def(id)));
        if !is_live && resolved.defs.iter().any(is_around) {
            return "This build leaves it out: it is for another system or mode".to_owned();
        }
        if self.retained.session.diags.error_count() > 0 {
            return "A mistake before it hides what it is".to_owned();
        }
        "The compiler didn't look at it as a value".to_owned()
    }

    /// What `node` means: the declaration of what it names, calls or makes, and of a
    /// declaration itself.
    pub(crate) fn target(&self, node: usize) -> Option<Target> {
        let child = |part: Part| self.child(node, part);
        match self.kind(node) {
            NodeKind::Name | NodeKind::Type | NodeKind::Tag => self.named(self.span(node), node),
            NodeKind::Call | NodeKind::Instance => self.target(child(Part::Callee)?),
            NodeKind::Build => self.target(child(Part::Type)?),
            NodeKind::Group => self.target(child(Part::Value)?),
            NodeKind::Member
            | NodeKind::Function
            | NodeKind::Structure
            | NodeKind::Either
            | NodeKind::Alias
            | NodeKind::Constant
            | NodeKind::Global
            | NodeKind::Field
            | NodeKind::FieldValue
            | NodeKind::Variant
            | NodeKind::Variable
            | NodeKind::Slot => self.named(self.span(child(Part::Name)?), node),
            _ => None,
        }
    }

    /// What the name at `span` means. A tag and a dotted path have more than one, of
    /// which the last counts.
    fn named(&self, span: Span, node: usize) -> Option<Target> {
        let locals = &self.retained.index.locals;
        let first = locals.partition_point(|site| place(site.span) < place(span));
        if let Some(site) = locals.get(first).filter(|site| site.span == span) {
            return Some(Target::Local(site.decl));
        }
        let uses = &self.retained.index.uses;
        let resolved = &self.analysis.resolved;
        let first = uses.partition_point(|site| place(site.span) < (span.file.0, span.lo.0, 0));
        let inside = uses[first..]
            .iter()
            .take_while(|site| site.span.file == span.file && site.span.lo < span.hi);
        let inside = inside.filter(|site| site.span.hi <= span.hi);
        let is_type = self.kind(node) == NodeKind::Type;
        let mut found: Option<(u32, bool, DefId)> = None;
        for site in inside {
            let def = resolved.def(site.def);
            let is_variant = matches!(def.kind, DefKind::Variant { .. });
            // `List[Int]` is a list, and `A.B` is `B`.
            let is_better = found.is_none_or(|(hi, was_variant, _)| {
                if is_type {
                    false
                } else {
                    (site.span.hi.0, is_variant) > (hi, was_variant)
                }
            });
            if is_better {
                found = Some((site.span.hi.0, is_variant, site.def));
            }
        }
        if let Some((_, _, def)) = found {
            return Some(Target::Item(def));
        }
        if let Some(intrinsic) = Intrinsic::lookup(self.source(span)) {
            return Some(Target::Builtin(intrinsic));
        }
        self.index
            .names
            .get(&place(span))
            .copied()
            .map(Target::Item)
    }

    // ---- lilac/values ----

    fn values(&self, node: usize) -> Value {
        let mut rows = Vec::new();
        for (name, site) in self.locals_at(self.span(node).lo.0) {
            rows.push((
                site.decl.lo.0,
                json!({
                    "name": name,
                    "type": self.type_row(site.ty),
                    "declaration": self.declaration_row(Target::Local(site.decl)),
                    "changeable": is_changeable(&site),
                }),
            ));
        }
        // The nearest one first: it is declared last.
        rows.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let mut rows: Vec<Value> = rows.into_iter().map(|(_, row)| row).collect();
        for (def, ty) in self.shared_values() {
            let data = self.analysis.resolved.def(def);
            rows.push(json!({
                "name": data.name,
                "type": self.type_row(ty),
                "declaration": self.declaration_row(Target::Item(def)),
                "changeable": matches!(data.kind, DefKind::Global { .. }),
            }));
        }
        json!({ "values": rows })
    }

    fn locals_at(&self, at: u32) -> Vec<(&'a str, LocalSite)> {
        crate::complete::locals_at(self.retained, self.file, at)
    }

    /// The globals and constants that have a name here, those of this file first.
    fn shared_values(&self) -> Vec<(DefId, TypeRef)> {
        let resolved = &self.analysis.resolved;
        let Some(scope) = resolved.files.get(&self.file) else {
            return Vec::new();
        };
        let mut found: Vec<(DefId, TypeRef)> = scope
            .visible
            .values()
            .filter_map(|lookup| match lookup {
                lilac_resolve::Lookup::One(id) => Some((*id, self.shared_type(*id)?)),
                lilac_resolve::Lookup::Ambiguous(_) => None,
            })
            .collect();
        found.sort_by_key(|(id, _)| {
            let def = resolved.def(*id);
            (def.file != self.file, def.ns != self.ns, id.0)
        });
        found
    }

    fn shared_type(&self, def: DefId) -> Option<TypeRef> {
        let hir = &self.analysis.hir;
        match self.analysis.resolved.def(def).kind {
            DefKind::Global { .. } => hir.globals.get(&def).map(|global| global.ty),
            DefKind::Const { .. } => hir.consts.get(&def).map(|value| value.ty),
            _ => None,
        }
    }

    fn type_named(&self, name: &str) -> Result<TypeId, String> {
        match self.index.types.get(name) {
            Some(Some(ty)) => Ok(*ty),
            Some(None) => Err(format!("Several types are called `{name}`")),
            None => Err(format!("Nothing has the type `{name}`")),
        }
    }

    // ---- lilac/membersOf ----

    fn members(&self, name: &str) -> Value {
        let ty = match self.type_named(name) {
            Ok(ty) => ty,
            Err(why) => return json!({ "why": why }),
        };
        let mut rows = Vec::new();
        for member in self.members_of(ty).iter() {
            rows.push(json!({
                "name": self.analysis.resolved.def(member.def).name,
                "type": member.ty.map(|ty| self.type_row(ty)),
                "declaration": self.declaration_row(Target::Item(member.def)),
                "static": member.is_static,
            }));
        }
        json!({ "members": rows })
    }

    /// What a value of `ty` has, and what the type has by itself, in the order it is
    /// declared: only what this file may name.
    fn members_of(&self, ty: TypeId) -> Arc<[Member]> {
        let mut known = self
            .index
            .members
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let found = known
            .entry((self.ns, ty))
            .or_insert_with(|| self.find_members(ty).into());
        Arc::clone(found)
    }

    fn find_members(&self, ty: TypeId) -> Vec<Member> {
        let types = &self.analysis.types;
        let resolved = &self.analysis.resolved;
        let (owner, args) = match types.kind(ty) {
            TypeKind::Object(def) => (*def, &[][..]),
            TypeKind::Instance { base, args } => (*base, &args[..]),
            _ => return Vec::new(),
        };
        let layout = match self.analysis.hir.layouts.get(&ty) {
            Some(
                lilac_hir::Layout::Object { fields }
                | lilac_hir::Layout::Union { variants: fields },
            ) => &fields[..],
            _ => &[],
        };
        let mut found: Vec<Member> = resolved
            .def(owner)
            .members()
            .filter(|(name, id)| {
                let is_seen = resolved.def(*id).vis == lilac_resolve::Visibility::Public
                    || resolved.reaches(self.ns, resolved.def(*id).ns);
                is_seen && !name.starts_with('@')
            })
            .filter_map(|(name, def)| {
                let (ty, is_static) = match &resolved.def(def).kind {
                    DefKind::Field(_) => {
                        let field = layout.iter().find(|(own, _)| own == name);
                        (field.map(|(_, ty)| *ty), false)
                    }
                    DefKind::Func(decl) => {
                        let is_method = decl
                            .params
                            .first()
                            .is_some_and(lilac_ast::Param::is_receiver);
                        let sig = self.analysis.sigs.get(&def);
                        let first = sig.filter(|_| !decl.returns.is_empty());
                        let first = first.and_then(|sig| sig.returns.first());
                        let first = first.and_then(|ty| types.find_substituted(*ty, args));
                        (first, !is_method)
                    }
                    DefKind::Variant { .. } => (Some(TypeRef::value(ty)), true),
                    DefKind::Const { .. } => (self.shared_type(def), true),
                    _ => return None,
                };
                Some(Member { def, ty, is_static })
            })
            .collect();
        found.sort_by_key(|member| place(resolved.def(member.def).span));
        found
    }

    /// The text of the first piece in `node` that is in none of its children and is a mark or
    /// a word: the sign of `a + b`.
    fn sign(&self, node: usize) -> Option<&'a str> {
        let left = self.child(node, Part::Left)?;
        let from = self.tree().nodes[left].end as usize;
        let to = self.tree().nodes[node].end as usize;
        let mut pieces = self.tree().pieces[from..to].iter();
        let piece =
            pieces.find(|piece| !matches!(piece.kind, PieceKind::Comment | PieceKind::Doc))?;
        self.view.text.get(piece.start as usize..piece.end as usize)
    }
}

/// A parameter's name. The syntax tree has none for `self`.
fn name_of(param: &lilac_ast::Param) -> &str {
    if param.name.is_empty() && param.is_receiver() {
        "self"
    } else {
        &param.name
    }
}

/// The text of a type without the namespaces: `List[Int]`.
fn short(full: &str) -> String {
    // A very long one is cut.
    let (full, cut) = match full.strip_suffix("...") {
        Some(full) => (full, "..."),
        None => (full, ""),
    };
    let mut text = String::with_capacity(full.len());
    let mut word = 0;
    for letter in full.chars() {
        if letter == '.' {
            text.truncate(word);
            continue;
        }
        text.push(letter);
        if !(letter.is_alphanumeric() || letter == '_' || letter == '@') {
            word = text.len();
        }
    }
    text + cut
}

/// Whether the variable may be given another value.
fn is_changeable(site: &LocalSite) -> bool {
    !site.is_fixed && !site.ty.is_readonly
}

struct Member {
    def: DefId,
    /// A field's own, what a function gives first.
    ty: Option<TypeRef>,
    /// Whether the type has it, and not each value.
    is_static: bool,
}
