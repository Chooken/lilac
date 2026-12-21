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
}

impl OptimizeMode {
    /// Parses one of `debug`/`release`/`release-small`; `None` otherwise.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "debug" => Some(Self::Debug),
            "release" => Some(Self::Release),
            "release-small" => Some(Self::ReleaseSmall),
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
