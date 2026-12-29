//! `[renamed]` in a `lilac.toml` ([`lilac_module::renames`]): collecting the lists for a
//! compile, and checking that each still says what is there.

use std::path::PathBuf;

use lilac_error::{codes, Diagnostic};
use lilac_module::renames::{split, Rename, Renames};
use lilac_resolve::{Resolved, Segment, Visibility};
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::FileId;

use crate::Session;

/// How many releases' names a list keeps.
const KEPT_RELEASES: usize = 2;

/// One `lilac.toml`'s entries, and what a library's own name in them stands for
/// ([`Renames::add`]).
struct List<'a> {
    entries: &'a [Rename],
    mount: Option<&'a str>,
}

impl Session {
    /// The project's own list, then each mounted library's.
    fn lists(&self) -> Vec<List<'_>> {
        let own = self.config.renamed.iter().map(|renamed| List {
            entries: &renamed.entries,
            mount: renamed.is_library.then_some(""),
        });
        let libraries = self.output.libraries.renamed.iter();
        own.chain(libraries.map(|(mount, entries)| List {
            entries,
            mount: Some(mount),
        }))
        .collect()
    }

    /// The `lilac.toml`s of the mounted libraries that have a list, which
    /// [`Self::check_renames`] finds mistakes in.
    #[must_use]
    pub fn manifest_files(&self) -> &[(FileId, PathBuf)] {
        &self.output.libraries.files
    }

    /// All that was renamed, as this compile names it.
    pub(crate) fn renames(&self) -> Renames {
        let mut renames = Renames::default();
        for list in self.lists() {
            renames.add(list.entries, list.mount);
        }
        renames
    }

    /// Reports every entry that is no longer right (`E076`): one whose new name isn't
    /// there, whose old one still is, or whose release is too long ago.
    pub(crate) fn check_renames(&mut self, resolved: &Resolved) {
        let mut found = Vec::new();
        for list in self.lists() {
            check_releases(list.entries, &mut found);
            if list.mount.is_some() && !check_own_name(list.entries, &mut found) {
                continue;
            }
            let mut renames = Renames::default();
            renames.add(list.entries, list.mount);
            check_names(&renames, resolved, &mut found);
        }
        for diagnostic in found {
            self.diags.emit(diagnostic);
        }
    }
}

/// `0.3` as numbers, to compare.
fn release(version: &str) -> [u64; 3] {
    let mut numbers = [0; 3];
    for (number, text) in numbers.iter_mut().zip(version.split('.')) {
        *number = text.parse().unwrap_or(u64::MAX);
    }
    numbers
}

/// A list with names of more than two releases has some that are two releases old: the
/// list doesn't grow with a library's age.
fn check_releases(entries: &[Rename], found: &mut Vec<Diagnostic>) {
    let mut releases: Vec<[u64; 3]> = entries
        .iter()
        .map(|entry| release(&entry.version))
        .collect();
    releases.sort_unstable();
    releases.dedup();
    let old = releases.len().saturating_sub(KEPT_RELEASES);

    for release_of in &releases[..old] {
        let mut group = entries
            .iter()
            .filter(|entry| release(&entry.version) == *release_of);
        let Some(entry) = group.next() else {
            continue;
        };
        let version = &entry.version;
        found.push(
            Diagnostic::error(
                codes::E076,
                format!("the names renamed in {version} are two releases old"),
            )
            .label(entry.version_span, true, "take these out")
            .note("a list has the names of its last two releases; a project older than that is updated one release at a time"),
        );
    }
}

