//! The elementary functions (math plan phase 5) against reference tables.
//!
//! `tools/math-reference/` holds a generator (`gen_tests.py`, standard
//! library only) and the tables it wrote: for each function and float
//! width, rows of argument bit patterns and the correctly rounded
//! result's, in hexadecimal. This test builds one Lilac program per family
//! that embeds those tables as string literals, checks every row against
//! the `Standard` function (a NaN expectation accepts any NaN), and prints
//! one line per failing row. The program runs in Debug and in Release.
//!
//! Regenerate a table with
//! `python tools/math-reference/gen_tests.py <function>`.

mod support;

use std::fmt::Write as _;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// A function under test: its table name, and how many arguments it takes
/// (`x`, and `y` for a second).
struct Table {
    name: &'static str,
    arity: u32,
    /// The second argument is an `Int32` (eight digits), not a float.
    int_second: bool,
}

macro_rules! data {
    ($name:literal) => {
        [
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tools/math-reference/data/",
                $name,
                ".16.txt"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tools/math-reference/data/",
                $name,
                ".32.txt"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tools/math-reference/data/",
                $name,
                ".64.txt"
            )),
        ]
    };
}

const fn t(name: &'static str, arity: u32) -> Table {
    Table {
        name,
        arity,
        int_second: false,
    }
}

const fn ti(name: &'static str) -> Table {
    Table {
        name,
        arity: 2,
        int_second: true,
    }
}

const EXPONENTIAL: &[Table] = &[
    t("exp", 1),
    t("exp2", 1),
    t("exp10", 1),
    t("exp_m1", 1),
    t("ln", 1),
    t("log2", 1),
    t("log10", 1),
    t("ln_1p", 1),
    t("log", 2),
];

fn exponential_data() -> Vec<[&'static str; 3]> {
    vec![
        data!("exp"),
        data!("exp2"),
        data!("exp10"),
        data!("exp_m1"),
        data!("ln"),
        data!("log2"),
        data!("log10"),
        data!("ln_1p"),
        data!("log"),
    ]
}

const POWER: &[Table] = &[
    t("pow", 2),
    ti("pow_int"),
    t("cbrt", 1),
    t("hypot", 2),
    ti("root"),
];

fn power_data() -> Vec<[&'static str; 3]> {
    vec![
        data!("pow"),
        data!("pow_int"),
        data!("cbrt"),
        data!("hypot"),
        data!("root"),
    ]
}

const TRIGONOMETRY: &[Table] = &[
    t("sin", 1),
    t("cos", 1),
    t("tan", 1),
    t("sin_pi", 1),
    t("cos_pi", 1),
    t("tan_pi", 1),
];

fn trigonometry_data() -> Vec<[&'static str; 3]> {
    vec![
        data!("sin"),
        data!("cos"),
        data!("tan"),
        data!("sin_pi"),
        data!("cos_pi"),
        data!("tan_pi"),
    ]
}

const INVERSE: &[Table] = &[t("atan", 1), t("asin", 1), t("acos", 1), t("atan2", 2)];

fn inverse_data() -> Vec<[&'static str; 3]> {
    vec![data!("atan"), data!("asin"), data!("acos"), data!("atan2")]
}

const HYPERBOLIC: &[Table] = &[
    t("sinh", 1),
    t("cosh", 1),
    t("tanh", 1),
    t("asinh", 1),
    t("acosh", 1),
    t("atanh", 1),
];

fn hyperbolic_data() -> Vec<[&'static str; 3]> {
    vec![
        data!("sinh"),
        data!("cosh"),
        data!("tanh"),
        data!("asinh"),
        data!("acosh"),
        data!("atanh"),
    ]
}

const SPECIAL: &[Table] = &[t("erf", 1), t("erfc", 1), t("gamma", 1), t("ln_gamma", 1)];

fn special_data() -> Vec<[&'static str; 3]> {
    vec![
        data!("erf"),
        data!("erfc"),
        data!("gamma"),
        data!("ln_gamma"),
    ]
}

