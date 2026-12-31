//! Driver: `Session` plus the one pipeline (`Session::run`): module load,
//! the generated `@builtin` namespace ([`builtin`]), parse, resolve, check, lower, runtime injection, DCE, the live
//! `@compile_error` check, stack-trace instrumentation, and verification.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use lilac_error::{
    codes, Diagnostic, Diags, Emitter, EmitterHuman, EmitterJson, ErrorGuaranteed, Level,
    Unreported,
};
use lilac_ir::LirModule;
use lilac_module::Fs;
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::{FileId, SourceMap, Span};

mod again;
mod builds;
pub mod builtin;
mod fixes;
mod imports;
mod notes;
mod outside;
mod renames;
mod report;
mod settings;
mod uncalled;

pub use again::LastCompile;
pub use fixes::Fix;
pub use imports::{import_kind, SystemImport};

pub use lilac_ir::{Entry, TestInputs};
pub use lilac_target::{
    Arch, CodeModel, Cpu, LinkFlavor, LinkInfo, OptimizeMode, Os, Target, LIB_SYSTEM,
};
pub use report::{Finding, Report};

pub use lilac_typeck::COMPILE_STACK_BYTES;

/// How many errors a terminal shows ([`Session::render_diagnostics`]); the
/// summary counts the rest. The session keeps them all, and JSON output
/// carries them all.
pub const SHOWN_ERRORS: usize = 10;

/// `--error-format=` selection.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ErrorFormat {
    /// `rustc`-style human output.
    #[default]
    Human,
    /// Newline-delimited JSON.
    Json,
}

/// A pipeline stage, reported to [`Config::progress`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    /// Loading and parsing the source files (the module loader, or the one
    /// file).
    Load,
    /// Reporting syntax errors, and building the definition table.
    Resolve,
    /// Deciding the top-level conditionals.
    Conditions,
    /// Type checking.
    Check,
    /// HIR to LIR.
    Lower,
    /// Injecting the `.lilac.*` runtime.
    Runtime,
    /// Dead-code elimination.
    Prune,
    /// The live `@compile_error` check and IR verification.
    Verify,
}

/// A progress event for one [`Stage`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StageEvent {
    /// The stage is starting.
    Begin,
    /// The stage finished. `count` is the files loaded ([`Stage::Load`]),
    /// the functions checked ([`Stage::Check`]) or the functions left after
    /// pruning ([`Stage::Prune`]); `None` for the other stages.
    End {
        /// The stage's item count, if it has one.
        count: Option<usize>,
    },
}

/// A progress callback. The driver only calls it; timing and printing are
/// the caller's (the driver stays I/O-free and clock-free).
pub struct Progress(Box<dyn FnMut(Stage, StageEvent) + Send + Sync>);

impl Progress {
    /// Wraps `hook` as a progress callback.
    #[must_use]
    pub fn new(hook: impl FnMut(Stage, StageEvent) + Send + Sync + 'static) -> Self {
        Self(Box::new(hook))
    }
}

impl std::fmt::Debug for Progress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Progress(..)")
    }
}

/// Per-compilation options.
#[derive(Clone, Debug, Default)]
pub struct Opts {
    /// Show full instantiation stacks (default elides past 5 frames).
    pub verbose: bool,
    /// Output format.
    pub error_format: ErrorFormat,
    /// Colour human diagnostics with ANSI codes.
    pub color: bool,
}

/// What a compile keeps for editor tooling ([`Config::keep_analysis`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Keep {
    /// Nothing (the CLI): the pipeline stops at the first failing stage,
    /// and the passes' outputs go once lowered.
    #[default]
    Nothing,
    /// The [`Analysis`] of a compile that got through type checking; the
    /// pipeline still stops at the first failing stage.
    Analysis,
    /// The [`Analysis`], with the passes run past parse and type errors so
    /// a broken program has a partial one (the language server).
    Partial,
}

/// What the last compile found, for editor tooling
/// ([`Config::keep_analysis`]). It owns the passes' outputs: the pipeline
/// lowers from them and then moves them in, so keeping it copies nothing.
#[derive(Debug)]
pub struct Analysis {
    /// Resolved definitions, namespaces and per-file scopes.
    pub resolved: lilac_resolve::Resolved,
    /// Type table (for rendering types).
    pub types: lilac_ty::Types,
    /// Declared signature of every function and hook.
    pub sigs: lilac_span::hash::HashMap<lilac_resolve::DefId, lilac_ty::FuncSig>,
    /// Checked HIR (carries `uses`), with the sites inside top-level
    /// conditions. Its `semantics` moved to [`Analysis::semantics`].
    pub hir: lilac_hir::HirProgram,
    /// The never-lowered bodies of uninstantiated generic functions
    /// (`Checked::templates`), for semantic tokens and hovers.
    pub templates: Vec<lilac_hir::HirFunc>,
    /// Non-item semantic-token sites, deduped by `(span, kind)` and sorted by
    /// `(file, lo)`.
    pub semantics: Vec<lilac_hir::SemanticSite>,
}

impl Analysis {
    /// Takes the check's outputs and the top-level conditions' editor
    /// sites.
    fn new(
        resolved: lilac_resolve::Resolved,
        types: lilac_ty::Types,
        checked: lilac_typeck::Checked,
        conditions: lilac_hir::HirProgram,
    ) -> Self {
        let lilac_typeck::Checked {
            mut hir,
            sigs,
            templates,
            ..
        } = checked;
        hir.add_sites(conditions);
        let namespaces = resolved
            .namespace_sites
            .iter()
            .map(|&span| lilac_hir::SemanticSite {
                span,
                kind: lilac_hir::SemanticKind::Namespace,
            });
        // A generic parameter's declaration colors like its uses.
        let generics = resolved.ids().flat_map(|id| {
            let def = resolved.def(id);
            def.generic_spans
                .iter()
                .enumerate()
                .map(|(position, span)| {
                    let takes_value = matches!(def.generic_types.get(position), Some(Some(_)));
                    let kind = if takes_value {
                        lilac_hir::SemanticKind::Constant
                    } else {
                        lilac_hir::SemanticKind::UserType
                    };
                    lilac_hir::SemanticSite { span: *span, kind }
                })
        });
        let semantics = merge_semantics(
            std::mem::take(&mut hir.semantics)
                .into_iter()
                .chain(namespaces)
                .chain(generics),
        );
        Self {
            resolved,
            types,
            sigs,
            hir,
            templates,
            semantics,
        }
    }
}

/// What a cancelled compile stops with ([`Session::cancelled`]): no
/// diagnostic of its own, and it keeps no analysis.
fn stopped() -> ErrorGuaranteed {
    ErrorGuaranteed::unreported(Unreported::Cancelled)
}

/// Dedups semantic-token sites by `(span, kind)` and sorts them by
/// `(file, lo)`.
fn merge_semantics(
    sites: impl Iterator<Item = lilac_hir::SemanticSite>,
) -> Vec<lilac_hir::SemanticSite> {
    let mut sites: Vec<_> = sites.collect();
    sites.sort_by_key(|site| (site.span.file.0, site.span.lo.0, site.span.hi.0));
    sites.dedup_by(|a, b| a.span == b.span && a.kind == b.kind);
    sites
}

/// One test of the run set ([`Output::tests`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestInfo {
    /// Its name, the text of `test "name"`.
    pub name: String,
    /// The dotted path of its namespace (`""` for the root).
    pub namespace: String,
    /// Where it is declared (`file:line:col`).
    pub location: String,
    /// What its answer depends on, once the program is lowered.
    pub inputs: Option<TestInputs>,
}

/// What to compile for and how: set before a compile, which only reads it.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct Config {
    /// Host (the compiler runs here).
    pub host: Target,
    /// Target (code runs here; fixes `@bit_native`).
    pub target: Target,
    /// Whether a manifest or a flag says the target. When not, what only it has
    /// against a function that nothing calls yet is not reported.
    pub has_chosen_target: bool,
    /// How diagnostics print.
    pub opts: Opts,
    /// Optimization level (read by the LLVM backend).
    pub optimize: OptimizeMode,
    /// Whether arithmetic that overflows panics, which
    /// `@builtin.Build.overflow_checks` says: by default, in every mode
    /// but `release-unsafe`
    /// ([`Config::checks_overflow`]).
    pub overflow_checks: Option<bool>,
    /// Whether a calculation that makes a NaN from numbers panics, which
    /// `@builtin.Build.nan_checks` says: by default, in Debug alone
    /// ([`Config::checks_nan`]).
    pub nan_checks: Option<bool>,
    /// Whether every function keeps where its caller is
    /// (`build.frame-pointers`), which `@builtin.Build.frame_pointers` says.
    pub frame_pointers: bool,
    /// Whether `lilac profile` runs it, which `@builtin.Build.is_profiled`
    /// says: a runtime then records it.
    pub is_profiled: bool,
    /// The processor to build for, which says what
    /// `@builtin.Target.Features` holds.
    pub cpu: Cpu,
    /// How the program enters: [`Entry::Native`] (`lilac build` without
    /// `--libc`) enters at `.lilac.start`; [`Entry::CMain`] has the C
    /// `main` call it, and sets `@builtin.Target.libc`.
    pub entry: Entry,
    /// Whether to instrument functions for panic stack traces
    /// (`lilac_ir::trace`); the CLI sets it from the mode and
    /// `--stack-traces`.
    pub stack_traces: bool,
    /// Whether to check the LIR the compiler made (`lilac_ir::verify`), and
    /// the backend its own output: both find the compiler's mistakes, never
    /// the program's. On in a compiler built with debug assertions (its own
    /// tests), else only with `--verify-ir`.
    pub verify_ir: bool,
    /// Whether to keep what the backend needs to write debug information
    /// ([`Session::debug_sources`]); the CLI sets it from the mode and
    /// `--debug-info`.
    pub debug_info: bool,
    /// Whether to check what a mounted library declares and the program does
    /// not use. On, but for a `lilac build` told otherwise
    /// (`build.check-unused`).
    pub check_unused: bool,
    /// The files whose functions call `@note` (`build.notes`), their spans in
    /// [`Session::source_map`].
    pub notes: Vec<lilac_manifest::Spanned<String>>,
    /// Whether to leave out the `assembly` functions of mounted libraries that
    /// the program does not reach. Off, but for a `lilac build` in which only the
    /// program can name one: no linker script or entry of its own.
    pub drop_unused_assembly: bool,
    /// Compiles one function to try it, and only what that uses: the name of a function
    /// of the program, which nothing else has, and the library whose `@note` it calls.
    pub tried: Option<(String, String)>,
    /// Set to check only the functions whose names are in these places of these files, with all
    /// that they use ([`lilac_typeck::Options::focus`]).
    pub focus: Option<Vec<(PathBuf, std::ops::Range<usize>)>>,
    /// Whether the next compile may start from what this one knew
    /// ([`Session::last`]): that of a compiler that stays open.
    pub keep_compile: bool,
    /// Whether to keep what each value is and what its place wants
    /// ([`lilac_hir::Meaning`]).
    pub keep_meaning: bool,
    /// Mounted libraries (`--lib Name=dir`): `using Name.X` loads `dir/X`.
    pub libraries: Vec<(String, PathBuf)>,
    /// The project's own `[imports]` (`lilac.toml`), its namespaces
    /// relative to the root namespace. Each mounted library's are read
    /// from its own manifest when it loads.
    pub imports: Vec<lilac_manifest::Import>,
    /// The project's own `[test]`, its names relative to the root namespace and
    /// their spans in [`Session::source_map`].
    pub test: Option<lilac_manifest::TestCode>,
    /// The project's own `[renamed]` (`lilac.toml`), its spans in the session's
    /// source map. Each mounted library's is read from its own manifest.
    pub renamed: Option<lilac_manifest::Renamed>,
    /// The build folder, which a folder compile does not load as a
    /// namespace; `None` means `<root>/build`. A manifest names it
    /// ([`Session::configure`]).
    pub build_dir: Option<PathBuf>,
    /// The project's global `using`s (`lilac.toml`'s `project.usings`,
    /// their spans in [`Session::source_map`]): a folder compile gives
    /// them to every project file ([`lilac_module::Project::usings`]).
    pub usings: Vec<lilac_module::Using>,
    /// Whether the unit is an executable (`lilac build`): it needs the three
    /// platform hooks (`E033`), its `@entry` must find what it calls
    /// (`E032`), and the entry stub `.lilac.start` is added as the root.
    pub require_entry: bool,
    /// Whether the unit is a shared library (`build.emit = "library"`):
    /// its roots are the project's own `export`s (`E097` with none), it
    /// has no entry stub and needs no `@entry`, and it needs `@exit` and
    /// `@compiler_print` (`E033`), since it can panic. The backend makes
    /// only those exports visible ([`Session::exports`]).
    pub library: bool,
    /// Whether this is a test build (`lilac test`): the entry stub calls
    /// `@test_entry`, which runs the tests, in place of `@entry`, so an
    /// executable needs `@test_entry`, `@exit` and `@compiler_print`, and
    /// `main` may be missing (the `@entry` that calls it is dropped).
    pub testing: bool,
    /// Whether the arms of top-level conditionals this build does not pick
    /// are checked too, each as a build that picks it (`lilac check`, `lilac
    /// test` and the editor). A mounted library's are left to the library. They
    /// report what cannot be compiled in functions that nothing calls yet, too.
    pub check_arms: bool,
    /// Whether the compile is for its problems alone: the module it gives has
    /// no more in it than the checks read, for a fraction of the memory.
    pub only_checks: bool,
    /// What a compile keeps for editor tooling, and so whether it runs
    /// past errors.
    pub keep_analysis: Keep,
    /// Called at the start and end of each pipeline [`Stage`].
    pub progress: Option<Progress>,
    /// Cancels the compile when set, by whoever holds the other end (the
    /// language server, when a newer compile is due). The pipeline checks
    /// it between stages, before each function instance it type checks and
    /// before each function it lowers. A cancelled compile returns an error
    /// with no diagnostic of its own ([`Session::cancelled`] says why), its
    /// diagnostics are incomplete, and it keeps no analysis.
    pub cancel: Option<Arc<AtomicBool>>,
    /// For tests of what holds a compiler: what it does wrong when it meets a function
    /// of this name.
    pub planted: Option<(Planted, String)>,
}

