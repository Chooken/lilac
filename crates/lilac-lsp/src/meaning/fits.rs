//! What could stand where a value is (`lilac/fits`), and where a value could go
//! (`lilac/slots`).

use lilac_ast::Param;
use lilac_resolve::{DefId, DefKind, Lookup};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::Span;
use lilac_tree::{NodeKind, Part};
use lilac_ty::{TypeId, TypeKind, TypeRef};
use serde_json::{json, Value};

use super::{Asked, Target};

/// How many come when nobody says how many.
const MOST: u64 = 50;
/// How many fields lead from a variable to a value at most.
const DEEPEST: usize = 2;

/// What is wanted at a place.
#[derive(Clone, Debug, Default)]
pub(super) struct Wanted {
    /// A value of one of these types.
    pub types: Vec<TypeRef>,
    /// Whether every value will do, as in a text.
    pub is_any: bool,
    /// Whether the place is behind a `ref` that is there already.
    is_behind_ref: bool,
    /// What the parameter, the field or the variable there is called.
    name: Option<String>,
}

/// How a value fits, the closest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Fit {
    /// It has the type.
    Same,
    /// It changes by itself (`@conversion`).
    Converted,
    /// It has the type for the right generic arguments.
    Generic,
    /// `as` changes it (`@cast`).
    Cast,
}

/// Something that could stand at a place.
struct Candidate {
    /// What to write there, with `{}` for each value it wants.
    code: String,
    fit: Fit,
    /// Its own type. None for that of a generic function.
    ty: Option<TypeRef>,
    /// The type to name behind `as`.
    cast: Option<TypeRef>,
    target: Target,
    /// Its last name.
    name: String,
    /// The higher, the further away ([`Asked::score`]).
    far: i32,
}

/// What makes something further away or closer, added up. The numbers are measured, not
/// felt: `tests/meaning_on_projects.rs` asks for every value in real files what could stand
/// there, and looks where in the list the one is that does. These were found on half of
/// Waffle's files and checked on the other half (`docs/code-api-plan.md`, "Meaning").
mod far {
    /// For each variable that is declared closer to the place.
    pub const NEAR: i32 = 1;
    /// A part of a variable, and for each step further in.
    pub const FIELD: i32 = 14;
    pub const DEEPER: i32 = 6;
    /// What a method of a variable gives, on top of what a part is.
    pub const METHOD: i32 = 10;
    /// For each variant declared before it.
    pub const VARIANT: i32 = 1;
    pub const OWN_CONSTANT: i32 = 6;
    pub const SHARED: i32 = 14;
    pub const FUNCTION: i32 = 18;
    pub const MAKER: i32 = 22;
    pub const OTHER_FILE: i32 = 8;
    pub const LIBRARY: i32 = 10;
    pub const CONVERTED: i32 = 20;
    pub const CAST: i32 = 40;
    /// It is called like the parameter, the field or the variable that wants it.
    pub const SAME_NAME: i32 = -20;
    /// A variable that nothing uses yet: it was made for something.
    pub const UNUSED: i32 = -20;
    /// The function around names it already, alone or with what leads to it.
    pub const USED: i32 = -10;
    pub const USED_WHOLE: i32 = -6;
    /// For each time that twice as many places in the project name it.
    pub const POPULAR: i32 = -1;
    /// It stands on the other side already, or in the same call.
    pub const BESIDE: i32 = 16;
}

/// What the function around a place says already.
#[derive(Default)]
struct Said<'a> {
    /// The names in it, but for those that are declared there.
    names: HashSet<&'a str>,
    /// The members and calls in it, without what is in the brackets.
    paths: HashSet<&'a str>,
    /// The other values of the same operator or call.
    beside: Vec<&'a str>,
}

