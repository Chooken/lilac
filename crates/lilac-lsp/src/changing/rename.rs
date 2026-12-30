//! Another name for something, wherever it is named (`textDocument/rename`, `lilac/rename`).
//!
//! A rename is right when each name still leads to what it led to. So nothing else may have the new name where
//! the renamed thing is named, and the new name may not hide something that is named so there.

use std::path::{Path, PathBuf};

use lilac_hir::{HirProgram, LocalSite};
use lilac_resolve::{DefId, DefKind, Lookup, Resolved, Segment};
use lilac_span::hash::HashMap;
use lilac_span::{FileId, Span};
use lilac_tree::{NodeKind, Part, Tree};

use super::edits::is_name;
use super::text::Code;
use crate::docs;
use crate::index::Retained;
use crate::navigate::{reference_spans, Target};
use crate::roots::url_to_path;

/// The places that get the new name, by file and in order.
pub struct Renamed {
    pub places: Vec<(FileId, Vec<Span>)>,
    /// Where the name stands in code that this build leaves out, so nobody knows what it means there.
    pub unseen: Vec<Span>,
}

/// The files that are looked at, each read once.
struct Files<'a> {
    retained: &'a Retained,
    trees: HashMap<FileId, Tree>,
}

impl Files<'_> {
    fn code(&mut self, file: FileId) -> Option<Code<'_>> {
        let text = &self.retained.session.source_map.file(file)?.src;
        let tree = self.trees.entry(file).or_insert_with(|| Tree::read(text));
        Some(Code::new(text, tree))
    }
}

/// Whether the name `node` stands for itself, and isn't one of something: no field behind a `.`, and no
/// name in a declaration or a `{ … }`.
fn is_bare(code: &Code, node: usize) -> bool {
    if !matches!(code.kind(node), NodeKind::Name | NodeKind::Type) {
        return false;
    }
    let around = code.kind(code.parent(node));
    code.part(node) != Part::Name && !matches!(around, NodeKind::Using)
}

fn is_in(span: Span, around: Span) -> bool {
    span.file == around.file && around.lo <= span.lo && span.hi <= around.hi
}

/// Where `target` gets the name `new`, or why it can't have it.
pub fn rename(
    retained: &Retained,
    home: Option<&Path>,
    target: Target,
    new: &str,
    libraries: &[(String, PathBuf)],
) -> Result<Renamed, String> {
    if !is_name(new) {
        return Err(format!("`{new}` can't be a name"));
    }
    let analysis = retained
        .session
        .analysis()
        .ok_or("no check has read it yet")?;
    let resolved = &analysis.resolved;
    let mut spans = renamable(retained, home, target, libraries)?;
    let old = match target {
        Target::Item(def) => resolved.def(def).name.clone(),
        Target::Local(decl) | Target::Alias(decl) => {
            source(retained, decl).unwrap_or_default().to_owned()
        }
    };
    // Only a name spelled out is renamed (a `.Variant` tag also records its enum).
    spans.retain(|span| source(retained, *span) == Some(&old));
    // The word says that a function belongs to its type's values.
    if old == "self" || new == "self" {
        return Err("`self` is a name that means something by itself".to_owned());
    }
    if old == new {
        return Ok(Renamed {
            places: Vec::new(),
            unseen: Vec::new(),
        });
    }

    let mut files = Files {
        retained,
        trees: HashMap::default(),
    };
    match target {
        Target::Local(decl) => check_local(&mut files, decl, new)?,
        Target::Item(def) => {
            check_item(&analysis.hir, resolved, def, new)?;
            check_uses(&mut files, resolved, def, new, &spans)?;
        }
        Target::Alias(decl) => check_bare(&mut files, new, &spans, decl.file)?,
    }
    if let Target::Item(def) = target {
        spans.extend(doc_places(retained, resolved, def, &old));
    }
    spans.sort_by_key(|span| (span.file.0, span.lo.0));
    spans.dedup();

    let mut places: Vec<(FileId, Vec<Span>)> = Vec::new();
    for span in &spans {
        match places.last_mut() {
            Some((file, own)) if *file == span.file => own.push(*span),
            _ => places.push((span.file, vec![*span])),
        }
    }
    let unseen = unseen(&mut files, resolved, &old, &spans);
    Ok(Renamed { places, unseen })
}

fn source(retained: &Retained, span: Span) -> Option<&str> {
    let file = retained.session.source_map.file(span.file)?;
    file.src.get(span.lo.0 as usize..span.hi.0 as usize)
}

