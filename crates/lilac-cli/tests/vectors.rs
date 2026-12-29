//! Every operation of a vector's lanes gives what the scalar operation gives
//! on each, bit for bit, whatever the processor: a generated program runs both
//! on random and awkward numbers, in Debug, in Release and for this machine's
//! own processor. Add new operations to the lists here.

mod support;

#[path = "support/interpret.rs"]
mod interpret;

use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

/// What a lane is: its container, its suffix, and the integer of its bits.
struct Lane {
    ty: &'static str,
    width: u32,
    is_float: bool,
}

const LANES: [Lane; 6] = [
    Lane::int("@bit8", 8),
    Lane::int("@bit16", 16),
    Lane::int("@bit32", 32),
    Lane::int("@bit64", 64),
    Lane::float("@fbit32", 32),
    Lane::float("@fbit64", 64),
];

impl Lane {
    const fn int(ty: &'static str, width: u32) -> Self {
        Self {
            ty,
            width,
            is_float: false,
        }
    }

    const fn float(ty: &'static str, width: u32) -> Self {
        Self {
            ty,
            width,
            is_float: true,
        }
    }

    fn bits(&self) -> String {
        format!("@bit{}", self.width)
    }

    /// The lane whose bits are `bits`.
    fn value_of(&self, bits: &str) -> String {
        if self.is_float {
            format!("@bits_to_fbit_{}({bits})", self.width)
        } else {
            bits.to_owned()
        }
    }

    fn to_bits(&self, value: &str) -> String {
        if self.is_float {
            format!("@fbit_to_bits_{}({value})", self.width)
        } else {
            value.to_owned()
        }
    }
}

const INT_PAIRS: [&str; 9] = [
    "add",
    "sub",
    "mul",
    "add_saturating",
    "add_saturating_u",
    "sub_saturating",
    "sub_saturating_u",
    "multiply_high",
    "multiply_high_u",
];
const BIT_PAIRS: [&str; 8] = [
    "and",
    "or",
    "xor",
    "shift_left",
    "shift_right",
    "shift_right_u",
    "rotate_left",
    "rotate_right",
];
const BIT_ONES: [&str; 6] = [
    "not",
    "count_ones",
    "leading_zeros",
    "trailing_zeros",
    "swap_bytes",
    "reverse",
];
const FLOAT_PAIRS: [&str; 7] = ["add", "sub", "mul", "div", "min", "max", "copy_sign"];
const FLOAT_ONES: [&str; 8] = [
    "negate",
    "sqrt",
    "abs",
    "floor",
    "ceil",
    "trunc",
    "round",
    "round_even",
];
const COMPARISONS: [&str; 4] = [
    "less_than",
    "greater_than",
    "less_than_or_equal",
    "greater_than_or_equal",
];

/// One operation: its name with no suffix, how many operands it takes, and
/// what it should give in a lane, from `a0`, `b0` and `c0`.
struct Case {
    name: String,
    operands: usize,
    want: String,
    is_comparison: bool,
}

fn cases(lane: &Lane) -> Vec<Case> {
    let width = lane.width;
    let mut cases = Vec::new();
    let mut add = |family: &str, op: &str, operands: usize| {
        let args = ["a0", "b0", "c0"][..operands].join(", ");
        cases.push(Case {
            name: format!("@{family}_{op}"),
            operands,
            want: format!("@{family}_{op}_{width}({args})"),
            is_comparison: false,
        });
    };
    if lane.is_float {
        for op in FLOAT_PAIRS {
            add("f", op, 2);
        }
        for op in FLOAT_ONES {
            add("f", op, 1);
        }
        add("f", "multiply_add", 3);
    } else {
        for op in INT_PAIRS {
            add("i", op, 2);
        }
        for op in BIT_PAIRS {
            add("bit", op, 2);
        }
        let ones = BIT_ONES
            .iter()
            .filter(|op| width > 8 || **op != "swap_bytes");
        ones.for_each(|op| add("bit", op, 1));
        add("i", "negate", 1);
    }

    let family = if lane.is_float { "f" } else { "i" };
    let signs: &[&str] = if lane.is_float { &[""] } else { &["", "_u"] };
    for sign in signs {
        for op in COMPARISONS {
            cases.push(Case {
                name: format!("@{family}_{op}{sign}"),
                operands: 2,
                want: format!("@{family}_{op}{sign}_{width}(a0, b0)"),
                is_comparison: true,
            });
        }
        if !lane.is_float {
            for (op, less) in [("min", "a0, b0"), ("max", "b0, a0")] {
                cases.push(Case {
                    name: format!("@i_{op}{sign}"),
                    operands: 2,
                    want: format!("if @i_less_than{sign}_{width}({less}) then a0 else b0"),
                    is_comparison: false,
                });
            }
        }
    }
    let equal = if lane.is_float {
        format!("@f_less_than_or_equal_{width}(a0, b0) and @f_less_than_or_equal_{width}(b0, a0)")
    } else {
        "a0 == b0".to_owned()
    };
    cases.push(Case {
        name: format!("@{family}_equal"),
        operands: 2,
        want: equal,
        is_comparison: true,
    });
    cases
}

