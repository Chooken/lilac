//! Compiling the workspace off the main thread: a [`Job`] snapshots what a
//! compile reads (documents, root, settings), runs on the worker
//! ([`spawn_worker`]), and comes back as [`Compiled`]: the retained
//! analyses and the diagnostics to publish.

use std::collections::BTreeSet;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender};
use lilac_ast::{Item, ItemKind};
use lilac_driver::{Keep, LirStage, Planted, Session, Target};
use lilac_error::{Diagnostic, Diags, ErrorGuaranteed};
use lilac_ir::LirModule;
use lilac_lex::{Lexer, TokenKind};
use lilac_manifest::{Overrides, Settings};
use lilac_module::ParsedFiles;
use lilac_parse::Parser;
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::FileId;
use lsp_types::{Diagnostic as LspDiagnostic, Url};

use crate::convert::{to_lsp_diagnostic, trace_diagnostics};
use crate::documents::Documents;
use crate::fs::{KeepingFs, OverlayFs};
use crate::hints;
use crate::index::{LirStages, Retained};
use crate::manifest;
use crate::roots::canonical_file_uri;

/// One compile's inputs, snapshotted when it starts so edits that arrive
/// meanwhile do not affect it.
pub struct Job {
    /// The edit generation the snapshot was taken at.
    pub generation: u64,
    /// The open documents.
    pub documents: Documents,
    /// The project root.
    pub root: Option<PathBuf>,
    /// The workspace's settings (its `lilac.toml` under the
    /// `lilac.libraries` setting), applied to every session.
    pub settings: Settings,
    /// The `lilac.libraries` setting, over another project's `lilac.toml`
    /// as over the workspace's.
    pub setting_libraries: Vec<(String, PathBuf)>,
    /// The workspace's `lilac.toml` and its diagnostics, published with
    /// the project's diagnostics that have no span.
    pub manifest: Option<(Url, Vec<LspDiagnostic>)>,
    /// Set by the server when a newer compile is due: every session of
    /// this job stops at its next check, and [`Job::run`] returns `None`.
    pub cancel: Arc<AtomicBool>,
    /// Whether to keep the IR at each stage for the IR view (`lilac/lir`);
    /// the server sets it once the client has asked for one. Otherwise no
    /// stage is copied.
    pub capture_lir: bool,
    /// Where `{ bundled = true }` libraries are ([`manifest::bundled_dir`]).
    pub bundled: Option<PathBuf>,
    /// Whether to keep what values are ([`lilac_hir::Meaning`]).
    pub keep_meaning: bool,
    /// The trees of the files as earlier compiles had them.
    pub parsed: ParsedFiles,
    /// Whether to find what is copied where, which an editor may show.
    pub copy_hints: bool,
    /// For tests ([`lilac_driver::Config::planted`]).
    pub planted: Option<(Planted, String)>,
}

/// A finished compile.
pub struct Compiled {
    /// The [`Job::generation`] it was compiled from.
    pub generation: u64,
    /// Whether it kept its IR stages ([`Job::capture_lir`]).
    pub captured_lir: bool,
    /// The project compile (project mode).
    pub project: Option<Retained>,
    /// Compiles of open files the project does not reach, by canonical URI.
    pub per_file: HashMap<Url, Arc<Retained>>,
    /// Diagnostics by URI (an open document under the client's spelling),
    /// with the document version they were computed from. Every open
    /// document has an entry, so clean ones are cleared.
    pub diagnostics: HashMap<Url, (Vec<LspDiagnostic>, Option<i32>)>,
    /// The version of each open document it compiled.
    pub versions: HashMap<Url, i32>,
}

/// How a compile ended.
pub enum Outcome {
    /// It finished (boxed: the analyses are large, the other outcomes
    /// small).
    Compiled(Box<Compiled>),
    /// It was cancelled ([`Job::cancel`]): it has nothing to install or
    /// publish.
    Cancelled,
    /// The compiler panicked, with this message (also printed to stderr).
    Panicked(String),
}

/// What the server has no use for any more, which takes a while to free.
#[derive(Default)]
pub struct Old {
    pub project: Option<Retained>,
    pub per_file: HashMap<Url, Arc<Retained>>,
}

