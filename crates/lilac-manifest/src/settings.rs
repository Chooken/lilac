//! The settings `lilac.toml` holds: the table of them ([`SETTINGS`]), the
//! reader that checks a manifest against it ([`Manifest::read`], `E076`
//! for a setting that is unknown or has a wrong value), and how the
//! settings meet the flags ([`Settings::resolve`]). A session takes the
//! result (`lilac_driver::Session::configure`).
//!
//! Nothing here touches the machine: files come through
//! [`lilac_module::Fs`], and the environment and the compiler's folder are
//! arguments.

use std::path::{Path, PathBuf};

use lilac_error::{closest, codes, Diagnostic, Diags, ErrorGuaranteed};
use lilac_module::{is_identifier, Fs, Using, MANIFEST_FILE};
use lilac_span::{SourceMap, Span};
use lilac_target::{CodeModel, Cpu, OptimizeMode, Target};
use lilac_toml::{Entry as TomlEntry, Table, Value, ValueKind};

mod imports;
mod ios;
mod notes;
mod renamed;
mod test;

pub use imports::{Import, ImportKind};
pub use ios::{Devices, InfoValue, Ios, IosManifest, Orientation, WRITTEN_INFO};
pub use notes::NotedFiles;
pub use renamed::Renamed;
pub use test::TestCode;

/// The environment variable naming the folder of bundled libraries.
pub const LIB_DIR_VAR: &str = "LILAC_LIB_DIR";

/// What a setting's value is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A program name: letters, digits, `-`, `_` and `.`.
    Name,
    /// A folder, relative to the manifest.
    Folder,
    /// An optimization mode's name.
    Mode,
    /// A processor: `"baseline"`, `"native"` or a name.
    Cpu,
    /// A target triple, or `"host"`.
    Target,
    /// `true` or `false`.
    Bool,
    /// A library: a folder, `{ path = "folder" }` or `{ bundled = true }`.
    Library,
    /// A program on `PATH`, or a path to one.
    Program,
    /// An array of strings.
    Strings,
    /// An array of `using`s: `"A.B"` or `"A.B as Name"`.
    Usings,
    /// A string that is not empty.
    Text,
    /// A version: one to three numbers joined by `.`, such as `"15.0"`.
    Version,
    /// A reverse-DNS bundle identifier, such as `"com.example.game"`.
    BundleId,
    /// One of the listed words.
    Choice(&'static [&'static str]),
    /// An array of the listed words.
    Choices(&'static [&'static str]),
    /// A file, relative to the manifest.
    File,
    /// An array of files and folders, relative to the manifest.
    Paths,
    /// An `[imports]` entry: an array of namespaces.
    Namespaces,
    /// An array of functions, by their paths in the manifest's code.
    Functions,
    /// A table of environment variables, each an array of functions.
    Variables,
    /// An array of the project's files, relative to its root.
    Files,
    /// A `[renamed]` entry: a table of old names and new ones.
    Renames,
    /// A table of `Info.plist` keys, each a string, a boolean or an array
    /// of strings.
    Info,
}

/// One setting of [`SETTINGS`].
#[derive(Clone, Copy, Debug)]
pub struct Setting {
    /// Its section, the `[header]` it goes under.
    pub section: &'static str,
    /// Its key; `<Name>` stands for any library name.
    pub key: &'static str,
    /// What its value is.
    pub kind: Kind,
    /// Its default as TOML, or `None` when the default is computed.
    pub default: Option<&'static str>,
    /// The flag that overrides it for one run, if any.
    pub flag: Option<&'static str>,
    /// What it does, in one line.
    pub about: &'static str,
}

impl Setting {
    /// Whether this is the `[libraries]` entry, which takes any name.
    #[must_use]
    pub fn is_library(&self) -> bool {
        self.kind == Kind::Library
    }

    /// Whether its key stands for any name: a `[libraries]`,
    /// `[imports]` or `[renamed]` entry.
    #[must_use]
    pub fn takes_any_key(&self) -> bool {
        matches!(self.kind, Kind::Library | Kind::Namespaces | Kind::Renames)
    }
}

/// What `lilac build` makes (`build.emit`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Emit {
    /// A program: a linked executable.
    #[default]
    Program,
    /// A shared library (`name.dll`, `libname.so`, `libname.dylib`) whose
    /// only visible names are the project's own `export`s.
    Library,
    /// The object file, unlinked.
    Object,
}

impl Emit {
    /// Every kind's name, as `build.emit` and `--emit=` take them.
    pub const NAMES: &'static [&'static str] = &["program", "library", "object"];

    /// Parses a kind's name; `None` otherwise.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "program" => Some(Self::Program),
            "library" => Some(Self::Library),
            "object" => Some(Self::Object),
            _ => None,
        }
    }
}

/// The sections of a manifest, in the order a template writes them.
pub const SECTIONS: &[&str] = &[
    "project",
    "build",
    "libraries",
    "link",
    "imports",
    "test",
    "renamed",
    "ios",
];