/// A mistake for [`Config::planted`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Planted {
    /// It panics.
    Panic,
    /// It goes on until it is cancelled.
    Endless,
}

impl Config {
    /// Whether this build's arithmetic panics when it overflows.
    #[must_use]
    pub fn checks_overflow(&self) -> bool {
        self.overflow_checks
            .unwrap_or(self.optimize.checks_overflow())
    }

    /// Whether this build's calculations panic when they make a NaN.
    #[must_use]
    pub fn checks_nan(&self) -> bool {
        self.nan_checks.unwrap_or(self.optimize.checks_nan())
    }
}

impl Default for Config {
    /// The real host, the canonical default target, and human errors.
    fn default() -> Self {
        Self {
            host: Target::host(),
            has_chosen_target: false,
            target: Target::default(),
            opts: Opts::default(),
            optimize: OptimizeMode::default(),
            overflow_checks: None,
            nan_checks: None,
            frame_pointers: false,
            is_profiled: false,
            cpu: Cpu::default(),
            entry: Entry::CMain,
            stack_traces: false,
            verify_ir: cfg!(debug_assertions),
            debug_info: false,
            check_unused: true,
            notes: Vec::new(),
            drop_unused_assembly: false,
            tried: None,
            focus: None,
            keep_compile: false,
            keep_meaning: false,
            libraries: Vec::new(),
            imports: Vec::new(),
            test: None,
            renamed: None,
            build_dir: None,
            usings: Vec::new(),
            require_entry: false,
            library: false,
            testing: false,
            check_arms: false,
            only_checks: false,
            keep_analysis: Keep::Nothing,
            progress: None,
            cancel: None,
            planted: None,
        }
    }
}

/// What the last compile leaves beside its module; the next one starts
/// from an empty one.
#[derive(Debug, Default)]
pub struct Output {
    /// The loaded files: identity to path.
    pub project_files: Vec<(FileId, PathBuf)>,
    /// The analysis, when [`Config::keep_analysis`] keeps one and the
    /// compile got through type checking (a later failure keeps it).
    pub analysis: Option<Analysis>,
    /// The run set: the project's tests, in the order `@test_name` and
    /// `@test_function` number them.
    pub tests: Vec<TestInfo>,
    /// Where the files say `lent`, the old name for `ref`.
    pub old_words: Vec<Span>,
    /// The files that are the user's own.
    own_files: HashSet<FileId>,
    /// Whether loading failed, so nothing in the files was looked at.
    pub is_unloaded: bool,
    /// The namespace [`Session::compile_namespace_with_stages`] compiles:
    /// its code is the user's own, though a library's.
    own_namespace: Option<String>,
    /// What the mounted libraries' manifests say.
    libraries: imports::LibraryManifests,
    /// The system libraries the live `extern`s import from
    /// ([`Session::imports`]).
    imports: Vec<SystemImport>,
    /// The functions' source names ([`Session::names`]).
    names: lilac_span::hash::HashMap<String, String>,
    /// A shared library's visible names ([`Session::exports`]).
    exports: Vec<String>,
    /// Where the module's spans point ([`Session::debug_sources`]).
    debug: Option<lilac_ir::debug::DebugSources>,
    /// What the passes made, when nobody asked for it: it goes with the
    /// session, since freeing it takes a tenth of a second, which a compiler
    /// that is about to end need not spend.
    passes: Option<Passes>,
}

/// What names gave, and types and checking when [`Session::last`] has it not.
type Passes = (
    lilac_resolve::Resolved,
    Option<(lilac_ty::Types, lilac_typeck::Checked)>,
);

/// Compilation session, threaded explicitly through every pass (no
/// globals): the configuration, the files and diagnostics that build up as it
/// compiles, and the last compile's results.
#[derive(Debug, Default)]
pub struct Session {
    /// What to compile for and how.
    pub config: Config,
    /// File contents.
    pub source_map: SourceMap,
    /// Collected diagnostics.
    pub diags: Diags,
    /// The last compile's results.
    pub output: Output,
    /// What the last compile knew, with [`Config::keep_compile`]. It may be
    /// another session's.
    pub last: Option<LastCompile>,
}

/// A point of the pipeline where a compile shows its module, in order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LirStage {
    /// As lowering made it.
    Lower,
    /// With the `.lilac.*` runtime injected, before dead-code elimination.
    Runtime,
    /// The module the compile returns.
    Final,
}

impl LirStage {
    /// Every stage, in order.
    pub const ALL: [Self; 3] = [Self::Lower, Self::Runtime, Self::Final];

    /// Its name, as `--dump-lir` names its files and the editor asks for it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Lower => "lower",
            Self::Runtime => "runtime",
            Self::Final => "final",
        }
    }
}

impl Session {
    /// Default session (real host, canonical default target, human errors).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Compiles one source file (a one-file project) through IR
    /// verification, returning the verified module.
    pub fn compile_lir(&mut self, name: &str, src: &str) -> Result<LirModule, ErrorGuaranteed> {
        self.compile_lir_with_stages(name, src, &mut |_: LirStage, _: &LirModule| {})
    }

    /// Like [`Session::compile_lir`], but invokes `on_stage` at every pipeline
    /// boundary with the stage name and the module as it stands there. Stages,
    /// in order: `lower`, `runtime` (after the
    /// `.lilac.*` prelude is injected, before DCE), and `final` (the returned
    /// module). The driver does no file I/O itself.
    pub fn compile_lir_with_stages(
        &mut self,
        name: &str,
        src: &str,
        on_stage: &mut dyn FnMut(LirStage, &LirModule),
    ) -> Result<LirModule, ErrorGuaranteed> {
        self.begin_load();
        let project = lilac_module::single_file(name, src, &mut self.source_map);
        self.run_loaded(project, false, on_stage)
    }

    /// Compiles a folder project rooted at `root`, loading every file reachable
    /// through `using` via the injected [`Fs`]. Returns the verified
    /// module.
    pub fn compile_project(
        &mut self,
        root: &Path,
        fs: &mut dyn Fs,
    ) -> Result<LirModule, ErrorGuaranteed> {
        self.compile_project_with_stages(root, fs, &mut |_: LirStage, _: &LirModule| {})
    }

    /// Like [`Session::compile_project`], but fires `on_stage` at every pipeline
    /// boundary exactly as [`Session::compile_lir_with_stages`] does.
    pub fn compile_project_with_stages(
        &mut self,
        root: &Path,
        fs: &mut dyn Fs,
        on_stage: &mut dyn FnMut(LirStage, &LirModule),
    ) -> Result<LirModule, ErrorGuaranteed> {
        self.begin_load();
        let manifests_failed = self.read_library_manifests(fs);
        let (project, failed) = lilac_module::load_with_status(
            root,
            &self.config.libraries,
            &self.renames(),
            self.config.build_dir.as_deref(),
            &self.config.usings,
            fs,
            &mut self.source_map,
            &mut self.diags,
        );
        self.run_loaded(project, failed || manifests_failed, on_stage)
    }

    /// Compiles one source file (`name`, already read as `src`) as the root
    /// namespace's only file, loading what its `using`s reach (mounted
    /// libraries, or folders next to it) through `fs`. This is how the CLI
    /// compiles a file argument.
    pub fn compile_file_with_stages(
        &mut self,
        name: &str,
        src: &str,
        fs: &mut dyn Fs,
        on_stage: &mut dyn FnMut(LirStage, &LirModule),
    ) -> Result<LirModule, ErrorGuaranteed> {
        self.begin_load();
        let manifests_failed = self.read_library_manifests(fs);
        let (project, failed) = lilac_module::load_file(
            name,
            src,
            &self.config.libraries,
            &self.renames(),
            fs,
            &mut self.source_map,
            &mut self.diags,
        );
        self.run_loaded(project, failed || manifests_failed, on_stage)
    }

    /// Starts a compile: the last one's files and analysis go, and the Load
    /// stage begins.
    fn begin_load(&mut self) {
        self.output = Output::default();
        self.report(Stage::Load, StageEvent::Begin);
    }

    /// Records a loaded project's files, ends the Load stage, and runs the
    /// pipeline unless loading failed. Every compile goes through here
    /// after [`Session::begin_load`].
    fn run_loaded(
        &mut self,
        project: lilac_module::Project,
        failed: bool,
        on_stage: &mut dyn FnMut(LirStage, &LirModule),
    ) -> Result<LirModule, ErrorGuaranteed> {
        self.output.project_files = project
            .files
            .iter()
            .map(|file| (file.file, file.path.clone()))
            .collect();
        self.output.own_files = self.own_files(&project);
        self.output.old_words = project
            .files
            .iter()
            .flat_map(|file| file.program.old_words.iter().copied())
            .collect();
        self.report(
            Stage::Load,
            StageEvent::End {
                count: Some(project.files.len()),
            },
        );
        if failed {
            self.output.is_unloaded = true;
            return Err(self.diags.already_reported());
        }
        self.run(project, on_stage)
    }

    /// Checks the namespace `namespace` (typically a mounted library folder)
    /// and everything it `using`s, with an empty root namespace. Editor
    /// tooling uses this for library files no project reaches.
    pub fn compile_namespace_with_stages(
        &mut self,
        root: &Path,
        namespace: &str,
        fs: &mut dyn Fs,
        on_stage: &mut dyn FnMut(LirStage, &LirModule),
    ) -> Result<LirModule, ErrorGuaranteed> {
        self.begin_load();
        self.output.own_namespace = Some(namespace.to_owned());
        let manifests_failed = self.read_library_manifests(fs);
        let (project, failed) = lilac_module::load_namespace(
            root,
            namespace,
            &self.config.libraries,
            &self.renames(),
            fs,
            &mut self.source_map,
            &mut self.diags,
        );
        self.run_loaded(project, failed || manifests_failed, on_stage)
    }

    /// The last compile's loaded files, identities and paths; maps
    /// diagnostic spans to file paths.
    #[must_use]
    pub fn project_files(&self) -> &[(FileId, PathBuf)] {
        &self.output.project_files
    }

    /// The last compile's analysis ([`Output::analysis`]).
    #[must_use]
    pub fn analysis(&self) -> Option<&Analysis> {
        self.output.analysis.as_ref()
    }

    /// Whether [`Config::cancel`] is set: a compile that returned an
    /// error was cut short, not failed, and its diagnostics are incomplete.
    #[must_use]
    pub fn cancelled(&self) -> bool {
        self.config
            .cancel
            .as_ref()
            .is_some_and(|cancel| cancel.load(Ordering::Relaxed))
    }

    /// Calls the progress hook, if any.
    fn report(&mut self, stage: Stage, event: StageEvent) {
        if let Some(Progress(hook)) = &mut self.config.progress {
            hook(stage, event);
        }
    }

