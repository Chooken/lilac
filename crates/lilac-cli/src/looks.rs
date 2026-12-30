//! What a test looked at outside the program, by what its runtime says of it
//! (`docs/files-tests-read-plan.md`), and what is there now. A test that passed passes
//! again while all it looked at is as it was **before it began**, so that is what
//! counts, and never what the test itself made.
//!
//! Contents are read each time. A file's age is only asked whether anybody
//! touched it since a run began, for what nobody knew to look at before.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use lilac_span::hash::{Fingerprint, HashMap, HashSet};
use lilac_span::parallel;

use crate::made_up::{INPUTS_VAR, TEST_VAR};

/// What stands before what a test looks at on its standard error, which is a word,
/// a space and the path, up to another NUL.
pub const LOOK_MARK: &str = "lilac-test looks at\0";

/// How much older than a run a file has to be, to be as it was when the run began.
/// Some drives count in steps of two seconds.
const MARGIN: Duration = Duration::from_secs(2);

/// How a test looks at a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum How {
    /// It reads the file.
    Contents,
    /// It lists the folder.
    Names,
    /// It takes it along, with all that is in it.
    Tree,
    /// It asks whether a file, a folder or nothing is there.
    Kind,
    /// It asks for the size and times too.
    About,
    /// It asks which folder it works in.
    Here,
    /// It reads the environment variable of that name.
    Variable,
}

impl How {
    const ALL: [(Self, &'static str); 7] = [
        (Self::Contents, "contents"),
        (Self::Names, "names"),
        (Self::Tree, "tree"),
        (Self::Kind, "kind"),
        (Self::About, "about"),
        (Self::Here, "here"),
        (Self::Variable, "variable"),
    ];

    /// Whether it looks at a file or folder, which the test may change.
    fn is_at_a_path(self) -> bool {
        !matches!(self, Self::Here | Self::Variable)
    }

    fn word(self) -> &'static str {
        let found = Self::ALL.iter().find(|(how, _)| *how == self);
        found.map_or("", |(_, word)| word)
    }

    pub fn of_word(word: &str) -> Option<Self> {
        let found = Self::ALL.iter().find(|(_, known)| *known == word);
        found.map(|(how, _)| *how)
    }
}

/// One look of a test.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Look {
    pub how: How,
    /// As the test said it, so one from the current folder is looked for from the folder
    /// that tests run in now.
    /// For [`How::Variable`], its name.
    pub path: String,
    /// For [`How::Names`], what the test had put there or taken away itself.
    pub but: Vec<String>,
}

impl Look {
    /// The one at the environment variable `name`.
    pub fn at_variable(name: &str) -> Self {
        Self {
            how: How::Variable,
            path: name.to_owned(),
            but: Vec::new(),
        }
    }

    /// What it looks at, for people.
    pub fn subject(&self) -> String {
        match self.how {
            How::Variable => format!("the environment variable {}", self.path),
            _ => self.path.clone(),
        }
    }

    /// How it is written, on one line.
    pub fn text(&self) -> String {
        let mut text = self.how.word().to_owned();
        for part in std::iter::once(&self.path).chain(&self.but) {
            text.push('\t');
            text.push_str(&escape(part));
        }
        text
    }