/// What the compile thread is told to do.
pub enum Order {
    /// Compile. The outcome comes back.
    Compile(Box<Job>),
    /// Free this, then call the function ([`Server::close_with`](crate::server::Server::close_with)).
    LetGo(Box<Old>, fn()),
}

/// The compile thread: it runs each job it receives and sends back its
/// [`Outcome`] (the server keeps its previous analysis when the compile was
/// cancelled or the compiler panicked).
pub struct Worker {
    /// Orders for it, done one after the other.
    pub orders: Sender<Order>,
    /// How each ended, by its generation.
    pub results: Receiver<(u64, Outcome)>,
    thread: JoinHandle<()>,
}

impl Worker {
    /// Ends the thread, once the job it is at has stopped.
    pub fn stop(self) {
        drop(self.orders);
        // Its panics were results.
        let _ = self.thread.join();
    }
}

/// Starts a [`Worker`].
///
/// # Panics
///
/// When the operating system cannot start a thread.
#[must_use]
pub fn spawn_worker() -> Worker {
    let (orders, order_receiver) = crossbeam_channel::unbounded::<Order>();
    let (result_sender, results) = crossbeam_channel::unbounded();
    let thread = std::thread::Builder::new()
        .name("lilac-compile".to_owned())
        .stack_size(lilac_driver::COMPILE_STACK_BYTES)
        .spawn(move || {
            for order in order_receiver {
                let job = match order {
                    Order::Compile(job) => job,
                    Order::LetGo(old, tidy) => {
                        drop(old);
                        tidy();
                        continue;
                    }
                };
                let generation = job.generation;
                let outcome = match guarded(|| job.run()) {
                    Ok(Some(compiled)) => Outcome::Compiled(Box::new(compiled)),
                    Ok(None) => Outcome::Cancelled,
                    Err(panic) => Outcome::Panicked(panic),
                };
                if result_sender.send((generation, outcome)).is_err() {
                    break;
                }
            }
        })
        .expect("spawning the compile thread");
    Worker {
        orders,
        results,
        thread,
    }
}

/// Runs `f`, turning a panic into its message.
///
/// # Errors
///
/// The panic message when `f` panicked.
pub fn guarded<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    panic::catch_unwind(AssertUnwindSafe(f)).map_err(|payload| {
        payload
            .downcast_ref::<&str>()
            .map(|message| (*message).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "unknown panic".to_owned())
    })
}

impl Job {
    /// Compiles the project and every open file it does not reach; `None`
    /// when [`Job::cancel`] stopped it.
    #[must_use]
    pub fn run(&self) -> Option<Compiled> {
        let overlay = self.documents.overlay();
        let mut by_uri: HashMap<Url, Vec<LspDiagnostic>> = HashMap::default();
        let mut covered: HashSet<Url> = HashSet::default();
        let project = match &self.root {
            Some(root) => {
                let mut session = self.new_session(&self.settings);
                let mut fs = KeepingFs {
                    files: OverlayFs { overlay: &overlay },
                    parsed: self.parsed.clone(),
                };
                let mut capture = Capture::new(self.capture_lir);
                let result =
                    session.compile_project_with_stages(root, &mut fs, &mut |name, lir| {
                        capture.stage(name, lir);
                    });
                if self.cancelled() {
                    return None;
                }
                // Project-load errors (E025) can have no source span.
                let anchor = self.project_anchor(root);
                Some(retain(
                    session,
                    capture.finish(result),
                    self.copy_hints,
                    anchor.as_ref(),
                    &mut covered,
                    &mut by_uri,
                ))
            }
            None => None,
        };
        // In the same publish as the project's, so neither clears the other.
        if let Some((manifest, found)) = &self.manifest {
            by_uri
                .entry(manifest.clone())
                .or_default()
                .extend(found.iter().cloned());
        }
        let mut per_file = self.compile_other_projects(&overlay, &mut covered, &mut by_uri)?;
        per_file.extend(self.compile_units(&overlay, &mut covered, &mut by_uri)?);

        // Key everything by the client's spelling of an open document's URI
        // (`file:///c%3A/...`), so one document never gets two diagnostic
        // sets that overwrite each other.
        let open: HashMap<Url, Url> = self
            .documents
            .iter()
            .map(|(uri, _)| (canonical_file_uri(uri), uri.clone()))
            .collect();
        let mut diagnostics: HashMap<Url, (Vec<LspDiagnostic>, Option<i32>)> = HashMap::default();
        for (uri, found) in by_uri {
            let uri = open.get(&canonical_file_uri(&uri)).cloned().unwrap_or(uri);
            diagnostics.entry(uri).or_default().0.extend(found);
        }
        // Publish open documents even when clean, so stale sets are cleared.
        for (uri, document) in self.documents.iter() {
            diagnostics.entry(uri.clone()).or_default().1 = Some(document.version);
        }
        Some(Compiled {
            generation: self.generation,
            captured_lir: self.capture_lir,
            project,
            per_file,
            diagnostics,
            versions: self
                .documents
                .iter()
                .map(|(uri, document)| (uri.clone(), document.version))
                .collect(),
        })
    }