/// Every setting a manifest takes: what `Manifest::read` checks keys
/// against, and what `lilac init`'s template (`templates/project/`) and
/// the README list.
pub const SETTINGS: &[Setting] = &[
    Setting {
        section: "project",
        key: "name",
        kind: Kind::Name,
        default: None,
        flag: None,
        about: "The program's name: the executable's file name. By default, the folder's name.",
    },
    Setting {
        section: "project",
        key: "root",
        kind: Kind::Folder,
        default: Some("\".\""),
        flag: None,
        about: "The folder holding the project's code, relative to this file.",
    },
    Setting {
        section: "project",
        key: "usings",
        kind: Kind::Usings,
        default: Some("[]"),
        flag: None,
        about: "`using`s every project file has, such as \"Standard\" or \"Standard.Io as Io\".",
    },
    Setting {
        section: "build",
        key: "mode",
        kind: Kind::Mode,
        default: Some("\"debug\""),
        flag: Some("--mode=, --release"),
        about: "\"debug\", \"release\", \"release-small\" or \"release-unsafe\", which is release without the checks for mistakes.",
    },
    Setting {
        section: "build",
        key: "target",
        kind: Kind::Target,
        default: Some("\"host\""),
        flag: Some("--target="),
        about: "A target triple, or \"host\" for this machine.",
    },
    Setting {
        section: "build",
        key: "stack-traces",
        kind: Kind::Bool,
        default: None,
        flag: Some("--stack-traces="),
        about: "Record panic stack traces. By default, in debug builds only.",
    },
    Setting {
        section: "build",
        key: "overflow-checks",
        kind: Kind::Bool,
        default: None,
        flag: Some("--overflow-checks="),
        about: "Panic when a number overflows, instead of wrapping around. By default, in every mode but release-unsafe.",
    },
    Setting {
        section: "build",
        key: "nan-checks",
        kind: Kind::Bool,
        default: None,
        flag: Some("--nan-checks="),
        about: "Panic when a calculation has no answer, such as 0.0 / 0.0, instead of giving a NaN. By default, in debug builds only.",
    },
    Setting {
        section: "build",
        key: "frame-pointers",
        kind: Kind::Bool,
        default: Some("false"),
        flag: Some("--frame-pointers="),
        about: "Keep in every function where its caller is, so that a profiler on Linux and macOS can say who called whom. It makes a program about 2% slower.",
    },
    Setting {
        section: "build",
        key: "debug-info",
        kind: Kind::Bool,
        default: None,
        flag: Some("--debug-info="),
        about: "Write debug information, so a debugger can step through the code. By default, in debug builds only.",
    },
    Setting {
        section: "build",
        key: "check-unused",
        kind: Kind::Bool,
        default: Some("true"),
        flag: Some("--check-unused="),
        about: "Check the parts of libraries the program does not use too. Off makes `lilac build` quicker; `lilac check` and `lilac test` check them whatever this says.",
    },
    Setting {
        section: "build",
        key: "notes",
        kind: Kind::Files,
        default: Some("[]"),
        flag: Some("--notes="),
        about: "Files whose functions say what they do as they run, by calling the program's `@note`, such as \"Enemies/bat.lilac\".",
    },
    Setting {
        section: "build",
        key: "dir",
        kind: Kind::Folder,
        default: Some("\"build\""),
        flag: Some("--build-dir="),
        about: "Where builds go, relative to this file.",
    },
    Setting {
        section: "build",
        key: "emit",
        kind: Kind::Choice(Emit::NAMES),
        default: Some("\"program\""),
        flag: Some("--emit="),
        about: "\"program\", \"library\" for a shared library, or \"object\" to stop at the object file.",
    },
    Setting {
        section: "build",
        key: "code-model",
        kind: Kind::Choice(CodeModel::NAMES),
        default: None,
        flag: Some("--code-model="),
        about: "Where code and data may sit: \"small\", \"kernel\", \"medium\" or \"large\". By default, the target's.",
    },
    Setting {
        section: "build",
        key: "cpu",
        kind: Kind::Cpu,
        default: Some("\"baseline\""),
        flag: Some("--cpu="),
        about: "The oldest processor the program runs on: \"baseline\" for any, \"native\" for this machine's, or a name such as \"x86-64-v3\".",
    },
    Setting {
        section: "libraries",
        key: "<Name>",
        kind: Kind::Library,
        default: None,
        flag: Some("--lib=Name=dir"),
        about:
            "Name = \"folder\", or Name = { bundled = true } for a library installed with Lilac.",
    },
    Setting {
        section: "link",
        key: "libc",
        kind: Kind::Bool,
        default: Some("false"),
        flag: Some("--libc"),
        about: "Link through a C compiler and the C library.",
    },
    Setting {
        section: "link",
        key: "linker",
        kind: Kind::Program,
        default: None,
        flag: Some("--linker="),
        about:
            "The C compiler that links when libc is on. By default LILAC_LINKER, else cc or clang.",
    },
    Setting {
        section: "link",
        key: "args",
        kind: Kind::Strings,
        default: Some("[]"),
        flag: Some("--link-arg="),
        about: "More linker arguments. Relative paths are relative to this file.",
    },
    Setting {
        section: "link",
        key: "script",
        kind: Kind::File,
        default: None,
        flag: Some("--link-script="),
        about: "A linker script: where a program for a machine with no OS loads.",
    },
    Setting {
        section: "link",
        key: "natvis",
        kind: Kind::File,
        default: None,
        flag: None,
        about: "How Windows debuggers show the types declared here: a .natvis file, put in the PDB.",
    },
    Setting {
        section: "link",
        key: "lldb",
        kind: Kind::File,
        default: None,
        flag: None,
        about: "How lldb shows the types declared here: a Python file, loaded by obj/lilac_<name>.py.",
    },
    Setting {
        section: "link",
        key: "entry",
        kind: Kind::Text,
        default: None,
        flag: Some("--link-entry="),
        about: "The symbol the program starts at. By default, Lilac's own entry.",
    },
    Setting {
        section: "imports",
        key: "<Library>",
        kind: Kind::Namespaces,
        default: None,
        flag: None,
        about: "\"system.dll\" = [\"Namespace\"]: the system library a namespace's `extern`s come from in a native link.",
    },
    Setting {
        section: "test",
        key: "repeatable",
        kind: Kind::Functions,
        default: Some("[]"),
        flag: None,
        about: "Functions that call the system or C but give a test the same answer every time, so `lilac test` may skip a test that uses them.",
    },
    Setting {
        section: "test",
        key: "varying",
        kind: Kind::Functions,
        default: Some("[]"),
        flag: None,
        about: "Functions and global variables that read the outside world without calling anything: a test that uses one always runs.",
    },
    Setting {
        section: "test",
        key: "variables",
        kind: Kind::Variables,
        default: Some("{}"),
        flag: None,
        about: "NAME = [\"Path.of_a_function\"]: the environment variables that functions read, beside which they are `repeatable`. `lilac test` runs a test that uses one when its variable changed.",
    },
    Setting {
        section: "renamed",
        key: "<version>",
        kind: Kind::Renames,
        default: None,
        flag: None,
        about: "\"0.3\" = { \"Shapes.Dot\" = \"Shapes.Point\" }: what names are called since that release, for programs that use the old ones.",
    },
    Setting {
        section: "ios",
        key: "bundle-id",
        kind: Kind::BundleId,
        default: None,
        flag: None,
        about: "The app's identifier, such as \"com.example.game\". An iOS build needs one.",
    },
    Setting {
        section: "ios",
        key: "display-name",
        kind: Kind::Text,
        default: None,
        flag: None,
        about: "The name under the app's icon. By default, the program's name.",
    },
    Setting {
        section: "ios",
        key: "version",
        kind: Kind::Version,
        default: Some("\"1.0\""),
        flag: None,
        about: "The version people see in the App Store.",
    },
    Setting {
        section: "ios",
        key: "build-number",
        kind: Kind::Version,
        default: Some("\"1\""),
        flag: None,
        about: "The build of that version; raise it for each upload.",
    },
    Setting {
        section: "ios",
        key: "minimum-version",
        kind: Kind::Version,
        default: Some("\"15.0\""),
        flag: None,
        about: "The oldest iOS the app runs on.",
    },
    Setting {
        section: "ios",
        key: "devices",
        kind: Kind::Choice(ios::DEVICES),
        default: Some("\"universal\""),
        flag: None,
        about: "\"iphone\", \"ipad\" or \"universal\".",
    },
    Setting {
        section: "ios",
        key: "orientations",
        kind: Kind::Choices(ios::ORIENTATIONS),
        default: Some("[\"landscape\"]"),
        flag: None,
        about: "\"landscape\", \"portrait\" and \"portrait-upside-down\".",
    },
    Setting {
        section: "ios",
        key: "icon",
        kind: Kind::File,
        default: None,
        flag: None,
        about: "A 1024x1024 PNG, the app's icon.",
    },
    Setting {
        section: "ios",
        key: "resources",
        kind: Kind::Paths,
        default: Some("[]"),
        flag: None,
        about: "Files and folders copied into the app, beside the program.",
    },
    Setting {
        section: "ios",
        key: "frameworks",
        kind: Kind::Strings,
        default: Some("[]"),
        flag: None,
        about: "System frameworks to link, such as \"UIKit\" or \"Metal\".",
    },
    Setting {
        section: "ios",
        key: "embed",
        kind: Kind::Paths,
        default: Some("[]"),
        flag: None,
        about: "Frameworks and dylibs copied into the app and signed.",
    },
    Setting {
        section: "ios",
        key: "link-args",
        kind: Kind::Strings,
        default: Some("[]"),
        flag: None,
        about: "More linker arguments, for iOS builds only. {sdk} is iphoneos or iphonesimulator.",
    },
    Setting {
        section: "ios",
        key: "team",
        kind: Kind::Text,
        default: None,
        flag: None,
        about: "The signing team's ID (Xcode's Signing & Capabilities, or developer.apple.com).",
    },
    Setting {
        section: "ios",
        key: "identity",
        kind: Kind::Text,
        default: Some("\"Apple Development\""),
        flag: None,
        about: "The certificate that signs a device build.",
    },
    Setting {
        section: "ios",
        key: "profile",
        kind: Kind::File,
        default: None,
        flag: None,
        about: "A .mobileprovision. By default, the one installed for bundle-id and team.",
    },
    Setting {
        section: "ios",
        key: "entitlements",
        kind: Kind::File,
        default: None,
        flag: None,
        about: "An entitlements .plist. By default, the profile's.",
    },
    Setting {
        section: "ios",
        key: "device",
        kind: Kind::Text,
        default: None,
        flag: Some("--device="),
        about: "The device `lilac run` installs on. By default, the only one connected.",
    },
    Setting {
        section: "ios",
        key: "info",
        kind: Kind::Info,
        default: Some("{}"),
        flag: None,
        about: "More Info.plist keys, such as NSCameraUsageDescription = \"why\".",
    },
];

