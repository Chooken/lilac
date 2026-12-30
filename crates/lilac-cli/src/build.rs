//! `lilac build`: compile, write an object file, and link an executable into
//! the build folder, printing progress as it goes.
//!
//! The build folder is the manifest's `build.dir` (`build` beside
//! `lilac.toml` by default), else `<project>/build` for a folder project
//! and `./build` for a single file (`--build-dir` moves it). Each mode gets
//! a folder (`build/debug`, `build/release`, …), nested under the triple
//! for a cross target (`build/<triple>/debug`). The mode folder holds the
//! executable and `obj/` with the object file, which is kept. `-o` puts the
//! executable elsewhere. In a manifest build the linker runs in the
//! manifest's folder, so a relative link argument is relative to it, and
//! every path Lilac passes it is absolute.
//!
//! An iOS target links against Xcode's SDK into `<mode dir>/<name>.app`,
//! which [`crate::ios::bundle`] then fills and signs.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use lilac_codegen::{Backend as _, MadeFrom};
use lilac_driver::{
    CodeModel, Entry, ErrorFormat, LinkFlavor, LinkInfo, OptimizeMode, Os, Progress, Session,
};
use lilac_manifest::{Emit, Overrides, Settings};

use crate::ios;
use crate::kept::KeptObjects;
use crate::link;
use crate::progress::{Reporter, Verbosity};
use crate::unchanged::{Request, WatchedFs};
use crate::watch::{self, Until, Watch};

/// Splits the build-only flags off `args` into `overrides`, returning
/// `-o`'s path and the rest (for `parse_common`).
pub fn parse_build_flags(
    args: &[String],
    overrides: &mut Overrides,
) -> Result<(Option<PathBuf>, Vec<String>), String> {
    let mut output = None;
    let mut rest = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let nonempty = |value: &str, flag: &str| {
            if value.is_empty() {
                Err(format!("{flag} needs a value"))
            } else {
                Ok(value.to_owned())
            }
        };
        if arg == "-o" {
            let Some(path) = iter.next() else {
                return Err("-o needs a path".to_owned());
            };
            output = Some(PathBuf::from(nonempty(path, "-o")?));
        } else if let Some(dir) = arg.strip_prefix("--build-dir=") {
            overrides.build_dir = Some(PathBuf::from(nonempty(dir, "--build-dir=")?));
        } else if let Some(path) = arg.strip_prefix("--linker=") {
            overrides.linker = Some(PathBuf::from(nonempty(path, "--linker=")?));
        } else if let Some(value) = arg.strip_prefix("--link-arg=") {
            overrides.link_args.push(nonempty(value, "--link-arg=")?);
        } else if let Some(value) = arg.strip_prefix("--device=") {
            overrides.device = Some(nonempty(value, "--device=")?);
        } else if let Some(value) = arg.strip_prefix("--emit=") {
            overrides.emit =
                Some(Emit::parse(value).ok_or_else(|| {
                    format!("--emit= takes {}, not `{value}`", words(Emit::NAMES))
                })?);
        } else if let Some(value) = arg.strip_prefix("--code-model=") {
            overrides.code_model = Some(CodeModel::parse(value).ok_or_else(|| {
                format!(
                    "--code-model= takes {}, not `{value}`",
                    words(CodeModel::NAMES)
                )
            })?);
        } else if let Some(path) = arg.strip_prefix("--link-script=") {
            overrides.link_script = Some(PathBuf::from(nonempty(path, "--link-script=")?));
        } else if let Some(value) = arg.strip_prefix("--link-entry=") {
            overrides.link_entry = Some(nonempty(value, "--link-entry=")?);
        } else {
            rest.push(arg.clone());
        }
    }
    Ok((output, rest))
}

/// Where an object-only build writes: `-o`, else beside where the
/// executable would go.
fn object_layout(paths: &Layout, output: Option<&Path>, name: &str, info: &LinkInfo) -> Layout {
    let object = output.map_or_else(
        || {
            paths
                .exe
                .with_file_name(format!("{name}{}", info.obj_suffix))
        },
        Path::to_path_buf,
    );
    Layout {
        obj: object.clone(),
        exe: object,
    }
}

/// What the build makes (a test build always an executable) and the
/// target's link facts; an error when it cannot make it there.
fn product(
    settings: &Settings,
    target: lilac_driver::Target,
    purpose: Purpose,
) -> Result<(Emit, LinkInfo), ExitCode> {
    let emit = if purpose == Purpose::Use {
        settings.emit
    } else {
        Emit::Program
    };
    let command = purpose.command();
    let Some(info) = link_info(target, emit) else {
        eprintln!(
            "error: `lilac {command}` cannot link executables for `{target}`; `--emit=object` stops at the object file"
        );
        return Err(ExitCode::from(2));
    };
    if emit == Emit::Library {
        library_problem(settings, target, &info)?;
    }
    if settings.link_script.is_some() && info.flavor != LinkFlavor::Elf {
        eprintln!(
            "error: a linker script (`link.script`) is for an ELF target: Linux, or a machine with no OS"
        );
        return Err(ExitCode::from(2));
    }
    Ok((emit, info))
}

