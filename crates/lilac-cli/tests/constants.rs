//! One evaluator, one answer: the same expressions as a global's
//! initializer, as a constant condition, as an array's length and at run
//! time have the same values, and the same errors.
//!
//! Each case is written over operands. At run time they are globals, whose
//! values nothing folds; everywhere else they are constants. The first
//! build prints the run-time value and the global's. The second states the
//! run-time value in an `if` whose other arm is a `@compile_error`, so it
//! compiles only when the condition is constant and agrees.

mod support;

use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

/// An expression over the operands `A` and `B`: their type and values, and
/// the expression, a `@bit64`.
type Case = (&'static str, &'static str, &'static str, &'static str);

const CASES: &[Case] = &[
    // Wrapping, signs and widths.
    ("@bit8", "0xC8", "0x64", "@extend_zero(@i_add_8(A, B))"),
    ("@bit8", "0x05", "0xFF", "@extend_sign(@i_mul_8(A, B))"),
    ("@bit16", "0x8000", "0x1", "@extend_sign(@i_sub_16(A, B))"),
    (
        "@bit32",
        "0xFFFFFFF9",
        "0x2",
        "@extend_sign(@i_div_32(A, B))",
    ),
    (
        "@bit32",
        "0xFFFFFFF9",
        "0x2",
        "@extend_sign(@i_mod_32(A, B))",
    ),
    (
        "@bit32",
        "0xFFFFFFF9",
        "0x2",
        "@extend_zero(@i_div_u_32(A, B))",
    ),
    ("@bit64", "0xFFFFFFFFFFFFFFFF", "0x3", "@i_mul_64(A, B)"),
    ("@bit64", "0x123456789ABCDEF", "0x1F", "@i_mod_u_64(A, B)"),
    // Bits, with an amount past the width.
    (
        "@bit32",
        "0x80000001",
        "0x1",
        "@extend_zero(@bit_rotate_left_32(A, B))",
    ),
    (
        "@bit8",
        "0x81",
        "0x9",
        "@extend_zero(@bit_rotate_right_8(A, B))",
    ),
    (
        "@bit16",
        "0x0",
        "0x1",
        "@extend_zero(@bit_leading_zeros_16(A))",
    ),
    // Saturation and overflow tests.
    (
        "@bit8",
        "0x64",
        "0x64",
        "@extend_zero(@i_add_saturating_8(A, B))",
    ),
    (
        "@bit8",
        "0x80",
        "0xFF",
        "@extend_zero(@i_add_overflows_8(A, B))",
    ),
    // Comparisons, `not`, and short circuits.
    ("@bit8", "0xFF", "0x0", "@extend_zero(@i_less_than_8(A, B))"),
    (
        "@bit8",
        "0xFF",
        "0x0",
        "@extend_zero(@i_less_than_u_8(A, B))",
    ),
    ("@bit8", "0x2", "0x0", "@extend_zero(not A or B == 0x0)"),
    ("@bit8", "0x0", "0x1", "@extend_zero(A and B == 0x1)"),
    ("@bit8", "0x3", "0x3", "if A != B then 0x7 else 0x9"),
    // Floats round once, at their width.
    (
        "@fbit32",
        "16777216.0",
        "1.0",
        "@extend_zero(@fbit_to_bits_32(@f_add_32(A, B)))",
    ),
    ("@fbit64", "0.1", "0.2", "@fbit_to_bits_64(@f_add_64(A, B))"),
    ("@fbit64", "5.5", "2.0", "@fbit_to_bits_64(@f_mod_64(A, B))"),
    ("@fbit64", "2.0", "0.0", "@fbit_to_bits_64(@f_sqrt_64(A))"),
    // Structures and eithers, built, read and compared.
    ("@bit8", "0x4", "0x9", "pair(A, B).second"),
    (
        "@bit8",
        "0x4",
        "0x9",
        "@extend_zero(pair(A, B) == pair(B, A))",
    ),
    ("@bit8", "0x4", "0x9", "pick(Shape.Square(@extend_zero(A)))"),
    ("@bit8", "0x4", "0x9", "pick(Shape.None)"),
    (
        "@bit8",
        "0x4",
        "0x9",
        "match Shape.Square(@extend_zero(A)) { .Square -> side: @bit64 => side } else 0x3",
    ),
    ("Int", "-7", "2", "match A { 2 => 0x1 -7 => 0x5 } else 0x3"),
    // By the `@eql` of each part.
    (
        "Int64",
        "-7",
        "2",
        "@extend_zero(ends(A, B) == ends(-7, B))",
    ),
    // `Standard`'s operators, through their hooks.
    ("Int64", "-7", "2", "(A / B * 100 + A % B) as @bit64"),
    ("Int8", "100", "27", "(A + B) as Int64 as @bit64"),
];