/// The names of the optimization modes, as `build.mode` takes them.
const MODES: &[&str] = &["debug", "release", "release-small", "release-unsafe"];

/// A setting's value and where the manifest writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spanned<T> {
    /// The value.
    pub value: T,
    /// The value as written.
    pub span: Span,
}

/// `build.target`, or `--target=`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetChoice {
    /// The machine the compiler runs on.
    Host,
    /// A triple.
    Triple(Target),
}

/// One `[libraries]` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Library {
    /// The name it mounts as.
    pub name: String,
    /// The name as written.
    pub name_span: Span,
    /// Its folder: as written (relative to the manifest), or for a
    /// bundled one, the folder installed beside the compiler.
    pub dir: PathBuf,
    /// Whether it is `{ bundled = true }`.
    pub bundled: bool,
    /// The value as written.
    pub span: Span,
}

/// `project.usings`: the `using`s every project file has, and the
/// manifest's text, which their spans are in ([`Settings::apply`] adds it
/// to the session's source map).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalUsings {
    /// The `using`s, in the manifest's order.
    pub usings: Vec<Using>,
    /// The manifest's text.
    pub source: String,
}

/// A read `lilac.toml`: every setting it gives that has a right value. A
/// setting that is `E076` is left out, as if it were not written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    /// The folder holding it, as the caller named it.
    pub dir: PathBuf,
    /// The manifest file.
    pub path: PathBuf,
    /// `project.name`.
    pub name: Option<Spanned<String>>,
    /// `project.root`, as written.
    pub root: Option<Spanned<PathBuf>>,
    /// `project.usings`, when it names any.
    pub usings: Option<GlobalUsings>,
    /// `build.mode`.
    pub mode: Option<Spanned<OptimizeMode>>,
    /// `build.target`.
    pub target: Option<Spanned<TargetChoice>>,
    /// `build.stack-traces`.
    pub stack_traces: Option<Spanned<bool>>,
    /// `build.overflow-checks`.
    pub overflow_checks: Option<Spanned<bool>>,
    /// `build.nan-checks`.
    pub nan_checks: Option<Spanned<bool>>,
    /// `build.frame-pointers`.
    pub frame_pointers: Option<Spanned<bool>>,
    /// `build.debug-info`.
    pub debug_info: Option<Spanned<bool>>,
    /// `build.check-unused`.
    pub check_unused: Option<Spanned<bool>>,
    /// `build.notes`.
    pub notes: Option<NotedFiles>,
    /// `build.dir`, as written.
    pub build_dir: Option<Spanned<PathBuf>>,
    /// `build.emit`.
    pub emit: Option<Spanned<Emit>>,
    /// `build.code-model`.
    pub code_model: Option<Spanned<CodeModel>>,
    /// `build.cpu`.
    pub cpu: Option<Spanned<Cpu>>,
    /// `[libraries]`, in the file's order.
    pub libraries: Vec<Library>,
    /// `link.libc`.
    pub libc: Option<Spanned<bool>>,
    /// `link.linker`, as written.
    pub linker: Option<Spanned<PathBuf>>,
    /// `link.args`.
    pub link_args: Option<Spanned<Vec<String>>>,
    /// `link.script`, as written.
    pub link_script: Option<Spanned<PathBuf>>,
    /// `link.natvis`, as written.
    pub natvis: Option<Spanned<PathBuf>>,
    /// `link.lldb`, as written.
    pub lldb: Option<Spanned<PathBuf>>,
    /// `link.entry`.
    pub link_entry: Option<Spanned<String>>,
    /// `[imports]`, in the file's order.
    pub imports: Vec<Import>,
    /// `[test]`, when it names anything.
    pub test: Option<TestCode>,
    /// `[renamed]`, when it names any.
    pub renamed: Option<Renamed>,
    /// `[ios]`.
    pub ios: IosManifest,
}