    pub fn of_text(text: &str) -> Option<Self> {
        let mut parts = text.split('\t');
        Some(Self {
            how: How::of_word(parts.next()?)?,
            path: unescape(parts.next()?)?,
            but: parts.map(unescape).collect::<Option<_>>()?,
        })
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn unescape(text: &str) -> Option<String> {
    let mut plain = String::new();
    let mut chars = text.chars();
    while let Some(next) = chars.next() {
        plain.push(match next {
            '\\' => match chars.next()? {
                't' => '\t',
                'n' => '\n',
                'r' => '\r',
                '\\' => '\\',
                _ => return None,
            },
            _ => next,
        });
    }
    Some(plain)
}

/// What one test looked at, each with whether the test may have changed it
/// itself later.
pub type Looked = Vec<(Look, bool)>;

/// What the test that left `marks`, in order, looked at. `None` when its answer can't be
/// told from what is there.
pub fn looks_of(marks: &[Vec<u8>]) -> Option<Looked> {
    // What the test made, from then on.
    let mut own: Vec<PathBuf> = Vec::new();
    let mut looked: Vec<(Look, PathBuf)> = Vec::new();
    let mut known = HashSet::default();
    for mark in marks {
        let said = std::str::from_utf8(mark).ok()?;
        // Two marks that got mixed.
        if said.contains("lilac-test ") {
            return None;
        }
        let (word, path) = said.split_once(' ')?;
        let whole = absolute(path)?;
        if word == "makes" {
            if !own.contains(&whole) {
                own.push(whole);
            }
            continue;
        }

        let how = How::of_word(word)?;
        // `lilac test` itself says what is in these, another thing for each test.
        if how == How::Variable
            && [TEST_VAR, INPUTS_VAR]
                .iter()
                .any(|own| own.eq_ignore_ascii_case(path))
        {
            return None;
        }
        let is_own = how.is_at_a_path() && own.iter().any(|made| whole.starts_with(made));
        let within: Vec<&PathBuf> = own
            .iter()
            .filter(|made| made.starts_with(&whole) && **made != whole)
            .collect();
        let but = match how {
            // The time of what it made is a clock.
            How::About if is_own || !within.is_empty() => return None,
            _ if is_own => continue,
            // Some of what it takes along is its own.
            How::Tree if !within.is_empty() => return None,
            How::Names => {
                let names = within.iter().filter(|made| made.parent() == Some(&whole));
                let mut names: Vec<String> = names
                    .map(|made| made.file_name()?.to_str().map(str::to_owned))
                    .collect::<Option<_>>()?;
                names.sort();
                names
            }
            _ => Vec::new(),
        };
        let look = Look {
            how,
            path: path.to_owned(),
            but,
        };
        if known.insert(look.clone()) {
            looked.push((look, whole));
        }
    }

    let is_changed = |path: &Path| {
        own.iter()
            .any(|made| made.starts_with(path) || path.starts_with(made))
    };
    let looked = looked.into_iter().map(|(look, whole)| {
        let changed = look.how.is_at_a_path() && is_changed(&whole);
        (look, changed)
    });
    Some(looked.collect())
}

fn absolute(path: &str) -> Option<PathBuf> {
    if path.is_empty() {
        return std::env::current_dir().ok();
    }
    std::path::absolute(path).ok()
}

/// What each look finds, as a number; `None` for what can't be told, such as a
/// device, or a file that doesn't open.
pub type Found = HashMap<Look, Option<u128>>;

/// Looks at each of `looks` once.
pub fn find<'a>(looks: impl IntoIterator<Item = &'a Look>) -> Found {
    let looks: HashSet<&Look> = looks.into_iter().collect();
    let looks: Vec<&Look> = looks.into_iter().collect();
    let found = parallel::each(looks.len(), || (), |(), index| look_at(looks[index]));
    looks.into_iter().cloned().zip(found).collect()
}

fn look_at(look: &Look) -> Option<u128> {
    let mut found = Fingerprint::default();
    if look.how == How::Variable {
        let value = std::env::var_os(&look.path);
        found.add(if value.is_some() { b"value" } else { b"none" });
        found.add(value.unwrap_or_default().as_encoded_bytes());
        return Some(found.finish());
    }
    let path = absolute(&look.path)?;
    if look.how == How::Here {
        found.add(b"here");
        found.add(path.as_os_str().as_encoded_bytes());
        return Some(found.finish());
    }

    let about = match std::fs::metadata(&path) {
        Ok(about) => about,
        Err(error) if is_missing(&error) => return missing(&path),
        Err(_) => return None,
    };
    if !about.is_file() && !about.is_dir() {
        return None;
    }
    found.add(if about.is_dir() { b"folder" } else { b"file" });
    match look.how {
        How::Contents if about.is_file() => found.add(&std::fs::read(&path).ok()?),
        How::Names if about.is_dir() => add_names(&mut found, &path, &look.but)?,
        How::Tree => add_tree(&mut found, &path)?,
        How::About => {
            found.add(&about.len().to_le_bytes());
            for time in [about.modified().ok(), about.created().ok()] {
                found.add(format!("{time:?}").as_bytes());
            }
        }
        How::Contents | How::Names | How::Kind | How::Here | How::Variable => {}
    }
    Some(found.finish())
}

/// Whether `error` says that nothing is there, and not that it can't be told.
fn is_missing(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// Nothing is at `path`, and how much of it is missing: a file can be made where only it
/// is, but not where its folder is too.
fn missing(path: &Path) -> Option<u128> {
    let mut found = Fingerprint::default();
    found.add(b"missing");
    // A link that leads nowhere is still something to who asks for the link itself.
    if std::fs::symlink_metadata(path).is_ok() {
        found.add(b"link");
    }
    for above in path.ancestors().skip(1) {
        match std::fs::metadata(above) {
            Ok(about) => {
                found.add(if about.is_dir() { b"folder" } else { b"file" });
                return Some(found.finish());
            }
            Err(error) if is_missing(&error) => found.add(b"above"),
            Err(_) => return None,
        }
    }
    Some(found.finish())
}

/// The names in the folder and what each is, in the order the system gives, but those in `but`.
fn add_names(found: &mut Fingerprint, path: &Path, but: &[String]) -> Option<()> {
    for entry in std::fs::read_dir(path).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name();
        if but.iter().any(|own| name == own.as_str()) {
            continue;
        }
        found.add(name.as_encoded_bytes());
        found.add(format!("{:?}", entry.file_type().ok()?).as_bytes());
    }
    Some(())
}

/// What a file holds, or all that is in a folder. A link in one isn't followed, but
/// what it leads to can't be told here either.
fn add_tree(found: &mut Fingerprint, path: &Path) -> Option<()> {
    let kind = std::fs::symlink_metadata(path).ok()?.file_type();
    if kind.is_file() {
        found.add(&std::fs::read(path).ok()?);
        return Some(());
    }
    if !kind.is_dir() {
        return None;
    }
    add_names(found, path, &[])?;
    for entry in std::fs::read_dir(path).ok()? {
        add_tree(found, &entry.ok()?.path())?;
    }
    Some(())
}

/// Whether what was found is what was there when a run began, for looks nobody knew of
/// before it.
pub struct Settled {
    /// A little before the run.
    before: SystemTime,
    known: HashMap<PathBuf, bool>,
}

impl Settled {
    /// For a run that begins now.
    pub fn begin() -> Self {
        let now = SystemTime::now();
        Self {
            before: now.checked_sub(MARGIN).unwrap_or(SystemTime::UNIX_EPOCH),
            known: HashMap::default(),
        }
    }