/// Refuses a shared library `target` has none of, or one built with
/// `link.libc` on where a library links natively. A Linux library always
/// goes through the C library, whatever `link.libc` says, as the program
/// loading it must: only the C library's loader loads one.
fn library_problem(
    settings: &Settings,
    target: lilac_driver::Target,
    info: &LinkInfo,
) -> Result<(), ExitCode> {
    let problem = if info.library.is_none() {
        Some(format!(
            "`lilac build` makes no shared library for `{target}`"
        ))
    } else if target.os != Os::Linux && settings.libc == Some(true) {
        Some(format!(
            "a shared library for `{target}` links natively: turn `libc` off"
        ))
    } else {
        None
    };
    match problem {
        Some(message) => {
            eprintln!("error: {message}");
            Err(ExitCode::from(2))
        }
        None => Ok(()),
    }
}

/// Where a shared library goes: `-o`, else the mode folder, named the
/// target's way (`name.dll`, `libname.so`, `libname.dylib`).
fn library_path(paths: &Layout, output: Option<&Path>, name: &str, info: &LinkInfo) -> PathBuf {
    let (prefix, suffix) = info.library.unwrap_or(("", ""));
    output.map_or_else(
        || paths.exe.with_file_name(format!("{prefix}{name}{suffix}")),
        Path::to_path_buf,
    )
}

/// The target's link facts; for an object only, a target `lilac build`
/// cannot link has the object suffix and entry of one it can.
fn link_info(target: lilac_driver::Target, emit: Emit) -> Option<LinkInfo> {
    target.link_info().or_else(|| {
        (emit == Emit::Object).then_some(LinkInfo {
            flavor: LinkFlavor::Elf,
            exe_suffix: "",
            obj_suffix: if target.os == Os::Windows {
                ".obj"
            } else {
                ".o"
            },
            build_id: false,
            entry_symbol: ".lilac.native_entry",
            runtime_imports: &[],
            libc_libs: &[],
            dynamic_linker: None,
            library: None,
        })
    })
}

/// `words` as `"a"`, `"b"` or `"c"`.
fn words(words: &[&str]) -> String {
    let quoted: Vec<String> = words.iter().map(|word| format!("`{word}`")).collect();
    match quoted.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// Where a build's files go.
#[derive(Debug, PartialEq)]
pub struct Layout {
    /// The object file, `<mode dir>/obj/<name><obj suffix>`.
    pub obj: PathBuf,
    /// The executable.
    pub exe: PathBuf,
}

impl Layout {
    /// The layout with both paths absolute.
    fn absolute(self) -> Self {
        Self {
            obj: absolute(&self.obj),
            exe: absolute(&self.exe),
        }
    }
}

/// Computes the build layout in the build folder `build_dir`. `output` is
/// `-o`; `cross` is the triple when it differs from the host.
pub fn layout(
    name: &str,
    build_dir: &Path,
    output: Option<&Path>,
    mode: &str,
    cross: Option<&str>,
    info: &LinkInfo,
) -> Layout {
    let mut dir = build_dir.to_path_buf();
    if let Some(triple) = cross {
        dir.push(triple);
    }
    dir.push(mode);
    let exe = output.map_or_else(
        || dir.join(format!("{name}{}", info.exe_suffix)),
        Path::to_path_buf,
    );
    Layout {
        obj: dir.join("obj").join(format!("{name}{}", info.obj_suffix)),
        exe,
    }
}

/// The program name without a manifest: the file stem, or the project
/// folder's name.
fn program_name(input: &Path, is_dir: bool) -> String {
    let named = if is_dir {
        std::fs::canonicalize(input).ok().and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
    } else {
        input
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
    };
    named.unwrap_or_else(|| "main".to_owned())
}

/// A path made absolute against the working folder, for a linker that runs
/// in another one.
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn cmd_build(args: &[String]) -> ExitCode {
    match args.iter().find_map(|arg| Until::of_flag(arg)) {
        Some(Ok(until)) => {
            let rest = args.iter().filter(|arg| Until::of_flag(arg).is_none());
            return watch::watch(&rest.cloned().collect::<Vec<_>>(), until);
        }
        Some(Err(problem)) => {
            eprintln!("{problem}\n{}", crate::HELP_HINT);
            return ExitCode::from(2);
        }
        None => {}
    }

    match build(args, Purpose::Use, None) {
        Ok(built) => {
            // The process ends here, and takes all of it at once.
            std::mem::forget(built);
            ExitCode::SUCCESS
        }
        Err(code) => code,
    }
}

/// What a build is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Purpose {
    /// `lilac build`, `lilac run`: what the settings say.
    Use,
    /// `lilac test`: its entry runs the tests.
    Test,
    /// `lilac profile`: it records itself.
    Profile,
    /// `lilac profile --compare`: the same beside the last one, which it is
    /// compared with.
    Compare,
}