    /// Conditions → resolve → check → lower → inject runtime → prune → live
    /// `@compile_error` check (with the reach chain) → trace (when
    /// [`Config::stack_traces`] is set) → verify. Strict mode (the CLI) stops at the
    /// first failing stage; under [`Keep::Partial`] (editor tooling) it keeps going
    /// through checking, so a broken program has a partial analysis.
    /// A set [`Config::cancel`] stops it at the next check.
    fn run(
        &mut self,
        mut project: lilac_module::Project,
        on_stage: &mut dyn FnMut(LirStage, &LirModule),
    ) -> Result<LirModule, ErrorGuaranteed> {
        const DONE: StageEvent = StageEvent::End { count: None };
        if self.cancelled() {
            return Err(stopped());
        }
        let strict = self.config.keep_analysis != Keep::Partial;
        let facts = builtin::Facts {
            target: self.config.target,
            features: self.config.cpu.features(self.config.target.arch),
            entry: self.config.entry,
            mode: self.config.optimize,
            overflow_checks: self.config.checks_overflow(),
            nan_checks: self.config.checks_nan(),
            frame_pointers: self.config.frame_pointers,
            is_profiled: self.config.is_profiled,
            fingerprint: builtin::fingerprint(
                (self.config.target, self.config.cpu),
                self.config.entry,
                (
                    self.config.optimize,
                    self.config.checks_overflow(),
                    self.config.checks_nan(),
                ),
                &project,
                &self.source_map,
            ),
            export_count: builtin::export_count(&project),
        };
        builtin::add_builtin(&mut project, facts, &mut self.source_map);
        self.report(Stage::Resolve, StageEvent::Begin);
        if project.report_syntax(&mut self.diags, strict) && strict {
            return Err(self.diags.already_reported());
        }
        let mut options = lilac_typeck::Options {
            target: self.config.target,
            // A test build may have no `main`: its `@entry` is dropped.
            require_entry: self.config.require_entry && !self.config.testing,
            check_unused: self.config.check_unused,
            notes: self.noted_files(&project),
            tried: None,
            focus: None,
            retain: self.config.keep_compile,
            meaning: self.config.keep_meaning,
            cancel: self.config.cancel.clone(),
        };
        let again = self.compile_again(&project, facts, options.clone(), on_stage);
        if let Some(result) = again {
            return result;
        }

        let mut resolved = lilac_resolve::resolve(&project, &mut self.diags);
        if let Some((name, notes)) = &self.config.tried {
            let call = resolved.ids().find(|id| resolved.def(*id).name == *name);
            options.tried = call.map(|call| lilac_typeck::Tried {
                call,
                notes: notes.clone(),
            });
        }
        options.focus = self.focus();
        if !options.notes.is_empty() {
            self.check_note_hooks(&resolved);
        }
        self.report(Stage::Resolve, DONE);
        self.report(Stage::Conditions, StageEvent::Begin);
        let mut types = lilac_ty::Types::new();
        let undecided = self.undecided(&resolved);
        let condition_sites =
            lilac_typeck::decide_conditions(&mut resolved, &mut types, &mut self.diags, &options);
        if self.cancelled() {
            return Err(stopped());
        }
        self.select_tests(&mut resolved);
        self.check_test_code(&resolved);
        if self.diags.has_errors() && strict {
            return Err(self.diags.already_reported());
        }
        self.report(Stage::Conditions, DONE);
        self.report(Stage::Check, StageEvent::Begin);
        let checked = lilac_typeck::check(&resolved, &mut types, &mut self.diags, options);
        if self.config.check_arms {
            self.check_renames(&resolved);
        }
        self.do_planted(&resolved);
        if let Some(undecided) = undecided {
            self.check_other_builds(&undecided, &resolved, facts);
        }
        if self.cancelled() {
            return Err(stopped());
        }
        let result = self.lower_checked(&checked, &resolved, &types, on_stage);
        // Kept even when a later stage failed; a cancelled compile's is
        // incomplete, so it is not.
        if self.config.keep_analysis != Keep::Nothing && !self.cancelled() {
            self.output.analysis = Some(Analysis::new(resolved, types, checked, condition_sites));
        } else {
            let mut checked = checked;
            checked.hir.uses.extend(condition_sites.uses);
            let declared = again::Declared::of(project, &self.source_map);
            let unkept = self.keep_compile(facts, declared, &resolved, types, checked, true);
            self.output.passes = Some((resolved, unkept));
        }
        result
    }

    /// The places of [`Config::focus`] in the files that were loaded.
    fn focus(&self) -> Option<Vec<lilac_span::Span>> {
        let files = &self.output.project_files;
        let places = self.config.focus.as_ref()?.iter();
        let places = places.filter_map(|(path, place)| {
            let (file, _) = files.iter().find(|(_, own)| own == path)?;
            let at = |byte: usize| u32::try_from(byte).unwrap_or(u32::MAX);
            Some(lilac_span::Span::new(at(place.start), at(place.end), *file))
        });
        Some(places.collect())
    }

