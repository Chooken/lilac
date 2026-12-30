//! What the manifests say of the world outside (`[test]`): which functions of a
//! library that call the system answer a test the same every time, and
//! which read the world though they call nothing, and which go by environment variables. The compiler knows no library's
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
    /// `variables`: `Repeatable` beside those.
    Reading,
}

/// A name in a `[test]`.
struct Named<'a> {
    /// The whole path of what it names.
    path: String,
    /// How it is written.
    name: &'a Spanned<String>,
    list: List,
    /// The environment variable it reads, for [`List::Reading`].
    variable: Option<&'a str>,
    found: Vec<DefId>,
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
        for named in &named {
            if named.found.is_empty() {
                wrong.push(missing(resolved, &named.path, named.name, named.list));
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
        let mut variables: HashMap<DefId, Vec<String>> = HashMap::default();
        let mut outside = Outside::default();
        for named in self.test_code(resolved) {
            for def in named.found {
                if matches!(resolved.def(def).kind, DefKind::Global { .. }) {
                    outside
                        .varying
                        .insert(lilac_lower::global_symbol(resolved, def));
                } else {
                    // One that varies does, whatever else is said of it.
                    let list = lists.entry(def).or_insert(named.list);
                    if named.list == List::Varying {
                        *list = List::Varying;
                    }
                    let read = named.variable.map(str::to_owned);
                    variables.entry(def).or_default().extend(read);
                }
            }
        }
        for (key, symbol) in symbols {
            match lists.get(&key.def) {
                Some(List::Repeatable | List::Reading) => {
                    let read = variables.get(&key.def).cloned().unwrap_or_default();
                    outside.variables.insert(symbol.clone(), read);
                    outside.repeatable.insert(symbol.clone())
                }
                Some(List::Varying) => outside.varying.insert(symbol.clone()),
                None => false,
            };
        }
        outside
    }

    /// Each name in a `[test]`, with what it names.
    fn test_code<'a>(&'a self, resolved: &Resolved) -> Vec<Named<'a>> {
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
            let mut lists = vec![
                (List::Repeatable, None, &test.repeatable),
                (List::Varying, None, &test.varying),
            ];
            let read = test.variables.iter();
            lists.extend(read.map(|(name, names)| (List::Reading, Some(name.as_str()), names)));
            for (list, variable, name) in lists.into_iter().flat_map(|(list, variable, names)| {
                names.iter().map(move |name| (list, variable, name))
            }) {
                let path = if library.is_empty() {
                    name.value.clone()
                } else {
                    format!("{library}.{}", name.value)
                };
                named.push(Named {
                    path,
                    name,
                    list,
                    variable,
                    found: Vec::new(),
                });
            }
        }
        if named.is_empty() {
            return named;
        }

        let lasts: HashSet<String> = named
            .iter()
            .map(|named| last(&named.path).to_owned())
            .collect();
        for index in 0..resolved.defs.len() {
            let id = DefId(u32::try_from(index).unwrap_or(u32::MAX));
            let def = resolved.def(id);
            if !lasts.contains(&def.name) {
                continue;
            }
            let path = resolved.qualified_name(id);
            for named in &mut named {
                if named.path == path && named.list.takes(&def.kind) {
                    named.found.push(id);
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
        List::Repeatable | List::Reading => format!("there is no function `{}`", name.value),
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