impl Purpose {
    /// What comes after the program's name in the file's.
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Use => "",
            Self::Test => "-test",
            Self::Profile => "-profile",
            Self::Compare => "-profile-new",
        }
    }

    /// The command that builds for it.
    fn command(self) -> &'static str {
        match self {
            Self::Use => "build",
            Self::Test => "test",
            Self::Profile | Self::Compare => "profile",
        }
    }

    fn is_profile(self) -> bool {
        matches!(self, Self::Profile | Self::Compare)
    }
}

/// A linked executable.
pub struct Built {
    /// Where it is.
    pub exe: PathBuf,
    /// Its first object file.
    pub object: PathBuf,
    /// What was compiled for it: the folder of its code, or one file.
    pub input: PathBuf,
    /// The folder that builds go in.
    pub build_dir: PathBuf,
    /// The app bundle holding it, for an iOS target.
    pub app: Option<PathBuf>,
    /// The target it is for.
    pub target: lilac_driver::Target,
    /// The settings it was built with.
    pub settings: Settings,
    /// The compile's session (a test build's [`Output::tests`]).
    pub session: Session,
    /// The reporter the build printed through.
    pub reporter: Reporter,
    /// The program, unless nothing was compiled.
    pub module: Option<lilac_ir::LirModule>,
}

/// What `args` ask for, read and decided.
struct Plan {
    settings: Settings,
    session: Session,
    reporter: Reporter,
    /// The file or folder as it was given, and what to compile for it.
    given: String,
    input: PathBuf,
    name: String,
    emit: Emit,
    info: LinkInfo,
    build_dir: PathBuf,
    paths: Layout,
    app: Option<App>,
    dump_dir: Option<PathBuf>,
}

impl Plan {
    fn new(args: &[String], purpose: Purpose, watch: Option<&mut Watch>) -> Result<Self, ExitCode> {
        let (output, mut common) = parse_args(args)?;
        let verbosity = common.verbosity(Some(Verbosity::Normal));
        let verbosity = verbosity.unwrap_or(Verbosity::Normal);
        let reporter = Reporter::new(verbosity, common.session.config.opts.color);
        if let Some(watch) = watch {
            watch.start(&common.file, reporter.clone());
        }

        let (settings, input) = common.configure()?;
        let mut session = common.session;
        set_defaults(&mut session, &settings, purpose);
        if settings.target.is_none() {
            session.config.target = session.config.host;
        }
        crate::check_cpu(&session)?;
        let target = session.config.target;
        let (emit, info) = product(&settings, target, purpose)?;

        let (name, build_dir) = name_and_folder(&settings, &input, purpose);
        let mode = session.config.optimize.name();
        let triple = target.to_triple();
        let cross = (target != session.config.host).then_some(triple.as_str());
        let output = output.as_deref();
        let mut paths = layout(&name, &build_dir, output, mode, cross, &info);
        match emit {
            Emit::Object => paths = object_layout(&paths, output, &name, &info),
            Emit::Library => paths.exe = library_path(&paths, output, &name, &info),
            Emit::Program => {}
        }
        let app = if emit == Emit::Program {
            App::prepare(&settings, target, purpose, &name, &mut paths)?
        } else {
            None
        };
        // The linker runs in the manifest's folder, so Lilac's own paths are
        // absolute.
        if settings.manifest_dir.is_some() {
            paths = paths.absolute();
        }

        set_product(&mut session, &settings, emit, purpose);
        Ok(Self {
            settings,
            session,
            reporter,
            given: common.file,
            input,
            name,
            emit,
            info,
            build_dir,
            paths,
            app,
            dump_dir: common.dump_lir,
        })
    }