    /// Makes the mistake of [`Config::planted`], when its function is there.
    fn do_planted(&self, resolved: &lilac_resolve::Resolved) {
        let Some((planted, name)) = &self.config.planted else {
            return;
        };
        if !resolved.ids().any(|id| resolved.def(id).name == *name) {
            return;
        }
        match planted {
            Planted::Panic => panic!("the planted mistake"),
            Planted::Endless => {
                while !self.cancelled() {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
        }
    }

    /// The pipeline past type checking: lower `hir` (unless checking
    /// failed), inject the runtime, prune, then the live checks, stack-trace
    /// instrumentation and verification.
    fn lower_checked(
        &mut self,
        checked: &lilac_typeck::Checked,
        resolved: &lilac_resolve::Resolved,
        types: &lilac_ty::Types,
        on_stage: &mut dyn FnMut(LirStage, &LirModule),
    ) -> Result<LirModule, ErrorGuaranteed> {
        const DONE: StageEvent = StageEvent::End { count: None };
        let hir = &checked.hir;
        if self.diags.has_errors() {
            self.report_bad_constants(&checked.bad_constants, None);
            return Err(self.diags.already_reported());
        }
        let target = self.config.target;
        lilac_lower::check_extern_signatures(hir, resolved, types, &target, &mut self.diags);
        if self.config.require_entry || self.config.library {
            self.check_platform_hooks(resolved);
        }
        if self.diags.has_errors() {
            self.report_bad_constants(&checked.bad_constants, None);
            return Err(self.diags.already_reported());
        }
        self.report(
            Stage::Check,
            StageEvent::End {
                count: Some(hir.funcs.len()),
            },
        );
        self.report(Stage::Lower, StageEvent::Begin);
        let mut lowered = lilac_lower::lower(
            hir,
            resolved,
            types,
            &self.source_map,
            self.config.target,
            lilac_lower::Asked {
                runtime_checks: self.config.optimize.has_runtime_checks(),
                only_checked: self.config.only_checks,
            },
            self.config.cancel.as_deref(),
        );
        if self.cancelled() {
            return Err(stopped());
        }
        self.report_bad_constants(&checked.bad_constants, Some(&lowered));
        if self.config.require_entry && self.config.entry == lilac_ir::Entry::CMain {
            self.check_c_main(&lowered, resolved)?;
        }
        let mut lir = std::mem::take(&mut lowered.module);
        on_stage(LirStage::Lower, &lir);
        self.report(Stage::Lower, DONE);
        self.report(Stage::Runtime, StageEvent::Begin);
        self.inject_runtime(&mut lir);
        on_stage(LirStage::Runtime, &lir);
        self.report(Stage::Runtime, DONE);
        self.report(Stage::Prune, StageEvent::Begin);
        let uncalled = self.uncalled_failures(&lir, &lowered, checked, resolved);
        self.prune(&mut lir, &lowered.roots, &lowered.symbols, resolved)?;
        if self.cancelled() {
            return Err(stopped());
        }
        self.report(
            Stage::Prune,
            StageEvent::End {
                count: Some(lir.funcs.len()),
            },
        );
        self.report(Stage::Verify, StageEvent::Begin);
        self.check_failures(&lir, &lowered, uncalled)?;
        if self.config.only_checks {
            self.report(Stage::Verify, DONE);
            return Ok(lir);
        }
        if !lir.roots.is_empty() {
            lilac_ir::settle_unwritten_globals(&mut lir);
            // Some was only named in what fell away with that.
            self.drop_assembly(&mut lir);
        }
        if self.config.testing {
            self.find_test_inputs(&lir, &lowered.symbols, resolved);
        }
        if self.config.stack_traces {
            lilac_ir::trace::instrument(&mut lir, &self.source_map, &lowered.names);
        }
        if self.config.debug_info {
            self.output.debug = Some(
                lilac_ir::debug::DebugSources::new(
                    &self.source_map,
                    &self.output.project_files,
                    lowered.names.clone(),
                    std::mem::take(&mut lowered.variables),
                    std::mem::take(&mut lowered.type_names),
                )
                .with_variants(std::mem::take(&mut lowered.variants)),
            );
        }
        if self.config.verify_ir {
            lilac_ir::verify(&lir, &mut self.diags)?;
        }
        if self.diags.has_errors() {
            return Err(self.diags.already_reported());
        }
        self.report(Stage::Verify, DONE);
        self.collect_imports(&lir, &lowered.symbols, resolved);
        self.output.names = std::mem::take(&mut lowered.names);
        on_stage(LirStage::Final, &lir);
        Ok(lir)
    }

    /// Reports what typeck found to fail whenever it runs (`E037`, `E038`,
    /// `E085`). In a program that was `lowered`, each lists every call that
    /// reaches it, live or not: it is wrong whether or not anything calls
    /// the function yet.
    fn report_bad_constants(
        &mut self,
        bad: &[lilac_typeck::BadConstant],
        lowered: Option<&lilac_lower::Lowered>,
    ) {
        if bad.is_empty() {
            return;
        }
        let graph = lowered.map(|lowered| (lilac_ir::CallGraph::new(&lowered.module), lowered));
        for bad in bad {
            let mut diagnostic = bad.diagnostic();
            if let (Some((graph, lowered)), Some(func)) = (&graph, &bad.func) {
                if let Some(symbol) = lowered.symbols.get(func) {
                    let trace = graph.trace(symbol.as_str(), bad.span, &lowered.names);
                    diagnostic = diagnostic.trace(trace);
                }
            }
            self.diags.emit(diagnostic);
        }
    }

    fn human_emitter(&self) -> EmitterHuman {
        EmitterHuman {
            color: self.config.opts.color,
            verbose: self.config.opts.verbose,
        }
    }

    /// Renders the recorded diagnostics to one string: for a terminal the
    /// first [`SHOWN_ERRORS`] errors, separated by blank lines; as JSON,
    /// every one.
    #[must_use]
    pub fn render_diagnostics(&self) -> String {
        match self.config.opts.error_format {
            ErrorFormat::Human => {
                let human = self.human_emitter();
                self.diags
                    .shown(SHOWN_ERRORS)
                    .into_iter()
                    .map(|diagnostic| human.render(diagnostic, &self.source_map))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            ErrorFormat::Json => self
                .diags
                .diagnostics()
                .iter()
                .map(|diagnostic| EmitterJson.render(diagnostic, &self.source_map))
                .collect(),
        }
    }

    /// How many errors [`Self::render_diagnostics`] leaves out.
    #[must_use]
    pub fn hidden_errors(&self) -> usize {
        self.diags.error_count().saturating_sub(SHOWN_ERRORS)
    }

    /// The human closing line (`error: aborting due to …`), preceded by a
    /// blank line; empty for JSON or when nothing was reported.
    #[must_use]
    pub fn render_summary(&self) -> String {
        if self.config.opts.error_format == ErrorFormat::Json {
            return String::new();
        }
        let warnings = self
            .diags
            .diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.level == Level::Warning)
            .count();
        let summary =
            self.human_emitter()
                .summary(self.diags.error_count(), self.hidden_errors(), warnings);
        if summary.is_empty() {
            summary
        } else {
            format!("\n{summary}")
        }
    }
}

impl Session {
    /// Keeps the project's own tests in the run set (a mounted library's
    /// and `@builtin`'s are checked, never run) and records them in
    /// [`Output::tests`].
    fn select_tests(&mut self, resolved: &mut lilac_resolve::Resolved) {
        for index in 0..resolved.tests.len() {
            let def = resolved.def(resolved.tests[index].def);
            let path = resolved.namespace_path(def.ns).to_owned();
            let run = resolved.origin(def.ns) == lilac_module::Origin::Project;
            let location = self.source_map.location(def.name_span).unwrap_or_default();
            resolved.tests[index].run = run;
            if run {
                self.output.tests.push(TestInfo {
                    name: resolved.tests[index].name.clone(),
                    namespace: path,
                    location,
                    inputs: None,
                });
            }
        }
    }

    /// Says of each test what its answer depends on ([`TestInfo::inputs`]).
    fn find_test_inputs(
        &mut self,
        lir: &LirModule,
        symbols: &HashMap<lilac_hir::FuncKey, lilac_ir::Symbol>,
        resolved: &lilac_resolve::Resolved,
    ) {
        let outside = self.outside(resolved, symbols);
        let entry = lilac_ir::entry_roots(self.config.entry, self.config.target);
        let run = resolved.tests.iter().filter(|test| test.run);
        let tests = run.map(|test| {
            let key = lilac_hir::FuncKey {
                def: test.def,
                args: Vec::new(),
            };
            symbols.get(&key).cloned().unwrap_or_default()
        });
        let tests: Vec<lilac_ir::Symbol> = tests.collect();
        let inputs = lilac_ir::test_inputs(lir, &tests, &entry, &outside, &self.source_map);
        for (test, inputs) in self.output.tests.iter_mut().zip(inputs) {
            test.inputs = Some(inputs);
        }
    }

    /// Through a C library (`--libc`) the program is entered by its C
    /// `main`, which the backend writes: an `export` or `extern` of that
    /// symbol would be a second (`E055`, `E028`).
    fn check_c_main(
        &mut self,
        lowered: &lilac_lower::Lowered,
        resolved: &lilac_resolve::Resolved,
    ) -> Result<(), ErrorGuaranteed> {
        let mut found = None;
        for func in &lowered.module.funcs {
            let export = func
                .export
                .as_ref()
                .is_some_and(|export| export.symbol == "main");
            if export || (func.is_extern && func.name.as_str() == "main") {
                found = Some((func.name.clone(), export));
            }
        }
        let Some((name, export)) = found else {
            return Ok(());
        };
        let span = lowered
            .symbols
            .iter()
            .find(|(_, symbol)| **symbol == name)
            .map_or_else(lilac_span::Span::dummy, |(key, _)| {
                resolved.def(key.def).name_span
            });
        let (code, kind) = if export {
            (codes::E055, "an `export`")
        } else {
            (codes::E028, "an `extern`")
        };
        Err(self.diags.emit(
            Diagnostic::error(code, format!("{kind} takes the C symbol `main`"))
                .label(span, true, "the symbol `main`")
                .note("with `--libc` the C library enters the program through its own `main`")
                .help("give it another symbol, or build without `--libc`"),
        ))
    }

    /// Sets `lir`'s roots and prunes what they do not reach.
    fn prune(
        &mut self,
        lir: &mut LirModule,
        entry_roots: &[lilac_ir::Symbol],
        symbols: &lilac_span::hash::HashMap<lilac_hir::FuncKey, lilac_ir::Symbol>,
        resolved: &lilac_resolve::Resolved,
    ) -> Result<(), ErrorGuaranteed> {
        let exports: HashSet<String> = lir
            .funcs
            .iter()
            .filter(|func| func.export.is_some())
            .map(|func| func.name.as_str().to_owned())
            .collect();
        // The roots: a shared library's own `export`s; the entry stub in an
        // executable, else what `@entry` calls through `@root`, and every
        // `export` beside them. With neither (a library checked alone)
        // nothing is pruned but what cannot be compiled and nothing runs.
        if self.config.library {
            let mut exports = self.library_exports(lir, symbols, resolved)?;
            exports.extend(export_library_hooks(lir));
            exports.sort();
            lir.roots = exports
                .iter()
                .map(|(name, _)| name.as_str().into())
                .collect();
            self.output.exports = exports.into_iter().map(|(_, symbol)| symbol).collect();
            lilac_ir::prune_unreachable(lir);
        } else if self.config.require_entry || !entry_roots.is_empty() {
            let mut roots = exports;
            roots.extend(entry_roots.iter().map(|root| root.as_str().to_owned()));
            if self.config.require_entry {
                let entry = lilac_ir::entry_roots(self.config.entry, self.config.target);
                roots.extend(entry.into_iter().map(str::to_owned));
            }
            let mut roots: Vec<String> = roots.into_iter().collect();
            roots.sort();
            lir.roots = roots.iter().map(|root| root.as_str().into()).collect();
            lilac_ir::prune_unreachable(lir);
        } else {
            // A library: everything it defines is kept, and of the runtime
            // only what that uses.
            lilac_ir::drop_unused_failures(lir, &exports);
            lir.roots = lir
                .funcs
                .iter()
                .filter(|func| !func.is_hidden())
                .map(|func| func.name.clone())
                .collect();
            lilac_ir::prune_unreachable(lir);
        }
        self.drop_assembly(lir);
        Ok(())
    }

    fn drop_assembly(&self, lir: &mut LirModule) {
        if self.config.drop_unused_assembly {
            lilac_ir::drop_unused_assembly(lir, |assembly| self.is_own_file(assembly.span.file));
        }
    }

    /// A shared library's roots: each `export` the project declares
    /// itself (not a mounted library's), as its LIR name and its C symbol,
    /// sorted. `E097` when there is none.
    fn library_exports(
        &mut self,
        lir: &LirModule,
        symbols: &lilac_span::hash::HashMap<lilac_hir::FuncKey, lilac_ir::Symbol>,
        resolved: &lilac_resolve::Resolved,
    ) -> Result<Vec<(String, String)>, ErrorGuaranteed> {
        let own: HashSet<&str> = symbols
            .iter()
            .filter(|(key, _)| {
                resolved.origin(resolved.def(key.def).ns) == lilac_module::Origin::Project
            })
            .map(|(_, symbol)| symbol.as_str())
            .collect();
        let mut exports: Vec<(String, String)> = lir
            .funcs
            .iter()
            .filter(|func| own.contains(func.name.as_str()))
            .filter_map(|func| {
                let export = func.export.as_ref()?;
                Some((
                    func.name.as_str().to_owned(),
                    export.symbol.as_str().to_owned(),
                ))
            })
            .collect();
        exports.sort();
        if exports.is_empty() {
            return Err(self.diags.emit(
                Diagnostic::error(codes::E097, "the library exports nothing")
                    .note("a shared library's only visible names are the project's own `export`s, and nothing else is kept")
                    .help("declare what the program loading it calls as `name: export function (…) …`"),
            ));
        }
        Ok(exports)
    }

    /// A shared library's visible names after the last compile
    /// ([`Config::library`]): the C symbols of the project's own
    /// `export`s, sorted. Empty for anything else.
    #[must_use]
    pub fn exports(&self) -> &[String] {
        &self.output.exports
    }

    /// The source name of each function of the last compile, by its symbol
    /// (`Standard.Collections.List[Standard.Int].add`).
    #[must_use]
    pub fn names(&self) -> &lilac_span::hash::HashMap<String, String> {
        &self.output.names
    }

    /// Takes what the backend needs to write the last compile's debug
    /// information: its files on disk and its functions' source names.
    /// `None` unless [`Config::debug_info`] is on and the compile lowered.
    pub fn take_debug_sources(&mut self) -> Option<lilac_ir::debug::DebugSources> {
        self.output.debug.take()
    }

    /// `E033` for each platform hook (`lilac_hir::PLATFORM_HOOKS`) the
    /// program does not define. An executable needs `@exit`,
    /// `@compiler_print` and `@entry`, or a test build `@test_entry`; a
    /// shared library needs neither entry; duplicates are `E034` in the
    /// checker.
    fn check_platform_hooks(&mut self, resolved: &lilac_resolve::Resolved) {
        let skipped: &[&str] = if self.config.library {
            &["@entry", "@test_entry"]
        } else if self.config.testing {
            &["@entry"]
        } else {
            &["@test_entry"]
        };
        let product = if self.config.library {
            "a library"
        } else {
            "an executable"
        };
        for (hook, symbol) in lilac_hir::PLATFORM_HOOKS {
            // A library's own hooks are optional, and so is a panic's head.
            let optional = symbol == lilac_hir::PANIC_HEAD_HOOK
                || lilac_hir::LIBRARY_HOOKS
                    .iter()
                    .any(|(own, _)| *own == symbol);
            if optional || skipped.contains(&hook) {
                continue;
            }
            let defined = resolved.hooks.iter().any(|&id| {
                let def = resolved.def(id);
                def.name == hook && def.parent.is_none()
            });
            if !defined {
                self.diags.emit(
                    Diagnostic::error(
                        codes::E033,
                        format!("the program defines no `{hook}`; {product} needs one"),
                    )
                    .note("a runtime library supplies `@entry`, `@test_entry`, `@exit` and `@compiler_print`")
                    .help("mount a runtime library, such as `Standard` (`--lib=Standard=<dir>`), or define the hook yourself"),
                );
            }
        }
    }

    /// Appends the runtime helpers, the panic handler `.lilac.panic` and its
    /// text (data, or templates when `@compiler_print` takes a format), and, for an executable, the entry stub `.lilac.start`. An
    /// `@exit` or `@compiler_print` hook the program does not define (only
    /// allowed outside an executable) is declared `extern` under its fixed
    /// symbol, so the panic handler links against whatever defines it.
    fn inject_runtime(&self, lir: &mut LirModule) {
        let message = lilac_ir::PanicMessage::of(lir);
        lir.funcs
            .extend(lilac_ir::build_runtime(&self.config.target));
        for hook in lilac_ir::hook_externs() {
            if !lir.funcs.iter().any(|func| func.name == hook.name) {
                lir.funcs.push(hook);
            }
        }
        let head = lir
            .funcs
            .iter()
            .any(|func| func.name == lilac_hir::PANIC_HEAD_HOOK);
        lilac_ir::panic_runtime(message, head).add_to(lir);
        if self.config.require_entry && self.config.testing {
            lir.funcs.push(lilac_ir::test_entry_point());
        } else if self.config.require_entry {
            lir.funcs.push(lilac_ir::entry_point());
        }
    }
}

/// Exports `@connect` and `@disconnect`, where the library defines them,
/// under their C symbols (`lilac_hir::LIBRARY_HOOKS`), and gives their
/// LIR names and symbols.
fn export_library_hooks(lir: &mut LirModule) -> Vec<(String, String)> {
    let mut exported = Vec::new();
    for func in &mut lir.funcs {
        let Some((_, symbol)) = lilac_hir::LIBRARY_HOOKS
            .iter()
            .find(|(hook, _)| func.name.as_str() == *hook)
        else {
            continue;
        };
        func.export = Some(lilac_ir::LirExport {
            symbol: (*symbol).into(),
            ins: func.ins.iter().map(|(_, ty)| ty.clone()).collect(),
            outs: func.outs.iter().map(|(_, ty)| ty.clone()).collect(),
        });
        exported.push((func.name.as_str().to_owned(), (*symbol).to_owned()));
    }
    exported
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The generated `@builtin.Target`/`Build` constants follow the session.
    #[test]
    fn builtin_sources_follow_the_target() {
        let facts = |triple: &str, entry, mode| builtin::Facts {
            target: Target::parse(triple).expect("triple"),
            features: lilac_target::Features::NONE.with(lilac_target::Feature::Avx2),
            entry,
            mode,
            overflow_checks: mode.checks_overflow(),
            nan_checks: mode.checks_nan(),
            frame_pointers: false,
            is_profiled: false,
            fingerprint: 0x1234,
            export_count: 2,
        };
        let [(_, types), (_, target), (_, features), (_, build)] = builtin::sources(facts(
            "x86_64-pc-windows-msvc",
            Entry::Native,
            OptimizeMode::Release,
        ));
        assert!(types.contains("Os: either {\n    Windows\n"), "{types}");
        assert!(types.contains("    X86_64\n"), "{types}");
        assert!(target.contains("os: Os => .Windows\n"), "{target}");
        assert!(target.contains("arch: Arch => .X86_64\n"), "{target}");
        assert!(
            target.contains("pointer_size: @bit_native => 0x8\n"),
            "{target}"
        );
        assert!(
            target.contains("page_size: @bit_native => 0x1000\n"),
            "{target}"
        );
        assert!(target.contains("libc: @bit8 => 0x0\n"), "{target}");
        assert!(features.contains("avx2: @bit8 => 0x1\n"), "{features}");
        assert!(features.contains("neon: @bit8 => 0x0\n"), "{features}");
        assert!(build.contains("mode: Mode => .Release\n"), "{build}");
        assert!(build.contains("overflow_checks: @bit8 => 0x1\n"), "{build}");
        assert!(build.contains("nan_checks: @bit8 => 0x0\n"), "{build}");
        assert!(build.contains("fingerprint: @bit64 => 0x1234\n"), "{build}");
        assert!(
            build.contains("export_count: @bit_native => 0x2\n"),
            "{build}"
        );

        let [_, (_, target), _, (_, build)] = builtin::sources(facts(
            "aarch64-apple-darwin",
            Entry::Native,
            OptimizeMode::Debug,
        ));
        assert!(target.contains("os: Os => .MacOs\n"), "{target}");
        assert!(
            target.contains("page_size: @bit_native => 0x4000\n"),
            "{target}"
        );
        assert!(target.contains("libc: @bit8 => 0x1\n"), "{target}");
        assert!(build.contains("mode: Mode => .Debug\n"), "{build}");
        assert!(build.contains("overflow_checks: @bit8 => 0x1\n"), "{build}");
        assert!(build.contains("nan_checks: @bit8 => 0x1\n"), "{build}");

        let [_, (_, target), _, _] = builtin::sources(facts(
            "x86_64-unknown-linux-gnu",
            Entry::CMain,
            OptimizeMode::Debug,
        ));
        assert!(target.contains("libc: @bit8 => 0x1\n"), "{target}");

        let [_, (_, target), _, _] = builtin::sources(facts(
            "riscv32-unknown-none",
            Entry::Native,
            OptimizeMode::Debug,
        ));
        assert!(target.contains("os: Os => .None\n"), "{target}");
        assert!(
            target.contains("pointer_size: @bit_native => 0x4\n"),
            "{target}"
        );
    }

    /// A `match` on `@builtin.Target.os` compiles only the target's arm, and
    /// a `@compile_error` in a dead arm is silent.
    #[test]
    fn builtin_target_match_keeps_the_live_arm() {
        let src = "win: function () nothing {\n    @compile_error(\"dead\")\n}\nlin: function () nothing {}\nmain: function () nothing {\n    match @builtin.Target.os {\n        .Windows => win()\n        .Linux => lin()\n    }\n}\n\n@entry: function (count: @bit_native, arguments: ref unknown, environment: ref unknown) nothing {\n    @root.main()\n}\n";
        let mut session = Session::new();
        session.config.target = Target::parse("x86_64-unknown-linux-gnu").expect("triple");
        let text = session
            .compile_lir("m.lilac", src)
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()))
            .to_text();
        assert!(text.contains("call @.root.lin"), "{text}");
        assert!(!text.contains("@.root.win"), "{text}");

        let mut session = Session::new();
        session.config.target = Target::parse("x86_64-pc-windows-msvc").expect("triple");
        assert!(session.compile_lir("m.lilac", src).is_err());
        assert!(session.render_diagnostics().contains("error[E031]: dead"));
    }