/// Conversions of a lane, with what the lanes before and after are.
fn conversions() -> Vec<(&'static str, &'static Lane, &'static Lane)> {
    let mut all = Vec::new();
    for from in &LANES {
        for to in &LANES {
            let names: &[&str] = match (from.is_float, to.is_float) {
                (false, false) if to.width < from.width => &["@truncate"],
                (false, false) if to.width > from.width => &["@extend_zero", "@extend_sign"],
                (false, true) => &["@int_to_float", "@uint_to_float"],
                (true, false) => &["@float_to_int", "@float_to_uint"],
                (true, true) if to.width != from.width => &["@float_convert"],
                _ => &[],
            };
            all.extend(names.iter().map(|name| (*name, from, to)));
        }
    }
    all
}

/// The function `check_<index>`, which converts `count` lanes by `name`.
fn check_conversion(index: usize, name: &str, from: &Lane, to: &Lane, count: u32) -> String {
    let (from_bits, to_bits) = (from.bits(), to.bits());
    let next = if from.is_float { "next_f" } else { "next_i" };
    let want = to.to_bits("want");
    let same = if to.is_float {
        let width = to.width;
        format!("got == {want} or (is_nan_{width}(got) and is_nan_{width}({want}))")
    } else {
        format!("got == {want}")
    };
    let value = from.value_of("@array_at(ref a_bits, i)");
    format!(
        "check_{index}: function () nothing {{
    round: @bit32 = 0x0
    loop if @i_less_than_32(round, 0x28) {{
        i: @bit_native = 0x0
        a_bits: @array({from_bits}, {count}) = @array({from_bits}, {count}) {{}}
        got_bits: @array({to_bits}, {count}) = @array({to_bits}, {count}) {{}}
        loop if @i_less_than_native(i, {count}) {{
            @array_at(ref a_bits, i) = {next}{}()
            i = @i_add_native(i, 0x1)
        }}
        a: @vector({}, {count}) = @vector_load(ref a_bits as ref unknown)
        converted: @vector({}, {count}) = {name}(a)
        @vector_store(ref got_bits as ref unknown, converted)
        i = 0x0
        loop if @i_less_than_native(i, {count}) {{
            got: {to_bits} = @array_at(ref got_bits, i)
            want: {} = {name}({value})
            expect_same({same}, \"{name} {} to {}\")
            i = @i_add_native(i, 0x1)
        }}
        round = @i_add_32(round, 0x1)
    }}
}}

",
        from.width, from.ty, to.ty, to.ty, from.ty, to.ty
    )
}

/// The function `check_<index>`, which runs `case` on `count` lanes.
fn check(index: usize, lane: &Lane, count: u32, case: &Case) -> String {
    let (ty, width, bits) = (lane.ty, lane.width, lane.bits());
    let (vector, array) = (
        format!("@vector({ty}, {count})"),
        format!("@array({bits}, {count})"),
    );
    let suffix = format!("{width}x{count}");
    let names = &["a", "b", "c"][..case.operands];
    let next = if lane.is_float { "next_f" } else { "next_i" };
    let mut text = format!("check_{index}: function () nothing {{\n    round: @bit32 = 0x0\n");
    text.push_str("    loop if @i_less_than_32(round, 0x28) {\n");
    text.push_str("        i: @bit_native = 0x0\n");
    for name in names.iter().chain(&["got"]) {
        let _ = writeln!(text, "        {name}_bits: {array} = {array} {{}}");
    }

    let _ = writeln!(text, "        loop if @i_less_than_native(i, {count}) {{");
    for name in names {
        let _ = writeln!(
            text,
            "            @array_at(ref {name}_bits, i) = {next}{width}()"
        );
    }
    text.push_str("            i = @i_add_native(i, 0x1)\n        }\n");

    for name in names {
        let _ = writeln!(
            text,
            "        {name}: {vector} = @vector_load(ref {name}_bits as ref unknown)"
        );
    }
    let call = format!("{}_{suffix}({})", case.name, names.join(", "));
    let _ = writeln!(
        text,
        "        @vector_store(ref got_bits as ref unknown, {call})\n        i = 0x0"
    );

    let _ = writeln!(text, "        loop if @i_less_than_native(i, {count}) {{");
    for name in names {
        let value = lane.value_of(&format!("@array_at(ref {name}_bits, i)"));
        let _ = writeln!(text, "            {name}0: {ty} = {value}");
    }
    text.push_str("            got: ");
    let _ = writeln!(text, "{bits} = @array_at(ref got_bits, i)");
    let ones = u64::MAX >> (64 - width);
    let want = if case.is_comparison {
        format!("if {} then 0x{ones:x} else 0x0", case.want)
    } else {
        lane.to_bits(&format!("({})", case.want))
    };
    let _ = writeln!(text, "            want: {bits} = {want}");
    // Which NaN an operation gives is the processor's to say.
    let same = if lane.is_float && !case.is_comparison {
        format!("got == want or (is_nan_{width}(got) and is_nan_{width}(want))")
    } else {
        "got == want".to_owned()
    };
    let _ = writeln!(
        text,
        "            expect_same({same}, \"{}_{suffix}\")",
        case.name
    );
    text.push_str("            i = @i_add_native(i, 0x1)\n        }\n");
    text.push_str("        round = @i_add_32(round, 0x1)\n    }\n}\n\n");
    text
}