    /// What it is asked for, as [`crate::unchanged`] compares it.
    fn request(&self) -> Request<'_> {
        Request {
            session: &self.session,
            settings: &self.settings,
            emit: self.emit,
            input: &self.input,
            build_dir: &self.build_dir,
            object: &self.paths.obj,
            product: &self.paths.exe,
            link_dir: self.settings.manifest_dir.as_deref(),
        }
    }

    /// Links `module` and finishes the app around it. Gives the files the
    /// linker read that no setting names.
    fn link(&mut self, module: &lilac_ir::LirModule) -> Result<Vec<PathBuf>, ExitCode> {
        let debug = debug_sources(&mut self.session);
        let link = Link {
            emit: self.emit,
            settings: &self.settings,
            info: &self.info,
            paths: &self.paths,
            dir: self.settings.manifest_dir.as_deref(),
            sdk: self.app.as_ref().map(|app| &app.sdk),
        };
        let linked = emit_and_link(module, &self.session, debug, &link, &self.reporter);
        let linked = linked.map_err(|err| {
            self.reporter.error(&err);
            ExitCode::from(1)
        })?;

        if let Some(app) = &self.app {
            let target = self.session.config.target;
            app.finish(
                &self.name,
                &self.settings,
                target,
                &self.paths,
                &self.reporter,
            )?;
        }
        Ok(linked)
    }

    /// Says that it is done. `module` is the program, unless nothing was
    /// compiled.
    fn finish(self, module: Option<lilac_ir::LirModule>) -> Built {
        let exe = self.paths.exe;
        let app = self.app.filter(|_| module.is_some());
        let app = app.and_then(|_| exe.parent().map(Path::to_path_buf));
        if let Some(module) = module.as_ref().filter(|_| self.reporter.is_timing()) {
            self.reporter.end();
            eprintln!("{}", crate::weights::report(&self.session, module));
        }

        let mode = self.session.config.optimize.name();
        let product = app.as_ref().unwrap_or(&exe);
        self.reporter.finished(mode, &shown(product));
        if !self.session.config.optimize.has_runtime_checks() {
            self.reporter.status(
                "",
                "release-unsafe omits runtime checks. If a skipped check would fail, anything can happen.",
            );
        }
        Built {
            exe,
            input: self.input,
            object: self.paths.obj,
            build_dir: self.build_dir,
            app,
            target: self.session.config.target,
            settings: self.settings,
            session: self.session,
            reporter: self.reporter,
            module,
        }
    }
}

/// Compiles and links the program `args` name for `purpose`: for tests
/// `<name>-test`, whose entry runs them. A build of a
/// `watch` takes what the last one left, and leaves the same.
pub fn build(
    args: &[String],
    purpose: Purpose,
    mut watch: Option<&mut Watch>,
) -> Result<Built, ExitCode> {
    let mut plan = Plan::new(args, purpose, watch.as_deref_mut())?;
    let shows_steps = plan.reporter.is_timing() || plan.dump_dir.is_some();
    // A watch builds even so: it is to have the files parsed by the first
    // change.
    let may_skip = watch.is_none() && !shows_steps;
    if may_skip && plan.request().is_done() {
        return Ok(plan.finish(None));
    }

    let config = &plan.session.config;
    let mode = config.optimize.name();
    let triple = config.target.to_triple();
    let message = format!("{} ({}) [{mode}, {triple}]", plan.name, plan.given);
    plan.reporter.status("Compiling", &message);

    let mut seen = plan.request().link_inputs();
    if let Some(watch) = &mut watch {
        plan.session.config.keep_compile = true;
        plan.session.last = watch.last.take();
    }
    let parsed = watch.as_mut().map(|watch| &mut watch.parsed);
    let mut sources = WatchedFs::new(&plan.build_dir, parsed);
    let compiled = compile(
        &mut plan.session,
        &plan.input,
        &mut sources,
        plan.dump_dir.as_deref(),
        &plan.reporter,
        &plan.name,
    );
    seen.extend(sources.into_seen());
    if let Some(watch) = watch {
        watch.last = plan.session.last.take();
        watch.parsed.keep(plan.session.project_files());
        watch.note(&plan.build_dir, seen.clone());
    }
    let module = compiled?;

    let linked = plan.link(&module)?;
    // A warning is said on every build.
    if plan.session.diags.diagnostics().is_empty() {
        plan.request().note_done(seen, &linked);
    }
    Ok(plan.finish(Some(module)))
}

/// The program's name, and the folder builds of it go in.
fn name_and_folder(settings: &Settings, input: &Path, purpose: Purpose) -> (String, PathBuf) {
    let is_dir = crate::is_dir(input);
    let name = settings.name.clone();
    let mut name = name.unwrap_or_else(|| program_name(input, is_dir));
    name.push_str(purpose.suffix());

    let build_dir = settings.build_dir.clone();
    let build_dir = build_dir.unwrap_or_else(|| {
        if is_dir {
            input.join("build")
        } else {
            PathBuf::from("build")
        }
    });
    (name, build_dir)
}

/// `product`'s whole path, for the closing line.
fn shown(product: &Path) -> String {
    let whole = std::fs::canonicalize(product);
    display_path(&whole.unwrap_or_else(|_| product.to_path_buf()))
}