    /// Two externs linking one symbol with one signature become one
    /// declaration under the link name; a variadic one prints `in ...`.
    #[test]
    fn externs_merge_by_link_name() {
        let src = "a: extern \"abs\" function (v: @bit32) r: @bit32\nb: extern \"abs\" function (x: @bit32) y: @bit32\nopen: extern function (path: ref @bit8, flags: @bit32, ...) fd: @bit32\nmain: function () nothing {\n    p: @bit8 = 0x0\n    m: @bit32 = 0x1b6\n    s: @bit32 = @i_add_32(a(0x1), b(0x2))\n    fd: @bit32 = open(ref p, 0x0, m)\n}\n";
        let mut session = Session::new();
        let text = session
            .compile_lir("e.lilac", src)
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()))
            .to_text();
        assert_eq!(text.matches("extern @abs\n").count(), 1, "{text}");
        assert_eq!(text.matches("call @abs").count(), 2, "{text}");
        assert!(!text.contains("@a "), "{text}");
        assert!(text.contains("extern @open\n"), "{text}");
        assert!(text.contains("  in ...\n"), "{text}");
    }

    /// Two externs linking one symbol with different signatures are `E028`,
    /// labelling both declarations.
    #[test]
    fn extern_link_name_mismatch_is_e028() {
        let src = "a: extern \"abs\" function (v: @bit32) r: @bit32\nb: extern \"abs\" function (v: @bit64) r: @bit64\nmain: function () nothing {}\n";
        let mut session = Session::new();
        assert!(session.compile_lir("e.lilac", src).is_err());
        let text = session.render_diagnostics();
        assert!(
            text.contains("error[E028]: `abs` is declared with two different signatures"),
            "{text}"
        );
        assert!(
            text.contains("first declared as `(@bit32) @bit32`"),
            "{text}"
        );
        assert!(
            text.contains("declared here as `(@bit64) @bit64`"),
            "{text}"
        );
    }

    /// C sees only pointers, so externs of one symbol may differ in pointee:
    /// they merge into one `ref #unknown` declaration and each call casts.
    #[test]
    fn externs_differing_in_pointee_merge() {
        let src = "Text: structure {
    first: @bit8
}
a: extern \"puts\" function (s: ref @bit8) r: @bit32
b: extern \"puts\" function (s: ref Text) r: @bit32
main: function () nothing {
    t: Text = Text { first = 0x0 }
    x: @bit32 = a(ref t.first)
    y: @bit32 = b(ref t)
}
";
        let mut session = Session::new();
        let text = session
            .compile_lir("e.lilac", src)
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()))
            .to_text();
        assert_eq!(
            text.matches(
                "extern @puts
"
            )
            .count(),
            1,
            "{text}"
        );
        assert!(text.contains("in ref #unknown %s"), "{text}");
        assert_eq!(text.matches("= bitcast").count(), 2, "{text}");
    }

    /// A root function's symbol is `.root.`-prefixed, so one named like an
    /// extern's C symbol does not take it; `main` stays bare.
    #[test]
    fn root_function_does_not_take_an_extern_symbol() {
        let src = "release: extern \"free\" function (p: ref unknown) nothing
free: function () nothing {}
main: function () nothing {
    free()
    release(@address_to_ptr(0x0))
}
";
        let mut session = Session::new();
        let lir = session
            .compile_lir("e.lilac", src)
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
        let names: Vec<&str> = lir.funcs.iter().map(|func| func.name.as_str()).collect();
        assert!(names.contains(&".root.free"), "{names:?}");
        assert!(names.contains(&"free"), "{names:?}");
        assert!(names.contains(&".root.main"), "{names:?}");
    }

    /// A program that never names `@builtin` gets none of its types.
    #[test]
    fn unused_builtin_adds_nothing() {
        let mut session = Session::new();
        let text = session
            .compile_lir("hello.lilac", "main: function () nothing {\n}\n")
            .expect("compiles")
            .to_text();
        assert!(!text.contains("@builtin"), "{text}");
    }

    /// A cancelled compile stops with no diagnostic and keeps no analysis,
    /// not even one an earlier compile of the session left.
    #[test]
    fn a_cancelled_compile_stops_and_keeps_nothing() {
        let src = "main: function () nothing {\n    x: @bit8 = nope\n}\n";
        let mut session = Session::new();
        session.config.keep_analysis = Keep::Partial;
        assert!(session.compile_lir("c.lilac", src).is_err());
        assert!(session.analysis().is_some());
        assert!(!session.cancelled());

        let cancel = Arc::new(AtomicBool::new(true));
        let mut session = Session::new();
        session.config.keep_analysis = Keep::Partial;
        session.config.cancel = Some(Arc::clone(&cancel));
        assert!(session.compile_lir("c.lilac", src).is_err());
        assert!(session.cancelled());
        assert!(session.analysis().is_none());
        assert_eq!(
            session.diags.error_count(),
            0,
            "{}",
            session.render_diagnostics()
        );

        // An analysis from before the cancel is not left for a reader.
        let mut session = Session::new();
        session.config.keep_analysis = Keep::Partial;
        session.config.cancel = Some(Arc::new(AtomicBool::new(false)));
        assert!(session.compile_lir("c.lilac", src).is_err());
        assert!(session.analysis().is_some());
        session.config.cancel = Some(cancel);
        assert!(session.compile_lir("c.lilac", src).is_err());
        assert!(session.analysis().is_none());
    }

    /// A valid program that takes seconds to check in a debug build: 15
    /// levels of generics, each instantiating the next at two new argument
    /// types, so 32,767 instances (below typeck's instance budget), each
    /// body copying its argument 40 times.
    fn slow_program() -> String {
        use std::fmt::Write as _;
        let mut src = String::from(
            "A[T]: structure {\n    value: T\n}\n\nB[T]: structure {\n    value: T\n}\n\n",
        );
        for level in 1..15 {
            let _ = writeln!(src, "f{level}[T]: function (x0: T) nothing {{");
            for copy in 1..=40 {
                let _ = writeln!(src, "    x{copy}: T = x{}", copy - 1);
            }
            let next = level + 1;
            let _ = writeln!(src, "    f{next}[A[T]](A[T] {{ value = x40 }})");
            let _ = writeln!(src, "    f{next}[B[T]](B[T] {{ value = x40 }})\n}}\n");
        }
        src.push_str("f15[T]: function (x0: T) nothing {\n}\n\n");
        src.push_str("main: function () nothing {\n    f1[@bit32](0x1)\n}\n");
        src
    }

    /// Cancelling a running check stops it at the next instance: the
    /// [`slow_program`] stops soon after the token is set.
    #[test]
    fn cancelling_stops_a_slow_check() {
        let src = slow_program();
        let cancel = Arc::new(AtomicBool::new(false));
        let token = Arc::clone(&cancel);
        let compile = std::thread::Builder::new()
            .stack_size(COMPILE_STACK_BYTES)
            .spawn(move || {
                let mut session = Session::new();
                session.config.cancel = Some(token);
                let result = session.compile_lir("slow.lilac", &src);
                (result.is_err(), session.cancelled())
            })
            .expect("spawns a compile thread");
        std::thread::sleep(std::time::Duration::from_millis(300));
        let set = std::time::Instant::now();
        cancel.store(true, Ordering::Relaxed);
        let (failed, cancelled) = compile.join().expect("the compile ends");
        assert!(failed && cancelled);
        assert!(
            set.elapsed() < std::time::Duration::from_secs(2),
            "stopped {:?} after the cancel",
            set.elapsed()
        );
    }

    #[test]
    fn hello_compiles() {
        let mut session = Session::new();
        let module = session
            .compile_lir("hello.lilac", "main: function () nothing {\n}\n")
            .expect("hello should compile");
        assert!(module.funcs.iter().any(|func| func.name == ".root.main"));
        assert_eq!(session.render_diagnostics(), "");
    }

    /// `@panic` calls the handler with its own site, then ends the block.
    #[test]
    fn panic_lowers_to_the_handler_with_its_site() {
        let mut session = Session::new();
        let module = session
            .compile_lir(
                "p.lilac",
                "main: function () nothing {\n    @panic(\"stop\")\n}\n",
            )
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
        let text = module.to_text();
        assert!(text.contains("call @.lilac.panic"), "{text}");
        assert!(text.contains("unreachable"), "{text}");
        assert!(
            module
                .data
                .iter()
                .any(|datum| datum.bytes == b"  at main (p.lilac:2:5)\n"),
            "{text}"
        );
    }

    /// Stack traces off (the default) adds no frame; on, `main` links one.
    #[test]
    fn stack_traces_instrument_only_when_on() {
        let src = "main: function () nothing {\n    @panic(\"stop\")\n}\n";
        let mut off = Session::new();
        let text = off.compile_lir("p.lilac", src).expect("compiles").to_text();
        assert!(!text.contains("%.lilac.frame"), "{text}");
        let mut on = Session::new();
        on.config.stack_traces = true;
        let text = on.compile_lir("p.lilac", src).expect("compiles").to_text();
        assert!(text.contains("call @trace_head"), "{text}");
        assert!(text.contains("%.lilac.frame"), "{text}");
    }

    /// The handler and its data are pruned from a program that never panics.
    #[test]
    fn no_panic_no_handler() {
        let mut session = Session::new();
        let module = session
            .compile_lir("p.lilac", "main: function () nothing {\n}\n")
            .expect("compiles");
        assert!(module.funcs.iter().all(|func| func.name != ".lilac.panic"));
        assert!(module.data.is_empty());
    }

    #[test]
    fn analysis_is_retained_on_a_type_error() {
        let mut session = Session::new();
        session.config.keep_analysis = Keep::Analysis;
        let result = session.compile_lir(
            "bad.lilac",
            "pi: @bit32 = 0x2A\nmain: function () nothing {\n    y: @bit8 = pi\n}\n",
        );
        assert!(result.is_err(), "the body has a type error");
        let analysis = session.analysis().expect("partial analysis retained");
        assert!(
            !analysis.hir.uses.is_empty(),
            "uses must survive the error: {:?}",
            analysis.hir.uses
        );
    }

    #[test]
    fn tolerant_analysis_retained_after_syntax_and_type_errors() {
        // (a) A syntax error in one function: the recovered `ItemKind::Error`
        // does not stop the pipeline, and the surviving items still contribute
        // name/type sites to the retained HIR.
        let mut session = Session::new();
        session.config.keep_analysis = Keep::Partial;
        let result = session.compile_lir(
            "syntax.lilac",
            "broken: function ( {\n}\npi: @bit32 = 0x2A\nmain: function () nothing {\n    x: @bit32 = pi\n}\n",
        );
        assert!(result.is_err(), "errors still refuse lowering");
        let analysis = session.analysis().expect("partial analysis retained");
        assert!(
            !analysis.hir.uses.is_empty(),
            "uses must survive the syntax error: {:?}",
            analysis.hir.uses
        );

        // (b) A type error in one body: `check_bodies` runs to completion and
        // its partial HIR is retained.
        let mut session = Session::new();
        session.config.keep_analysis = Keep::Partial;
        let result = session.compile_lir(
            "type.lilac",
            "pi: @bit32 = 0x2A\nmain: function () nothing {\n    y: @bit8 = pi\n    x: @bit32 = pi\n}\n",
        );
        assert!(result.is_err(), "the body has a type error");
        let analysis = session.analysis().expect("partial analysis retained");
        assert!(
            !analysis.hir.uses.is_empty(),
            "uses must survive the type error: {:?}",
            analysis.hir.uses
        );
    }

    /// In strict mode the post-parse gate stops before `collect`, so a syntax
    /// error retains no analysis (the CLI's stop-at-the-first-failing-stage
    /// behavior is unchanged).
    #[test]
    fn strict_analysis_is_not_retained_on_syntax_error() {
        let mut session = Session::new();
        session.config.keep_analysis = Keep::Analysis;
        let result = session.compile_lir(
            "syntax.lilac",
            "broken: function ( {\n}\npi: @bit32 = 0x2A\nmain: function () nothing {\n    x: @bit32 = pi\n}\n",
        );
        assert!(result.is_err(), "strict mode refuses the syntax error");
        assert!(
            session.analysis().is_none(),
            "strict mode must stop before building the analysis"
        );
    }

    #[test]
    fn analysis_is_retained_on_success() {
        let mut session = Session::new();
        session.config.keep_analysis = Keep::Analysis;
        let result = session.compile_lir(
            "ok.lilac",
            "pi: @bit32 = 0x2A\nmain: function () nothing {\n    x: @bit32 = pi\n}\n",
        );
        assert!(result.is_ok(), "{:?}", session.render_diagnostics());
        let analysis = session.analysis().expect("analysis retained");
        assert!(!analysis.hir.uses.is_empty(), "{:?}", analysis.hir.uses);
    }

    /// The CLI keeps no analysis: with `Keep::Nothing` the passes'
    /// outputs go once lowered. A compile drops the last one's at its start,
    /// so one that stops before checking holds none.
    #[test]
    fn analysis_is_kept_only_when_asked() {
        let src = "pi: @bit32 = 0x2A\nmain: function () nothing {\n    x: @bit32 = pi\n}\n";
        let mut session = Session::new();
        assert!(session.compile_lir("ok.lilac", src).is_ok());
        assert!(session.analysis().is_none());

        let mut session = Session::new();
        session.config.keep_analysis = Keep::Analysis;
        assert!(session.compile_lir("ok.lilac", src).is_ok());
        assert!(session.analysis().is_some());
        assert!(session
            .compile_lir("bad.lilac", "main: function ( {\n}\n")
            .is_err());
        assert!(session.analysis().is_none());
    }

    /// An uninstantiated generic's checked body is kept beside the HIR, not
    /// in it: only `funcs` is lowered.
    #[test]
    fn templates_are_kept_apart_from_the_lowered_functions() {
        let src = "same[T]: function (value: T) result: T {\n    result = value\n}\nmain: function () nothing {}\n";
        let mut session = Session::new();
        session.config.keep_analysis = Keep::Analysis;
        let lir = session
            .compile_lir("t.lilac", src)
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
        let analysis = session.analysis().expect("analysis kept");
        // `@builtin.build` is another.
        let own = analysis.templates.iter();
        let own = own.filter(|func| {
            let ns = analysis.resolved.def(func.key.def).ns;
            analysis.resolved.origin(ns) == lilac_module::Origin::Project
        });
        let [template] = own.collect::<Vec<_>>()[..] else {
            panic!("one template: {:?}", analysis.templates);
        };
        assert_eq!(analysis.resolved.def(template.key.def).name, "same");
        assert!(analysis
            .hir
            .funcs
            .iter()
            .all(|func| func.key.def != template.key.def));
        assert!(!lir.to_text().contains("same"), "{}", lir.to_text());
    }

    #[test]
    fn semantic_analysis_populated_on_success_and_type_error() {
        let mut session = Session::new();
        session.config.keep_analysis = Keep::Analysis;
        let result = session.compile_lir(
            "ok.lilac",
            "main: function () nothing {\n    x: @bit32 = 0x1\n    y: @bit32 = x\n}\n",
        );
        assert!(result.is_ok(), "{}", session.render_diagnostics());
        let analysis = session.analysis().expect("analysis retained");
        assert!(
            !analysis.semantics.is_empty(),
            "semantics must be populated: {:?}",
            analysis.semantics
        );

        let mut session = Session::new();
        session.config.keep_analysis = Keep::Analysis;
        let result = session.compile_lir(
            "bad.lilac",
            "pi: @bit32 = 0x2A\nmain: function () nothing {\n    y: @bit8 = pi\n}\n",
        );
        assert!(result.is_err(), "the body has a type error");
        let analysis = session.analysis().expect("partial analysis retained");
        assert!(
            !analysis.semantics.is_empty(),
            "semantics must survive the error: {:?}",
            analysis.semantics
        );
    }

    #[test]
    fn broken_source_reports_e001() {
        let mut session = Session::new();
        let result = session.compile_lir("bad.lilac", "main: function ( {\n}\n");
        assert!(result.is_err());
        assert!(session.render_diagnostics().contains("error[E001]"));
    }

    #[test]
    fn check_runs_typeck() {
        let mut session = Session::new();
        let result = session.compile_lir(
            "bad.lilac",
            "main: function () nothing {\n    x: @bit8 = nope\n}\n",
        );
        assert!(result.is_err());
        assert!(session.render_diagnostics().contains("error[E021]"));
    }

    #[test]
    fn check_accepts_clean_typed_source() {
        let mut session = Session::new();
        let result = session.compile_lir(
            "ok.lilac",
            "@conversion: function (from: @bit32) to: @bit8 {\n    to = @truncate(from)\n}\nmain: function () nothing {\n    a: @bit32 = 0x1\n    b: @bit8 = a\n}\n",
        );
        assert!(result.is_ok(), "{}", session.render_diagnostics());
    }

    /// A source that reaches no runtime function must not keep any of the
    /// injected `.lilac.*` prelude: DCE culls it.
    #[test]
    fn no_runtime_source_culls_the_prelude() {
        let mut session = Session::new();
        let module = session
            .compile_lir("hello.lilac", "main: function () nothing {\n}\n")
            .expect("hello should compile");
        let names: Vec<&str> = module.funcs.iter().map(|f| f.name.as_str()).collect();
        assert!(
            names.iter().all(|name| !name.starts_with(".lilac.")),
            "unreachable prelude survived DCE: {names:?}"
        );
    }

    /// A source that reaches the byte-buffer runtime keeps exactly the
    /// reachable prelude functions (and no others): the `@byte_buffer_ptr`
    /// call keeps its `.lilac.` body alive.
    #[test]
    fn used_runtime_survives_dce() {
        let mut session = Session::new();
        let module = session
            .compile_lir(
                "string.lilac",
                "main: function () nothing {\n    s: @byte_buffer = \"hello\"\n    p: ref @bit8 = ref @byte_buffer_ptr(s)\n}\n",
            )
            .expect("string should compile");
        let names: Vec<&str> = module.funcs.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&".lilac.byte_buffer_ptr"), "{names:?}");
        assert!(!names.contains(&".lilac.format_args_piece"), "{names:?}");
    }

    /// A non-const `@load_u8`/`@store_u8` keeps its `.lilac.` body through DCE,
    /// closing the gap where the moved byte-access runtime had no definition.
    #[test]
    fn non_const_byte_access_keeps_runtime() {
        let mut session = Session::new();
        let module = session
            .compile_lir(
                "byte_access.lilac",
                "main: function () nothing {\n    s: @byte_buffer = \"hello\"\n    p: ref @bit8 = ref @byte_buffer_ptr(s)\n    c: @bit8 = @load_u8(ref p, 0x0)\n    @store_u8(ref p, 0x0, 0x41)\n}\n",
            )
            .expect("byte access should compile");
        let names: Vec<&str> = module.funcs.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&".lilac.load_u8"), "{names:?}");
        assert!(names.contains(&".lilac.store_u8"), "{names:?}");
    }

    #[test]
    fn pipeline_produces_lir() {
        let mut session = Session::new();
        let module = session
            .compile_lir(
                "branch.lilac",
                "main: function () nothing {\n    x: @bit8 = 0x0\n    if x {\n    }\n}\n",
            )
            .expect("branch source should lower");
        assert!(module.to_text().contains("branch"), "{}", module.to_text());
    }

    #[test]
    fn check_runs_through_verify() {
        let mut session = Session::new();
        let result = session.compile_lir(
            "ok.lilac",
            "main: function () nothing {\n    x: @bit8 = 0x1\n    if x {\n    }\n}\n",
        );
        assert!(result.is_ok(), "{}", session.render_diagnostics());
        assert_eq!(session.render_diagnostics(), "");
    }

    #[test]
    fn generic_inline_control_flow_inlines() {
        // Regression: a generic `=>` body with control flow lowers cleanly.
        let mut session = Session::new();
        let result = session.compile_lir(
            "gen.lilac",
            "pick[T]: function (x: T, c: @bit8) T => if c then x else x\nmain: function () nothing {\n    y: @bit32 = pick[@bit32](0x1, 0x1)\n}\n",
        );
        assert!(result.is_ok(), "{}", session.render_diagnostics());
        assert_eq!(session.render_diagnostics(), "");
    }

    #[test]
    fn concrete_inline_control_flow_arguments_inline() {
        // Regression: a *concrete* `=>` callee whose argument itself carries
        // control flow (a value-`if` or an inline `or`) must have its own body
        // temps renamed *before* substitution, so the argument's already-emitted
        // prelude keeps its temp id and lowering does not ICE with `use of
        // unassigned join temp`.
        for src in [
            // value-`if` argument
            "pick: function (a: @bit8, b: @bit8) @bit8 => a or b\n\
             main: function () nothing {\n    c: @bit8 = 0x1\n    r: @bit8 = pick(if c then 0x1 else 0x2, 0x3)\n}\n",
            // inline `or` argument
            "or2: function (a: @bit8, b: @bit8) @bit8 => a or b\n\
             main: function () nothing {\n    c: @bit8 = 0x1\n    r: @bit8 = or2(c or c, 0x3)\n}\n",
            // nested inline calls: `inner`'s value is `outer`'s argument
            "inner: function (a: @bit8, b: @bit8) @bit8 => a or b\n\
             outer: function (a: @bit8) @bit8 => a or a\n\
             main: function () nothing {\n    r: @bit8 = outer(inner(0x1, 0x2))\n}\n",
        ] {
            let mut session = Session::new();
            let result = session.compile_lir("inline_cf.lilac", src);
            assert!(result.is_ok(), "{}", session.render_diagnostics());
            assert_eq!(session.render_diagnostics(), "");
        }
    }

    #[test]
    fn e010_shows_both_sides() {
        let mut session = Session::new();
        let result = session.compile_lir(
            "e010.lilac",
            "set: function (r: ref @bit8) nothing {\n}\nmain: function () nothing {\n    v: @bit8 = 0x1\n    set(v)\n}\n",
        );
        assert!(result.is_err());
        let rendered = session.render_diagnostics();
        assert!(rendered.contains("error[E010]"), "{rendered}");
        assert!(rendered.contains("expected `ref @bit8`"), "{rendered}");
        assert!(rendered.contains("found `@bit8`"), "{rendered}");
    }

    #[test]
    fn mode_parses_known_names_only() {
        assert_eq!(OptimizeMode::parse("debug"), Some(OptimizeMode::Debug));
        assert_eq!(OptimizeMode::parse("release"), Some(OptimizeMode::Release));
        assert_eq!(
            OptimizeMode::parse("release-small"),
            Some(OptimizeMode::ReleaseSmall)
        );
        assert_eq!(
            OptimizeMode::parse("release-unsafe"),
            Some(OptimizeMode::ReleaseUnsafe)
        );
        assert_eq!(OptimizeMode::parse("O2"), None);
        assert_eq!(OptimizeMode::parse("bogus"), None);
        assert_eq!(OptimizeMode::default(), OptimizeMode::Debug);
    }

    #[test]
    fn target_host_is_valid_and_parse_reports_width() {
        assert!(!Target::host().to_triple().is_empty());
        assert_eq!(
            Target::parse("x86_64-pc-windows-msvc")
                .expect("valid")
                .bit_native_width(),
            64
        );
    }

    /// The integer constants of the runtime function `name` in `module`.
    fn runtime_constants(module: &LirModule, name: &str) -> Vec<u64> {
        let func = module
            .funcs
            .iter()
            .find(|func| func.name == name)
            .unwrap_or_else(|| panic!("missing runtime function `{name}`"));
        func.blocks
            .iter()
            .flat_map(|block| &block.insts)
            .filter_map(|inst| match inst {
                lilac_ir::LirInst::Const {
                    value: lilac_ir::LirConst::Int(value),
                    ..
                } => Some(*value),
                _ => None,
            })
            .collect()
    }

    /// The driver builds the f-string readers for the session's target, so
    /// a part's stride is the target's. Regression (of the stride the old
    /// runtime baked): `riscv64` once got 32-bit offsets.
    #[test]
    fn format_readers_follow_the_target() {
        for (triple, want) in [
            ("riscv64-unknown-none", vec![24, 8]),
            ("riscv32-unknown-none", vec![12, 4]),
        ] {
            let mut session = Session::new();
            session.config.target = Target::parse(triple).expect("valid triple");
            let module = session
                .compile_lir(
                    "fs.lilac",
                    "Out: structure {}\n\n@format: function (value: ref @byte_buffer, out: ref Out) nothing {}\n\nmain: function () nothing {\n    part: @byte_buffer = \"x\"\n    msg: @format_args(Out) = $\"a{part}b\"\n    first: @byte_buffer = @format_args_piece(msg, 0x0)\n}\n",
                )
                .unwrap_or_else(|_| panic!("{triple}: {}", session.render_diagnostics()));
            assert_eq!(
                runtime_constants(&module, ".lilac.format_args_piece"),
                want,
                "{triple}"
            );
        }
    }

    /// `compile_lir_with_stages` fires the hook at each boundary, in order, and
    /// the `final` stage is exactly the returned module.
    #[test]
    fn stages_hook_fires_in_order() {
        let mut session = Session::new();
        let mut texts: Vec<(LirStage, String)> = Vec::new();
        let module = session
            .compile_lir_with_stages(
                "s.lilac",
                "main: function () nothing {\n    x: @bit_native = @i_add_native(0x1, 0x2)\n}\n",
                &mut |stage, lir| texts.push((stage, lir.to_text())),
            )
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
        let names: Vec<&str> = texts.iter().map(|(stage, _)| stage.name()).collect();
        assert_eq!(names, LirStage::ALL.map(LirStage::name));
        assert_ne!(
            texts[0].1, texts[1].1,
            "runtime injection must change the module"
        );
        assert_eq!(
            texts[2].1,
            module.to_text(),
            "final stage is the returned module"
        );
    }

    /// A `@compile_error` in a function unreachable from `main` is silent:
    /// global DCE drops the function before the live-error check runs.
    #[test]
    fn unreachable_compile_error_is_silent() {
        let mut session = Session::new();
        let result = session.compile_lir(
            "dead.lilac",
            "dead: function () nothing {\n    @compile_error(\"dead\")\n}\n\nmain: function () nothing {\n}\n",
        );
        assert!(result.is_ok(), "{}", session.render_diagnostics());
    }

    /// Only the comments that a program asks for are in it, and the same ones
    /// whatever ends the lines of its file.
    #[test]
    fn only_comments_that_are_read_are_in_the_program() {
        let source = "/// Of the type,\n///  in two lines.\nShape: structure {\n\
            /// Of a field.\n    side: @bit32\n    /// Of another.\n    top: @bit32\n}\n\n\
            keep: export function (length: @bit_native) nothing {}\n\n\
            main: function () nothing {\n    keep(@byte_buffer_len(@type_doc(Shape)))\n    \
            keep(@byte_buffer_len(@field_doc(Shape, 0x1)))\n}\n\n\
            @entry: function (count: @bit_native, arguments: ref unknown, \
            environment: ref unknown) nothing {\n    @root.main()\n}\n";
        let printed = |source: &str| {
            let mut session = Session::new();
            let module = session.compile_lir("docs.lilac", source);
            let module = module.unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
            module.to_text()
        };
        let lines = printed(source);
        assert!(lines.contains("Of the type,"), "{lines}");
        assert!(lines.contains("Of another."), "{lines}");
        assert!(!lines.contains("Of a field."), "{lines}");
        assert_eq!(lines, printed(&source.replace('\n', "\r\n")));
        assert_ne!(lines, printed(&source.replace("Of another", "Of one")));
        assert_eq!(lines, printed(&source.replace("Of a field", "Of one")));
    }

    /// A `@compile_error` reachable from `main` still reports `E031`, with
    /// the call chain from `main` as a note.
    #[test]
    fn reachable_compile_error_is_e031() {
        let mut session = Session::new();
        let result = session.compile_lir(
            "live.lilac",
            "boom: function () nothing {\n    @compile_error(\"live\")\n}\n\nmain: function () nothing {\n    boom()\n}\n\n@entry: function (count: @bit_native, arguments: ref unknown, environment: ref unknown) nothing {\n    @root.main()\n}\n",
        );
        assert!(result.is_err());
        let rendered = session.render_diagnostics();
        assert!(rendered.contains("error[E031]"), "{rendered}");
        assert!(
            rendered.contains("reached from:")
                && rendered.contains("at boom (live.lilac:2:5)")
                && rendered.contains("at main (live.lilac:6:5)"),
            "{rendered}"
        );
    }

    /// Every live call site is traced, not only the shortest chain; a
    /// function whose callers are already listed is marked `[see above]`.
    #[test]
    fn compile_error_traces_every_call_site() {
        let mut session = Session::new();
        let result = session.compile_lir(
            "many.lilac",
            "boom: function () nothing {\n    @compile_error(\"many\")\n}\n\nagain: function () nothing {\n    boom()\n    again()\n}\n\nmain: function () nothing {\n    boom()\n    again()\n}\n\n@entry: function (count: @bit_native, arguments: ref unknown, environment: ref unknown) nothing {\n    @root.main()\n}\n",
        );
        assert!(result.is_err());
        let rendered = session.render_diagnostics();
        let expected = "reached from:
            at boom (many.lilac:2:5)
              at again (many.lilac:6:5)
                at again (many.lilac:7:5) [see above]
                at main (many.lilac:12:5)
              at main (many.lilac:11:5) [see above]";
        assert!(rendered.contains(expected), "{rendered}");
        assert_eq!(rendered.matches("error[E031]").count(), 1, "{rendered}");
    }

    /// A function reached only through `addr.func` marks that frame.
    #[test]
    fn address_taken_compile_error_marks_the_edge() {
        let mut session = Session::new();
        let result = session.compile_lir(
            "addr.lilac",
            "boom: function () nothing {\n    @compile_error(\"addr\")\n}\n\nmain: function () nothing {\n    f: ref function () nothing = ref boom\n}\n\n@entry: function (count: @bit_native, arguments: ref unknown, environment: ref unknown) nothing {\n    @root.main()\n}\n",
        );
        let rendered = session.render_diagnostics();
        assert!(result.is_err(), "{rendered}");
        assert!(
            rendered.contains("at main (addr.lilac:6:") && rendered.contains("[address taken]"),
            "{rendered}"
        );
    }

    /// An `export` roots the module: a `@compile_error` in one nothing
    /// calls still reports `E031`.
    #[test]
    fn exported_compile_error_is_e031() {
        let mut session = Session::new();
        let result = session.compile_lir(
            "api.lilac",
            "api: export function () nothing {\n    @compile_error(\"api\")\n}\n\nmain: function () nothing {\n}\n",
        );
        assert!(result.is_err());
        let rendered = session.render_diagnostics();
        assert!(rendered.contains("error[E031]"), "{rendered}");
        assert!(rendered.contains("at api (api.lilac:2:5)"), "{rendered}");
        assert!(!rendered.contains("at main"), "{rendered}");
    }

    /// An `export` survives pruning beside `main`, under its own symbol; a
    /// function nothing reaches does not.
    #[test]
    fn exports_are_roots() {
        let mut session = Session::new();
        let module = session
            .compile_lir(
                "lib.lilac",
                "api: export \"lib_api\" function (x: @bit32) y: @bit32 {\n    y = x\n}\n\ndead: function () nothing {\n}\n\nmain: function () nothing {\n}\n\n@entry: function (count: @bit_native, arguments: ref unknown, environment: ref unknown) nothing {\n    @root.main()\n}\n",
            )
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
        let api = module.funcs.iter().find(|func| func.name == ".root.api");
        let export = api.and_then(|func| func.export.as_ref());
        assert_eq!(export.map(|export| export.symbol.as_str()), Some("lib_api"));
        assert!(module.funcs.iter().all(|func| func.name != ".root.dead"));
    }

    /// The platform hooks a program can define itself.
    const HOOKS: &str = "@entry: function (count: @bit_native, arguments: ref unknown, environment: ref unknown) nothing {
    @root.main()
}

                         @exit: function (code: @bit32) nothing {
}

                         @compiler_print: function (text: @byte_buffer) nothing {
}
";

    fn codes(session: &Session) -> Vec<&str> {
        session
            .diags
            .diagnostics()
            .iter()
            .map(|diagnostic| diagnostic.code)
            .collect()
    }

    /// `require_entry` (set by `lilac build`) needs all three platform hooks:
    /// each missing one is `E033`. Other compiles need none.
    #[test]
    fn require_entry_needs_every_hook() {
        let main = "main: function () nothing {
}
";
        let mut session = Session::new();
        assert!(session.compile_lir("main.lilac", main).is_ok());

        let mut session = Session::new();
        session.config.require_entry = true;
        assert!(session.compile_lir("main.lilac", main).is_err());
        assert_eq!(codes(&session), ["E033", "E033", "E033"]);

        let mut session = Session::new();
        session.config.require_entry = true;
        let module = session
            .compile_lir(
                "main.lilac",
                &format!(
                    "{HOOKS}
{main}"
                ),
            )
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
        let names: Vec<&str> = module.funcs.iter().map(|func| func.name.as_str()).collect();
        for name in [".lilac.start", ".lilac.entry", ".lilac.exit", ".root.main"] {
            assert!(names.contains(&name), "{name}: {names:?}");
        }
    }

    /// Only a `--libc` build reserves the C symbol `main`, for the C
    /// library's entry: an `extern` of it checks, and links natively.
    #[test]
    fn libc_reserves_the_c_main() {
        let program = format!("{HOOKS}\nmain: function () nothing {{\n}}\nstart: extern \"main\" function () nothing\n");
        let mut session = Session::new();
        assert!(
            session.compile_lir("c.lilac", &program).is_ok(),
            "{}",
            session.render_diagnostics()
        );
        let mut session = Session::new();
        session.config.require_entry = true;
        session.config.entry = lilac_ir::Entry::Native;
        assert!(
            session.compile_lir("c.lilac", &program).is_ok(),
            "{}",
            session.render_diagnostics()
        );
        let mut session = Session::new();
        session.config.require_entry = true;
        assert!(session.compile_lir("c.lilac", &program).is_err());
        let rendered = session.render_diagnostics();
        assert!(
            rendered.contains("error[E028]: an `extern` takes the C symbol `main`"),
            "{rendered}"
        );
    }

    /// An `@entry` that calls a missing `main` is `E032` in an executable;
    /// elsewhere the hook is dropped silently, so a library checks.
    #[test]
    fn entry_without_main_is_e032_only_in_an_executable() {
        let lib = format!(
            "{HOOKS}
helper: function () nothing {{
}}
"
        );
        let mut session = Session::new();
        let module = session
            .compile_lir("lib.lilac", &lib)
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
        assert!(module.funcs.iter().all(|func| func.name != ".lilac.entry"));

        let mut session = Session::new();
        session.config.require_entry = true;
        assert!(session.compile_lir("lib.lilac", &lib).is_err());
        let rendered = session.render_diagnostics();
        assert_eq!(codes(&session), ["E032"], "{rendered}");
        assert!(
            rendered.contains("the program has no `main`, which `@entry` calls"),
            "{rendered}"
        );
    }

    /// A second definition of a platform hook is `E034`, and a wrong
    /// signature or a member hook is `E022`.
    #[test]
    fn platform_hook_duplicates_and_shapes() {
        let mut session = Session::new();
        let src = "@exit: function (code: @bit32) nothing {
}

                   @exit: function (code: @bit32) nothing {
}
";
        assert!(session.compile_lir("dup.lilac", src).is_err());
        assert_eq!(codes(&session), ["E034"]);

        for src in [
            "@exit: function (code: @bit8) nothing {
}
",
            "@entry: function () code: @bit32 => 0x0