/// The places that name `target`, or why it is refused.
pub fn renamable(
    retained: &Retained,
    home: Option<&Path>,
    target: Target,
    libraries: &[(String, PathBuf)],
) -> Result<Vec<Span>, String> {
    if let Target::Item(def) = target {
        let info = retained.index.defs.get(&def).ok_or("unknown definition")?;
        if info.kind == "hook" || info.name.starts_with('@') {
            return Err(format!("`{}` is a hook; its name is fixed", info.name));
        }
    }
    let spans = reference_spans(retained, target);
    let home = home.and_then(|path| library_of(path, libraries));
    for span in &spans {
        let Some(path) = retained.file_uris.get(&span.file).and_then(url_to_path) else {
            return Err("it is defined by the compiler".to_owned());
        };
        if let Some(library) = library_of(&path, libraries) {
            if home.as_deref() != Some(library.as_str()) {
                return Err(format!("it is used in the library `{library}`"));
            }
        }
    }
    Ok(spans)
}

/// The mounted library holding `path`, by name.
fn library_of(path: &Path, libraries: &[(String, PathBuf)]) -> Option<String> {
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let path = canonical(path);
    libraries
        .iter()
        .find(|(_, dir)| path.starts_with(canonical(dir)))
        .map(|(name, _)| name.clone())
}

fn taken(new: &str) -> String {
    format!("there is a `{new}` already")
}

/// Whether the local declared at `decl` may be called `new`.
fn check_local(files: &mut Files, decl: Span, new: &str) -> Result<(), String> {
    let locals = &files.retained.index.locals;
    let own = locals
        .iter()
        .find(|site| site.decl == decl)
        .ok_or("it isn't known")?;
    let scope = own.scope;
    let is_other = |site: &&LocalSite| {
        site.span == site.decl && site.decl != decl && site.decl.file == decl.file
    };
    let others: Vec<Span> = locals
        .iter()
        .filter(is_other)
        .filter(|site| is_in(site.decl, scope) || is_in(decl, site.scope))
        .map(|site| site.decl)
        .collect();
    if others
        .iter()
        .any(|other| source(files.retained, *other) == Some(new))
    {
        return Err(taken(new));
    }
    // A function, a constant or a type of that name, used where this would hide it.
    let code = files.code(decl.file).ok_or("it can't be read")?;
    let hidden = (1..code.tree.nodes.len()).any(|node| {
        let (start, end) = code.place(node);
        let is_there = scope.lo.0 as usize <= start && end <= scope.hi.0 as usize;
        is_there && is_bare(&code, node) && head(code.of(node)) == new
    });
    if hidden {
        return Err(taken(new));
    }
    Ok(())
}

/// What a path or a type begins with.
fn head(text: &str) -> &str {
    let end = text.find(|letter: char| !(letter.is_alphanumeric() || letter == '_'));
    &text[..end.unwrap_or(text.len())]
}

/// Whether what `def` stands beside leaves the name `new` free.
fn check_item(hir: &HirProgram, resolved: &Resolved, def: DefId, new: &str) -> Result<(), String> {
    let own = resolved.def(def);
    if hir.roots.contains(&def) {
        return Err("the program begins with it".to_owned());
    }
    if let DefKind::Func(func) = &own.kind {
        if func.is_export || func.assembly.is_some() || func.is_extern && func.link_name.is_none() {
            return Err("other languages know it by this name".to_owned());
        }
    }
    let is_taken = match own.parent {
        Some(parent) => resolved.member(parent, new).is_some(),
        None => resolved.namespaces[own.ns.0 as usize]
            .items
            .contains_key(new),
    };
    if is_taken || own.generic_params.iter().any(|param| param == new) {
        return Err(taken(new));
    }
    Ok(())
}