    /// Whether [`Job::cancel`] is set.
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Where the project's diagnostics without a source span go: the
    /// workspace's `lilac.toml`, else the root's `main.lilac`, else the
    /// first open document under the root (by URI, so the choice is stable).
    fn project_anchor(&self, root: &Path) -> Option<Url> {
        if let Some((manifest, _)) = &self.manifest {
            return Some(manifest.clone());
        }
        let open: Vec<&Url> = self
            .documents
            .iter()
            .filter(|(_, document)| document.path.starts_with(root))
            .map(|(uri, _)| uri)
            .collect();
        self.unit_anchor(root, &open)
    }

    /// Where a unit's diagnostics without a source span go: `dir`'s
    /// `main.lilac` when it exists or is open, else the first of `uris`.
    fn unit_anchor(&self, dir: &Path, uris: &[&Url]) -> Option<Url> {
        let main = dir.join("main.lilac");
        let main_open = self
            .documents
            .iter()
            .any(|(_, document)| document.path == main);
        if main.is_file() || main_open {
            return Url::from_file_path(main).ok();
        }
        uris.iter().min().map(|uri| (*uri).clone())
    }

    /// Compiles each other project an open file belongs to, under its own
    /// `lilac.toml`: the nearest one above the file, when the file is in
    /// that manifest's project root. A second folder of a multi-root
    /// workspace is one. Returns each file's compile by canonical URI;
    /// `None` when [`Job::cancel`] stopped one.
    fn compile_other_projects(
        &self,
        overlay: &HashMap<PathBuf, String>,
        covered: &mut HashSet<Url>,
        by_uri: &mut HashMap<Url, Vec<LspDiagnostic>>,
    ) -> Option<HashMap<Url, Arc<Retained>>> {
        let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let own = self.settings.manifest_dir.as_deref().map(canonical);
        let projects: BTreeSet<PathBuf> = self
            .documents
            .iter()
            .filter(|(uri, _)| !covered.contains(&canonical_file_uri(uri)))
            .filter_map(|(_, document)| {
                manifest::enclosing(&document.path, self.bundled.as_deref())
            })
            .filter(|dir| Some(canonical(dir)) != own)
            .collect();
        let overrides = Overrides {
            libraries: self.setting_libraries.clone(),
            ..Overrides::default()
        };
        let mut per_file: HashMap<Url, Arc<Retained>> = HashMap::default();
        for dir in projects {
            let Some(file) = manifest::read(&dir, self.bundled.as_deref()) else {
                continue;
            };
            by_uri
                .entry(file.uri.clone())
                .or_default()
                .extend(file.diagnostics.iter().cloned());
            let settings = Settings::resolve(file.manifest.as_ref(), &overrides, Target::host());
            let Some(root) = settings.root.clone() else {
                continue;
            };
            let root_canonical = canonical(&root);
            let any_open = self.documents.iter().any(|(uri, document)| {
                !covered.contains(&canonical_file_uri(uri))
                    && canonical(&document.path).starts_with(&root_canonical)
            });
            if !any_open {
                continue;
            }
            let mut session = self.new_session(&settings);
            let mut fs = KeepingFs {
                files: OverlayFs { overlay },
                parsed: self.parsed.clone(),
            };
            let mut capture = Capture::new(self.capture_lir);
            let result = session.compile_project_with_stages(&root, &mut fs, &mut |name, lir| {
                capture.stage(name, lir);
            });
            if self.cancelled() {
                return None;
            }
            let stages = capture.finish(result);
            let retained = Arc::new(retain(
                session,
                stages,
                self.copy_hints,
                Some(&file.uri),
                covered,
                by_uri,
            ));
            for uri in retained.uri_files.keys() {
                per_file
                    .entry(canonical_file_uri(uri))
                    .or_insert_with(|| Arc::clone(&retained));
            }
        }
        Some(per_file)
    }

