//! Which processor code is built for (`build.cpu`), and what it can do.
//!
//! A build runs on every processor of its architecture unless it asks for
//! more. What the one asked for can do is known here, with no help from the
//! backend, so `@builtin.Target.Features` is the same in the editor as in a
//! build.

mod table;

use crate::{Arch, Target};
use table::Row;

/// The processor code is built for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Cpu {
    /// Any processor of the architecture ([`Arch::baseline_cpu`]).
    #[default]
    Baseline,
    /// The one the compiler runs on.
    Native,
    /// This one, by LLVM's name (`x86-64-v3`, `apple-m1`), and those that
    /// can do what it can.
    Named(&'static str),
}

impl Cpu {
    /// Reads `baseline`, `native` or a processor of any architecture; `None`
    /// for another name.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "baseline" => Some(Self::Baseline),
            "native" => Some(Self::Native),
            _ => {
                let mut rows = [table::X86_64, table::AARCH64, table::X86]
                    .into_iter()
                    .flatten();
                rows.find(|row| row.0 == name).map(|row| Self::Named(row.0))
            }
        }
    }

    /// Its name, as [`Cpu::parse`] reads it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::Native => "native",
            Self::Named(name) => name,
        }
    }

    /// Every name a build for `arch` takes.
    pub fn names(arch: Arch) -> impl Iterator<Item = &'static str> {
        let words = ["baseline", "native"].into_iter();
        words.chain(processors(arch).iter().map(|row| row.0))
    }

    /// Every name a build for some architecture takes.
    pub fn all_names() -> impl Iterator<Item = &'static str> {
        [Arch::X86_64, Arch::Aarch64, Arch::X86]
            .into_iter()
            .flat_map(Self::names)
    }

    /// Whether a build for `target` on `host` may be for this one: a named
    /// processor is one of the target's architecture, and `native` needs the
    /// host to be.
    #[must_use]
    pub fn fits(self, target: Target, host: Target) -> bool {
        match self {
            Self::Baseline => true,
            Self::Native => target.arch == host.arch,
            Self::Named(name) => processors(target.arch).iter().any(|row| row.0 == name),
        }
    }

    /// What it can do, in a build for `arch`. One that does not fit
    /// ([`Cpu::fits`]) can do what every processor there can.
    #[must_use]
    pub fn features(self, arch: Arch) -> Features {
        let baseline = Features::baseline(arch);
        match self {
            Self::Baseline => baseline,
            Self::Native => Features(baseline.0 | host_features(arch).0),
            Self::Named(name) => {
                let row = processors(arch).iter().find(|row| row.0 == name);
                row.map_or(baseline, |row| Features(row.1))
            }
        }
    }
}

/// The processors a build for `arch` may name; none where only the baseline
/// is built for.
fn processors(arch: Arch) -> &'static [Row] {
    match arch {
        Arch::X86 => table::X86,
        Arch::X86_64 => table::X86_64,
        Arch::Aarch64 => table::AARCH64,
        _ => &[],
    }
}

