//! What a library says its names are called now (`[renamed."0.3"]` in its
//! `lilac.toml`). It is read when a name is missing: the error then says the new one.

use lilac_span::Span;

/// One entry: `old` is called `new` since `version`. Both are paths from the root
/// (`Standard.Io.ByteReader`), to a namespace, an item or a member of a type, and what
/// is inside the one is inside the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rename {
    pub old: String,
    pub new: String,
    /// The release that renamed it, as written.
    pub version: String,
    pub version_span: Span,
    pub old_span: Span,
    pub new_span: Span,
}

impl Rename {
    /// The help that says it, before what to do about it.
    #[must_use]
    pub fn says(&self) -> String {
        format!("`{}` is `{}` since {}", self.old, self.new, self.version)
    }
}

/// The renames of every library, and of the project itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Renames {
    entries: Vec<Rename>,
}

impl Renames {
    /// Adds the entries of one `lilac.toml`. A library calls itself by its own name in them,
    /// which `mount` takes the place of: the name it is mounted under, or nothing
    /// (`""`) when it is compiled by itself. `None` is a project's own, whose paths are
    /// the ones its files write.
    pub fn add(&mut self, entries: &[Rename], mount: Option<&str>) {
        for entry in entries {
            let mut entry = entry.clone();
            if let Some(mount) = mount {
                for path in [&mut entry.old, &mut entry.new] {
                    let rest = path.split_once('.').map_or("", |(_, rest)| rest);
                    *path = join(mount, rest);
                }
            }
            self.entries.push(entry);
        }
    }

    #[must_use]
    pub fn entries(&self) -> &[Rename] {
        &self.entries
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// What `path` is called now, when it or something around it was renamed: the
    /// nearest entry counts.
    #[must_use]
    pub fn current(&self, path: &str) -> Option<(String, &Rename)> {
        let around = self.entries.iter().filter_map(|entry| {
            let rest = path.strip_prefix(entry.old.as_str())?;
            (rest.is_empty() || rest.starts_with('.')).then_some((entry, rest))
        });
        let (entry, rest) = around.max_by_key(|(entry, _)| entry.old.len())?;
        Some((format!("{}{rest}", entry.new), entry))
    }

    /// The entries for a `name` that was in `holder`, a namespace or a type by its
    /// name of today, and is not there anymore.
    pub fn of<'a>(&'a self, holder: &'a str, name: &'a str) -> impl Iterator<Item = &'a Rename> {
        self.entries.iter().filter(move |entry| {
            let (was_in, was_called) = split(&entry.old);
            was_called == name
                && (was_in == holder
                    || self
                        .current(was_in)
                        .is_some_and(|(now_in, _)| now_in == holder))
        })
    }
}

/// `path` as what holds it (`""` for the root) and its last name.
#[must_use]
pub fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('.').unwrap_or(("", path))
}

/// `name` in `holder`.
#[must_use]
pub fn join(holder: &str, name: &str) -> String {
    match (holder, name) {
        ("", path) | (path, "") => path.to_owned(),
        _ => format!("{holder}.{name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{Rename, Renames};

    fn entry(old: &str, new: &str) -> Rename {
        Rename {
            old: old.to_owned(),
            new: new.to_owned(),
            version: "0.3".to_owned(),
            version_span: lilac_span::Span::dummy(),
            old_span: lilac_span::Span::dummy(),
            new_span: lilac_span::Span::dummy(),
        }
    }

    fn names(renames: &Renames, holder: &str, name: &str) -> Vec<String> {
        let found = renames.of(holder, name);
        found.map(|entry| entry.new.clone()).collect()
    }

    #[test]
    fn an_entry_covers_what_is_inside() {
        let mut renames = Renames::default();
        let entries = [
            entry("Lib.Text", "Lib.Strings"),
            entry("Lib.Text.trim", "Lib.Strings.strip"),
            entry("Lib.Text.Line.len", "Lib.Strings.Line.length"),
        ];
        renames.add(&entries, Some("Lib"));

        let now = |path| renames.current(path).map(|(path, _)| path);
        assert_eq!(now("Lib.Text.Utf8"), Some("Lib.Strings.Utf8".to_owned()));
        assert_eq!(now("Lib.Text.trim"), Some("Lib.Strings.strip".to_owned()));
        assert_eq!(now("Lib.Texts"), None);

        // The holder may be known by its name of today only.
        assert_eq!(
            names(&renames, "Lib.Strings", "trim"),
            ["Lib.Strings.strip"]
        );
        assert_eq!(names(&renames, "Lib.Strings.Line", "len").len(), 1);
        assert!(names(&renames, "Other", "trim").is_empty());
    }

    #[test]
    fn a_library_answers_to_the_name_it_is_mounted_as() {
        let mut renames = Renames::default();
        renames.add(&[entry("Lib.old", "Lib.new")], Some("Other"));
        assert_eq!(names(&renames, "Other", "old"), ["Other.new"]);

        let mut alone = Renames::default();
        alone.add(&[entry("Lib.old", "Lib.new")], Some(""));
        assert_eq!(names(&alone, "", "old"), ["new"]);

        let mut project = Renames::default();
        project.add(&[entry("Shapes.old", "Shapes.new")], None);
        assert_eq!(names(&project, "Shapes", "old"), ["Shapes.new"]);
    }
}