impl Asked<'_> {
    /// What is wanted where `node` is.
    pub(super) fn wanted(&self, node: usize) -> Wanted {
        if !super::is_value(self.kind(node)) {
            return Wanted::default();
        }
        // Brackets say nothing.
        let mut outer = node;
        while self.kind(self.parent(outer)) == NodeKind::Group {
            outer = self.parent(outer);
        }
        let (part, parent) = (self.part(outer), self.parent(outer));
        if matches!(
            part,
            Part::Name | Part::Type | Part::Callee | Part::GenericArgument | Part::Target
        ) {
            return Wanted::default();
        }

        let mut wanted = Wanted {
            name: self.wanted_name(outer, part, parent),
            ..Wanted::default()
        };
        let slot = self.index.slot_at(self.read_span(self.unwrapped(node)));
        if let Some(slot) = slot.filter(|slot| slot.is_declared) {
            let types = &self.analysis.types;
            wanted.is_any = matches!(types.kind(slot.want.id), TypeKind::FormatArgs { .. });
            wanted.types.push(slot.want);
            return wanted;
        }
        match self.kind(parent) {
            NodeKind::Reference => {
                let around = self.wanted(parent);
                wanted.types = around.types;
                wanted.name = around.name;
                wanted.is_behind_ref = true;
                return wanted;
            }
            NodeKind::Binary => {
                wanted.types = self.operand(outer, part, parent);
                if !wanted.types.is_empty() {
                    return wanted;
                }
            }
            NodeKind::Hole => {
                wanted.is_any = true;
                return wanted;
            }
            NodeKind::Not => {
                wanted.types.extend(self.condition_type());
                return wanted;
            }
            _ if part == Part::Condition => {
                wanted.types.extend(self.condition_type());
                return wanted;
            }
            _ => {}
        }
        wanted.types.extend(slot.map(|slot| slot.want));
        wanted
    }

    /// What `@condition` calls the answer to a question, `Bool` in `Standard`.
    fn condition_type(&self) -> Option<TypeRef> {
        let alias = self.analysis.resolved.condition_types.first()?;
        self.analysis.types.alias(*alias).map(TypeRef::value)
    }

    /// What the operator `parent` takes at `part`, next to what is on its other side.
    fn operand(&self, node: usize, part: Part, parent: usize) -> Vec<TypeRef> {
        let Some(sign) = self.sign(parent) else {
            return Vec::new();
        };
        if matches!(sign, "and" | "or") {
            return self.condition_type().into_iter().collect();
        }
        let is_left = part == Part::Left;
        let other = self.child(parent, if is_left { Part::Right } else { Part::Left });
        let other = other.and_then(|other| self.type_of(other)?.ok());
        let hook = match sign {
            "+" => "@add",
            "-" => "@sub",
            "*" => "@mul",
            "/" => "@div",
            "%" => "@mod",
            "<" => "@less_than",
            "<=" => "@less_than_or_equal",
            ">" => "@greater_than",
            ">=" => "@greater_than_or_equal",
            // A literal on the other side takes the type of this one.
            _ => {
                let own = self.type_of(node).and_then(Result::ok);
                let mut both: Vec<TypeRef> = other.into_iter().chain(own).collect();
                if both.len() == 2 && self.is_literal(parent, !is_left) {
                    both.remove(0);
                }
                return both.into_iter().map(TypeRef::deref).take(1).collect();
            }
        };
        let Some(other) = other else {
            return self
                .type_of(node)
                .and_then(Result::ok)
                .into_iter()
                .collect();
        };
        let out = self.index.slot_at(self.read_span(parent));
        let out = out.filter(|slot| slot.is_declared).map(|slot| slot.want.id);
        let (own, others) = if is_left { (0, 1) } else { (1, 0) };
        let rules = self.analysis.hir.meaning.rules.iter();
        let rules = rules.filter(|rule| rule.name == hook && rule.params.len() == 2);
        let rules: Vec<_> = rules
            .filter(|rule| rule.params[others].id == other.id)
            .collect();
        let is_wanted = |rule: &&&lilac_hir::HookRule| Some(rule.out.id) == out;
        let mut found: Vec<TypeRef> = rules
            .iter()
            .filter(is_wanted)
            .map(|rule| rule.params[own].deref())
            .collect();
        if found.is_empty() {
            found = rules.iter().map(|rule| rule.params[own].deref()).collect();
        }
        // The same type on both sides is what is mostly meant.
        found.sort_by_key(|ty| (ty.id != other.id, ty.id.0));
        found.dedup();
        found
    }

    /// Whether the left or the right side of `binary` is written as a literal.
    fn is_literal(&self, binary: usize, is_left: bool) -> bool {
        let part = if is_left { Part::Left } else { Part::Right };
        let side = self.child(binary, part);
        side.is_some_and(|side| {
            matches!(
                self.kind(side),
                NodeKind::Number | NodeKind::Text | NodeKind::Character
            )
        })
    }

    fn wanted_name(&self, outer: usize, part: Part, parent: usize) -> Option<String> {
        match (self.kind(parent), part) {
            (NodeKind::Call, Part::Argument) => {
                let arguments = self.tree().children(parent);
                let mut arguments = arguments.filter(|child| self.part(*child) == Part::Argument);
                let at = arguments.position(|child| child == outer)?;
                let Some(Target::Item(def)) = self.target(parent) else {
                    return None;
                };
                let data = self.analysis.resolved.def(def);
                let DefKind::Func(decl) = &data.kind else {
                    // What a variant holds goes by the variant's name.
                    return Some(data.name.clone());
                };
                // A method called on a value has it before the brackets.
                let mut params = decl.params.iter().filter(|param| !param.is_receiver());
                params.nth(at).map(|param| param.name.clone())
            }
            (NodeKind::FieldValue | NodeKind::Variable | NodeKind::Constant, Part::Value) => {
                let name = self.name_node(parent)?;
                Some(self.text(name).to_owned())
            }
            (NodeKind::Assign, Part::Value) => {
                let target = self.child(parent, Part::Target)?;
                let text = self.text(target);
                Some(text.rsplit('.').next().unwrap_or(text).to_owned())
            }
            _ => None,
        }
    }

    /// Whether a value of type `from` can stand where `wanted` is, and how. Of a place
    /// that is changed there, it has to be the very type.
    fn fit(&self, from: TypeRef, wanted: &Wanted) -> Option<(Fit, TypeRef)> {
        if wanted.is_any {
            let is_text = !self.analysis.types.is_opaque_ref(from);
            return is_text.then_some((Fit::Same, from.deref()));
        }
        let mut best: Option<(Fit, TypeRef)> = None;
        for want in &wanted.types {
            let fit = if from.id == want.id {
                Fit::Same
            } else if want.is_ref && !want.is_readonly {
                continue;
            } else if let Some(fit) = self.index.changed(from.id, want.id) {
                fit
            } else {
                continue;
            };
            if best.is_none_or(|(known, _)| fit < known) {
                best = Some((fit, *want));
            }
        }
        best
    }

    /// Whether a generic function that gives `out` can give what is wanted.
    fn generic_fit(&self, out: TypeRef, wanted: &Wanted) -> Option<(Fit, TypeRef)> {
        let types = &self.analysis.types;
        let want = wanted.types.iter().find(|want| {
            // One that gives whatever it is given fits everywhere, which says nothing.
            !matches!(types.kind(out.id), TypeKind::Param { .. })
                && self.matches(out.id, want.id, &mut HashMap::default())
        });
        want.map(|want| (Fit::Generic, *want))
    }

    fn matches(&self, open: TypeId, ty: TypeId, given: &mut HashMap<u32, TypeId>) -> bool {
        let types = &self.analysis.types;
        if open == ty {
            return true;
        }
        match (types.kind(open), types.kind(ty)) {
            (TypeKind::Param { index, .. }, _) => *given.entry(*index).or_insert(ty) == ty,
            (
                TypeKind::Instance { base, args },
                TypeKind::Instance {
                    base: other,
                    args: others,
                },
            ) => {
                base == other
                    && args.len() == others.len()
                    && args
                        .iter()
                        .zip(others)
                        .all(|(arg, other)| self.matches(arg.id, other.id, given))
            }
            _ => false,
        }
    }

    // ---- lilac/fits ----

    /// What could stand at `node`, the closest first.
    pub(super) fn fits(&self, node: usize, most: Option<u64>) -> Value {
        let wanted = self.wanted(node);
        if wanted.types.is_empty() && !wanted.is_any {
            let why = if super::is_value(self.kind(node)) {
                self.error_at(node).map_or(
                    "The code around it doesn't say what it wants here".to_owned(),
                    str::to_owned,
                )
            } else {
                "No value stands here".to_owned()
            };
            return json!({ "why": why });
        }
        let found = self.candidates(node, &wanted);
        let count = found.len();
        let most = usize::try_from(most.unwrap_or(MOST)).unwrap_or(usize::MAX);
        let rows: Vec<Value> = found
            .into_iter()
            .take(most)
            .map(|candidate| {
                let ty = candidate.ty.or(candidate.cast);
                json!({
                    "code": candidate.code,
                    "fit": match candidate.fit {
                        Fit::Same => "same",
                        Fit::Generic => "generic",
                        Fit::Converted => "converted",
                        Fit::Cast => "cast",
                    },
                    "type": ty.map(|ty| self.type_row(ty)),
                    "declaration": self.declaration_row(candidate.target),
                })
            })
            .collect();
        let wanted: Vec<usize> = wanted.types.iter().map(|ty| self.type_row(*ty)).collect();
        json!({ "wanted": wanted, "fits": rows, "count": count })
    }

    /// Everything with a name here that fits, in order.
    fn candidates(&self, node: usize, wanted: &Wanted) -> Vec<Candidate> {
        let mut found = Vec::new();
        let at = self.span(node).lo.0;
        let said = self.said_around(node);
        let locals = self.locals_at(at);
        let own_type = crate::complete::own_type_at(self.retained, self.file, at);
        let own_name = self.declared_around(node);

        // Those of a scope further in are declared later.
        let mut near: Vec<_> = locals
            .iter()
            .filter(|(_, site)| Some(site.decl.lo) != own_name.map(|name| name.lo))
            .collect();
        near.sort_by_key(|(_, site)| std::cmp::Reverse(site.decl.lo.0));
        for (rank, (name, site)) in near.into_iter().enumerate() {
            let rank = i32::try_from(rank.min(8)).unwrap_or(8);
            let far = rank * far::NEAR;
            let target = Target::Local(site.decl);
            self.add(&mut found, wanted, (*name).to_owned(), site.ty, target, far);
            let far = far::FIELD + if *name == "self" { 0 } else { far };
            self.add_members(&mut found, wanted, name, site.ty, far, 1);
        }

        if let Some(owner) = own_type {
            self.add_own_names(&mut found, wanted, owner);
        }
        for want in &wanted.types {
            self.add_makers(&mut found, wanted, want.id);
        }
        for (def, ty) in self.shared_values() {
            let far = far::SHARED + self.distance(def);
            let name = self.analysis.resolved.def(def).name.clone();
            self.add(&mut found, wanted, name, ty, Target::Item(def), far);
        }
        if !wanted.is_any {
            self.add_functions(&mut found, wanted);
        }

        for candidate in &mut found {
            candidate.far += self.closeness(candidate, wanted, &said);
        }
        found.sort_by(|a, b| (a.far, a.fit, &a.code).cmp(&(b.far, b.fit, &b.code)));
        let mut seen = lilac_span::hash::HashSet::default();
        found.retain(|candidate| seen.insert(candidate.code.clone()));
        found
    }

    /// What its name, its fit and the code around it say of a candidate.
    fn closeness(&self, candidate: &Candidate, wanted: &Wanted, said: &Said) -> i32 {
        let mut far = match candidate.fit {
            Fit::Same | Fit::Generic => 0,
            Fit::Converted => far::CONVERTED,
            Fit::Cast => far::CAST,
        };
        let is_name = |name: &String| name.eq_ignore_ascii_case(&candidate.name);
        if wanted.name.as_ref().is_some_and(is_name) {
            far += far::SAME_NAME;
        }
        let name = candidate.name.as_str();
        let path = head(&candidate.code);
        if said.names.contains(name) {
            far += far::USED;
        } else if matches!(candidate.target, Target::Local(_)) && path == name {
            far += far::UNUSED;
        }
        if path != name && said.paths.contains(path) {
            far += far::USED_WHOLE;
        }
        if said.beside.contains(&path) {
            far += far::BESIDE;
        }
        if let Target::Item(def) = candidate.target {
            let count = self.index.counts.get(&def).copied().unwrap_or(0);
            far += far::POPULAR * i32::try_from((count + 1).ilog2()).unwrap_or(0);
        }
        far
    }

    fn add(
        &self,
        found: &mut Vec<Candidate>,
        wanted: &Wanted,
        code: String,
        ty: TypeRef,
        target: Target,
        far: i32,
    ) {
        let Some((fit, want)) = self.fit(ty, wanted) else {
            return;
        };
        self.push(found, wanted, code, (fit, want), Some(ty), target, far);
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        &self,
        found: &mut Vec<Candidate>,
        wanted: &Wanted,
        mut code: String,
        (fit, want): (Fit, TypeRef),
        ty: Option<TypeRef>,
        target: Target,
        far: i32,
    ) {
        let needs_ref = want.is_ref && !want.is_readonly && !wanted.is_behind_ref;
        // What can't be changed is no place for a `ref`.
        let is_fixed = ty.is_some_and(|ty| ty.is_readonly)
            || matches!(target, Target::Local(decl)
                if self.local_site(decl).is_some_and(|site| site.is_fixed));
        if (needs_ref || (want.is_ref && !want.is_readonly)) && is_fixed {
            return;
        }
        let name = match target {
            Target::Item(def) => self.analysis.resolved.def(def).name.clone(),
            Target::Local(decl) => self.source(decl).to_owned(),
            Target::Builtin(_) => String::new(),
        };
        if needs_ref {
            code.insert_str(0, "ref ");
        }
        if fit == Fit::Cast {
            code.push_str(" as ");
            code.push_str(&super::short(&self.analysis.types.display(want.id)));
        }
        found.push(Candidate {
            code,
            fit,
            ty,
            cast: Some(want),
            target,
            name,
            far,
        });
    }

    /// The fields of the value `code`, and the functions of its type that take it.
    fn add_members(
        &self,
        found: &mut Vec<Candidate>,
        wanted: &Wanted,
        code: &str,
        ty: TypeRef,
        far: i32,
        depth: usize,
    ) {
        for member in self.members_of(ty.id).iter() {
            if member.is_static {
                continue;
            }
            let Some(own) = member.ty else { continue };
            let data = self.analysis.resolved.def(member.def);
            let own = own.with_readonly(ty.is_readonly && own.is_ref || own.is_readonly);
            let code = format!("{code}.{}", data.name);
            let target = Target::Item(member.def);
            if let DefKind::Func(decl) = &data.kind {
                if wanted.is_any || decl.failures.is_some() || decl.never {
                    continue;
                }
                let code = call_code(&code, &decl.params[1..]);
                let far = far + far::METHOD;
                self.add(found, wanted, code, own, target, far);
                continue;
            }
            self.add(found, wanted, code.clone(), own, target, far);
            if depth < DEEPEST {
                self.add_members(found, wanted, &code, own, far + far::DEEPER, depth + 1);
            }
        }
    }

    /// The constants and functions that a type's own functions name alone.
    fn add_own_names(&self, found: &mut Vec<Candidate>, wanted: &Wanted, owner: DefId) {
        let resolved = &self.analysis.resolved;
        let Some(ty) = self.analysis.types.object(owner) else {
            return;
        };
        for member in self.members_of(ty).iter() {
            let data = resolved.def(member.def);
            let (Some(own), true) = (member.ty, data.is_own_name()) else {
                continue;
            };
            let target = Target::Item(member.def);
            if let DefKind::Func(decl) = &data.kind {
                if wanted.is_any || decl.failures.is_some() || decl.never {
                    continue;
                }
                let code = call_code(&data.name, &decl.params);
                let far = far::FUNCTION;
                self.add(found, wanted, code, own, target, far);
            } else {
                let far = far::OWN_CONSTANT;
                self.add(found, wanted, data.name.clone(), own, target, far);
            }
        }
    }

    /// The variants of the wanted type, and its own functions that make one.
    fn add_makers(&self, found: &mut Vec<Candidate>, wanted: &Wanted, want: TypeId) {
        let resolved = &self.analysis.resolved;
        if wanted
            .types
            .iter()
            .any(|want| want.is_ref && !want.is_readonly)
        {
            return;
        }
        for (rank, member) in self.members_of(want).iter().enumerate() {
            let data = resolved.def(member.def);
            let is_it = member.is_static && member.ty.is_some_and(|ty| ty.id == want && !ty.is_ref);
            if !is_it {
                continue;
            }
            let rank = i32::try_from(rank.min(8)).unwrap_or(8);
            let (code, far) = match &data.kind {
                DefKind::Variant { payload, .. } => {
                    let hole = if payload.is_some() { "({})" } else { "" };
                    (format!(".{}{hole}", data.name), far::VARIANT * rank)
                }
                DefKind::Func(decl) if decl.failures.is_none() && !decl.never => {
                    let code = call_code(&format!(".{}", data.name), &decl.params);
                    (code, far::MAKER)
                }
                DefKind::Const { .. } => {
                    let Some(owner) = data.parent.filter(|owner| self.has_name(*owner)) else {
                        continue;
                    };
                    let owner = &resolved.def(owner).name;
                    (format!("{owner}.{}", data.name), far::MAKER)
                }
                _ => continue,
            };
            let target = Target::Item(member.def);
            self.add(found, wanted, code, TypeRef::value(want), target, far);
        }
    }

    /// Whether the file can name `def` by its name alone.
    fn has_name(&self, def: DefId) -> bool {
        let resolved = &self.analysis.resolved;
        let found = resolved.lookup(self.file, &resolved.def(def).name);
        matches!(found, Some(Lookup::One(found)) if *found == def)
    }

    fn add_functions(&self, found: &mut Vec<Candidate>, wanted: &Wanted) {
        let resolved = &self.analysis.resolved;
        let Some(scope) = resolved.files.get(&self.file) else {
            return;
        };
        for lookup in scope.visible.values() {
            let Lookup::One(def) = lookup else { continue };
            let data = resolved.def(*def);
            let DefKind::Func(decl) = &data.kind else {
                continue;
            };
            if decl.failures.is_some() || decl.never || decl.returns.is_empty() {
                continue;
            }
            let sig = self.analysis.sigs.get(def);
            let Some(out) = sig.and_then(|sig| sig.returns.first()).copied() else {
                continue;
            };
            let is_open = self.analysis.types.contains_param(out.id);
            let fit = if is_open {
                self.generic_fit(out, wanted)
            } else {
                self.fit(out, wanted)
            };
            let Some(fit) = fit else { continue };
            let code = call_code(&data.name, &decl.params);
            let far = far::FUNCTION + self.distance(*def);
            let ty = (!is_open).then_some(out);
            self.push(found, wanted, code, fit, ty, Target::Item(*def), far);
        }
    }

    /// How far away the file of `def` is.
    fn distance(&self, def: DefId) -> i32 {
        let resolved = &self.analysis.resolved;
        let data = resolved.def(def);
        if data.file == self.file {
            0
        } else if resolved.origin(data.ns) == resolved.origin(self.ns) {
            far::OTHER_FILE
        } else {
            far::LIBRARY
        }
    }

    /// The name that `node` declares, the first of several.
    fn name_node(&self, node: usize) -> Option<usize> {
        let slot = self.tree().children(node);
        // What a function takes is none of its own.
        let is_own =
            |child: &usize| self.kind(*child) == NodeKind::Slot && self.part(*child) == Part::Item;
        let mut slot = slot.filter(is_own);
        let own = self.child(node, Part::Name);
        own.or_else(|| self.child(slot.next()?, Part::Name))
    }

    /// The variable whose value `node` is in, which has none yet.
    fn declared_around(&self, node: usize) -> Option<Span> {
        let mut around = node;
        while around != 0 {
            if self.kind(around) == NodeKind::Variable {
                return self.name_node(around).map(|name| self.span(name));
            }
            if self.kind(around) == NodeKind::Block {
                return None;
            }
            around = self.parent(around);
        }
        None
    }

    /// What the function around `node` says, without `node` itself.
    fn said_around(&self, node: usize) -> Said<'_> {
        let mut function = node;
        while function != 0 && self.kind(function) != NodeKind::Function {
            function = self.parent(function);
        }
        let end = self.tree().nodes[function].next as usize;
        let inside = self.tree().nodes[node].next as usize;
        let mut said = Said::default();
        for other in (function..end).filter(|other| !(node..inside).contains(other)) {
            match self.kind(other) {
                NodeKind::Name => {
                    let is_member = self.kind(self.parent(other)) == NodeKind::Member;
                    if self.part(other) != Part::Name || is_member {
                        said.names.insert(self.text(other));
                    }
                }
                NodeKind::Member => {
                    said.paths.insert(self.text(other));
                }
                _ => {}
            }
        }
        let around = self.parent(node);
        if matches!(self.kind(around), NodeKind::Binary | NodeKind::Call) {
            let others = self.tree().children(around).filter(|other| *other != node);
            said.beside = others.map(|other| head(self.text(other))).collect();
        }
        said
    }

    // ---- lilac/slots ----

    /// Every place in the file that a value of the type `name` can stand at.
    pub(super) fn slots(&self, name: &str) -> Value {
        let ty = match self.type_named(name) {
            Ok(ty) => ty,
            Err(why) => return json!({ "why": why }),
        };
        let from = TypeRef::value(ty);
        let mut rows = Vec::new();
        for node in 1..self.tree().nodes.len() {
            let wanted = self.wanted(node);
            // A `ref` wants a variable, which a type alone isn't.
            if let Some((fit, _)) = self.fit(from, &wanted) {
                let number = match fit {
                    Fit::Same => 0,
                    Fit::Converted => 1,
                    Fit::Generic => 2,
                    Fit::Cast => 3,
                };
                rows.push(json!([self.view.ids[node], number]));
            }
        }
        json!({ "slots": rows })
    }
}

impl super::Index {
    /// Whether a value of type `from` can be changed to `to`.
    fn changed(&self, from: TypeId, to: TypeId) -> Option<Fit> {
        self.changes.get(&(from, to)).map(
            |is_cast| {
                if *is_cast {
                    Fit::Cast
                } else {
                    Fit::Converted
                }
            },
        )
    }
}

/// A call of `name` with a hole for each of `params`.
fn call_code(name: &str, params: &[Param]) -> String {
    let holes = vec!["{}"; params.len()].join(", ");
    format!("{name}({holes})")
}

/// `code` up to its first bracket, and without a `ref` before it.
fn head(code: &str) -> &str {
    let code = code.strip_prefix("ref ").unwrap_or(code);
    code.split(['(', '[']).next().unwrap_or(code)
}