const SUPPORT: &str = r#"using Standard
using Standard.Io

state: @bit64 = 0x9e3779b97f4a7c15
failures: Int = 0
checks: Int = 0

next_i64: function () value: @bit64 {
    state = @bit_xor_64(state, @bit_shift_left_64(state, 0xd))
    state = @bit_xor_64(state, @bit_shift_right_u_64(state, 0x7))
    state = @bit_xor_64(state, @bit_shift_left_64(state, 0x11))
    // One in four is near an end of the range.
    kind: @bit64 = @bit_and_64(state, 0xf)
    value = match kind {
        0x0 => 0x0
        0x1 => 0xffffffffffffffff
        0x2 => 0x7f7f7f7f7f7f7f7f
        0x3 => 0x8080808080808080
    } else @bit_reverse_64(state)
}

next_i32: function () value: @bit32 {
    value = @truncate(next_i64())
}

next_i16: function () value: @bit16 {
    value = @truncate(next_i64())
}

next_i8: function () value: @bit8 {
    value = @truncate(next_i64())
}

next_f32: function () value: @bit32 {
    raw: @bit32 = next_i32()
    kind: @bit32 = @bit_and_32(raw, 0xf)
    value = match kind {
        0x0 => 0x7fc00000
        0x1 => 0x80000000
        0x2 => 0xff800000
        0x3 => 0x3f000000
        0x4 => 0xc0200000
        0x5 => 0x4b000001
        0x6 => 0x1
        // Near 1, so rounding and fused products have work to do.
        0x7 => @bit_or_32(0x3f000000, @bit_and_32(raw, 0x80ffffff))
    } else raw
}

next_f64: function () value: @bit64 {
    raw: @bit64 = next_i64()
    kind: @bit64 = @bit_and_64(raw, 0xf)
    value = match kind {
        0x0 => 0x7ff8000000000000
        0x1 => 0x8000000000000000
        0x2 => 0xfff0000000000000
        0x3 => 0x3fe0000000000000
        0x4 => 0xc004000000000000
        0x5 => 0x4330000000000001
        0x6 => 0x1
        0x7 => @bit_or_64(0x3fe0000000000000, @bit_and_64(raw, 0x801fffffffffffff))
    } else raw
}

is_nan_32: function (value: @bit32) yes: @bit8 {
    yes = @i_greater_than_u_32(@bit_and_32(value, 0x7fffffff), 0x7f800000)
}

is_nan_64: function (value: @bit64) yes: @bit8 {
    yes = @i_greater_than_u_64(@bit_and_64(value, 0x7fffffffffffffff), 0x7ff0000000000000)
}

expect_same: function (is_same: @bit8, name: @byte_buffer) nothing {
    checks += 1
    if is_same == 0x0 {
        failures += 1
        print_line($"FAIL {name}")
    }
}

"#;

/// The program, and how many functions it runs.
fn program() -> String {
    let mut text = SUPPORT.to_owned();
    let mut count = 0;
    for lane in &LANES {
        // A half register, a whole one, and more than most processors have.
        for bytes in [8, 16, 64] {
            let lanes = bytes * 8 / lane.width;
            if lanes < 2 {
                continue;
            }
            for case in cases(lane) {
                text.push_str(&check(count, lane, lanes, &case));
                count += 1;
            }
        }
    }
    for (name, from, to) in conversions() {
        let wide = from.width.max(to.width);
        for lanes in [2, 128 / wide, 512 / wide] {
            text.push_str(&check_conversion(count, name, from, to, lanes));
            count += 1;
        }
    }
    text.push_str("main: function () nothing {\n");
    for index in 0..count {
        let _ = writeln!(text, "    check_{index}()");
    }
    text.push_str("    print_line($\"checked {checks} with {failures} wrong\")\n}\n");
    text
}