const WIDTHS: [(u32, &str, &str); 3] = [
    (16, "Float16", "Uint16"),
    (32, "Float32", "Uint32"),
    (64, "Float64", "Uint64"),
];

/// The Lilac program for a family: a checker per table and width.
fn program(tables: &[Table], data: &[[&'static str; 3]]) -> String {
    let mut text = String::from(HEADER);
    let mut calls = String::new();
    for (table, rows) in tables.iter().zip(data) {
        for (index, (bits, float, uint)) in WIDTHS.iter().enumerate() {
            let digits = bits / 4;
            let compact: String = rows[index]
                .lines()
                .map(|line| line.split_whitespace().collect::<String>())
                .collect();
            let second = if table.int_second { 8 } else { digits };
            let result_at =
                digits * (table.arity - 1) + if table.arity > 1 { second } else { digits };
            let width = (result_at + digits) as usize;
            assert_eq!(compact.len() % width, 0, "{} {bits}", table.name);
            let count = compact.len() / width;
            assert!(count > 20, "{} {bits}: {count} rows", table.name);
            let container = format!("@bit{bits}");
            let mut inputs = String::new();
            for argument in 0..table.arity {
                let name = ["x", "y"][argument as usize];
                let raw = ["a0", "a1"][argument as usize];
                let int_arg = table.int_second && argument == 1;
                let (arg_digits, arg_bits) = if int_arg { (8, 32) } else { (digits, *bits) };
                let _ = writeln!(
                    inputs,
                    "        {raw}: @bit64 = hex(data, @i_add_native(at, 0x{:X}), 0x{arg_digits:X})",
                    argument * digits
                );
                let _ = writeln!(
                    inputs,
                    "        {raw}t: @bit{arg_bits} = {}",
                    truncate(raw, arg_bits)
                );
                if int_arg {
                    let _ = writeln!(inputs, "        {name}: Int32 = {raw}t as Int32");
                } else {
                    let _ = writeln!(
                        inputs,
                        "        {name}: {float} = {float}.from_bits({raw}t as {uint})"
                    );
                }
            }
            let _ = write!(
                text,
                r#"
check_{name}_{bits}: function () bad: @bit_native {{
    data: @byte_buffer = "{compact}"
    row: @bit_native = 0x0
    bad = 0x0
    loop {{
        if row == 0x{count:X} {{ break }}
        at: @bit_native = @i_mul_native(row, 0x{width:X})
{inputs}        wb: @bit64 = hex(data, @i_add_native(at, 0x{result_at:X}), 0x{digits:X})
        wt: {container} = {want_truncate}
        want: {float} = {float}.from_bits(wt as {uint})
        got: {float} = {float}.{name}({arguments})
        gb: {uint} = got.to_bits()
        if gb != (wt as {uint}) and not (got.is_nan() and want.is_nan()) {{
            bad = @i_add_native(bad, 0x1)
            fail_row("{name}.{bits}", row, a0, gb as Uint64, wb as Uint64)
        }}
        row = @i_add_native(row, 0x1)
    }}
    print_line($"checked {name}.{bits} {{row}} rows")
}}
"#,
                name = table.name,
                bits = bits,
                count = count,
                width = width,
                inputs = inputs,
                result_at = result_at,
                digits = digits,
                container = container,
                want_truncate = truncate("wb", *bits),
                float = float,
                uint = uint,
                arguments = if table.arity == 1 { "x" } else { "x, y" },
            );
            let _ = writeln!(
                calls,
                "    bad = @i_add_native(bad, check_{}_{bits}())",
                table.name
            );
        }
    }
    let _ = write!(
        text,
        r#"
main: function () nothing {{
    bad: @bit_native = 0x0
{calls}    if bad != 0x0 {{
        print_line($"FAILED {{bad}} rows")
        exit(0x1)
    }}
}}
"#
    );
    text
}

fn truncate(name: &str, bits: u32) -> String {
    if bits == 64 {
        name.to_string()
    } else {
        format!("@truncate({name})")
    }
}

const HEADER: &str = r#"using Standard
using Standard.Io
using Standard.Process

failures_shown: @bit_native

hex: function (data: @byte_buffer, at: @bit_native, count: @bit_native) value: @bit64 {
    ptr: ref @bit8 = ref @byte_buffer_ptr(data)
    value = 0x0
    i: @bit_native = 0x0
    loop {
        if i == count { break }
        c: @bit8 = @load_u8(ref ptr, @i_add_native(at, i))
        d: @bit8 = if @i_less_than_u_8(c, 0x3A) then @i_sub_8(c, 0x30) else @i_sub_8(c, 0x57)
        value = @bit_or_64(@bit_shift_left_64(value, 0x4), @extend_zero(d))
        i = @i_add_native(i, 0x1)
    }
}

fail_row: function (name: @byte_buffer, row: @bit_native, input: @bit64, got: Uint64, want: Uint64) nothing {
    if @i_less_than_u_native(failures_shown, 0x40) {
        failures_shown = @i_add_native(failures_shown, 0x1)
        print_line($"FAIL {name} row {row} input {(input as Uint64).hex()} got {got.hex()} want {want.hex()}")
    }
}
"#;

fn run_family(label: &str, tables: &[Table], data: &[[&'static str; 3]]) {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let dir = std::env::temp_dir().join(format!("lilac-math-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    let source = program(tables, data);
    std::fs::write(dir.join("math.lilac"), &source).expect("writes the program");
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let failures = support::parallel(&["debug", "release", "native"], |mode| {
        let mut failures = Vec::new();
        let exe = dir.join(format!("math-{mode}{}", std::env::consts::EXE_SUFFIX));
        let build = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .args(["build", "-q"])
            .arg(format!("--lib=Standard={}", standard.display()))
            .args(support::mode_flags(mode))
            // The tables have the NaNs too, which Debug panics for.
            .arg("--nan-checks=off")
            .arg(format!(
                "--build-dir={}",
                dir.join(format!("build-{mode}")).display()
            ))
            .arg("-o")
            .arg(&exe)
            .arg("math.lilac")
            .current_dir(&dir)
            .env("LILAC_SYSROOT", &sysroot)
            .env("NO_COLOR", "1")
            .output()
            .expect("runs lilac");
        assert!(
            build.status.success(),
            "{label} {mode} build failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&exe).output().expect("runs the program");
        let output = String::from_utf8_lossy(&run.stdout);
        let checked = output.lines().filter(|l| l.starts_with("checked ")).count();
        for line in output.lines().filter(|l| l.starts_with("FAIL")) {
            failures.push(format!("{mode}: {line}"));
        }
        assert_eq!(
            checked,
            tables.len() * WIDTHS.len(),
            "{label} {mode}: not every table ran:\n{output}{}",
            String::from_utf8_lossy(&run.stderr)
        );
        if !run.status.success() && failures.is_empty() {
            failures.push(format!("{mode}: exit {:?}", run.status));
        }
        failures
    })
    .concat();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        failures.is_empty(),
        "{} wrong rows:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn exponential_functions_match_the_reference() {
    run_family("exponential", EXPONENTIAL, &exponential_data());
}

#[test]
fn power_and_root_functions_match_the_reference() {
    run_family("power", POWER, &power_data());
}

#[test]
fn trigonometric_functions_match_the_reference() {
    run_family("trigonometry", TRIGONOMETRY, &trigonometry_data());
}

#[test]
fn inverse_trigonometric_functions_match_the_reference() {
    run_family("inverse", INVERSE, &inverse_data());
}

#[test]
fn hyperbolic_functions_match_the_reference() {
    run_family("hyperbolic", HYPERBOLIC, &hyperbolic_data());
}

#[test]
fn special_functions_match_the_reference() {
    run_family("special", SPECIAL, &special_data());
}

/// The unary methods checked exhaustively on `Float32`.
const EXHAUSTIVE: &[&str] = &[
    "exp", "exp2", "exp10", "exp_m1", "ln", "log2", "log10", "ln_1p", "sin", "cos", "tan",
    "sin_pi", "cos_pi", "tan_pi", "atan", "asin", "acos", "sinh", "cosh", "tanh", "asinh", "acosh",
    "atanh", "erf", "erfc", "gamma", "ln_gamma", "cbrt",
];

/// A program that runs every `Float32` pattern (every `stride`-th) through
/// each method and through the `Float64` method rounded once, and prints the
/// disagreements. Where the `Float64` result is exactly half way between two
/// `Float32`s the second rounding is inherently a coin toss, and either
/// neighbour is accepted.
fn exhaustive_program(stride: u64) -> String {
    let mut text = String::from(
        r#"using Standard
using Standard.Collections
using Standard.Io
using Standard.Process

shown: @bit_native

report: function (name: @byte_buffer, input: Uint32, got: Float32, want: Float32) nothing {
    if @i_less_than_u_native(shown, 0x40) {
        shown = @i_add_native(shown, 0x1)
        print_line($"FAIL {name} input {input.hex()} got {got.hex()} want {want.hex()}")
    }
}

"#,
    );
    let mut calls = String::new();
    for name in EXHAUSTIVE {
        let _ = write!(
            text,
            r#"
sweep_{name}: function () bad: @bit_native {{
    bad = 0x0
    i: @bit64 = 0x0
    loop {{
        if @i_greater_than_or_equal_u_64(i, 0x100000000) {{ break }}
        raw: @bit32 = @truncate(i)
        x: Float32 = Float32.from_bits(raw as Uint32)
        got: Float32 = Float32.{name}(x)
        wide: Float64 = x as Float64
        exact: Float64 = Float64.{name}(wide)
        want: Float32 = exact.to_float32_rounded()
        if got != want and not (got.is_nan() and want.is_nan()) {{
            // accept the other neighbour when `exact` is exactly half way
            other: Float64 = got as Float64
            near: Float64 = want as Float64
            if not ((exact - near).abs() == (other - exact).abs()) {{
                bad = @i_add_native(bad, 0x1)
                report("{name}", raw as Uint32, got, want)
            }}
        }}
        i = @i_add_64(i, 0x{stride:X})
    }}
}}
"#
        );
        let _ = writeln!(
            calls,
            "    if name == \"{name}\" {{ bad = sweep_{name}() }}"
        );
    }
    let _ = write!(
        text,
        r#"
main: function () nothing {{
    given: List[String] = arguments()
    name: String = given.get(0)
    bad: @bit_native = 0x0
{calls}    print_line($"mismatches: {{bad}}")
    if bad != 0x0 {{ exit(0x1) }}
}}
"#
    );
    text
}

/// Every `Float32` input of every unary function: `cargo test --release
/// -p lilac-cli --test math -- --ignored` (25 minutes on 16
/// cores). Set `LILAC_MATH_STRIDE` to sample every n-th pattern instead.
#[test]
#[ignore = "runs 2^32 inputs per function: many minutes on every core"]
fn float32_agrees_with_the_float64_path_on_every_input() {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };
    let stride: u64 = std::env::var("LILAC_MATH_STRIDE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let dir = std::env::temp_dir().join(format!("lilac-math-exhaustive-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    std::fs::write(dir.join("sweep.lilac"), exhaustive_program(stride)).expect("writes");
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let exe = dir.join(format!("sweep{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["build", "-q", "--mode=release"])
        .arg(format!("--lib=Standard={}", standard.display()))
        .arg("-o")
        .arg(&exe)
        .arg("sweep.lilac")
        .current_dir(&dir)
        .env("LILAC_SYSROOT", &sysroot)
        .env("NO_COLOR", "1")
        .output()
        .expect("runs lilac");
    assert!(
        build.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    // One process per function, one per core at a time.
    let waiting = Mutex::new(EXHAUSTIVE.to_vec());
    let failures = Mutex::new(String::new());
    let cores = std::thread::available_parallelism().map_or(1, NonZero::get);
    std::thread::scope(|scope| {
        for _ in 0..cores {
            scope.spawn(|| loop {
                let Some(name) = waiting.lock().expect("not poisoned").pop() else {
                    break;
                };
                let run = Command::new(&exe).arg(name).output();
                let run = run.expect("runs the sweep");
                if !run.status.success() {
                    let output = String::from_utf8_lossy(&run.stdout);
                    failures.lock().expect("not poisoned").push_str(&output);
                }
            });
        }
    });
    let _ = std::fs::remove_dir_all(&dir);
    let failures = failures.into_inner().expect("not poisoned");
    assert!(failures.is_empty(), "disagreements:\n{failures}");
}

/// `Standard`'s tables are what their generators write. Skipped without Python.
#[test]
fn library_tables_match_their_generators() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("math-quick");
    std::fs::create_dir_all(&out).expect("creates the folder");
    let reference = root.join("tools/math-reference");
    for (script, option, target) in [
        ("gen_quick.py", None, out.clone()),
        ("gen_kernels.py", None, out.join("float_tables.lilac")),
        // This one also proves that its table is exact enough.
        ("gen_powers.py", None, out.clone()),
        ("gen_powers.py", Some("--hard"), out.join("hard_floats.txt")),
    ] {
        let output = Command::new("python")
            .arg(reference.join(script))
            .args(option)
            .arg(target)
            .output();
        let output = match output {
            Ok(output) => output,
            Err(error) => {
                eprintln!("skipping: no Python ({error})");
                return;
            }
        };
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{errors}");
    }

    let read = |path: PathBuf| {
        std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
            .replace("\r\n", "\n")
    };
    let library = root.join("lib/Standard");
    for file in [
        "float_tables.lilac",
        "float_single_tables.lilac",
        "float_fast_tables.lilac",
        "Simd/function_tables.lilac",
    ] {
        assert!(
            read(out.join(file)) == read(library.join(file)),
            "{file} is stale: run gen_quick.py and gen_kernels.py"
        );
    }

    assert!(
        read(out.join("hard_floats.txt")) == read(reference.join("hard_floats.txt")),
        "hard_floats.txt is stale: run gen_powers.py --hard"
    );

    let tables = std::fs::read_dir(out.join("tables")).expect("wrote the tables");
    for table in tables {
        let table = table.expect("reads the folder");
        let bytes = |path: PathBuf| std::fs::read(&path).expect("reads a table");
        let ours = library.join("tables").join(table.file_name());
        assert!(
            bytes(table.path()) == bytes(ours),
            "{} is stale: run gen_quick.py, gen_kernels.py and gen_powers.py",
            table.path().display()
        );
    }
}

/// The checked-in tables are what the generator writes: a few of them,
/// regenerated. Skipped without Python.
#[test]
fn tables_match_their_generator() {
    let names = ["cbrt", "ln_1p", "sin"];
    let tools = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/math-reference");
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("math-reference");
    let mut generate = Command::new("python");
    generate
        .arg(tools.join("gen_tests.py"))
        .arg(format!("--out={}", out.display()))
        .args(names);
    let output = match generate.output() {
        Ok(output) => output,
        Err(error) => {
            eprintln!("skipping: no Python ({error})");
            return;
        }
    };
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let read = |path: &Path| {
        std::fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
            .replace("\r\n", "\n")
    };
    for name in names {
        for width in [16, 32, 64] {
            let file = format!("{name}.{width}.txt");
            assert_eq!(
                read(&out.join(&file)),
                read(&tools.join("data").join(&file)),
                "{file} is stale: run gen_tests.py {name}"
            );
        }
    }
}