    /// Whether nobody touched what `look` looks at since. **When in doubt no**, which only costs
    /// another run.
    pub fn is(&mut self, look: &Look) -> bool {
        match look.how {
            // Nobody changes these for a program that runs.
            How::Here | How::Variable => return true,
            // It would have to be asked of all that is in it.
            How::Tree => return false,
            _ => {}
        }
        let Some(path) = absolute(&look.path) else {
            return false;
        };

        // A folder's age tells of what was renamed into it, whatever the age of that.
        let mut is_settled = path.ancestors().all(|above| self.is_old(above));
        let there = path.ancestors().find_map(|above| above.canonicalize().ok());
        for above in there.iter().flat_map(|there| there.ancestors()) {
            is_settled = is_settled && self.is_old(above);
        }
        is_settled
    }

    /// Whether `path` is well older than the run, or nothing is there.
    fn is_old(&mut self, path: &Path) -> bool {
        if let Some(&known) = self.known.get(path) {
            return known;
        }
        let is_old = match std::fs::symlink_metadata(path) {
            Ok(about) => {
                let modified = about.modified().is_ok_and(|time| time < self.before);
                modified && self.is_unchanged(&about)
            }
            Err(error) => is_missing(&error),
        };
        self.known.insert(path.to_owned(), is_old);
        is_old
    }

