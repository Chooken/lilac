//! What the manifests say of the world outside (`[test]`): which functions of a
//! library that call the system answer a test the same every time, and
//! which read the world though they call nothing. The compiler knows no library's
//! functions, so each library names its own.

use lilac_error::{closest, codes, Diagnostic};
use lilac_ir::{Outside, Symbol};
use lilac_manifest::Spanned;
use lilac_resolve::{DefId, DefKind, Resolved};
use lilac_span::hash::{HashMap, HashSet};

use crate::Session;

/// What a list of `[test]` may name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Repeatable,
    Varying,
}

impl List {
    fn takes(self, kind: &DefKind) -> bool {
        match kind {
            DefKind::Func(_) => true,
            DefKind::Global { .. } => self == Self::Varying,
            _ => false,
        }
    }
}

impl Session {
    /// `E076` for each name in a `[test]` that is nothing there. One in an arm
    /// for another system is fine.
    pub(crate) fn check_test_code(&mut self, resolved: &Resolved) {
        let named = self.test_code(resolved);
        let mut wrong = Vec::new();
        for (path, name, list, found) in &named {
            if found.is_empty() {
                wrong.push(missing(resolved, path, name, *list));
            }
        }
        for diagnostic in wrong {
            self.diags.emit(diagnostic);
        }
    }

    /// The functions and global variables the `[test]`s name, by their symbols:
    /// `symbols` has the functions'.
    pub(crate) fn outside(
        &self,
        resolved: &Resolved,
        symbols: &HashMap<lilac_hir::FuncKey, Symbol>,
    ) -> Outside {
        let mut lists: HashMap<DefId, List> = HashMap::default();
        let mut outside = Outside::default();
        for (_, _, list, found) in self.test_code(resolved) {
            for def in found {
                if matches!(resolved.def(def).kind, DefKind::Global { .. }) {
                    outside
                        .varying
                        .insert(lilac_lower::global_symbol(resolved, def));
                } else {
                    lists.insert(def, list);
                }
            }
        }
        for (key, symbol) in symbols {
            match lists.get(&key.def) {
                Some(List::Repeatable) => outside.repeatable.insert(symbol.clone()),
                Some(List::Varying) => outside.varying.insert(symbol.clone()),
                None => false,
            };
        }
        outside
    }

    /// Each name in a `[test]`: its whole path, how it is written, its list, and
    /// what it names.
    fn test_code<'a>(
        &'a self,
        resolved: &Resolved,
    ) -> Vec<(String, &'a Spanned<String>, List, Vec<DefId>)> {
        let own = self.config.test.iter().map(|test| ("", test));
        let libraries = self.output.libraries.test.iter();
        let libraries = libraries.map(|(name, test)| (name.as_str(), test));
        // One namespace compiled alone loads only what it uses.
        let is_loaded = |name: &str| {
            self.output.own_namespace.is_none()
                && resolved.namespaces.iter().any(|ns| ns.path == name)
        };
        let mut named = Vec::new();
        for (library, test) in own.chain(libraries).filter(|(name, _)| is_loaded(name)) {
            let lists = [
                (List::Repeatable, &test.repeatable),
                (List::Varying, &test.varying),
            ];
            for (list, name) in lists
                .into_iter()
                .flat_map(|(list, names)| names.iter().map(move |name| (list, name)))
            {
                let path = if library.is_empty() {
                    name.value.clone()
                } else {
                    format!("{library}.{}", name.value)
                };
                named.push((path, name, list, Vec::new()));
            }
        }
        if named.is_empty() {
            return named;
        }

        let lasts: HashSet<String> = named
            .iter()
            .map(|(path, ..)| last(path).to_owned())
            .collect();
        for index in 0..resolved.defs.len() {
            let id = DefId(u32::try_from(index).unwrap_or(u32::MAX));
            let def = resolved.def(id);
            if !lasts.contains(&def.name) {
                continue;
            }
            let path = resolved.qualified_name(id);
            for (name, _, list, found) in &mut named {
                if *name == path && list.takes(&def.kind) {
                    found.push(id);
                }
            }
        }
        named
    }
}

fn last(path: &str) -> &str {
    path.rsplit_once('.').map_or(path, |(_, last)| last)
}

fn missing(resolved: &Resolved, path: &str, name: &Spanned<String>, list: List) -> Diagnostic {
    let message = match list {
        List::Repeatable => format!("there is no function `{}`", name.value),
        List::Varying => format!("there is no function or global variable `{}`", name.value),
    };
    let diagnostic = Diagnostic::error(codes::E076, message).label(name.span, true, "");

    // The paths of what is beside it, less what the manifest leaves out.
    let library = path.len() - name.value.len();
    let near: Vec<String> = resolved
        .ids()
        .filter(|id| list.takes(&resolved.def(*id).kind))
        .map(|id| resolved.qualified_name(id))
        .filter(|near| near.starts_with(&path[..library]))
        .map(|near| near[library..].to_owned())
        .collect();
    match closest(&name.value, near.iter().map(String::as_str)) {
        Some(near) => diagnostic.suggest(name.span, format!("\"{near}\"")),
        None => diagnostic
            .note("a name here is its path from this file's code, such as \"Os.map_pages\" or \"Files.File.read\""),
    }
}
