//! `build.cpu` and `--cpu=`: which processor code is built for, and what
//! `@builtin.Target.Features` says of it.

mod support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use lilac_target::{Cpu, Feature, Target};

/// Runs `lilac` with `args`.
fn lilac(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(args)
        .output()
        .expect("runs lilac")
}

/// Writes `source` to a file of its own.
fn program(name: &str, source: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cpu");
    std::fs::create_dir_all(&dir).expect("creates the folder");
    let file = dir.join(name);
    std::fs::write(&file, source).expect("writes");
    file
}

const PICKS: &str = "\
if @builtin.Target.Features.avx2 {
    wide: export function () n: @bit32 { n = 0x20 }
} else if @builtin.Target.Features.neon {
    wide: export function () n: @bit32 { n = 0x10 }
} else {
    wide: export function () n: @bit32 { n = 0x1 }
}
";

#[test]
fn the_processor_picks_the_arm() {
    let file = program("picks.lilac", PICKS);
    let file = file.to_string_lossy();
    for (target, cpu, picked) in [
        ("x86_64-unknown-linux-gnu", "baseline", "0x1"),
        ("x86_64-unknown-linux-gnu", "x86-64-v2", "0x1"),
        ("x86_64-unknown-linux-gnu", "x86-64-v3", "0x20"),
        ("aarch64-apple-darwin", "baseline", "0x10"),
        ("aarch64-apple-darwin", "apple-m2", "0x10"),
        ("wasm32-unknown-unknown", "baseline", "0x1"),
    ] {
        let target_flag = format!("--target={target}");
        let output = lilac(&["emit-ir", &target_flag, &format!("--cpu={cpu}"), &file]);
        let text = String::from_utf8_lossy(&output.stdout);
        let found = text
            .lines()
            .any(|line| line.trim().ends_with(&format!("const {picked}")));
        assert!(found, "{target} {cpu}: want {picked} in\n{text}");
    }
}

#[test]
fn a_processor_has_to_fit_the_target() {
    let file = program("fits.lilac", PICKS);
    let file = file.to_string_lossy();
    let refused = |args: &[&str]| {
        let mut all = vec!["check"];
        all.extend(args);
        all.push(&file);
        let output = lilac(&all);
        assert!(!output.status.success(), "{args:?}");
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    let stderr = refused(&["--target=x86_64-pc-windows-msvc", "--cpu=apple-m1"]);
    assert!(
        stderr.contains("`apple-m1` is not a processor for `x86_64-pc-windows-msvc`"),
        "{stderr}"
    );
    let stderr = refused(&["--target=wasm32-unknown-unknown", "--cpu=native"]);
    assert!(stderr.contains("this machine's processor"), "{stderr}");
    let stderr = refused(&["--cpu=aple-m1"]);
    assert!(stderr.contains("did you mean `apple-m1`?"), "{stderr}");
}

/// Both the arm for a feature and the one without it are checked, whichever
/// this build picks.
#[test]
fn an_arm_behind_a_feature_is_checked() {
    let source = "\
if @builtin.Target.Features.avx2 {
    size: function () n: @bit32 => wide_typo
} else {
    size: function () n: @bit32 => narrow_typo
}
";
    let file = program("arms.lilac", source);
    for cpu in ["baseline", "x86-64-v3"] {
        let output = lilac(&[
            "check",
            "--target=x86_64-pc-windows-msvc",
            &format!("--cpu={cpu}"),
            &file.to_string_lossy(),
        ]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        for typo in ["wide_typo", "narrow_typo"] {
            assert!(stderr.contains(typo), "{cpu}: {stderr}");
        }
    }
}

const SUMS: &str = "\
using Standard
using Standard.Io

main: function () nothing {
    sum: Float = 0.0
    bits: Bits64 = Bits64.bit(0)
    i: Int = 0

    loop if i < 1000 {
        x: Float = i.to_float64_rounded() / 7.0
        sum += Float.sin(x) * Float.sqrt(x) + x.multiply_add(1.5, -0.25)
        bits = bits.rotate_left(5).toggle(Float.sqrt(x).to_bits().to_bits())
        i += 1
    }

    print_line($\"{sum} {bits} {bits.count_ones()}\")
}
";

/// The host's own processor gives what every other gives.
#[test]
fn a_build_for_this_machine_gives_the_same_results() {
    let Some(clang) = support::clang() else {
        println!("skipping: no clang");
        return;
    };
    let file = program("sums.lilac", SUMS);
    let run = |cpu: &str| {
        let exe = file.with_file_name(format!("sums-{cpu}{}", std::env::consts::EXE_SUFFIX));
        let args = ["--release".to_owned(), format!("--cpu={cpu}")];
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let output = support::build_and_run(&clang, &file, &exe, &args);
        assert!(output.status.success(), "{output:?}");
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    assert_eq!(run("baseline"), run("native"));
}

/// Processors of one architecture to ask Clang about: the triple, Clang's
/// option, their names, and the macro that says each feature.
struct Sample {
    triple: &'static str,
    option: &'static str,
    names: &'static [&'static str],
    features: &'static [(&'static str, Feature)],
}

/// What the table says of a processor is what Clang defines for it.
#[test]
fn the_table_agrees_with_clang() {
    let Some(clang) = support::clang() else {
        println!("skipping: no clang");
        return;
    };
    let macros = |triple: &str, option: &str| {
        let output = Command::new(&clang)
            .args([
                &format!("--target={triple}"),
                option,
                "-dM",
                "-E",
                "-xc",
                "-",
            ])
            .stdin(std::process::Stdio::null())
            .output()
            .expect("runs clang");
        assert!(output.status.success(), "{option}");
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let samples = [
        Sample {
            triple: "x86_64-unknown-linux-gnu",
            option: "-march=",
            names: &[
                "x86-64-v2",
                "x86-64-v3",
                "x86-64-v4",
                "znver4",
                "sandybridge",
            ],
            features: &[
                ("__SSE3__", Feature::Sse3),
                ("__POPCNT__", Feature::Popcnt),
                ("__AVX__", Feature::Avx),
                ("__AVX2__", Feature::Avx2),
                ("__F16C__", Feature::F16c),
                ("__FMA__", Feature::Fma),
                ("__AVX512VL__", Feature::Avx512vl),
                ("__AES__", Feature::Aes),
            ],
        },
        Sample {
            triple: "aarch64-unknown-linux-gnu",
            option: "-mcpu=",
            names: &["apple-m1", "cortex-a53", "neoverse-v2", "neoverse-n1"],
            features: &[
                ("__ARM_NEON", Feature::Neon),
                ("__ARM_FEATURE_FMA", Feature::Fma),
                ("__ARM_FEATURE_FP16_VECTOR_ARITHMETIC", Feature::Fp16),
                ("__ARM_FEATURE_DOTPROD", Feature::Dotprod),
                ("__ARM_FEATURE_ATOMICS", Feature::Lse),
                ("__ARM_FEATURE_SVE2", Feature::Sve2),
            ],
        },
    ];
    for Sample {
        triple,
        option,
        names,
        features,
    } in samples
    {
        let arch = Target::parse(triple).expect("a triple").arch;
        for name in names {
            let defined = macros(triple, &format!("{option}{name}"));
            let ours = Cpu::parse(name).expect("a processor").features(arch);
            for (define, feature) in features {
                let theirs = defined.contains(&format!("#define {define} "));
                assert_eq!(ours.has(*feature), theirs, "{name}: {}", feature.name());
            }
        }
    }
}