    /// Compiles the open files the project did not cover (`covered`), one
    /// compile per unit, and returns each file's compile by canonical URI;
    /// `None` when [`Job::cancel`] stopped one.
    fn compile_units(
        &self,
        overlay: &HashMap<PathBuf, String>,
        covered: &mut HashSet<Url>,
        by_uri: &mut HashMap<Url, Vec<LspDiagnostic>>,
    ) -> Option<HashMap<Url, Arc<Retained>>> {
        // An open file the project does not reach is checked on its own unit
        // (see `unit_of`). Files sharing a unit share one compile, and a
        // compile also covers the open files of every unit it loads (a
        // library's root namespace loads its subfolders), so outer units go
        // first and covered files are neither recompiled nor re-published.
        let mut new_per_file: HashMap<Url, Arc<Retained>> = HashMap::default();
        let mut units: HashMap<Unit, Vec<Url>> = HashMap::default();
        let roots = entry_roots(&self.settings.libraries);
        for (uri, document) in self.documents.iter() {
            if covered.contains(&canonical_file_uri(uri)) {
                continue;
            }
            units
                .entry(unit_of(
                    &document.path,
                    &document.text,
                    &self.settings.libraries,
                    &roots,
                ))
                .or_default()
                .push(uri.clone());
        }
        let mut units: Vec<(Unit, Vec<Url>)> = units.into_iter().collect();
        units.sort_by_key(|(unit, _)| unit.order());
        for (unit, uris) in units {
            if uris
                .iter()
                .all(|uri| new_per_file.contains_key(&canonical_file_uri(uri)))
            {
                continue;
            }
            let mut session = self.new_session(&self.settings);
            let mut capture = Capture::new(self.capture_lir);
            let mut on_stage = |name, lir: &LirModule| capture.stage(name, lir);
            let mut fs = KeepingFs {
                files: OverlayFs { overlay },
                parsed: self.parsed.clone(),
            };
            let result = match &unit {
                Unit::Namespace(namespace) => {
                    let root = self.root.clone().unwrap_or_default();
                    session.compile_namespace_with_stages(&root, namespace, &mut fs, &mut on_stage)
                }
                Unit::Folder(dir) => {
                    // A folder outside the project is no file of it.
                    session.config.usings.clear();
                    session.compile_project_with_stages(dir, &mut fs, &mut on_stage)
                }
                Unit::File(_) => {
                    let Some(document) = self.documents.get(&uris[0]) else {
                        continue;
                    };
                    let name = document.path.to_string_lossy().into_owned();
                    session.compile_lir_with_stages(&name, &document.text, &mut on_stage)
                }
            };
            if self.cancelled() {
                return None;
            }
            let stages = capture.finish(result);
            let retained = Arc::new(match &unit {
                Unit::Namespace(_) => retain(
                    session,
                    stages,
                    self.copy_hints,
                    uris.iter().min(),
                    covered,
                    by_uri,
                ),
                Unit::Folder(dir) => {
                    let anchor = self.unit_anchor(dir, &uris.iter().collect::<Vec<_>>());
                    retain(
                        session,
                        stages,
                        self.copy_hints,
                        anchor.as_ref(),
                        covered,
                        by_uri,
                    )
                }
                Unit::File(_) => {
                    retain_single(session, stages, self.copy_hints, &uris[0], covered, by_uri)
                }
            });
            for uri in retained.uri_files.keys().chain(&uris) {
                new_per_file
                    .entry(canonical_file_uri(uri))
                    .or_insert_with(|| Arc::clone(&retained));
            }
        }
        Some(new_per_file)
    }