impl Manifest {
    /// An empty manifest in `dir`: every setting at its default.
    #[must_use]
    pub fn empty(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            path: dir.join(MANIFEST_FILE),
            name: None,
            root: None,
            usings: None,
            mode: None,
            target: None,
            stack_traces: None,
            overflow_checks: None,
            nan_checks: None,
            frame_pointers: None,
            debug_info: None,
            check_unused: None,
            notes: None,
            build_dir: None,
            emit: None,
            code_model: None,
            cpu: None,
            libraries: Vec::new(),
            libc: None,
            linker: None,
            link_args: None,
            link_script: None,
            natvis: None,
            lldb: None,
            link_entry: None,
            imports: Vec::new(),
            test: None,
            renamed: None,
            ios: IosManifest::default(),
        }
    }

    /// Whether this is a library's manifest: it says only what a library
    /// says (`[imports]`, `[renamed]`, `[test]`, `ios.frameworks`, `link.natvis`, `link.lldb`),
    /// and says something. The editor takes no such manifest as a project's.
    #[must_use]
    pub fn is_library(&self) -> bool {
        self.says_only_library()
            && (!self.imports.is_empty()
                || self.test.is_some()
                || self.renamed.is_some()
                || self.ios.frameworks.is_some()
                || self.natvis.is_some()
                || self.lldb.is_some())
    }

    /// Whether it says nothing a library does not say: no setting but
    /// `[imports]`, `[renamed]`, `[test]`, `ios.frameworks`, `link.natvis` and `link.lldb`. A mounted
    /// library's manifest that says more is a project's, and the build reads none of it.
    #[must_use]
    pub fn says_only_library(&self) -> bool {
        let mut rest = self.clone();
        rest.imports.clear();
        rest.test = None;
        rest.renamed = None;
        rest.ios.frameworks = None;
        rest.natvis = None;
        rest.lldb = None;
        rest.path = self.dir.join(MANIFEST_FILE);
        rest == Self::empty(&self.dir)
    }

    /// Reads `dir/lilac.toml` through `fs`. `None` when `dir` has none;
    /// an error when it cannot be read or is not TOML Lilac reads
    /// (`E075`). Otherwise every setting is checked (`E076`), and the
    /// manifest holds those that are right. The file is added to `sources`
    /// as `lilac.toml`, so its diagnostics render with snippets.
    /// `bundled` is the folder of bundled libraries ([`bundled_dir`]).
    pub fn read(
        dir: &Path,
        bundled: Option<&Path>,
        fs: &mut dyn Fs,
        sources: &mut SourceMap,
        diags: &mut Diags,
    ) -> Option<Result<Self, ErrorGuaranteed>> {
        Self::read_as(MANIFEST_FILE, dir, bundled, fs, sources, diags)
    }

    /// [`Manifest::read`], adding the file to `sources` as `name` (a
    /// mounted library's is `<Name>/lilac.toml`).
    pub fn read_as(
        name: &str,
        dir: &Path,
        bundled: Option<&Path>,
        fs: &mut dyn Fs,
        sources: &mut SourceMap,
        diags: &mut Diags,
    ) -> Option<Result<Self, ErrorGuaranteed>> {
        let path = dir.join(MANIFEST_FILE);
        let listed = fs.list_dir(dir).ok()?;
        if !listed
            .iter()
            .any(|entry| entry.file_name() == Some(MANIFEST_FILE.as_ref()))
        {
            return None;
        }
        let text = match fs.read(&path) {
            Ok(text) => text,
            Err(err) => {
                return Some(Err(diags.emit(Diagnostic::error(
                    codes::E075,
                    format!("cannot read `{}`: {err}", path.display()),
                ))));
            }
        };
        let file = sources.add_file(name, &text);
        let Some(table) = lilac_toml::read(file, &text, diags) else {
            return Some(Err(diags.already_reported()));
        };
        let mut reader = Reader {
            manifest: Self::empty(dir),
            text: &text,
            bundled,
            fs,
            diags,
        };
        reader.manifest.path = path;
        reader.read(&table);
        Some(Ok(reader.manifest))
    }
}

/// Checks a manifest's table into a [`Manifest`].
struct Reader<'a> {
    manifest: Manifest,
    text: &'a str,
    bundled: Option<&'a Path>,
    fs: &'a mut dyn Fs,
    diags: &'a mut Diags,
}