/// Builds `program` with `flags`, then does `then` with the executable; `None`
/// with no linker.
fn build<T>(name: &str, program: &str, flags: &[String], then: impl Fn(&Path) -> T) -> Option<T> {
    let sysroot = support::sysroot()?;
    let dir = std::env::temp_dir().join(format!("lilac-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    std::fs::write(dir.join("vectors.lilac"), program).expect("writes the program");
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let exe = dir.join(format!("vectors{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["build", "-q"])
        .args(flags)
        .arg(format!("--lib=Standard={}", standard.display()))
        .arg("-o")
        .arg(&exe)
        .arg("vectors.lilac")
        .current_dir(&dir)
        .env("LILAC_SYSROOT", &sysroot)
        .env("NO_COLOR", "1")
        .output()
        .expect("runs lilac");
    assert!(
        build.status.success(),
        "{name} build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let result = then(&exe);
    let _ = std::fs::remove_dir_all(&dir);
    Some(result)
}

/// What `program` built in `mode` prints.
fn run(name: &str, program: &str, mode: &str) -> Option<String> {
    let name = format!("{name}-{mode}");
    build(&name, program, &support::mode_flags(mode), |exe| {
        let run = Command::new(exe).output().expect("runs the program");
        let output = String::from_utf8_lossy(&run.stdout).into_owned();
        assert!(run.status.success(), "{name}: {:?}\n{output}", run.status);
        output
    })
}

/// No operation becomes a call to a C library, which nothing links.
#[test]
fn every_operation_links_on_every_target() {
    let program = program();
    let mut builds = Vec::new();
    for target in [
        "x86_64-pc-windows-msvc",
        "aarch64-pc-windows-msvc",
        "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu",
        "x86_64-apple-darwin",
        "aarch64-apple-darwin",
    ] {
        builds.extend(["debug", "release"].map(|mode| (target, mode)));
    }
    support::parallel(&builds, |(target, mode)| {
        let flags = [format!("--target={target}"), format!("--mode={mode}")];
        let name = format!("vectors-{target}-{mode}");
        if build(&name, &program, &flags, |_| ()).is_none() {
            eprintln!("skipping: no lld");
        }
    });
}

#[test]
fn lanes_agree_with_scalars() {
    let program = program();
    support::parallel(&["debug", "release", "native"], |mode| {
        let Some(output) = run("vectors", &program, mode) else {
            eprintln!("skipping: no lld");
            return;
        };
        expect_all_right(mode, &output);
    });
}

fn expect_all_right(mode: &str, output: &str) {
    let last = output.lines().last().unwrap_or_default();
    assert!(last.ends_with(" with 0 wrong"), "{mode}:\n{output}");
    let checks = last.split(' ').nth(1).and_then(|n| n.parse::<u64>().ok());
    assert!(
        checks.is_some_and(|checks| checks > 200_000),
        "{mode}: {last}"
    );
}

/// The interpreter gives what the processor does.
#[test]
fn lanes_agree_without_a_build() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("vectors-interpreted");
    std::fs::create_dir_all(&dir).expect("creates");
    std::fs::write(dir.join("vectors.lilac"), program()).expect("writes the program");
    expect_all_right("interpreted", &interpret::output(&dir));
}

#[test]
fn the_check_catches_a_wrong_lane() {
    let broken = program().replace(
        "want: @bit32 = (@i_sub_32(a0",
        "want: @bit32 = (@i_add_32(a0",
    );
    let Some(output) = run("vectors-broken", &broken, "debug") else {
        eprintln!("skipping: no lld");
        return;
    };
    assert!(output.contains("FAIL @i_sub_32x4"), "{output}");
}

/// `Standard.Simd` is what its generator writes. Skipped without Python.
#[test]
fn the_library_matches_its_generator() {
    matches_generator("simd_types", "Simd");
}

/// So are the vectors of `Standard.Math`.
#[test]
fn the_math_types_match_their_generator() {
    matches_generator("math_types", "Math");
}

fn matches_generator(script: &str, folder: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = std::env::temp_dir().join(format!("lilac-simd-{folder}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let output = Command::new("python")
        .arg(root.join(format!("scripts/{script}.py")))
        .arg(&out)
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

    let read = |path: &Path| {
        let text = std::fs::read_to_string(path).expect("reads a file");
        text.replace("\r\n", "\n")
    };
    for file in std::fs::read_dir(&out).expect("wrote the files") {
        let file = file.expect("reads the folder").path();
        let name = file.file_name().expect("a file");
        let ours = root.join("lib/Standard").join(folder).join(name);
        assert!(
            read(&file) == read(&ours),
            "{} is stale: run scripts/{script}.py lib/Standard/{folder}",
            ours.display()
        );
    }
    let _ = std::fs::remove_dir_all(&out);
}