    /// A compiler session for editor use. It analyzes tolerantly and keeps
    /// the analysis, so hover/definition keep working while the buffer has
    /// syntax or type errors, and stops when [`Job::cancel`] is set. The settings
    /// give its libraries and, with a manifest, its target, mode and entry;
    /// it never requires the platform hooks, which only a build needs.
    fn new_session(&self, settings: &Settings) -> Session {
        let mut session = Session::new();
        session.configure(settings);
        session.config.cancel = Some(Arc::clone(&self.cancel));
        session.config.keep_analysis = Keep::Partial;
        session.config.check_arms = true;
        session.config.only_checks = !self.capture_lir;
        session.config.keep_meaning = self.keep_meaning;
        session.config.planted.clone_from(&self.planted);
        session
    }
}

/// A compile's IR stages for the IR view, when [`Job::capture_lir`] asks
/// for them; otherwise nothing is kept.
struct Capture {
    on: bool,
    stages: LirStages,
}

impl Capture {
    fn new(on: bool) -> Self {
        Self {
            on,
            stages: LirStages::default(),
        }
    }

    /// The compile's `on_stage` callback: copies each stage but the last,
    /// `final`, which is the compile's result ([`Capture::finish`]).
    fn stage(&mut self, stage: LirStage, lir: &LirModule) {
        if self.on && stage != LirStage::Final {
            self.stages.modules.push((stage, lir.clone()));
        }
    }

    /// The stages, with the module a compile that got through returned
    /// moved in as `final`.
    fn finish(mut self, result: Result<LirModule, ErrorGuaranteed>) -> LirStages {
        if let (true, Ok(module)) = (self.on, result) {
            self.stages.modules.push((LirStage::Final, module));
        }
        self.stages
    }
}

/// What an open file outside the project is compiled as.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Unit {
    /// A mounted library namespace (`Standard.Heap`).
    Namespace(String),
    /// A program folder (one with a `main.lilac`).
    Folder(PathBuf),
    /// The file alone (single-file mode).
    File(PathBuf),
}

impl Unit {
    /// Compile order: outer library namespaces first (they load their
    /// subfolders), then folders, then single files.
    fn order(&self) -> (usize, usize, Self) {
        match self {
            Self::Namespace(path) => (0, path.matches('.').count(), self.clone()),
            Self::Folder(_) => (1, 0, self.clone()),
            Self::File(_) => (2, 0, self.clone()),
        }
    }
}

/// The unit an open file belongs to: its namespace when it lies in a mounted
/// library; its folder when the folder is a program (has a `main.lilac`) or
/// the file declares none of the `roots` (library-style code that needs its
/// siblings); else the file alone (a loose program next to other programs,
/// or any file when no mounted library has an `@entry`).
fn unit_of(path: &Path, text: &str, libraries: &[(String, PathBuf)], roots: &[String]) -> Unit {
    let Some(dir) = path.parent() else {
        return Unit::File(path.to_path_buf());
    };
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let dir_canonical = canonical(dir);
    for (name, lib) in libraries {
        if let Ok(rest) = dir_canonical.strip_prefix(canonical(lib)) {
            let mut namespace = name.clone();
            for segment in rest.components() {
                namespace.push('.');
                namespace.push_str(&segment.as_os_str().to_string_lossy());
            }
            return Unit::Namespace(namespace);
        }
    }
    // With no runtime mounted nothing enters a program, so nothing tells
    // one from a library: the file alone is the safe unit.
    if dir.join("main.lilac").is_file() || (!roots.is_empty() && !declares_root(text, roots)) {
        return Unit::Folder(dir.to_path_buf());
    }
    Unit::File(path.to_path_buf())
}

/// Whether `text` declares a top-level function named one of `roots`, as
/// the parser reads it (in a `private` block or an arm of a conditional
/// too).
fn declares_root(text: &str, roots: &[String]) -> bool {
    fn any_root(items: &[Item], roots: &[String]) -> bool {
        items.iter().any(|item| match &item.kind {
            ItemKind::Func(_) | ItemKind::Error { function: true } => roots.contains(&item.name),
            ItemKind::Private { items } => any_root(items, roots),
            ItemKind::Conditional(conditional) => {
                conditional
                    .arms
                    .iter()
                    .any(|arm| any_root(&arm.items, roots))
                    || conditional
                        .els
                        .as_deref()
                        .is_some_and(|items| any_root(items, roots))
            }
            _ => false,
        })
    }
    if roots.is_empty() {
        return false;
    }
    any_root(&parse(text).items, roots)
}