/// Compiles `input`, read through `sources`, and prints what is wrong with it.
fn compile(
    session: &mut Session,
    input: &Path,
    sources: &mut WatchedFs<'_>,
    dump_dir: Option<&Path>,
    reporter: &Reporter,
    name: &str,
) -> Result<lilac_ir::LirModule, ExitCode> {
    let hook = reporter.clone();
    session.config.progress = Some(Progress::new(move |stage, event| hook.stage(stage, event)));
    let (result, dump_err) = crate::compile_input(session, input, sources, dump_dir)?;
    reporter.end();
    eprint!("{}", session.render_diagnostics());
    let Ok(module) = result else {
        could_not_compile(session, reporter, name);
        return Err(ExitCode::from(1));
    };
    if let Some(err) = &dump_err {
        eprintln!("{err}");
        return Err(ExitCode::from(1));
    }
    if crate::assembly::check(&module, session).is_err() {
        could_not_compile(session, reporter, name);
        return Err(ExitCode::from(1));
    }
    Ok(module)
}

/// Sets what `session` compiles: a program, its tests, or a shared
/// library, and how it enters.
fn set_product(session: &mut Session, settings: &Settings, emit: Emit, purpose: Purpose) {
    let library = emit == Emit::Library;
    // A linker script and an entry may name one, and so may what an object is linked with.
    session.config.drop_unused_assembly =
        emit != Emit::Object && settings.link_script.is_none() && settings.link_entry.is_none();
    session.config.require_entry = !library;
    session.config.library = library;
    session.config.testing = purpose == Purpose::Test;
    session.config.check_arms = purpose == Purpose::Test;
    session.config.is_profiled = purpose.is_profile();
    if library && session.config.target.os == Os::Linux {
        // A Linux library goes through the C library (`library_problem`).
        session.config.entry = Entry::CMain;
    } else if settings.libc.is_none() {
        session.config.entry = Entry::Native;
    }
}

/// `-o` and the common flags, with the build-only ones among their
/// overrides.
fn parse_args(args: &[String]) -> Result<(Option<PathBuf>, crate::Common), ExitCode> {
    let mut overrides = Overrides::default();
    let (output, rest) = parse_build_flags(args, &mut overrides).map_err(|message| {
        eprintln!("{message}\n{}", crate::HELP_HINT);
        ExitCode::from(2)
    })?;
    let mut common = crate::parse_common(&rest, false)?;
    common.overrides.build_dir = overrides.build_dir;
    common.overrides.linker = overrides.linker;
    common.overrides.link_args = overrides.link_args;
    common.overrides.device = overrides.device;
    common.overrides.emit = overrides.emit;
    common.overrides.code_model = overrides.code_model;
    common.overrides.link_script = overrides.link_script;
    common.overrides.link_entry = overrides.link_entry;
    Ok((output, common))
}

/// An iOS build's app bundle (`<mode dir>/<name>.app`, the folder the
/// executable is linked into) and the SDK it links against.
struct App {
    sdk: ios::Sdk,
}

impl App {
    /// For an iOS target: refuses a test build, `libc` and a missing
    /// bundle identifier, finds the SDK, and moves the executable into
    /// the app. `None` for any other target.
    fn prepare(
        settings: &Settings,
        target: lilac_driver::Target,
        purpose: Purpose,
        name: &str,
        paths: &mut Layout,
    ) -> Result<Option<Self>, ExitCode> {
        if target.os != lilac_driver::Os::Ios {
            return Ok(None);
        }
        let problem = if purpose == Purpose::Test {
            Some(format!(
                "`lilac test` runs tests on this machine: build them for the host, not `{target}`"
            ))
        } else if purpose.is_profile() {
            Some("`lilac profile` runs programs on this machine, not on a phone".to_owned())
        } else if settings.libc == Some(true) {
            Some("an iOS app links natively, against Xcode's SDK: turn `libc` off".to_owned())
        } else {
            ios::bundle_id(&settings.ios).err()
        };
        if let Some(message) = problem {
            eprintln!("error: {message}");
            return Err(ExitCode::from(2));
        }
        let sdk = ios::find_sdk(target).map_err(|message| {
            eprintln!("error: {message}");
            ExitCode::from(1)
        })?;
        paths.exe = ios::app_dir(&paths.exe, name).join(name);
        Ok(Some(Self { sdk }))
    }

    /// Fills and signs the app around the linked executable.
    fn finish(
        &self,
        name: &str,
        settings: &Settings,
        target: lilac_driver::Target,
        paths: &Layout,
        reporter: &Reporter,
    ) -> Result<(), ExitCode> {
        let work = paths
            .obj
            .parent()
            .map_or_else(|| PathBuf::from("obj"), Path::to_path_buf);
        let bundle = ios::Bundle {
            name,
            ios: &settings.ios,
            target: &target,
            sdk: &self.sdk,
            app: paths.exe.parent().unwrap_or(Path::new(".")),
            work: &work,
        };
        let step = |verb: &str, what: &str| reporter.status(verb, what);
        ios::bundle(&bundle, &step).map_err(|err| {
            reporter.error(&err);
            ExitCode::from(1)
        })
    }
}