/// Expressions that panic, with the message.
const PANICS: &[(&str, &str, &str, &str, &str)] = &[
    (
        "@bit32",
        "0x7",
        "0x0",
        "@i_div_u_32(A, B)",
        "division by zero",
    ),
    (
        "@bit32",
        "0x7",
        "0x0",
        "@i_mod_32(A, B)",
        "division by zero",
    ),
    (
        "@bit32",
        "0x80000000",
        "0xFFFFFFFF",
        "@i_div_32(A, B)",
        "division overflow",
    ),
    (
        "@bit32",
        "0x7",
        "0x1",
        "(A as Int32 / (B as Int32 - 1)) as @bit32",
        "division by zero",
    ),
    (
        "@bit32",
        "0x7FFFFFFF",
        "0x1",
        "(A as Int32 + B as Int32) as @bit32",
        "attempt to add with overflow",
    ),
];

const PRELUDE: &str = "using Standard
using Standard.Io

Pair: structure {
    first: @bit64
    second: @bit64
}

Shape: either {
    None
    Square: @bit64
}

Ends: structure {
    from: Int64
    to: Int64
}

ends: function (from: Int64, to: Int64) r: Ends => Ends { from = from, to = to }
pair: function (a: @bit8, b: @bit8) r: Pair => Pair { first = @extend_zero(a), second = @extend_zero(b) }
pick: function (s: Shape) r: @bit64 => match s {
    .Square -> side: @bit64 => @i_mul_64(side, side)
} else 0x11

";

/// `expr` with its operands named `a` and `b`.
fn over(expr: &str, a: &str, b: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    for ch in expr.chars().chain([' ']) {
        if ch.is_alphanumeric() || ch == '_' || ch == '@' {
            word.push(ch);
            continue;
        }
        out.push_str(match word.as_str() {
            "A" => a,
            "B" => b,
            word => word,
        });
        word.clear();
        out.push(ch);
    }
    out
}

fn constant(index: usize, expr: &str) -> String {
    over(expr, &format!("KA{index}"), &format!("KB{index}"))
}

fn runtime(index: usize, expr: &str) -> String {
    over(expr, &format!("ra{index}"), &format!("rb{index}"))
}

/// The operands of case `index` as constants and as globals.
fn operands(index: usize, ty: &str, a: &str, b: &str) -> String {
    format!(
        "KA{index}: {ty} => {a}\nKB{index}: {ty} => {b}\nra{index}: {ty} = {a}\nrb{index}: {ty} = {b}\n"
    )
}

fn lilac(sysroot: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
    command.env("LILAC_SYSROOT", sysroot);
    command
}