/// Whether each use of `def` would still lead to it, and each use of the name `new` to what it leads to now.
fn check_uses(
    files: &mut Files,
    resolved: &Resolved,
    def: DefId,
    new: &str,
    spans: &[Span],
) -> Result<(), String> {
    let mut by_file: Vec<FileId> = spans.iter().map(|span| span.file).collect();
    by_file.sort_unstable_by_key(|file| file.0);
    by_file.dedup();
    for file in &by_file {
        let own: Vec<Span> = spans
            .iter()
            .copied()
            .filter(|span| span.file == *file)
            .collect();
        check_bare(files, new, &own, *file)?;
    }

    let own = resolved.def(def);
    if let Some(parent) = own.parent {
        // In its own type's functions it goes by its name alone.
        if own.is_own_name() {
            let around = resolved.def(parent).span;
            let code = files.code(around.file).ok_or("it can't be read")?;
            let is_there = |node: usize| {
                let (start, end) = code.place(node);
                around.lo.0 as usize <= start && end <= around.hi.0 as usize
            };
            let mut nodes = 1..code.tree.nodes.len();
            if nodes
                .any(|node| is_there(node) && is_bare(&code, node) && head(code.of(node)) == new)
            {
                return Err(taken(new));
            }
        }
        return Ok(());
    }
    // Every file that sees it now sees the new name too, where another one may be.
    for (file, scope) in &resolved.files {
        let sees = |name: &str| scope.visible.get(name);
        let is_own = match sees(&own.name) {
            Some(Lookup::One(found)) => *found == def,
            Some(Lookup::Ambiguous(_)) => true,
            None => false,
        };
        if !is_own || sees(new).is_none() && !scope.aliases.contains_key(new) {
            continue;
        }
        let code = files.code(*file).ok_or("it can't be read")?;
        let is_used = (1..code.tree.nodes.len())
            .any(|node| is_bare(&code, node) && head(code.of(node)) == new);
        if is_used || by_file.contains(file) {
            return Err(taken(new));
        }
    }
    Ok(())
}

/// Whether a local called `new` hides what is named at `spans` in `file`, or an alias.
fn check_bare(files: &mut Files, new: &str, spans: &[Span], file: FileId) -> Result<(), String> {
    let retained = files.retained;
    let locals = retained.index.locals.iter();
    let scopes: Vec<Span> = locals
        .filter(|site| {
            site.decl == site.span
                && site.decl.file == file
                && source(retained, site.decl) == Some(new)
        })
        .map(|site| site.scope)
        .collect();
    if scopes.is_empty() {
        return Ok(());
    }
    let code = files.code(file).ok_or("it can't be read")?;
    let hidden = (1..code.tree.nodes.len()).any(|node| {
        let (start, end) = code.place(node);
        let is_use = |span: &Span| start == span.lo.0 as usize && span.hi.0 as usize <= end;
        let is_hidden = |scope: &Span| scope.lo.0 as usize <= start && end <= scope.hi.0 as usize;
        is_bare(&code, node) && spans.iter().any(is_use) && scopes.iter().any(is_hidden)
    });
    if hidden {
        return Err(taken(new));
    }
    Ok(())
}

/// Where documentation leads to `def` (`[List.add]`), which is no error when it leads nowhere.
fn doc_places(retained: &Retained, resolved: &Resolved, def: DefId, old: &str) -> Vec<Span> {
    let mut found = Vec::new();
    let origin = resolved.origin(resolved.def(def).ns);
    for id in resolved.ids() {
        let own = resolved.def(id);
        let Some(doc) = own.doc.as_ref().filter(|doc| doc.text.contains(old)) else {
            continue;
        };
        if resolved.origin(own.ns) != origin {
            continue;
        }
        let Some(text) = retained.session.source_map.file(doc.span.file) else {
            continue;
        };
        for link in docs::links(&doc.text) {
            let Some(place) = docs::link_span(&text.src, doc, &link) else {
                continue;
            };
            let Some(written) = source(retained, place) else {
                continue;
            };
            let Some(begin) = written.find(&link.path) else {
                continue;
            };
            let mut end = 0;
            for name in link.path.split('.') {
                let start = end;
                end += name.len();
                let leads_there = matches!(resolved.doc_link(id, &link.path[..end]), Some(Segment::Def(to)) if to == def);
                if leads_there && name == old {
                    let at = |byte: usize| place.lo.0 + u32::try_from(begin + byte).unwrap_or(0);
                    found.push(Span::new(at(start), at(end), place.file));
                }
                end += 1;
            }
        }
    }
    found
}

/// Where `old` stands in the arms that this build leaves out.
fn unseen(files: &mut Files, resolved: &Resolved, old: &str, spans: &[Span]) -> Vec<Span> {
    let mut found = Vec::new();
    let dead = resolved
        .defs
        .iter()
        .filter(|def| !resolved.arm_is_live(def.arm) && def.parent.is_none());
    for def in dead {
        let Some(code) = files.code(def.file) else {
            continue;
        };
        for node in 1..code.tree.nodes.len() {
            let (start, end) = code.place(node);
            let is_there = def.span.lo.0 as usize <= start && end <= def.span.hi.0 as usize;
            if is_there && code.kind(node) == NodeKind::Name && code.of(node) == old {
                let at = |byte: usize| u32::try_from(byte).unwrap_or(u32::MAX);
                found.push(Span::new(at(start), at(end), def.file));
            }
        }
    }
    found.retain(|span| !spans.contains(span));
    found
}