/// The closing line of a build that did not compile (human output only).
fn could_not_compile(session: &Session, reporter: &Reporter, name: &str) {
    if session.config.opts.error_format != ErrorFormat::Human {
        return;
    }
    let errors = session.diags.error_count();
    let noun = if errors == 1 { "error" } else { "errors" };
    let hidden = match session.hidden_errors() {
        0 => String::new(),
        n => format!("; {n} not shown"),
    };
    reporter.error(&format!(
        "could not compile `{name}` ({errors} {noun}{hidden})"
    ));
}

/// What linking needs.
struct Link<'a> {
    /// What to make: with [`Emit::Object`] nothing is linked.
    emit: Emit,
    settings: &'a Settings,
    info: &'a LinkInfo,
    paths: &'a Layout,
    /// The folder the linker runs in: the manifest's, else the working
    /// folder (`None`).
    dir: Option<&'a Path>,
    /// The SDK an iOS target links against.
    sdk: Option<&'a ios::Sdk>,
}

/// Compiles `module` to the object files and links the executable. Gives the
/// linker, and the files it read that no setting names.
fn emit_and_link(
    module: &lilac_ir::LirModule,
    session: &Session,
    debug: Option<std::sync::Arc<lilac_ir::debug::DebugSources>>,
    link: &Link<'_>,
    reporter: &Reporter,
) -> Result<Vec<PathBuf>, String> {
    let paths = link.paths;
    let file_name = |path: &Path| {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let opt = crate::opt_level(session.config.optimize);
    let object_name = file_name(&paths.obj);
    let natvis = natvis_files(module, session, debug.as_deref(), link)?;
    if let Some(debug) = debug.as_deref() {
        write_lldb_file(module, session, debug, link)?;
    }
    let mut backend = lilac_codegen_llvm::LlvmBackend::new(session.config.target, opt)
        .with_code_model(link.settings.code_model)
        .with_cpu(session.config.cpu)
        .with_frame_pointers(session.config.frame_pointers)
        .with_verify(session.config.verify_ir)
        .with_debug(debug)
        .with_parts(if link.emit == Emit::Object {
            // One object file is what was asked for.
            Some(1)
        } else {
            codegen_parts()
        });
    if link.emit == Emit::Library {
        backend = backend.as_library(session.exports().to_vec());
    }
    let kept = KeptObjects::read(&paths.obj);
    let has = |index: usize, from: MadeFrom| kept.find(index, from);
    let objects = backend.emit_objects(module, session.config.entry, &has, &mut |step| {
        reporter.codegen(step, session.config.optimize.title(), &object_name);
    })?;
    let object_paths = kept.write(objects)?;
    if link.emit == Emit::Object {
        return Ok(Vec::new());
    }
    if let Some(parent) = paths.exe.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    let stubs = if session.config.entry == Entry::CMain || link.sdk.is_some() {
        Vec::new()
    } else {
        let dir = paths.obj.parent().unwrap_or(Path::new(".")).join("imports");
        let _ = std::fs::remove_dir_all(&dir);
        crate::stubs::write(session.imports(), link.info, session.config.target, &dir)?
    };
    let (program, link_args, linker_name) =
        link_command(link, session, &object_paths, &stubs, &natvis)?;
    reporter.linking(
        &file_name(&paths.exe),
        &linker_name,
        &link::render(&program, &link_args),
    );
    link::run(&program, &link_args, link.dir)?;

    let mut files = vec![program];
    files.extend(natvis);
    files.extend(session.library_lldb().iter().cloned());
    Ok(files)
}

/// The `.natvis` files a link puts in its PDB: the one written here for the
/// program's eithers, then the libraries' and the project's. None when it
/// writes no PDB.
fn natvis_files(
    module: &lilac_ir::LirModule,
    session: &Session,
    debug: Option<&lilac_ir::debug::DebugSources>,
    link: &Link<'_>,
) -> Result<Vec<PathBuf>, String> {
    let has_pdb = link.info.flavor == LinkFlavor::Coff && link.emit != Emit::Object;
    let Some(debug) = debug.filter(|_| has_pdb) else {
        return Ok(Vec::new());
    };
    let own = link.paths.obj.with_extension("natvis");
    write_file(&own, lilac_ir::natvis::text(module, debug).as_bytes())?;
    let named = session.library_natvis().iter();
    let named = named.chain(&link.settings.natvis).cloned();
    Ok(std::iter::once(own)
        .chain(named)
        .map(|file| absolute(&file))
        .collect())
}

/// Writes the Python file that shows the program's values in lldb, beside
/// the object file. It loads the libraries' and the project's.
fn write_lldb_file(
    module: &lilac_ir::LirModule,
    session: &Session,
    debug: &lilac_ir::debug::DebugSources,
    link: &Link<'_>,
) -> Result<(), String> {
    let files = session.library_lldb().iter().chain(&link.settings.lldb);
    let files: Vec<PathBuf> = files.map(|file| absolute(file)).collect();
    let obj = &link.paths.obj;
    let name = obj.file_stem().unwrap_or_default().to_string_lossy();
    let path = obj.with_file_name(lilac_ir::lldb::file_name(&name));
    write_file(
        &path,
        lilac_ir::lldb::text(module, debug, &files).as_bytes(),
    )
}

/// The linker program, its arguments, and a short name for the progress
/// line.
fn link_command(
    link: &Link<'_>,
    session: &Session,
    objects: &[PathBuf],
    stubs: &[PathBuf],
    natvis: &[PathBuf],
) -> Result<(PathBuf, Vec<OsString>, String), String> {
    let exists = |path: &Path| path.is_file() || path.is_dir();
    // In another folder, a path the run was given is made absolute.
    let place = |path: PathBuf| {
        if link.dir.is_some() && path.components().count() > 1 {
            absolute(&path)
        } else {
            path
        }
    };
    let triple = session.config.target.to_triple();
    let (settings, paths) = (link.settings, link.paths);
    if session.config.entry == Entry::CMain && link.emit != Emit::Library {
        let program = link::find_driver(
            settings.linker.as_deref(),
            None,
            std::env::var_os("PATH").as_deref(),
            &exists,
        )?;
        let program = place(program);
        let cross = (session.config.target != session.config.host).then_some(triple.as_str());
        let libs = session
            .config
            .target
            .link_info()
            .map_or(&[][..], |info| info.libc_libs);
        let mut link_args = settings.link_args.clone();
        if session.config.debug_info && session.config.target.os == Os::Windows {
            // The C driver then has the linker write a PDB.
            link_args.insert(0, "-g".to_owned());
        }
        if link.info.build_id {
            // First, so that a `--link-arg` can ask for another.
            link_args.insert(0, format!("-Wl,{}", link::BUILD_ID));
        }
        for file in natvis {
            link_args.push("-Xlinker".to_owned());
            link_args.push(format!("/natvis:{}", file.display()));
        }
        let args = link::libc_args(objects, &paths.exe, cross, libs, &link_args);
        let name = program
            .file_stem()
            .map_or_else(|| "cc".to_owned(), |n| n.to_string_lossy().into_owned());
        return Ok((program, args, name));
    }
    let sysroot = link::find_sysroot(
        std::env::var_os(link::SYSROOT_VAR).map(PathBuf::from),
        crate::exe_dir().as_deref(),
        &exists,
    )?;
    let sysroot = if link.dir.is_some() {
        absolute(&sysroot)
    } else {
        sysroot
    };
    let program = sysroot
        .join("bin")
        .join(format!("lld{}", std::env::consts::EXE_SUFFIX));
    let is_library = link.emit == Emit::Library;
    let has_pdb = session.config.debug_info && link.info.flavor == LinkFlavor::Coff;
    let pdb = (is_library && has_pdb).then(|| link::free_pdb(&paths.exe));
    let args = match link.sdk {
        Some(sdk) => {
            // The mounted libraries' frameworks join the project's.
            let mut ios = settings.ios.clone();
            for framework in session.library_frameworks() {
                if !ios.frameworks.contains(framework) {
                    ios.frameworks.push(framework.clone());
                }
            }
            ios::link_args(
                link.info,
                session.config.target,
                sdk,
                &ios,
                objects,
                &paths.exe,
                &settings.link_args,
            )
        }
        None => link::native_args(
            link.info,
            &link::Native {
                arch: session.config.target.arch.as_str(),
                stubs,
                script: settings.link_script.as_deref(),
                entry: settings.link_entry.as_deref(),
                library: is_library,
                debug: session.config.debug_info,
                pdb: pdb.as_deref(),
                natvis,
            },
            objects,
            &paths.exe,
            &settings.link_args,
        ),
    };
    Ok((program, args, "lld".to_owned()))
}

/// Stack traces and debug information: as the settings say, else on in a
/// debug build only. What a library declares and nothing uses: checked unless
/// they say not to, and always for tests.
fn set_defaults(session: &mut Session, settings: &Settings, purpose: Purpose) {
    let debug = session.config.optimize == OptimizeMode::Debug;
    session.config.stack_traces = settings.stack_traces.unwrap_or(debug);
    session.config.debug_info = settings.debug_info.unwrap_or(debug);
    session.config.check_unused = purpose == Purpose::Test || settings.check_unused.unwrap_or(true);
}

/// The last compile's debug sources, its relative paths placed in the
/// folder the compiler runs in.
fn debug_sources(session: &mut Session) -> Option<std::sync::Arc<lilac_ir::debug::DebugSources>> {
    let mut sources = session.take_debug_sources()?;
    if let Ok(here) = std::env::current_dir() {
        sources.resolve_against(&here);
    }
    Some(std::sync::Arc::new(sources))
}

/// The object file of part `index` of a program written in parts: the
/// object path itself for the first, `name.1.obj` and so on after it.
pub fn part_path(object: &Path, index: usize) -> PathBuf {
    if index == 0 {
        return object.to_path_buf();
    }
    let stem = object
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = object
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    object.with_file_name(format!("{stem}.{index}{extension}"))
}

/// The number of parts `LILAC_CODEGEN_PARTS` asks the backend to write a
/// program in, for testing the split on small programs; `None` lets the
/// backend decide.
fn codegen_parts() -> Option<usize> {
    std::env::var("LILAC_CODEGEN_PARTS")
        .ok()
        .and_then(|value| value.parse().ok())
}

/// Writes `bytes` to `path`, creating its folder.
pub fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    std::fs::write(path, bytes).map_err(|err| format!("cannot write {}: {err}", path.display()))
}

