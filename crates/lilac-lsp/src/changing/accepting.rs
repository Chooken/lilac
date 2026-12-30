//! Whether the project would have more problems with a change than it has: a check of the texts as they
//! would be (`lilac/accepts`).
//!
//! When only the insides of functions differ, or there are more functions, those are checked with all
//! that they use ([`lilac_driver::Config::focus`]). Else it is the whole project.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use lilac_driver::{Keep, Session};
use lilac_error::{Diagnostic, Level};
use lilac_manifest::Settings;
use lilac_module::{Fs, ParsedFiles};
use lilac_span::hash::HashMap;
use lilac_span::SourceFile;
use lilac_tree::{NodeKind, Part, Tree};
use lsp_types::Url;
use serde_json::{json, Value};

use super::text::Code;
use crate::convert::to_lsp_diagnostic;
use crate::fs::OverlayFs;
use crate::roots::canonical_file_uri;

/// A file's text with a change.
#[derive(Clone, Debug)]
pub struct NewText {
    pub path: PathBuf,
    pub before: String,
    pub after: String,
}

/// One way to do what was asked for, and the reply when the compiler has nothing against it.
pub struct Way {
    pub files: Vec<NewText>,
    pub reply: Value,
}

/// A problem that is there already: its number and what it says.
pub type Known = (String, String);

pub struct AcceptJob {
    /// The texts of the open files as they are.
    pub overlay: HashMap<PathBuf, String>,
    /// Every file that the last check read, by the loader's name for it: they aren't read again.
    pub read: HashMap<PathBuf, Arc<SourceFile>>,
    pub root: PathBuf,
    pub settings: Settings,
    pub cancel: Arc<AtomicBool>,
    /// The ways, the best first.
    pub ways: Vec<Way>,
    /// What the project has against its code anyway.
    pub known: Vec<Known>,
    /// Whether the problems are the answer. Else it is the first way that has none.
    pub is_question: bool,
}

/// The problems of `diagnostics` for [`AcceptJob::known`].
pub fn known_of(diagnostics: &[Diagnostic]) -> Vec<Known> {
    let errors = diagnostics
        .iter()
        .filter(|found| found.level == Level::Error);
    errors.map(known_as).collect()
}

/// Every file that `session` read, for [`AcceptJob::read`].
#[must_use]
pub fn files_read(session: &Session) -> HashMap<PathBuf, Arc<SourceFile>> {
    let files = session.project_files().iter();
    let files =
        files.filter_map(|(file, path)| Some((path.clone(), session.source_map.shared(*file)?)));
    files.collect()
}

fn known_as(found: &Diagnostic) -> Known {
    (found.code.to_string(), found.msg.to_string())
}

/// The files as they would be. Their trees are kept for the next time.
struct ChangedFs<'a> {
    /// What isn't as the last check read it, by the loader's names.
    now: &'a HashMap<PathBuf, String>,
    read: &'a HashMap<PathBuf, Arc<SourceFile>>,
    /// The rest.
    files: OverlayFs<'a>,
    parsed: &'a mut ParsedFiles,
}

impl Fs for ChangedFs<'_> {
    fn read(&mut self, path: &Path) -> std::io::Result<String> {
        let text = self.now.get(path);
        let text = text.or_else(|| Some(&self.read.get(path)?.src));
        text.map_or_else(|| self.files.read(path), |text| Ok(text.clone()))
    }

    fn read_bytes(&mut self, path: &Path) -> std::io::Result<Vec<u8>> {
        self.files.read_bytes(path)
    }

    fn list_dir(&mut self, dir: &Path) -> std::io::Result<Vec<PathBuf>> {
        self.files.list_dir(dir)
    }

    fn canonicalize(&mut self, path: &Path) -> std::io::Result<PathBuf> {
        self.files.canonicalize(path)
    }

    fn parsed(&mut self) -> Option<&mut ParsedFiles> {
        Some(self.parsed)
    }
}

/// The project's folder and those of its libraries, and what the disk calls each.
struct Folders(Vec<(PathBuf, PathBuf)>);

impl Folders {
    fn new(job: &AcceptJob) -> Self {
        let libraries = job.settings.libraries.iter().map(|(_, folder)| folder);
        let folders = libraries.chain([&job.root]);
        let whole = folders
            .filter_map(|folder| Some((std::fs::canonicalize(folder).ok()?, folder.clone())));
        Self(whole.collect())
    }

    /// The file at `path` as the loader names it: one of the folders, and the way from there.
    fn as_loaded(&self, path: &Path) -> PathBuf {
        let whole = std::fs::canonicalize(path).ok();
        let found = whole.and_then(|file| {
            let mut folders = self.0.iter();
            folders.find_map(|(whole, folder)| Some(folder.join(file.strip_prefix(whole).ok()?)))
        });
        found.unwrap_or_else(|| path.to_path_buf())
    }
}