/// Whether every path of a library's list starts with one name, the library's for itself.
fn check_own_name(entries: &[Rename], found: &mut Vec<Diagnostic>) -> bool {
    let paths = entries
        .iter()
        .flat_map(|entry| [(&entry.old, entry.old_span), (&entry.new, entry.new_span)]);
    let mut own: Option<&str> = None;
    let mut is_right = true;
    for (path, span) in paths {
        let first = path.split_once('.').map(|(first, _)| first);
        let expected = *own.get_or_insert(first.unwrap_or(path));
        if first == Some(expected) {
            continue;
        }
        is_right = false;
        found.push(
            Diagnostic::error(codes::E076, format!("`{path}` is no name in `{expected}`"))
                .label(span, true, "")
                .note("in a library's `lilac.toml` each path starts with the library's name: \"Shapes.Dot\""),
        );
    }
    is_right
}

/// Whether each new name is there and each old one is not, in any arm of a condition: a
/// name may be one system's.
fn check_names(renames: &Renames, resolved: &Resolved, found: &mut Vec<Diagnostic>) {
    let there = Names::of(renames, resolved);
    for entry in renames.entries() {
        let Rename { old, new, .. } = entry;
        if there.visibility(old) == Some(Visibility::Public) {
            found.push(
                Diagnostic::error(codes::E076, format!("`{old}` is still there"))
                    .label(entry.old_span, true, "this name is not free")
                    .note("the list says what a name that is gone is called now"),
            );
            continue;
        }
        match there.visibility(new) {
            Some(Visibility::Public) => {}
            Some(Visibility::Private) => {
                found.push(
                    Diagnostic::error(codes::E076, format!("`{new}` is private")).label(
                        entry.new_span,
                        true,
                        "no program can use it",
                    ),
                );
                continue;
            }
            None => {
                let again = renames.current(new).map(|(now, _)| now);
                let diagnostic = Diagnostic::error(codes::E076, format!("there is no `{new}`"))
                    .label(entry.new_span, true, "");
                found.push(match again {
                    Some(now) => diagnostic.help(format!("it is `{now}` now: say that here too")),
                    None => diagnostic.note("when a name changes again, its entry changes with it"),
                });
                continue;
            }
        }

        // What a value has is found by the value's type alone.
        let (was_in, _) = split(old);
        let holder = renames
            .current(was_in)
            .map_or_else(|| was_in.to_owned(), |(now, _)| now);
        let is_type = matches!(resolved.find(&holder), Some(Segment::Def(_)));
        if is_type && split(new).0 != holder {
            found.push(
                Diagnostic::error(
                    codes::E076,
                    format!("`{old}` was in `{holder}`, and `{new}` is not"),
                )
                .label(entry.new_span, true, "")
                .note("a member can only be renamed inside its type; say in the documentation what to use in its place"),
            );
        }
    }
}

/// The names a list says that are declared, live or not.
struct Names(HashMap<String, Visibility>);

impl Names {
    fn of(renames: &Renames, resolved: &Resolved) -> Self {
        let entries = renames.entries().iter();
        let paths: HashSet<&str> = entries
            .flat_map(|entry| [entry.old.as_str(), entry.new.as_str()])
            .collect();
        let last: HashSet<&str> = paths.iter().map(|path| split(path).1).collect();

        let mut names = HashMap::default();
        for (index, def) in resolved.defs.iter().enumerate() {
            if def.synthetic || !last.contains(def.name.as_str()) {
                continue;
            }
            let id = lilac_resolve::DefId(u32::try_from(index).unwrap_or(u32::MAX));
            let path = resolved.qualified_name(id);
            let is_public = def.vis == Visibility::Public
                && def
                    .parent
                    .is_none_or(|owner| resolved.def(owner).vis == Visibility::Public);
            if is_public {
                names.insert(path, Visibility::Public);
            } else if paths.contains(path.as_str()) {
                names.entry(path).or_insert(Visibility::Private);
            }
        }
        for path in paths {
            if resolved.ns_by_path.contains_key(path) {
                names.insert(path.to_owned(), Visibility::Public);
            }
        }
        Self(names)
    }

    fn visibility(&self, path: &str) -> Option<Visibility> {
        self.0.get(path).copied()
    }
}