impl Reader<'_> {
    fn read(&mut self, table: &Table) {
        for entry in &table.entries {
            if SECTIONS.contains(&entry.key.as_str()) {
                let ValueKind::Table(section) = &entry.value.kind else {
                    self.wrong_type(&entry.key, "a table of settings", &entry.value);
                    continue;
                };
                if entry.key == "libraries" {
                    for library in &section.entries {
                        self.library(library);
                    }
                } else if entry.key == "imports" {
                    for import in &section.entries {
                        self.import(import);
                    }
                } else if entry.key == "renamed" {
                    for group in &section.entries {
                        self.renamed(group);
                    }
                } else {
                    for setting in &section.entries {
                        self.setting(&entry.key, setting);
                    }
                }
            } else {
                self.unknown_section(entry);
            }
        }
    }

    /// A top-level key no section has.
    fn unknown_section(&mut self, entry: &TomlEntry) {
        let key = &entry.key;
        let is_table = matches!(entry.value.kind, ValueKind::Table(_));
        let home = SETTINGS
            .iter()
            .find(|setting| !setting.takes_any_key() && setting.key == key);
        let diagnostic = match home {
            Some(setting) if !is_table => Diagnostic::error(
                codes::E076,
                format!("setting `{key}` is outside its section"),
            )
            .label(entry.key_span, true, "")
            .help(format!("write it under `[{}]`", setting.section)),
            _ => {
                let diagnostic = Diagnostic::error(codes::E076, format!("unknown section `{key}`"))
                    .label(entry.key_span, true, "");
                match closest(key, SECTIONS.iter().copied()) {
                    Some(name) => diagnostic.suggest(entry.key_span, name),
                    None => diagnostic.note(format!("the sections are {}", list(SECTIONS))),
                }
            }
        };
        self.diags.emit(diagnostic);
    }

    /// One key of `[section]` (not `[libraries]`).
    fn setting(&mut self, section: &str, entry: &TomlEntry) {
        let Some(setting) = SETTINGS
            .iter()
            .find(|setting| setting.section == section && setting.key == entry.key)
        else {
            self.unknown_setting(section, entry);
            return;
        };
        let name = format!("{section}.{}", setting.key);
        let value = &entry.value;
        let span = value.span;
        match section {
            "ios" => return self.ios_setting(setting, &name, value),
            "test" => return self.test_setting(setting.key, &name, value),
            _ => {}
        }
        match setting.key {
            "name" => {
                let read = self.name(&name, value);
                self.manifest.name = read.map(|value| Spanned { value, span });
            }
            "root" => {
                let read = self.folder(&name, value, true);
                self.manifest.root = read.map(|value| Spanned { value, span });
            }
            "usings" => self.manifest.usings = self.usings(&name, value),
            "mode" => {
                let read = self.mode(&name, value);
                self.manifest.mode = read.map(|value| Spanned { value, span });
            }
            "target" => {
                let read = self.target(&name, value);
                self.manifest.target = read.map(|value| Spanned { value, span });
            }
            "stack-traces" | "overflow-checks" | "nan-checks" | "frame-pointers" | "debug-info"
            | "check-unused" => {
                let read = self.boolean(&name, value);
                *self.manifest.switch(setting.key) = read.map(|value| Spanned { value, span });
            }
            "notes" => self.manifest.notes = self.noted_files(&name, value),
            "dir" => {
                let read = self.folder(&name, value, false);
                self.manifest.build_dir = read.map(|value| Spanned { value, span });
            }
            "libc" => {
                let read = self.boolean(&name, value);
                self.manifest.libc = read.map(|value| Spanned { value, span });
            }
            "linker" => {
                let read = self.program(&name, value);
                self.manifest.linker = read.map(|value| Spanned { value, span });
            }
            "args" => {
                let read = self.strings(&name, value);
                self.manifest.link_args = read.map(|value| Spanned { value, span });
            }
            "emit" => {
                let read = self.choice(&name, value, Emit::NAMES);
                self.manifest.emit = read
                    .and_then(|word| Emit::parse(&word))
                    .map(|value| Spanned { value, span });
            }
            "code-model" => {
                let read = self.choice(&name, value, CodeModel::NAMES);
                self.manifest.code_model = read
                    .and_then(|word| CodeModel::parse(&word))
                    .map(|value| Spanned { value, span });
            }
            "cpu" => {
                let read = self.cpu(&name, value);
                self.manifest.cpu = read.map(|value| Spanned { value, span });
            }
            "script" => {
                let read = self.file(&name, value);
                self.manifest.link_script = read.map(|value| Spanned { value, span });
            }
            "natvis" => {
                let read = self.file(&name, value);
                self.manifest.natvis = read.map(|value| Spanned { value, span });
            }
            "lldb" => {
                let read = self.file(&name, value);
                self.manifest.lldb = read.map(|value| Spanned { value, span });
            }
            "entry" => {
                let read = self.text(&name, value);
                self.manifest.link_entry = read.map(|value| Spanned { value, span });
            }
            _ => unreachable!("every setting is read: {name}"),
        }
    }

    /// A key `[section]` does not take.
    fn unknown_setting(&mut self, section: &str, entry: &TomlEntry) {
        let key = &entry.key;
        let keys = SETTINGS
            .iter()
            .filter(|setting| setting.section == section)
            .map(|setting| setting.key);
        let mut diagnostic = Diagnostic::error(
            codes::E076,
            format!("unknown setting `{key}` in `[{section}]`"),
        )
        .label(entry.key_span, true, "");
        if let Some(name) = closest(key, keys) {
            diagnostic = diagnostic.suggest(entry.key_span, name);
        } else if let Some(home) = SETTINGS
            .iter()
            .find(|setting| !setting.takes_any_key() && setting.key == key)
        {
            diagnostic = diagnostic.help(format!("`{key}` goes under `[{}]`", home.section));
        }
        self.diags.emit(diagnostic);
    }

    /// One `[libraries]` entry.
    fn library(&mut self, entry: &TomlEntry) {
        let name = &entry.key;
        let setting = format!("libraries.{name}");
        if name.starts_with('@') {
            self.diags.emit(
                Diagnostic::error(
                    codes::E076,
                    format!("library name `{name}` is reserved for the compiler"),
                )
                .label(entry.key_span, true, "")
                .note("`@` names belong to the compiler (`@builtin`)"),
            );
            return;
        }
        if !is_identifier(name) {
            self.diags.emit(
                Diagnostic::error(
                    codes::E076,
                    format!("library name `{name}` is not an identifier"),
                )
                .label(entry.key_span, true, "")
                .note("a library mounts as a namespace, so its name is letters, digits and `_`, not starting with a digit"),
            );
            return;
        }
        let (dir, bundled) = match &entry.value.kind {
            ValueKind::String(_) => {
                let Some(dir) = self.folder(&setting, &entry.value, false) else {
                    return;
                };
                (dir, false)
            }
            ValueKind::Table(table) => {
                let Some(read) = self.library_table(name, table, entry.value.span) else {
                    return;
                };
                read
            }
            _ => {
                self.wrong_type(&setting, "a folder or a table", &entry.value);
                return;
            }
        };
        let found = if bundled {
            self.fs.list_dir(&dir).is_ok()
        } else {
            self.fs.list_dir(&self.manifest.dir.join(&dir)).is_ok()
        };
        if !found {
            let message = if bundled {
                format!("no bundled library `{name}`")
            } else {
                format!("cannot find library folder `{}`", dir.display())
            };
            self.diags.emit(
                Diagnostic::error(codes::E076, message)
                    .label(entry.value.span, true, "")
                    .note(format!("looked for `{}`", dir.display())),
            );
            return;
        }
        self.manifest.libraries.push(Library {
            name: name.clone(),
            name_span: entry.key_span,
            dir,
            bundled,
            span: entry.value.span,
        });
    }

    /// `{ path = "folder" }` or `{ bundled = true }`: the folder and
    /// whether it is bundled.
    fn library_table(&mut self, name: &str, table: &Table, span: Span) -> Option<(PathBuf, bool)> {
        let mut path = None;
        let mut bundled = None;
        let mut failed = false;
        for entry in &table.entries {
            let setting = format!("libraries.{name}.{}", entry.key);
            match entry.key.as_str() {
                "path" => match self.folder(&setting, &entry.value, false) {
                    Some(dir) => path = Some(dir),
                    None => failed = true,
                },
                "bundled" => match self.boolean(&setting, &entry.value) {
                    Some(value) => bundled = Some((value, entry.value.span)),
                    None => failed = true,
                },
                key => {
                    let mut diagnostic = Diagnostic::error(
                        codes::E076,
                        format!("unknown key `{key}` in library `{name}`"),
                    )
                    .label(entry.key_span, true, "");
                    if let Some(near) = closest(key, ["path", "bundled"]) {
                        diagnostic = diagnostic.suggest(entry.key_span, near);
                    } else {
                        diagnostic = diagnostic.note("a library takes `path` or `bundled`");
                    }
                    self.diags.emit(diagnostic);
                    failed = true;
                }
            }
        }
        if failed {
            return None;
        }
        match (path, bundled) {
            (Some(_), Some(_)) => {
                self.diags.emit(
                    Diagnostic::error(
                        codes::E076,
                        format!("library `{name}` has both `path` and `bundled`"),
                    )
                    .label(span, true, "")
                    .help("give `path` for a folder, or `bundled = true` for a library installed with Lilac"),
                );
                None
            }
            (Some(dir), None) => Some((dir, false)),
            (None, Some((false, at))) => {
                self.diags.emit(
                    Diagnostic::error(codes::E076, "`bundled = false` mounts nothing")
                        .label(at, true, "")
                        .help(format!(
                            "give the folder as `path`, or remove library `{name}`"
                        )),
                );
                None
            }
            (None, Some((true, _))) => {
                let Some(folder) = self.bundled else {
                    self.diags.emit(
                        Diagnostic::error(codes::E076, "cannot find Lilac's bundled libraries")
                            .label(span, true, "")
                            .help(format!("set {LIB_DIR_VAR} to the folder that holds them")),
                    );
                    return None;
                };
                Some((folder.join(name), true))
            }
            (None, None) => {
                self.diags.emit(
                    Diagnostic::error(
                        codes::E076,
                        format!("library `{name}` needs `path` or `bundled = true`"),
                    )
                    .label(span, true, ""),
                );
                None
            }
        }
    }

    /// `project.name`.
    fn name(&mut self, setting: &str, value: &Value) -> Option<String> {
        let name = self.string(setting, value)?;
        if is_program_name(&name) {
            return Some(name);
        }
        self.diags.emit(
            Diagnostic::error(codes::E076, format!("invalid project name `{name}`"))
                .label(value.span, true, "")
                .note("a name takes letters, digits, `-`, `_` and `.`, and starts with a letter, a digit or `_`"),
        );
        None
    }

    /// A folder; with `must_exist`, one the manifest's folder holds.
    fn folder(&mut self, setting: &str, value: &Value, must_exist: bool) -> Option<PathBuf> {
        let folder = self.string(setting, value)?;
        if folder.is_empty() {
            self.empty(setting, "a folder", value);
            return None;
        }
        let folder = PathBuf::from(folder);
        if must_exist && self.fs.list_dir(&self.manifest.dir.join(&folder)).is_err() {
            self.diags.emit(
                Diagnostic::error(
                    codes::E076,
                    format!("cannot find folder `{}`", folder.display()),
                )
                .label(value.span, true, "")
                .note(format!(
                    "`{setting}` is relative to the folder holding `{MANIFEST_FILE}`"
                )),
            );
            return None;
        }
        Some(folder)
    }

    /// `link.linker`.
    fn program(&mut self, setting: &str, value: &Value) -> Option<PathBuf> {
        let program = self.string(setting, value)?;
        if program.is_empty() {
            self.empty(setting, "a program", value);
            return None;
        }
        Some(PathBuf::from(program))
    }

    /// `build.mode`.
    fn mode(&mut self, setting: &str, value: &Value) -> Option<OptimizeMode> {
        let mode = self.string(setting, value)?;
        if let Some(parsed) = OptimizeMode::parse(&mode) {
            return Some(parsed);
        }
        let mut diagnostic = Diagnostic::error(codes::E076, format!("unknown mode `{mode}`"))
            .label(value.span, true, "");
        match (
            closest(&mode, MODES.iter().copied()),
            self.inner(value, &mode),
        ) {
            (Some(near), Some(inner)) => diagnostic = diagnostic.suggest(inner, near),
            _ => diagnostic = diagnostic.note(format!("the modes are {}", list(MODES))),
        }
        self.diags.emit(diagnostic);
        None
    }

    /// `build.cpu`. Whether it is one of the target's is for the command to
    /// say, once the flags are read ([`Cpu::fits`]).
    fn cpu(&mut self, setting: &str, value: &Value) -> Option<Cpu> {
        let name = self.text(setting, value)?;
        let cpu = Cpu::parse(&name);
        if cpu.is_none() {
            let diagnostic = Diagnostic::error(codes::E076, format!("unknown processor `{name}`"))
                .label(value.span, true, "");
            let diagnostic = match closest(&name, Cpu::all_names()) {
                Some(near) => diagnostic.suggest(value.span, format!("\"{near}\"")),
                None => diagnostic.help(
                    "write \"baseline\", \"native\" or a processor's name, such as \"x86-64-v3\" \
                     or \"apple-m1\"",
                ),
            };
            self.diags.emit(diagnostic);
        }
        cpu
    }

    /// `build.target`.
    fn target(&mut self, setting: &str, value: &Value) -> Option<TargetChoice> {
        let triple = self.string(setting, value)?;
        if triple == "host" {
            return Some(TargetChoice::Host);
        }
        match Target::parse(&triple) {
            Ok(target) => Some(TargetChoice::Triple(target)),
            Err(err) => {
                self.diags.emit(
                    Diagnostic::error(codes::E076, format!("invalid target `{triple}`: {err}"))
                        .label(value.span, true, "")
                        .help("give a triple such as `x86_64-unknown-linux-gnu`, or \"host\""),
                );
                None
            }
        }
    }

    /// `project.usings`: each `"A.B"` or `"A.B as Name"`, a path from the
    /// root (a library's name, or a folder of the project) and an alias
    /// no other global `using` takes. Every mistake is reported, and the
    /// setting holds the rest.
    fn usings(&mut self, setting: &str, value: &Value) -> Option<GlobalUsings> {
        let ValueKind::Array(items) = &value.kind else {
            self.wrong_type(setting, "an array of `using`s", value);
            return None;
        };
        let mut usings: Vec<Using> = Vec::with_capacity(items.len());
        for item in items {
            let ValueKind::String(text) = &item.kind else {
                self.wrong_type(setting, "an array of `using`s", item);
                continue;
            };
            let Some(using) = self.using(text, item) else {
                continue;
            };
            if let Some((name, span)) = &using.alias {
                let previous = usings.iter().find_map(|earlier| {
                    earlier
                        .alias
                        .as_ref()
                        .filter(|(other, _)| other == name)
                        .map(|(_, at)| *at)
                });
                if let Some(previous) = previous {
                    self.diags.emit(
                        Diagnostic::error(codes::E076, format!("alias `{name}` is declared twice"))
                            .label(*span, true, "aliased again here")
                            .label(previous, false, "first aliased here"),
                    );
                    continue;
                }
            }
            usings.push(using);
        }
        (!usings.is_empty()).then(|| GlobalUsings {
            usings,
            source: self.text.to_owned(),
        })
    }

    /// One `project.usings` entry. Its spans are its parts' when the string
    /// is written as it reads (no escapes), else the whole string's.
    fn using(&mut self, text: &str, value: &Value) -> Option<Using> {
        let words: Vec<&str> = text.split(' ').filter(|word| !word.is_empty()).collect();
        let (path, alias) = match words.as_slice() {
            [path] => (*path, None),
            [path, "as", alias] => (*path, Some(*alias)),
            _ => {
                self.bad_using(text, value, "write \"A.B\", or \"A.B as Name\"");
                return None;
            }
        };
        if !path.split('.').all(is_identifier) {
            let note = if path.starts_with('*') {
                "a global `using` names a path from the root: it has no namespace to be relative to"
            } else {
                "a path is identifiers joined by `.`, such as `Standard.Io`"
            };
            self.bad_using(text, value, note);
            return None;
        }
        if let Some(alias) = alias.filter(|alias| !is_identifier(alias)) {
            self.bad_using(
                text,
                value,
                &format!("alias `{alias}` is not an identifier"),
            );
            return None;
        }
        // Where `word`, a slice of `text`, is written.
        let inner = self.inner(value, text);
        let at = |word: &str| -> Span {
            let Some(inner) = inner else {
                return value.span;
            };
            let start = word.as_ptr() as usize - text.as_ptr() as usize;
            let lo = inner.lo.0 + u32::try_from(start).unwrap_or(0);
            let hi = lo + u32::try_from(word.len()).unwrap_or(0);
            Span::new(lo, hi, inner.file)
        };
        Some(Using {
            path: path.to_owned(),
            span: value.span,
            alias: alias.map(|alias| (alias.to_owned(), at(alias))),
            segments: path.split('.').map(at).collect(),
        })
    }

    /// `E076`: `text`, written at `value`, is not a `using`.
    fn bad_using(&mut self, text: &str, value: &Value, note: &str) {
        self.diags.emit(
            Diagnostic::error(codes::E076, format!("`{text}` is not a `using`"))
                .label(value.span, true, "")
                .note(note.to_owned()),
        );
    }

    /// An array of strings.
    fn strings(&mut self, setting: &str, value: &Value) -> Option<Vec<String>> {
        let ValueKind::Array(items) = &value.kind else {
            self.wrong_type(setting, "an array of strings", value);
            return None;
        };
        let mut strings = Vec::with_capacity(items.len());
        for item in items {
            let ValueKind::String(text) = &item.kind else {
                self.wrong_type(setting, "an array of strings", item);
                return None;
            };
            strings.push(text.clone());
        }
        Some(strings)
    }

    fn string(&mut self, setting: &str, value: &Value) -> Option<String> {
        if let ValueKind::String(text) = &value.kind {
            Some(text.clone())
        } else {
            self.wrong_type(setting, "a string", value);
            None
        }
    }

    fn boolean(&mut self, setting: &str, value: &Value) -> Option<bool> {
        if let ValueKind::Bool(flag) = value.kind {
            Some(flag)
        } else {
            self.wrong_type(setting, "`true` or `false`", value);
            None
        }
    }

    /// `setting` takes `want`, and `value` is something else.
    fn wrong_type(&mut self, setting: &str, want: &str, value: &Value) {
        let found = match value.kind {
            ValueKind::String(_) => "a string",
            ValueKind::Bool(_) => "a boolean",
            ValueKind::Array(_) => "an array",
            ValueKind::Table(_) => "a table",
        };
        self.diags.emit(
            Diagnostic::error(codes::E076, format!("`{setting}` takes {want}")).label(
                value.span,
                true,
                format!("this is {found}"),
            ),
        );
    }

    /// `setting` takes `want`, and `value` is `""`.
    fn empty(&mut self, setting: &str, want: &str, value: &Value) {
        self.diags.emit(
            Diagnostic::error(codes::E076, format!("`{setting}` takes {want}, not \"\""))
                .label(value.span, true, ""),
        );
    }

    /// The span of a string value's text inside its quotes, when it is
    /// written without escapes (so a fix can replace just the text).
    fn inner(&self, value: &Value, text: &str) -> Option<Span> {
        let (lo, hi) = (value.span.lo.0, value.span.hi.0);
        let written = self
            .text
            .get(lo as usize + 1..(hi as usize).checked_sub(1)?)?;
        (written == text).then(|| Span::new(lo + 1, hi - 1, value.span.file))
    }
}

