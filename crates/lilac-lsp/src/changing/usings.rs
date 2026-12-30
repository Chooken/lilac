//! The `using`s that new code needs.

use lilac_resolve::{DefKind, Resolved, Visibility};
use lilac_span::FileId;
use lilac_tree::{NodeKind, Part};

use super::text::{Changed, Code, Cut};

/// What each new name in `changed` needs a `using` for: the namespaces. A name that nobody has, or more
/// than one, is left for the check to speak of. `file` is the file as `resolved` knows it.
fn missing(changed: &Changed, resolved: &Resolved, file: FileId) -> Vec<String> {
    let Some(scope) = resolved.files.get(&file) else {
        return Vec::new();
    };
    let new = Code::new(&changed.text, &changed.tree);
    let mut found: Vec<String> = Vec::new();
    for node in 1..new.tree.nodes.len() {
        let (start, end) = new.place(node);
        let is_new = changed
            .put
            .iter()
            .any(|(from, to)| *from <= start && end <= *to);
        let is_head = new.kind(node) == NodeKind::Name
            && !matches!(new.part(node), Part::Name | Part::Alias)
            || new.kind(node) == NodeKind::Type;
        if !is_new || !is_head {
            continue;
        }
        let name = head_of(new.of(node));
        let is_known = name.is_empty()
            || scope.visible.contains_key(name)
            || scope.aliases.contains_key(name)
            || resolved.namespace_named(scope.ns, name).is_some()
            || declares(&new, name);
        if is_known {
            continue;
        }
        let holders = resolved.namespaces.iter().filter(|namespace| {
            let item = namespace.items.get(name).map(|id| resolved.def(*id));
            let is_named = !namespace.path.is_empty() && !namespace.path.starts_with('@');
            is_named
                && item.is_some_and(|def| {
                    let is_raw = matches!(&def.kind, DefKind::Func(func) if func.is_extern);
                    def.vis == Visibility::Public && !is_raw
                })
        });
        let holders: Vec<&String> = holders.map(|namespace| &namespace.path).collect();
        if let [only] = holders[..] {
            if !found.contains(only) {
                found.push(only.clone());
            }
        }
    }
    found.sort();
    found
}

/// The first name of a path or a type, without what says that it is a reference.
fn head_of(text: &str) -> &str {
    let mut text = text;
    for word in ["unsafe ", "readonly ", "ref "] {
        text = text.strip_prefix(word).unwrap_or(text).trim_start();
    }
    let end = text.find(|letter: char| !(letter.is_alphanumeric() || letter == '_'));
    let head = &text[..end.unwrap_or(text.len())];
    if head.starts_with(|letter: char| letter.is_ascii_digit())
        || matches!(head, "self" | "function" | "nothing" | "unknown")
    {
        ""
    } else {
        head
    }
}

/// Whether something in the file is called `name`.
fn declares(code: &Code, name: &str) -> bool {
    (1..code.tree.nodes.len()).any(|node| {
        let is_name = code.kind(node) == NodeKind::Name && code.part(node) == Part::Name;
        let is_generic = code.kind(node) == NodeKind::Generic;
        // `list.items` declares nothing.
        let is_declared = is_name && code.kind(code.parent(node)) != NodeKind::Member;
        (is_declared || is_generic) && head_of(code.of(node)) == name
    })
}

/// `cuts`, and the `using`s that what they put in needs.
pub fn with_usings(
    code: &Code,
    cuts: Vec<Cut>,
    known: Option<(&Resolved, FileId)>,
) -> Result<(Vec<Cut>, Changed), String> {
    let changed = code.apply(&cuts)?;
    let Some((resolved, file)) = known else {
        return Ok((cuts, changed));
    };
    let missing = missing(&changed, resolved, file);
    if missing.is_empty() {
        return Ok((cuts, changed));
    }

    let mut text = String::new();
    for namespace in &missing {
        text.push_str("using ");
        text.push_str(namespace);
        text.push_str(code.newline);
    }
    let items = code.children(0);
    let is_using = |node: &&usize| code.kind(**node) == NodeKind::Using;
    let last = items.iter().take_while(is_using).last();
    let at = if let Some(last) = last {
        code.line_end(code.place(*last).1)
    } else {
        // Before the first declaration and what is said about it.
        text.push_str(code.newline);
        let first = items
            .first()
            .and_then(|first| code.lines_of(*first, *first));
        first.map_or(0, |(start, _)| start)
    };
    let mut with = cuts.clone();
    with.push(Cut::new(at, at, text));
    // It is no reason to do nothing.
    match code.apply(&with) {
        Ok(changed) => Ok((with, changed)),
        Err(_) => Ok((cuts, changed)),
    }
}