impl AcceptJob {
    /// The reply. `None` when nobody wants it any more.
    #[must_use]
    pub fn run(self, parsed: &mut ParsedFiles) -> Option<Value> {
        let mut first = None;
        for way in &self.ways {
            let Some(problems) = self.check(&way.files, parsed)? else {
                return Some(json!({ "why": "It is in no project" }));
            };
            if self.is_question {
                return Some(json!({ "problems": problems }));
            }
            if problems.is_empty() {
                return Some(way.reply.clone());
            }
            let message = problems[0]["message"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            first.get_or_insert(message);
        }
        let why = first.unwrap_or_default();
        let why = why.lines().next().unwrap_or_default();
        Some(json!({ "why": format!("The compiler has something against it: {why}") }))
    }

    /// The problems with `files`, but for those that are known, or `None` when the project hasn't these
    /// files. `None` around that when nobody wants to know any more.
    #[allow(clippy::option_option)] // Two things that are missing.
    fn check(&self, files: &[NewText], parsed: &mut ParsedFiles) -> Option<Option<Vec<Value>>> {
        let folders = Folders::new(self);
        let mut focus = Some(Vec::new());
        for file in files {
            let places = differing(&file.before, &file.after);
            focus = focus.zip(places).map(|(mut focus, places)| {
                let path = folders.as_loaded(&file.path);
                focus.extend(places.into_iter().map(|place| (path.clone(), place)));
                focus
            });
        }
        if focus.as_ref().is_some_and(Vec::is_empty) {
            return Some(Some(Vec::new()));
        }
        let open = self.overlay.iter();
        let mut now: HashMap<PathBuf, String> = open
            .map(|(path, text)| (folders.as_loaded(path), text.clone()))
            .collect();
        let changed = files.iter();
        now.extend(changed.map(|file| (folders.as_loaded(&file.path), file.after.clone())));

        if let Some(focus) = focus {
            let session = self.compile(&now, Some(focus.clone()), parsed);
            if session.cancelled() {
                return None;
            }
            let problems = self.new_problems(&session);
            // Which functions run in threads is only known of a whole program.
            let is_of_threads =
                |problem: &Value| matches!(problem["code"].as_str(), Some("E101" | "E103"));
            let is_sure = problems.iter().any(|problem| !is_of_threads(problem));
            // One in code that this build leaves out was not looked at.
            if is_sure || problems.is_empty() && has_all(&session, &focus) {
                return Some(Some(problems));
            }
        }
        let session = self.compile(&now, None, parsed);
        if session.cancelled() {
            return None;
        }
        let own = files.iter().map(|file| folders.as_loaded(&file.path));
        let has_them = own.map(|path| session.project_files().iter().any(|(_, own)| *own == path));
        Some(
            has_them
                .min()
                .unwrap_or(true)
                .then(|| self.new_problems(&session)),
        )
    }

    fn compile(
        &self,
        now: &HashMap<PathBuf, String>,
        focus: Option<Vec<(PathBuf, Range<usize>)>>,
        parsed: &mut ParsedFiles,
    ) -> Session {
        let mut session = Session::new();
        session.configure(&self.settings);
        session.config.cancel = Some(Arc::clone(&self.cancel));
        session.config.keep_analysis = Keep::Partial;
        session.config.only_checks = true;
        session.config.check_arms = focus.is_none();
        session.config.focus = focus;
        let mut fs = ChangedFs {
            now,
            read: &self.read,
            files: OverlayFs {
                overlay: &self.overlay,
            },
            parsed,
        };
        // What is wrong is in the session.
        let _ = session.compile_project(&self.root, &mut fs);
        session
    }

    fn new_problems(&self, session: &Session) -> Vec<Value> {
        // Asking the disk how it spells one takes time.
        let uri_of = |file| {
            let mut files = session.project_files().iter();
            let (_, path) = files.find(|(own, _)| *own == file)?;
            Some(canonical_file_uri(&Url::from_file_path(path).ok()?))
        };
        let mut known = self.known.clone();
        let errors = session.diags.diagnostics().iter();
        let errors = errors.filter(|found| found.level == Level::Error);
        let new = errors.filter(|found| {
            let own = known_as(found);
            let at = known.iter().position(|known| *known == own);
            at.map(|at| known.swap_remove(at)).is_none()
        });
        let rows = new.map(|found| {
            let shown = to_lsp_diagnostic(found, &session.source_map, &uri_of);
            let label = found.labels.iter().find(|label| label.primary);
            let mut row = shown.map_or_else(
                || json!({ "message": found.msg.to_string() }),
                |shown| json!(shown),
            );
            row["uri"] = json!(label.and_then(|label| uri_of(label.span.file)));
            row
        });
        rows.collect()
    }
}

/// Whether each place of `focus` holds a function that was there to be checked.
fn has_all(session: &Session, focus: &[(PathBuf, Range<usize>)]) -> bool {
    let Some(analysis) = session.analysis() else {
        return false;
    };
    let resolved = &analysis.resolved;
    let names: Vec<_> = resolved
        .ids()
        .map(|id| resolved.def(id).name_span)
        .collect();
    focus.iter().all(|(path, place)| {
        let file = session.project_files().iter().find(|(_, own)| own == path);
        file.is_some_and(|(file, _)| {
            names.iter().any(|name| {
                name.file == *file
                    && place.start <= name.lo.0 as usize
                    && name.hi.0 as usize <= place.end
            })
        })
    })
}

/// A function of a file: whose it is and what it declares, and its body.
struct Function {
    head: String,
    body: String,
    place: Range<usize>,
}

/// What a file says apart from its comments.
#[derive(Default)]
struct Outline {
    /// All but the functions and the `using`s.
    rest: Vec<String>,
    usings: Vec<String>,
    functions: Vec<Function>,
}

/// The words of `code` in the pieces `from`, with a space between them.
fn words(code: &Code, from: Range<u32>) -> String {
    let mut words = String::new();
    for piece in &code.tree.pieces[from.start as usize..from.end as usize] {
        let text = &code.text[piece.start as usize..piece.end as usize];
        if !text.starts_with("//") {
            words.push_str(text);
            words.push(' ');
        }
    }
    words
}

fn outline(code: &Code) -> Outline {
    let mut outline = Outline::default();
    let nodes = &code.tree.nodes;
    let (mut node, mut piece) = (1, 0);
    while node < nodes.len() {
        let own = &nodes[node];
        let is_function = matches!(code.kind(node), NodeKind::Function | NodeKind::Test);
        if !is_function && code.kind(node) != NodeKind::Using {
            node += 1;
            continue;
        }
        let row = node;
        node = own.next as usize;
        outline.rest.push(words(code, piece..own.first));
        piece = own.end;
        if !is_function {
            outline.usings.push(words(code, own.first..own.end));
            continue;
        }
        let body = code
            .child(row, Part::Body)
            .map_or(own.end, |body| nodes[body].first);
        let mut head = String::new();
        let mut around = code.parent(row);
        while around != 0 {
            if let Some(name) = code.child(around, Part::Name) {
                head.push_str(code.of(name));
                head.push(' ');
            }
            around = code.parent(around);
        }
        head.push_str(&words(code, own.first..body));
        let (start, end) = code.place(row);
        outline.functions.push(Function {
            head,
            body: words(code, body..own.end),
            place: start..end,
        });
    }
    let all = u32::try_from(code.tree.pieces.len()).unwrap_or(u32::MAX);
    outline.rest.push(words(code, piece..all));
    outline
}

/// The functions of `after` that aren't in `before`, or say something else there. `None` when
/// more than that is different.
fn differing(before: &str, after: &str) -> Option<Vec<Range<usize>>> {
    let (old, new) = (Tree::read(before), Tree::read(after));
    let old = outline(&Code::new(before, &old));
    let new = outline(&Code::new(after, &new));
    // A function that comes or goes splits the rest elsewhere.
    if old.rest.concat() != new.rest.concat() {
        return None;
    }
    let mut left: Vec<&Function> = old.functions.iter().collect();
    let mut different = Vec::new();
    for function in &new.functions {
        let is_same = |old: &&Function| old.head == function.head && old.body == function.body;
        if let Some(at) = left.iter().position(is_same) {
            left.swap_remove(at);
        } else {
            different.push(function);
        }
    }
    for function in &different {
        if let Some(at) = left.iter().position(|old| old.head == function.head) {
            left.swap_remove(at);
        }
    }
    // One that is gone, or declared in another way, may be used anywhere.
    if !left.is_empty() {
        return None;
    }
    if old.usings != new.usings {
        if old.usings.iter().any(|using| !new.usings.contains(using)) {
            return None;
        }
        // What a name leads to may be something else in all of the file.
        different = new.functions.iter().collect();
    }
    Some(
        different
            .into_iter()
            .map(|function| function.place.clone())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::differing;

    #[test]
    fn only_what_differs_is_checked() {
        let text = "using Standard\n\nA: Int => 1\n\nLamp: structure {\n    oil: Int\n\n    burn: function (self) nothing {\n        a()\n    }\n}\n\ngo: function () nothing {\n    b()\n}\n";
        let places = |after: &str| {
            let found = differing(text, after)?;
            Some(
                found
                    .into_iter()
                    .map(|place| after[place].split(':').next().unwrap_or("").to_owned())
                    .collect::<Vec<_>>(),
            )
        };
        let of = |names: &[&str]| {
            Some(
                names
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(places(text), of(&[]));
        assert_eq!(places(&text.replace("Lamp:", "// A lamp.\nLamp:")), of(&[]));
        assert_eq!(places(&text.replace("a()", "c()")), of(&["burn"]));
        assert_eq!(
            places(&text.replace("go:", "other: function () nothing {}\n\ngo:")),
            of(&["other"])
        );
        assert_eq!(
            places(&text.replace("using Standard\n", "using Standard\nusing A\n")),
            of(&["burn", "go"])
        );
        assert_eq!(places(&text.replace("=> 1", "=> 2")), None);
        assert_eq!(places(&text.replace("oil: Int", "oil: Bool")), None);
        assert_eq!(
            places(&text.replace("go: function ()", "go: function (a: Int)")),
            None
        );
        assert_eq!(places(&text.replace("using Standard\n", "")), None);
    }
}