macro_rules! features {
    ($($(#[$doc:meta])* $variant:ident $name:literal,)*) => {
        /// Instructions some processors of an architecture have: a constant
        /// each in `@builtin.Target.Features`.
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Feature {
            $($(#[$doc])* $variant,)*
        }

        impl Feature {
            /// Every feature, in the order of the bits in the table.
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];

            /// Its constant's name.
            #[must_use]
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }
        }
    };
}

features! {
    /// x86's third set of vector instructions.
    Sse3 "sse3",
    /// Its supplement: shuffles by a vector.
    Ssse3 "ssse3",
    /// Rounding, blends and integer minimums.
    Sse41 "sse4_1",
    /// String comparison and CRC-32.
    Sse42 "sse4_2",
    /// Counting the bits set.
    Popcnt "popcnt",
    /// Counting leading zeros.
    Lzcnt "lzcnt",
    /// Bit manipulation.
    Bmi1 "bmi1",
    /// More of it: `mulx`, `pdep`, `pext`.
    Bmi2 "bmi2",
    /// Vectors of 256 bits, for floats.
    Avx "avx",
    /// Vectors of 256 bits, for integers too.
    Avx2 "avx2",
    /// Conversions of 16-bit floats.
    F16c "f16c",
    /// Fused multiply-add, on x86 and Arm.
    Fma "fma",
    /// Vectors of 512 bits.
    Avx512f "avx512f",
    /// Those, for 8- and 16-bit integers.
    Avx512bw "avx512bw",
    /// Those, finding conflicts.
    Avx512cd "avx512cd",
    /// Those, for 32- and 64-bit integers.
    Avx512dq "avx512dq",
    /// Those, for shorter vectors.
    Avx512vl "avx512vl",
    /// AES encryption, on x86 and Arm.
    Aes "aes",
    /// Arm's vectors of 128 bits.
    Neon "neon",
    /// Arithmetic on 16-bit floats.
    Fp16 "fp16",
    /// Dot products of 8-bit integers.
    Dotprod "dotprod",
    /// Atomics in one instruction.
    Lse "lse",
    /// CRC-32, on Arm.
    Crc "crc",
    /// Arm's vectors of any length.
    Sve "sve",
    /// More of those.
    Sve2 "sve2",
}

/// A set of [`Feature`]s.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Features(u32);

impl Features {
    /// No feature.
    pub const NONE: Self = Self(0);
    /// Every feature, which no processor has: what a check of code behind
    /// features assumes.
    pub const EVERY: Self = Self(u32::MAX);

    /// What every processor of `arch` can do, beyond what the architecture's
    /// name says.
    #[must_use]
    pub fn baseline(arch: Arch) -> Self {
        match arch {
            Arch::Aarch64 => Self::NONE.with(Feature::Neon).with(Feature::Fma),
            _ => Self::NONE,
        }
    }

    /// Whether `feature` is one of these.
    #[must_use]
    pub fn has(self, feature: Feature) -> bool {
        self.0 & (1 << feature as u32) != 0
    }

    /// These and `feature`.
    #[must_use]
    pub fn with(self, feature: Feature) -> Self {
        Self(self.0 | 1 << feature as u32)
    }
}

/// These of a list of features the running processor has.
macro_rules! detected {
    ($detect:ident: $($name:tt $feature:ident),* $(,)?) => {{
        let mut features = Features::NONE;
        $(if std::arch::$detect!($name) {
            features = features.with(Feature::$feature);
        })*
        features
    }};
}

/// What the processor this runs on can do, if it is an `arch`.
#[cfg(target_arch = "x86_64")]
fn host_features(arch: Arch) -> Features {
    if arch != Arch::X86_64 {
        return Features::NONE;
    }
    detected!(is_x86_feature_detected:
        "sse3" Sse3, "ssse3" Ssse3, "sse4.1" Sse41, "sse4.2" Sse42, "popcnt" Popcnt,
        "lzcnt" Lzcnt, "bmi1" Bmi1, "bmi2" Bmi2, "avx" Avx, "avx2" Avx2, "f16c" F16c,
        "fma" Fma, "avx512f" Avx512f, "avx512bw" Avx512bw, "avx512cd" Avx512cd,
        "avx512dq" Avx512dq, "avx512vl" Avx512vl, "aes" Aes,
    )
}

/// What the processor this runs on can do, if it is an `arch`.
#[cfg(target_arch = "aarch64")]
fn host_features(arch: Arch) -> Features {
    if arch != Arch::Aarch64 {
        return Features::NONE;
    }
    detected!(is_aarch64_feature_detected:
        "neon" Neon, "fp16" Fp16, "dotprod" Dotprod, "lse" Lse, "crc" Crc, "sve" Sve,
        "sve2" Sve2, "aes" Aes,
    )
}

/// What the processor this runs on can do, where nothing says.
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn host_features(_arch: Arch) -> Features {
    Features::NONE
}

#[cfg(test)]
mod tests {
    use super::{Cpu, Feature, Features};
    use crate::{Arch, Target};

    fn target(triple: &str) -> Target {
        Target::parse(triple).expect("a triple")
    }

    #[test]
    fn names_read_back() {
        for name in Cpu::all_names() {
            assert_eq!(Cpu::parse(name).map(Cpu::name), Some(name));
        }
        assert_eq!(Cpu::parse("x86-64-v9"), None);
        assert_eq!(Cpu::parse("generic"), None);
    }

    #[test]
    fn a_processor_fits_its_architecture() {
        let windows = target("x86_64-pc-windows-msvc");
        let mac = target("aarch64-apple-darwin");
        let wasm = target("wasm32-unknown-unknown");
        let v3 = Cpu::Named("x86-64-v3");
        assert!(v3.fits(windows, mac) && !v3.fits(mac, mac) && !v3.fits(wasm, mac));
        assert!(Cpu::Native.fits(target("x86_64-unknown-linux-gnu"), windows));
        assert!(!Cpu::Native.fits(windows, mac));
        assert!(Cpu::Baseline.fits(wasm, mac));
    }

    #[test]
    fn features_follow_the_processor() {
        let of = |name, arch| Cpu::parse(name).expect("a processor").features(arch);
        let v3 = of("x86-64-v3", Arch::X86_64);
        assert!(v3.has(Feature::Avx2) && v3.has(Feature::Fma) && !v3.has(Feature::Avx512f));
        assert!(!of("x86-64-v2", Arch::X86_64).has(Feature::Avx));
        assert!(of("znver4", Arch::X86_64).has(Feature::Avx512vl));
        let m1 = of("apple-m1", Arch::Aarch64);
        assert!(m1.has(Feature::Fp16) && m1.has(Feature::Lse) && !m1.has(Feature::Sve));
        assert_eq!(of("baseline", Arch::X86_64), Features::NONE);
        assert!(of("baseline", Arch::Aarch64).has(Feature::Fma));
    }

    /// A processor listed can do all the baseline can.
    #[test]
    fn no_processor_has_less_than_the_baseline() {
        for arch in [Arch::X86, Arch::X86_64, Arch::Aarch64] {
            let baseline = Features::baseline(arch);
            for name in Cpu::names(arch) {
                let features = Cpu::parse(name).expect("a processor").features(arch);
                assert_eq!(features.0 & baseline.0, baseline.0, "{name}");
            }
        }
    }
}