/// Builds and runs `source` natively.
fn run(sysroot: &Path, name: &str, source: &str) -> std::process::Output {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("constants");
    std::fs::create_dir_all(&dir).expect("scratch folder");
    let file = dir.join(format!("{name}.lilac"));
    std::fs::write(&file, source).expect("writes the program");
    let exe = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let built = lilac(sysroot)
        .arg("build")
        .arg("-q")
        .arg(standard_flag())
        .arg(format!(
            "--build-dir={}",
            dir.join(format!("{name}.build")).display()
        ))
        .arg(&file)
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("runs lilac");
    assert!(
        built.status.success(),
        "{name}:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    Command::new(&exe).output().expect("runs the program")
}

/// What `lilac check` reports for `source`.
fn check(sysroot: &Path, name: &str, source: &str) -> String {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("constants");
    std::fs::create_dir_all(&dir).expect("scratch folder");
    let file = dir.join(format!("{name}.lilac"));
    std::fs::write(&file, source).expect("writes the program");
    let output = lilac(sysroot)
        .arg("check")
        .arg(standard_flag())
        .arg(&file)
        .output()
        .expect("runs lilac");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn standard_flag() -> String {
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    format!("--lib=Standard={}", standard.display())
}

#[test]
fn every_way_to_evaluate_agrees() {
    let Some(sysroot) = support::sysroot() else {
        println!("skipping: no lld");
        return;
    };
    let mut source = PRELUDE.to_owned();
    let mut body = String::new();
    for (index, (ty, a, b, expr)) in CASES.iter().enumerate() {
        source += &operands(index, ty, a, b);
        let _ = writeln!(source, "g{index}: @bit64 = {}", constant(index, expr));
        let _ = writeln!(body, "    v{index}: @bit64 = {}", runtime(index, expr));
        let _ = writeln!(
            body,
            "    print_line($\"{{v{index} as Uint64}} {{g{index} as Uint64}}\")"
        );
    }
    let program = format!("{source}\nmain: function () nothing {{\n{body}}}\n");
    let output = run(&sysroot, "values", &program);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), CASES.len(), "{output:?}");

    let mut body = String::new();
    for (index, line) in lines.iter().enumerate() {
        let expr = CASES[index].3;
        let (ran, global) = line.split_once(' ').expect("two values");
        assert_eq!(ran, global, "{expr}: at run time, then as a global");
        let _ = writeln!(source, "C{index}: @bit64 => {}", constant(index, expr));
        let _ = writeln!(
            body,
            "    if C{index} == {ran} {{ }} else {{ @compile_error(\"case {index}\") }}"
        );
        let length: u64 = ran.parse().expect("a number");
        if (1..=u64::from(u32::MAX)).contains(&length) {
            let _ = writeln!(source, "L{index}: alias @array(@bit8, C{index})");
            let _ = writeln!(
                body,
                "    if @array_len(L{index}) == {ran} {{ }} else {{ @compile_error(\"length {index}\") }}"
            );
        }
    }
    let program = format!("{source}\nmain: function () nothing {{\n{body}}}\n");
    let errors = check(&sysroot, "conditions", &program);
    assert_eq!(errors, "", "a condition or a length disagrees");
}

#[test]
fn every_way_to_evaluate_panics_alike() {
    let Some(sysroot) = support::sysroot() else {
        println!("skipping: no lld");
        return;
    };
    let cases: Vec<usize> = (0..PANICS.len()).collect();
    support::parallel(&cases, |&index| {
        let (ty, a, b, expr, message) = PANICS[index];
        let source = format!("{PRELUDE}{}", operands(index, ty, a, b));
        let (folded, ran) = (constant(index, expr), runtime(index, expr));

        let main = format!("main: function () nothing {{\n    v: @bit32 = {ran}\n}}\n");
        let output = run(
            &sysroot,
            &format!("panic{index}"),
            &format!("{source}{main}"),
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(101), "{expr}: {stderr}");
        assert!(
            stderr.contains(&format!("panic: {message}")),
            "{expr}: {stderr}"
        );

        let error = format!("error[E085]: {message}");
        for (kind, program) in [
            (
                "global",
                format!("g: @bit32 = {folded}\nmain: function () nothing {{\n}}\n"),
            ),
            (
                "condition",
                format!("main: function () nothing {{\n    if {folded} == 0x1 {{ }}\n}}\n"),
            ),
            (
                "length",
                format!("g: @array(@bit8, {folded})\nmain: function () nothing {{\n}}\n"),
            ),
        ] {
            let name = format!("panic{index}_{kind}");
            let errors = check(&sysroot, &name, &format!("{source}{program}"));
            assert!(errors.contains(&error), "{expr} in a {kind}:\n{errors}");
        }
    });
}