",
            "@compiler_print: function (text: ref @byte_buffer) nothing {
}
",
            "@compiler_print: function (text: @bit32) nothing {
}
",
            "Out: structure {}
@compiler_print: function (text: ref @format_args(Out)) nothing {
}
",
            "Thing: structure {
    @entry: function () nothing {
    }
}
",
        ] {
            let mut session = Session::new();
            assert!(session.compile_lir("shape.lilac", src).is_err(), "{src}");
            assert_eq!(codes(&session), ["E022"], "{src}");
        }
    }

    /// With a `@compiler_print` that takes a format, `@panic` takes one too
    /// (a literal, an f-string, or one value), the handler takes it, and a
    /// generated message (a division by zero) is a template with no holes.
    #[test]
    fn panics_take_what_compiler_print_takes() {
        let hooks = "Out: structure {}
@format: function (value: ref @bit32, out: ref Out) nothing {}
@compiler_print: function (text: @format_args(Out)) nothing {
}
";
        let mut session = Session::new();
        let module = session
            .compile_lir(
                "p.lilac",
                &format!(
                    "{hooks}
main: function () nothing {{
    n: @bit32 = 0x7
    if n == 0x1 {{ @panic(\"literal\") }}
    if n == 0x2 {{ @panic($\"bad {{n}}\") }}
    if n == 0x3 {{ @panic(n) }}
    m: @bit32 = @i_div_u_32(0x1, n)
}}
"
                ),
            )
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
        let text = module.to_text();
        assert!(
            text.contains("in #format_args %msg"),
            "the handler takes a format: {text}"
        );
        assert!(text.contains("format \"division by zero\""), "{text}");
        assert!(text.contains("format \"panic: \""), "{text}");
        assert!(!text.contains("str = \"panic: \""), "{text}");

        // One `@compiler_print`, whatever its type.
        let mut session = Session::new();
        let src = format!("{hooks}@compiler_print: function (text: @byte_buffer) nothing {{\n}}\n");
        assert!(session.compile_lir("dup.lilac", &src).is_err());
        assert_eq!(codes(&session), ["E034"]);

        // A bytes hook keeps `@panic` a `@byte_buffer`.
        let mut session = Session::new();
        let src = "@compiler_print: function (text: @byte_buffer) nothing {
}
main: function () nothing {
    n: @bit32 = 0x7
    @panic(n)
}
";
        assert!(session.compile_lir("bytes.lilac", src).is_err());
        assert_eq!(codes(&session), ["E043"]);
    }

    /// Without `@exit` or `@compiler_print`, outside an executable, the panic
    /// handler calls them as `extern` hook declarations that keep the Lilac
    /// place ABI.
    #[test]
    fn missing_hooks_are_declared_for_the_panic_handler() {
        let mut session = Session::new();
        let module = session
            .compile_lir(
                "p.lilac",
                "main: function () nothing {
    @panic(\"no\")
}
",
            )
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
        for name in [".lilac.exit", ".lilac.compiler_print"] {
            let hook = module
                .funcs
                .iter()
                .find(|func| func.name == name)
                .unwrap_or_else(|| panic!("{name} is declared"));
            assert!(hook.is_extern && !hook.uses_c_abi(), "{name}");
        }
    }

    /// The progress hook sees every stage begin and end, in pipeline order,
    /// with the load, check and prune counts.
    #[test]
    fn progress_reports_every_stage_in_order() {
        use std::sync::{Arc, Mutex};
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let mut session = Session::new();
        session.config.progress = Some(Progress::new(move |stage, event| {
            sink.lock().expect("unpoisoned").push((stage, event));
        }));
        session
            .compile_lir("p.lilac", "main: function () nothing {\n}\n")
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
        let events = events.lock().expect("unpoisoned");
        let stages = [
            Stage::Load,
            Stage::Resolve,
            Stage::Conditions,
            Stage::Check,
            Stage::Lower,
            Stage::Runtime,
            Stage::Prune,
            Stage::Verify,
        ];
        assert_eq!(events.len(), stages.len() * 2, "{events:?}");
        for (pair, stage) in events.chunks(2).zip(stages) {
            assert_eq!(pair[0], (stage, StageEvent::Begin), "{events:?}");
            assert_eq!(pair[1].0, stage, "{events:?}");
        }
        assert_eq!(events[1].1, StageEvent::End { count: Some(1) });
        assert_eq!(events[7].1, StageEvent::End { count: Some(1) });
        assert_eq!(events[13].1, StageEvent::End { count: Some(1) });
    }

    struct TestFs {
        files: lilac_span::hash::HashMap<PathBuf, String>,
        dirs: lilac_span::hash::HashMap<PathBuf, Vec<PathBuf>>,
    }

    impl lilac_module::Fs for TestFs {
        fn read(&mut self, path: &Path) -> std::io::Result<String> {
            self.files
                .get(path)
                .cloned()
                .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no such file"))
        }

        fn list_dir(&mut self, dir: &Path) -> std::io::Result<Vec<PathBuf>> {
            self.dirs.get(dir).cloned().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "no such directory")
            })
        }

        /// No links: each path is its own canonical form.
        fn canonicalize(&mut self, path: &Path) -> std::io::Result<PathBuf> {
            if self.files.contains_key(path) || self.dirs.contains_key(path) {
                Ok(path.to_path_buf())
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "no such path",
                ))
            }
        }
    }

    /// Which of the mistakes in this file are found when only the function `name` is checked.
    #[test]
    fn only_what_functions_in_focus_use_is_checked() {
        let code = "main: function () nothing {\n    in_main()\n}\n\nfirst: function () nothing {\n    second()\n}\n\nsecond: function () nothing {\n    in_second()\n}\n\nholder[T]: function () nothing {\n    @compile_error(\"held\")\n}\n\nthird: function () nothing {\n    holder[@bit8]()\n}\n\nalone: function () nothing {\n}\n";
        let mistakes = |name: &str| {
            let root = PathBuf::from("proj");
            let file = root.join("a.lilac");
            let start = code.find(&format!("\n{name}:")).expect("it is there") + 1;
            let mut fs = TestFs {
                files: std::iter::once((file.clone(), code.to_owned())).collect(),
                dirs: std::iter::once((root.clone(), vec![file.clone()])).collect(),
            };
            let mut session = Session::new();
            session.config.keep_analysis = Keep::Partial;
            session.config.focus = Some(vec![(file, start..start + name.len())]);
            let _ = session.compile_project(&root, &mut fs);
            let found = session.render_diagnostics();
            let all = ["in_main", "in_second", "held"];
            all.into_iter()
                .filter(|name| {
                    found.contains(&format!("`{name}`")) || found.contains(&format!(": {name}"))
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(mistakes("first"), ["in_second"]);
        assert_eq!(mistakes("third"), ["held"]);
        assert_eq!(mistakes("alone"), [""; 0]);
    }

    #[test]
    fn folded_literal_lowers_to_const() {
        let mut s = Session::new();
        let lir = s
            .compile_lir(
                "d.lilac",
                "main: function () nothing {\n    x: @bit8 = 2 * 3\n}\n",
            )
            .expect("compiles");
        assert!(lir.to_text().contains("const 0x6"), "{}", lir.to_text());
    }

    #[test]
    fn division_by_zero_is_e085() {
        let mut s = Session::new();
        assert!(s
            .compile_lir(
                "d.lilac",
                "main: function () nothing {\n    x: @byte_buffer = 1 / 0\n}\n"
            )
            .is_err());
        assert!(s.render_diagnostics().contains("E085"));
    }

    /// Strict mode aborts a project compile at the first parse-failing file
    /// (today's `?` on the old `Err` return), so later files' errors are not
    /// reported.
    #[test]
    fn strict_project_aborts_at_first_parse_failing_file() {
        let root = PathBuf::from("proj");
        let a = root.join("a.lilac");
        let b = root.join("b.lilac");
        let mut fs = TestFs {
            files: [
                (a.clone(), "broken_a: function (\n".to_owned()),
                (b.clone(), "broken_b: function (\n".to_owned()),
            ]
            .into_iter()
            .collect(),
            dirs: [(root.clone(), vec![a, b])].into_iter().collect(),
        };
        let mut session = Session::new();
        let result = session.compile_project(&root, &mut fs);
        assert!(result.is_err(), "both files are broken");
        let rendered = session.render_diagnostics();
        assert_eq!(
            rendered.matches("error[E001]").count(),
            1,
            "only the first parse-failing file is reported:\n{rendered}"
        );
        assert!(rendered.contains("a.lilac"), "{rendered}");
        assert!(
            !rendered.contains("b.lilac"),
            "the later file must not be reported in strict mode:\n{rendered}"
        );
    }

    /// Every file of a compile, `@builtin`'s included, is lexed once,
    /// through a `using` and a top-level condition alike.
    #[cfg(debug_assertions)]
    #[test]
    fn each_file_is_lexed_once() {
        let root = PathBuf::from("proj");
        let main = root.join("main.lilac");
        let util = root.join("Util");
        let helper = util.join("helper.lilac");
        let mut fs = TestFs {
            files: [
                (
                    main.clone(),
                    "using Util\n\nif @builtin.Target.os == .None {\n    \
                     main: function () nothing { help() }\n}\n"
                        .to_owned(),
                ),
                (helper.clone(), "help: function () nothing {}\n".to_owned()),
            ]
            .into_iter()
            .collect(),
            dirs: [
                (root.clone(), vec![main, util.clone()]),
                (util, vec![helper]),
            ]
            .into_iter()
            .collect(),
        };
        let mut session = Session::new();
        let before = lilac_lex::runs();
        session
            .compile_project(&root, &mut fs)
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
        let facts = builtin::Facts {
            target: session.config.target,
            features: lilac_target::Features::NONE,
            entry: session.config.entry,
            mode: session.config.optimize,
            overflow_checks: true,
            nan_checks: true,
            frame_pointers: false,
            is_profiled: false,
            fingerprint: 0,
            export_count: 0,
        };
        assert_eq!(
            lilac_lex::runs() - before,
            session.project_files().len() + builtin::sources(facts).len()
        );
    }

    #[test]
    fn project_files_maps_ids_to_paths() {
        let root = PathBuf::from("proj");
        let main = root.join("main.lilac");
        let mut fs = TestFs {
            files: [(main.clone(), "main: function () nothing {\n}\n".to_owned())]
                .into_iter()
                .collect(),
            dirs: [(root.clone(), vec![main.clone()])].into_iter().collect(),
        };
        let mut session = Session::new();
        let _ = session.compile_project(&root, &mut fs);
        assert_eq!(session.project_files(), [(FileId(0), main)]);
    }

    /// A library namespace compiled alone loads like a project: the Load
    /// stage is reported with its file count, and its files are recorded.
    #[test]
    fn a_namespace_compile_reports_its_load() {
        use std::sync::{Arc, Mutex};
        let lib = PathBuf::from("lib");
        let file = lib.join("util.lilac");
        let mut fs = TestFs {
            files: [(file.clone(), "helper: function () nothing {}\n".to_owned())]
                .into_iter()
                .collect(),
            dirs: [(lib.clone(), vec![file.clone()])].into_iter().collect(),
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let mut session = Session::new();
        session.config.libraries = vec![("Util".to_owned(), lib)];
        session.config.progress = Some(Progress::new(move |stage, event| {
            sink.lock().expect("unpoisoned").push((stage, event));
        }));
        session
            .compile_namespace_with_stages(Path::new("proj"), "Util", &mut fs, &mut |_, _| {})
            .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
        let events = events.lock().expect("unpoisoned");
        assert_eq!(
            events[..2],
            [
                (Stage::Load, StageEvent::Begin),
                (Stage::Load, StageEvent::End { count: Some(1) }),
            ],
            "{events:?}"
        );
        assert_eq!(session.project_files(), [(FileId(0), file)]);
    }
    /// A mounted library's `[imports]` name the system library of each
    /// `extern` still in use, for the target's kind of system library
    /// only; an unused one, another system's, or an `extern` outside the
    /// namespaces imports nothing.
    #[test]
    fn imports_follow_the_live_externs() {
        let root = PathBuf::from("proj");
        let main = root.join("main.lilac");
        let lib = PathBuf::from("lib");
        let manifest = lib.join("lilac.toml");
        let windows = lib.join("Win");
        let calls = windows.join("calls.lilac");
        let own = lib.join("own.lilac");
        let mut fs = TestFs {
            files: [
                (
                    main.clone(),
                    "using Sys\nmain: function () nothing {\n    Sys.run()\n}\n\
                     @entry: function (count: @bit_native, arguments: ref unknown, environment: ref unknown) nothing {\n    @root.main()\n}\n"
                        .to_owned(),
                ),
                (
                    manifest.clone(),
                    "[imports]\n\"kernel32.dll\" = [\"Win\"]\n\
                     \"/usr/lib/libSystem.B.dylib\" = [\".\"]\n"
                        .to_owned(),
                ),
                (
                    calls.clone(),
                    "Beep: extern function (f: @bit32, d: @bit32) ok: @bit32\n\
                     Sleep: extern function (ms: @bit32) nothing\n"
                        .to_owned(),
                ),
                (
                    own.clone(),
                    "write: extern function (fd: @bit32) n: @bit32\n\
                     other: extern function () nothing\n\
                     run: function () nothing {\n    \
                     ok: @bit32 = Win.Beep(0x1, 0x2)\n    n: @bit32 = write(0x1)\n}\n"
                        .to_owned(),
                ),
            ]
            .into_iter()
            .collect(),
            dirs: [
                (root.clone(), vec![main]),
                (lib.clone(), vec![manifest, windows.clone(), own]),
                (windows, vec![calls]),
            ]
            .into_iter()
            .collect(),
        };
        let imports = |triple: &str, fs: &mut TestFs| {
            let mut session = Session::new();
            session.config.target = Target::parse(triple).expect("a target");
            session.config.libraries = vec![("Sys".to_owned(), lib.clone())];
            session
                .compile_project(&root, fs)
                .unwrap_or_else(|_| panic!("{}", session.render_diagnostics()));
            session.imports().to_vec()
        };
        let found = imports("x86_64-pc-windows-msvc", &mut fs);
        assert_eq!(
            found,
            [SystemImport {
                library: "kernel32.dll".to_owned(),
                kind: lilac_manifest::ImportKind::Dll,
                symbols: vec!["Beep".to_owned()],
            }]
        );
        let found = imports("aarch64-apple-darwin", &mut fs);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].library, "/usr/lib/libSystem.B.dylib");
        assert_eq!(found[0].symbols, ["write"]);
        assert!(imports("x86_64-unknown-linux-gnu", &mut fs).is_empty());
    }
}