/// `text` parsed, its errors ignored.
pub(crate) fn parse(text: &str) -> lilac_ast::Program {
    let (tokens, _) = Lexer::lex_all(text, FileId(0));
    let mut ignore = Diags::new();
    Parser::new(tokens, FileId(0)).parse_program(&mut ignore)
}

/// The names the mounted libraries' top-level `@entry` reaches through
/// `@root` (`Standard`'s calls `@root.main()`): what makes a file a program
/// of its own. Read from the libraries' files as they are on disk.
fn entry_roots(libraries: &[(String, PathBuf)]) -> Vec<String> {
    let mut roots = Vec::new();
    let mut folders: Vec<PathBuf> = libraries.iter().map(|(_, dir)| dir.clone()).collect();
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            if path
                .extension()
                .is_none_or(|extension| extension != "lilac")
            {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            if text.contains("@entry") {
                root_names(&text, &mut roots);
            }
        }
    }
    roots.sort();
    roots.dedup();
    roots
}

/// Adds to `roots` each `@root.name` inside `text`'s top-level `@entry`.
fn root_names(text: &str, roots: &mut Vec<String>) {
    let program = parse(text);
    let Some(entry) = program.items.iter().find(|item| item.name == "@entry") else {
        return;
    };
    let (tokens, _) = Lexer::lex_all(text, FileId(0));
    let inside: Vec<_> = tokens
        .iter()
        .filter(|token| entry.span.lo <= token.span.lo && token.span.hi <= entry.span.hi)
        .collect();
    for window in inside.windows(4) {
        if let [at, head, dot, name] = window {
            if at.kind == TokenKind::At
                && head.kind == TokenKind::Ident
                && head.text == "root"
                && dot.kind == TokenKind::Dot
                && name.kind == TokenKind::Ident
            {
                roots.push(name.text.clone());
            }
        }
    }
}

/// Publishes a finished multi-file compile's diagnostics into `by_uri` and
/// retains it. Diagnostics without a file go to `anchor`. Files already in
/// `covered` (published by an earlier compile) are skipped; this compile's
/// files are added to it.
fn retain(
    session: Session,
    stages: LirStages,
    copy_hints: bool,
    anchor: Option<&Url>,
    covered: &mut HashSet<Url>,
    by_uri: &mut HashMap<Url, Vec<LspDiagnostic>>,
) -> Retained {
    let file_uris: HashMap<FileId, Url> = session
        .project_files()
        .iter()
        .chain(session.manifest_files())
        .filter_map(|(id, path)| {
            Url::from_file_path(path)
                .ok()
                .map(|uri| (*id, canonical_file_uri(&uri)))
        })
        .collect();
    let uri_of = |file| file_uris.get(&file).cloned();
    for diagnostic in session.diags.diagnostics() {
        let target = primary_file(diagnostic)
            .and_then(uri_of)
            .or_else(|| anchor.cloned());
        if let Some(uri) = target.filter(|uri| !covered.contains(&canonical_file_uri(uri))) {
            if let Some(lsp) = to_lsp_diagnostic(diagnostic, &session.source_map, &uri_of) {
                by_uri.entry(uri).or_default().push(lsp);
            }
        }
        for (uri, lsp) in trace_diagnostics(diagnostic, &session.source_map, &uri_of) {
            if !covered.contains(&canonical_file_uri(&uri)) {
                by_uri.entry(uri).or_default().push(lsp);
            }
        }
    }
    let fresh: HashSet<Url> = file_uris
        .values()
        .filter(|uri| !covered.contains(*uri))
        .cloned()
        .collect();
    covered.extend(file_uris.values().cloned());
    let uri_files = file_uris
        .iter()
        .map(|(id, uri)| (uri.clone(), *id))
        .collect();
    let retained = Retained::build_with(session, file_uris, uri_files, stages, copy_hints);
    publish_hints(&retained, &fresh, by_uri);
    retained
}