/// A path for messages, without Windows' `\\?\` verbatim prefix.
pub fn display_path(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\")
        .map_or(text.clone(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first part's object keeps the object's name; the others number
    /// theirs before the extension.
    #[test]
    fn parts_name_their_objects() {
        let object = Path::new("b").join("debug").join("obj").join("app.obj");
        assert_eq!(part_path(&object, 0), object);
        assert_eq!(
            part_path(&object, 2),
            Path::new("b").join("debug").join("obj").join("app.2.obj")
        );
        assert_eq!(part_path(Path::new("app.o"), 1), Path::new("app.1.o"));
    }
    use lilac_driver::Target;

    fn args(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| (*s).to_owned()).collect()
    }

    fn windows() -> LinkInfo {
        Target::parse("x86_64-pc-windows-msvc")
            .expect("triple")
            .link_info()
            .expect("links")
    }

    #[test]
    fn build_flags_split_from_common_flags() {
        let mut overrides = Overrides::default();
        let (output, rest) = parse_build_flags(
            &args(&[
                "--libc",
                "-o",
                "out/x.exe",
                "--release",
                "--link-arg=a.lib",
                "--link-arg=b.lib",
                "--device=phone",
                "--build-dir=b",
                "--linker=clang",
                "-q",
                "src",
            ]),
            &mut overrides,
        )
        .expect("valid");
        assert_eq!(output, Some(PathBuf::from("out/x.exe")));
        assert_eq!(overrides.link_args, ["a.lib", "b.lib"]);
        assert_eq!(overrides.build_dir, Some(PathBuf::from("b")));
        assert_eq!(overrides.linker, Some(PathBuf::from("clang")));
        assert_eq!(overrides.device.as_deref(), Some("phone"));
        assert_eq!(rest, ["--libc", "--release", "-q", "src"]);
    }

    #[test]
    fn bad_build_flags_are_rejected() {
        for bad in [
            &["-o"][..],
            &["--build-dir="],
            &["--link-arg="],
            &["--linker="],
            &["--device="],
        ] {
            assert!(parse_build_flags(&args(bad), &mut Overrides::default()).is_err());
        }
    }

    #[test]
    fn layout_uses_the_build_folder() {
        let single = layout("hello", Path::new("build"), None, "debug", None, &windows());
        assert_eq!(
            single,
            Layout {
                obj: Path::new("build")
                    .join("debug")
                    .join("obj")
                    .join("hello.obj"),
                exe: Path::new("build").join("debug").join("hello.exe"),
            }
        );
        let project = layout(
            "app",
            &Path::new("proj").join("build"),
            None,
            "release",
            None,
            &windows(),
        );
        assert_eq!(
            project.exe,
            Path::new("proj")
                .join("build")
                .join("release")
                .join("app.exe")
        );
        let cross = layout(
            "app",
            Path::new("build"),
            None,
            "debug",
            Some("x86_64-unknown-linux-gnu"),
            &windows(),
        );
        assert_eq!(
            cross.exe,
            Path::new("build")
                .join("x86_64-unknown-linux-gnu")
                .join("debug")
                .join("app.exe")
        );
    }

    #[test]
    fn output_overrides_the_executable() {
        let paths = layout(
            "app",
            Path::new("b"),
            Some(Path::new("bin/x.exe")),
            "debug",
            None,
            &windows(),
        );
        assert_eq!(paths.exe, PathBuf::from("bin/x.exe"));
        assert_eq!(
            paths.obj,
            Path::new("b").join("debug").join("obj").join("app.obj")
        );
    }
}