    /// The time that no program can set, where the system tells it.
    #[cfg(unix)]
    fn is_unchanged(&self, about: &std::fs::Metadata) -> bool {
        use std::os::unix::fs::MetadataExt;
        let before = self.before.duration_since(SystemTime::UNIX_EPOCH);
        before.is_ok_and(|before| {
            i64::try_from(before.as_secs()).is_ok_and(|before| about.ctime() < before)
        })
    }

    #[cfg(not(unix))]
    fn is_unchanged(&self, about: &std::fs::Metadata) -> bool {
        about.created().is_ok_and(|time| time < self.before)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a test that said these looked at: the look, `*` when the test changed it later, and
    /// what it leaves out of a folder.
    fn looked(marks: &[&str]) -> Option<Vec<String>> {
        let marks: Vec<Vec<u8>> = marks.iter().map(|mark| mark.as_bytes().to_vec()).collect();
        let looked = looks_of(&marks)?.into_iter().map(|(look, changed)| {
            let star = if changed { "*" } else { "" };
            format!("{star}{}", look.text().replace('\t', " "))
        });
        Some(looked.collect())
    }

    #[test]
    fn what_a_test_made_is_no_look() {
        let same = |marks: &[&str], wanted: &[&str]| {
            let wanted = wanted.iter().map(|look| (*look).to_owned()).collect();
            assert_eq!(looked(marks), Some(wanted), "{marks:?}");
        };
        same(
            &["contents a", "contents a", "contents b c"],
            &["contents a", "contents b c"],
        );
        // Read, then written, then read.
        same(
            &["contents a", "makes a", "contents a", "kind a"],
            &["*contents a"],
        );
        same(
            &["kind d", "makes d", "names d", "contents d/x", "tree d"],
            &["*kind d"],
        );
        same(&["makes d", "contents dx"], &["contents dx"]);
        // Its own things in a folder that was there.
        same(&["makes d/x", "makes d/y/z", "names d"], &["*names d x"]);
        same(&["here ", "contents ../a"], &["here ", "contents ../a"]);
        // A variable is no file, whatever a file is called.
        same(&["makes TZ", "variable TZ"], &["variable TZ"]);
    }

    #[test]
    fn some_answers_cannot_be_told() {
        for marks in [
            &["makes a", "about a"][..],
            &["makes d/x", "about d"],
            &["makes d/x", "tree d"],
            &["touches a"],
            &["contents"],
            &["long "],
            &["contents lilac-test looks at"],
            &["variable LILAC_TEST"],
        ] {
            assert_eq!(looked(marks), None, "{marks:?}");
        }
        assert!(looks_of(&[b"contents \xff".to_vec()]).is_none());
    }

    #[test]
    fn a_look_reads_back() {
        for text in [
            "names\ta b\tx\ty z",
            "contents\tc:\\\\x\\ty",
            "here\t",
            "variable\tTZ",
        ] {
            let look = Look::of_text(text).expect("it is one");
            assert_eq!(look.text(), text);
        }
        assert_eq!(Look::of_text("contents\ta\\"), None);
        assert_eq!(Look::of_text("sees\ta"), None);
    }

    #[test]
    fn only_what_is_well_older_than_a_run_is_as_it_was() {
        let file = |how, path: &str| Look {
            how,
            path: path.to_owned(),
            but: Vec::new(),
        };
        let settled = |before| Settled {
            before,
            known: HashMap::default(),
        };
        let here = concat!(env!("CARGO_MANIFEST_DIR"), "/src/looks.rs");
        let none = concat!(env!("CARGO_MANIFEST_DIR"), "/none/looks.rs");
        let hour = Duration::from_secs(3600);
        let mut later = settled(SystemTime::now() + hour);
        assert!(later.is(&file(How::Contents, here)) && later.is(&file(How::Kind, none)));
        assert!(!later.is(&file(How::Tree, here)));
        let mut earlier = settled(SystemTime::UNIX_EPOCH + hour);
        for path in [here, none] {
            assert!(!earlier.is(&file(How::Contents, path)), "{path}");
        }
    }
}