/// `a`, `b` and `c`.
fn list(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    match quoted.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => quoted.concat(),
    }
}

/// Whether `name` can be `project.name`: letters, digits, `-`, `_` and
/// `.`, starting with a letter, a digit or `_`.
#[must_use]
pub fn is_program_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The default `project.name` for a folder named `folder`: its name, with
/// every character a name does not take turned into `-` (and a leading
/// `-` or `.` into `_`).
#[must_use]
pub fn default_name(folder: &str) -> String {
    let mut name: String = folder
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if name.starts_with(['-', '.']) {
        name.replace_range(..1, "_");
    }
    if name.is_empty() {
        name.push_str("main");
    }
    name
}

/// The folder of bundled libraries: `LILAC_LIB_DIR` (`env`), else
/// `<exe dir>/../lib`. `lilac` and `lilac-lsp` sit in one `bin/`, so both
/// find the same folder.
#[must_use]
pub fn bundled_dir(env: Option<PathBuf>, exe_dir: Option<&Path>) -> Option<PathBuf> {
    env.filter(|dir| !dir.as_os_str().is_empty())
        .or_else(|| exe_dir.map(|dir| dir.join("..").join("lib")))
}

/// The libraries in the bundled folder `dir`: its identifier-named
/// folders, except the sysroot `lilac`, sorted.
pub fn bundled_libraries(dir: &Path, fs: &mut dyn Fs) -> Vec<String> {
    let Ok(entries) = fs.list_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .iter()
        .filter_map(|entry| entry.file_name()?.to_str().map(str::to_owned))
        .filter(|name| is_identifier(name) && name != "lilac")
        .filter(|name| fs.list_dir(&dir.join(name)).is_ok())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The flags of one run, each overriding its setting ([`SETTINGS`]), and
/// the environment's `LILAC_LINKER`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    /// `--mode=`, `--release`.
    pub mode: Option<OptimizeMode>,
    /// `--target=`.
    pub target: Option<TargetChoice>,
    /// `--stack-traces=`.
    pub stack_traces: Option<bool>,
    /// `--overflow-checks=`.
    pub overflow_checks: Option<bool>,
    /// `--nan-checks=`.
    pub nan_checks: Option<bool>,
    /// `--frame-pointers=`.
    pub frame_pointers: Option<bool>,
    /// `--debug-info=`.
    pub debug_info: Option<bool>,
    /// `--check-unused=`.
    pub check_unused: Option<bool>,
    /// `--notes=`, in order: they replace the manifest's.
    pub notes: Vec<String>,
    /// `--build-dir=`.
    pub build_dir: Option<PathBuf>,
    /// `--lib=Name=dir`, in order: each replaces the manifest's `Name`.
    pub libraries: Vec<(String, PathBuf)>,
    /// `--libc`.
    pub libc: Option<bool>,
    /// `--linker=`.
    pub linker: Option<PathBuf>,
    /// `--link-arg=`, in order, after the manifest's.
    pub link_args: Vec<String>,
    /// `LILAC_LINKER`: after `--linker=`, before `link.linker`.
    pub env_linker: Option<PathBuf>,
    /// `--device=`.
    pub device: Option<String>,
    /// `--emit=`.
    pub emit: Option<Emit>,
    /// `--code-model=`.
    pub code_model: Option<CodeModel>,
    /// `--cpu=`.
    pub cpu: Option<Cpu>,
    /// `--link-script=`.
    pub link_script: Option<PathBuf>,
    /// `--link-entry=`.
    pub link_entry: Option<String>,
}

