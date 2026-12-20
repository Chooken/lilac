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