/// Adds `retained`'s faded hints ([`hints`]) to `by_uri`, for the files in
/// `fresh` (those this compile publishes).
fn publish_hints(
    retained: &Retained,
    fresh: &HashSet<Url>,
    by_uri: &mut HashMap<Url, Vec<LspDiagnostic>>,
) {
    for hint in hints::hints(retained) {
        let Some(uri) = retained.file_uris.get(&hint.span.file) else {
            continue;
        };
        if let Some(lsp) = fresh
            .contains(uri)
            .then(|| hints::to_lsp_hint(retained, &hint))
            .flatten()
        {
            by_uri.entry(uri.clone()).or_default().push(lsp);
        }
    }
}

/// Like [`retain`] for a single-file compile of the document at `uri`.
fn retain_single(
    session: Session,
    stages: LirStages,
    copy_hints: bool,
    uri: &Url,
    covered: &mut HashSet<Url>,
    by_uri: &mut HashMap<Url, Vec<LspDiagnostic>>,
) -> Retained {
    covered.insert(canonical_file_uri(uri));
    let entry = by_uri.entry(uri.clone()).or_default();
    let uri_of = |file| (file == FileId(0)).then(|| uri.clone());
    for diagnostic in session.diags.diagnostics() {
        if let Some(lsp) = to_lsp_diagnostic(diagnostic, &session.source_map, &uri_of) {
            entry.push(lsp);
        }
        let sites = trace_diagnostics(diagnostic, &session.source_map, &uri_of);
        entry.extend(sites.into_iter().map(|(_, lsp)| lsp));
    }
    let file_uris = HashMap::from_iter([(FileId(0), uri.clone())]);
    let uri_files = HashMap::from_iter([(uri.clone(), FileId(0))]);
    let retained = Retained::build_with(session, file_uris, uri_files, stages, copy_hints);
    publish_hints(&retained, &HashSet::from_iter([uri.clone()]), by_uri);
    retained
}

/// The file of a diagnostic's primary label (else its first label).
fn primary_file(diagnostic: &Diagnostic) -> Option<FileId> {
    diagnostic
        .labels
        .iter()
        .find(|label| label.primary)
        .or_else(|| diagnostic.labels.first())
        .map(|label| label.span.file)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lone file outside any project, in a folder with no `main.lilac`.
    fn lone() -> PathBuf {
        std::env::temp_dir()
            .join("lilac-unit-of")
            .join("loose.lilac")
    }

    #[test]
    fn a_file_declaring_main_compiles_alone() {
        let text = "main : function () nothing {\n}\n";
        assert!(matches!(
            unit_of(&lone(), text, &[], &main()),
            Unit::File(_)
        ));
    }

    fn main() -> Vec<String> {
        vec!["main".to_owned()]
    }

    #[test]
    fn a_root_is_a_top_level_function_as_parsed() {
        let declares = |text: &str| declares_root(text, &main());
        assert!(declares(
            "private {\n    main: function () nothing {\n    }\n}\n"
        ));
        assert!(!declares("// main: function () nothing {}\n"));
        assert!(!declares(
            "s: @byte_buffer => \"main: function () nothing {}\"\n"
        ));
        assert!(!declares("main: structure {\n}\n"));
        assert!(!declares(
            "Holder: structure {\n    main: function () nothing {\n    }\n}\n"
        ));
    }

    /// What `@entry` calls through `@root` is what a program declares.
    #[test]
    fn roots_are_read_from_entry() {
        let mut roots = Vec::new();
        root_names(
            "@entry: function () nothing {\n    setup()\n    @root.start()\n}\nother: function () nothing {\n    @root.not_this()\n}\n",
            &mut roots,
        );
        assert_eq!(roots, ["start"]);
        let standard = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
        assert_eq!(entry_roots(&[("Standard".to_owned(), standard)]), ["main"]);
    }

    #[test]
    fn a_file_without_main_compiles_with_its_folder() {
        let text = "helper: function () nothing {\n}\n";
        assert!(matches!(
            unit_of(&lone(), text, &[], &main()),
            Unit::Folder(_)
        ));
        assert!(matches!(unit_of(&lone(), text, &[], &[]), Unit::File(_)));
    }
}