/// The settings of one run: the flags over the manifest, the manifest
/// over the defaults. A setting that is `None` was given by neither, and
/// the command keeps its own default (what it does without a manifest).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// The manifest's folder, when there is a manifest.
    pub manifest_dir: Option<PathBuf>,
    /// The program's name.
    pub name: Option<String>,
    /// The project's root folder.
    pub root: Option<PathBuf>,
    /// The global `using`s, when the manifest names any.
    pub usings: Option<GlobalUsings>,
    /// The optimization mode.
    pub mode: OptimizeMode,
    /// The target.
    pub target: Option<Target>,
    /// Stack traces: `--stack-traces=` over `build.stack-traces`. `build`
    /// defaults it from the mode; `check` and `emit-*` take only the flag.
    pub stack_traces: Option<bool>,
    /// Overflow checks: `--overflow-checks=` over `build.overflow-checks`.
    /// The driver defaults it from the mode.
    pub overflow_checks: Option<bool>,
    /// Checks for new NaNs: `--nan-checks=` over `build.nan-checks`. The
    /// driver defaults it from the mode.
    pub nan_checks: Option<bool>,
    /// Frame pointers: `--frame-pointers=` over `build.frame-pointers`, off
    /// by default.
    pub frame_pointers: Option<bool>,
    /// Debug information: `--debug-info=` over `build.debug-info`. `build`
    /// defaults it from the mode.
    pub debug_info: Option<bool>,
    /// Whether `build` checks what no program uses of a library:
    /// `--check-unused=` over `build.check-unused`, else on.
    pub check_unused: Option<bool>,
    /// The files to note: `--notes=` over `build.notes`.
    pub notes: Option<NotedFiles>,
    /// The build folder.
    pub build_dir: Option<PathBuf>,
    /// The mounted libraries.
    pub libraries: Vec<(String, PathBuf)>,
    /// Whether to link through the C library.
    pub libc: Option<bool>,
    /// The `--libc` linker: `--linker=`, `LILAC_LINKER`, then
    /// `link.linker`; `None` leaves `cc` or `clang` on `PATH`.
    pub linker: Option<PathBuf>,
    /// The linker arguments: the manifest's, then the flags'.
    pub link_args: Vec<String>,
    /// What to make.
    pub emit: Emit,
    /// The code model; `None` is the target's default.
    pub code_model: Option<CodeModel>,
    /// The processor to build for.
    pub cpu: Cpu,
    /// The linker script.
    pub link_script: Option<PathBuf>,
    /// The project's `.natvis`.
    pub natvis: Option<PathBuf>,
    /// The project's file for lldb.
    pub lldb: Option<PathBuf>,
    /// The entry symbol; `None` is Lilac's own (`LinkInfo::entry_symbol`).
    pub link_entry: Option<String>,
    /// The project's own `[imports]`.
    pub imports: Vec<Import>,
    /// The project's own `[test]`.
    pub test: Option<TestCode>,
    /// The project's own `[renamed]`.
    pub renamed: Option<Renamed>,
    /// `[ios]`, its paths joined to the manifest's folder.
    pub ios: Ios,
}

