//! The optimization mode, a fact of a build like its target.

/// Optimization mode (Zig-style names). The CLI maps each onto the LLVM
/// backend's `OptLevel`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum OptimizeMode {
    /// No optimization (default).
    #[default]
    Debug,
    /// Standard optimization (`--release`).
    Release,
    /// Optimize for size.
    ReleaseSmall,
    /// `Release` without the runtime checks
    /// ([`OptimizeMode::has_runtime_checks`]).
    ReleaseUnsafe,
}

impl OptimizeMode {
    /// Whether a program checks for its own mistakes as it runs, such as an
    /// index past a list's end. Where it does not, they are taken as never
    /// happening.
    #[must_use]
    pub fn has_runtime_checks(self) -> bool {
        self != Self::ReleaseUnsafe
    }

    /// Whether arithmetic that overflows panics, where the build does not
    /// say: the same in every mode that checks at all.
    #[must_use]
    pub fn checks_overflow(self) -> bool {
        self.has_runtime_checks()
    }

    /// Whether a calculation that makes a NaN from numbers panics, where the
    /// build does not say.
    #[must_use]
    pub fn checks_nan(self) -> bool {
        self == Self::Debug
    }

    /// Parses `debug`, `release`, `release-small` or `release-unsafe`;
    /// `None` otherwise.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "debug" => Some(Self::Debug),
            "release" => Some(Self::Release),
            "release-small" => Some(Self::ReleaseSmall),
            "release-unsafe" => Some(Self::ReleaseUnsafe),
            _ => None,
        }
    }

    /// The mode's name, as [`OptimizeMode::parse`] reads it and as `lilac
    /// build` names its output folder.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Release => "release",
            Self::ReleaseSmall => "release-small",
            Self::ReleaseUnsafe => "release-unsafe",
        }
    }

    /// The mode's title, as `@builtin.Build.Mode` names its variant and
    /// `lilac build` reports it.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Self::Debug => "Debug",
            Self::Release => "Release",
            Self::ReleaseSmall => "ReleaseSmall",
            Self::ReleaseUnsafe => "ReleaseUnsafe",
        }
    }
}

/// Where code and data may sit in memory, which bounds how the compiler
/// addresses them (`build.code-model`). Without one the target's default
/// applies: `Small` almost everywhere.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CodeModel {
    /// Everything within the low 2 GiB (on 64-bit targets).
    Small,
    /// Everything within the top 2 GiB: an x86-64 kernel.
    Kernel,
    /// Code small, data anywhere.
    Medium,
    /// Anything anywhere.
    Large,
}

impl CodeModel {
    /// Every model's name, as `build.code-model` takes them.
    pub const NAMES: &'static [&'static str] = &["small", "kernel", "medium", "large"];

    /// Parses a model's name; `None` otherwise.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "small" => Some(Self::Small),
            "kernel" => Some(Self::Kernel),
            "medium" => Some(Self::Medium),
            "large" => Some(Self::Large),
            _ => None,
        }
    }

    /// Its name, as [`CodeModel::parse`] reads it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Kernel => "kernel",
            Self::Medium => "medium",
            Self::Large => "large",
        }
    }
}