impl Settings {
    /// Applies `overrides` over `manifest` (when there is one) over the
    /// defaults. A manifest's paths are joined to its folder, so they are
    /// absolute when [`Manifest::dir`] is; `host` is what `"host"` means.
    #[must_use]
    pub fn resolve(manifest: Option<&Manifest>, overrides: &Overrides, host: Target) -> Self {
        let choose = |choice: TargetChoice| match choice {
            TargetChoice::Host => host,
            TargetChoice::Triple(target) => target,
        };
        let mut settings = Self {
            mode: overrides.mode.unwrap_or_default(),
            target: overrides.target.map(choose),
            stack_traces: overrides.stack_traces,
            overflow_checks: overrides.overflow_checks,
            nan_checks: overrides.nan_checks,
            frame_pointers: overrides.frame_pointers,
            debug_info: overrides.debug_info,
            check_unused: overrides.check_unused,
            notes: NotedFiles::from_flags(&overrides.notes),
            build_dir: overrides.build_dir.clone(),
            emit: overrides.emit.unwrap_or_default(),
            code_model: overrides.code_model,
            cpu: overrides.cpu.unwrap_or_default(),
            link_script: overrides.link_script.clone(),
            link_entry: overrides.link_entry.clone(),
            libc: overrides.libc,
            linker: overrides
                .linker
                .clone()
                .or_else(|| overrides.env_linker.clone()),
            ..Self::default()
        };
        if let Some(manifest) = manifest {
            let dir = &manifest.dir;
            settings.manifest_dir = Some(dir.clone());
            settings.name = spanned_value(manifest.name.as_ref()).or_else(|| {
                dir.file_name()
                    .map(|name| default_name(&name.to_string_lossy()))
            });
            settings.root = Some(
                manifest
                    .root
                    .as_ref()
                    .map_or_else(|| dir.clone(), |root| dir.join(&root.value)),
            );
            settings.usings.clone_from(&manifest.usings);
            if overrides.mode.is_none() {
                settings.mode = spanned_value(manifest.mode.as_ref()).unwrap_or_default();
            }
            if settings.target.is_none() {
                let choice = spanned_value(manifest.target.as_ref()).unwrap_or(TargetChoice::Host);
                settings.target = Some(choose(choice));
            }
            settings.resolve_switches(manifest);
            if settings.build_dir.is_none() {
                let build = manifest
                    .build_dir
                    .as_ref()
                    .map_or_else(|| PathBuf::from("build"), |dir| dir.value.clone());
                settings.build_dir = Some(dir.join(build));
            }
            settings.libraries = manifest
                .libraries
                .iter()
                .map(|library| (library.name.clone(), dir.join(&library.dir)))
                .collect();
            settings.libc = settings
                .libc
                .or_else(|| Some(spanned_value(manifest.libc.as_ref()).unwrap_or(false)));
            if settings.linker.is_none() {
                settings.linker = manifest.linker.as_ref().map(|linker| {
                    if is_bare_program(&linker.value) {
                        linker.value.clone()
                    } else {
                        dir.join(&linker.value)
                    }
                });
            }
            settings.link_args = spanned_value(manifest.link_args.as_ref()).unwrap_or_default();
            settings.resolve_output(manifest, overrides);
            settings.imports.clone_from(&manifest.imports);
            settings.test.clone_from(&manifest.test);
            settings.ios = Ios::resolve(&manifest.ios, dir);
        }
        if let Some(device) = &overrides.device {
            settings.ios.device = Some(device.clone());
        }
        for (name, dir) in &overrides.libraries {
            match settings
                .libraries
                .iter_mut()
                .find(|(mounted, _)| mounted == name)
            {
                Some(library) => library.1.clone_from(dir),
                None => settings.libraries.push((name.clone(), dir.clone())),
            }
        }
        settings
            .link_args
            .extend(overrides.link_args.iter().cloned());
        settings
    }
}

impl Manifest {
    /// What `[build]` says for `key`, which is on or off.
    fn switch(&mut self, key: &str) -> &mut Option<Spanned<bool>> {
        match key {
            "stack-traces" => &mut self.stack_traces,
            "overflow-checks" => &mut self.overflow_checks,
            "nan-checks" => &mut self.nan_checks,
            "frame-pointers" => &mut self.frame_pointers,
            "debug-info" => &mut self.debug_info,
            "check-unused" => &mut self.check_unused,
            _ => unreachable!("`{key}` is on or off"),
        }
    }
}

impl Settings {
    /// What `[build]` turns on or off, each under its flag.
    fn resolve_switches(&mut self, manifest: &Manifest) {
        self.stack_traces = or_written(self.stack_traces, manifest.stack_traces.as_ref());
        self.overflow_checks = or_written(self.overflow_checks, manifest.overflow_checks.as_ref());
        self.nan_checks = or_written(self.nan_checks, manifest.nan_checks.as_ref());
        self.frame_pointers =
            or_written(self.frame_pointers, manifest.frame_pointers.as_ref()).or(Some(false));
        self.debug_info = or_written(self.debug_info, manifest.debug_info.as_ref());
        self.check_unused =
            or_written(self.check_unused, manifest.check_unused.as_ref()).or(Some(true));
    }

    /// The project's list of renames, then what to make and how to link it: `build.emit`,
    /// `build.code-model`, `link.script` and `link.entry`, each under its flag.
    fn resolve_output(&mut self, manifest: &Manifest, overrides: &Overrides) {
        self.renamed = manifest.renamed.clone().map(|renamed| Renamed {
            is_library: manifest.says_only_library(),
            ..renamed
        });
        if self.notes.is_none() {
            self.notes.clone_from(&manifest.notes);
        }
        if overrides.emit.is_none() {
            self.emit = spanned_value(manifest.emit.as_ref()).unwrap_or_default();
        }
        if overrides.cpu.is_none() {
            self.cpu = spanned_value(manifest.cpu.as_ref()).unwrap_or_default();
        }
        self.code_model = self
            .code_model
            .or_else(|| spanned_value(manifest.code_model.as_ref()));
        if self.link_script.is_none() {
            self.link_script = manifest
                .link_script
                .as_ref()
                .map(|script| manifest.dir.join(&script.value));
        }
        let natvis = manifest.natvis.as_ref();
        self.natvis = natvis.map(|file| manifest.dir.join(&file.value));
        let lldb = manifest.lldb.as_ref();
        self.lldb = lldb.map(|file| manifest.dir.join(&file.value));
        if self.link_entry.is_none() {
            self.link_entry = spanned_value(manifest.link_entry.as_ref());
        }
    }
}

/// Whether `program` names a program on `PATH` (no folder in it) rather
/// than a path.
fn is_bare_program(program: &Path) -> bool {
    program.components().count() == 1 && !program.has_root()
}

/// What a flag says, else what the manifest does.
fn or_written(flag: Option<bool>, written: Option<&Spanned<bool>>) -> Option<bool> {
    flag.or_else(|| spanned_value(written))
}

/// The value of a setting the manifest gives.
fn spanned_value<T: Clone>(spanned: Option<&Spanned<T>>) -> Option<T> {
    spanned.map(|spanned| spanned.value.clone())
}
