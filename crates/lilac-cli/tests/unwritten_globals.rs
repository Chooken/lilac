//! A global that nothing alive writes is its first value (`lilac-ir`'s
//! `unwritten.rs`): what a test of it rules out is not in the program. What
//! may be written, or may be somewhere else, stays. What is left of a function
//! still runs as it did: `tests/language`'s `unwritten_globals`.

use std::path::Path;
use std::process::Command;

/// The functions of `program`'s IR, after everything unused is gone.
fn functions(name: &str, program: &str) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("lilac-unwritten-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    std::fs::write(dir.join("program.lilac"), program).expect("writes the program");
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["emit-ir", "--target=x86_64-unknown-linux-gnu"])
        .arg(format!("--lib=Standard={}", standard.display()))
        .arg("program.lilac")
        .current_dir(&dir)
        .output()
        .expect("runs lilac");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .expect("the IR is text")
        .lines()
        .filter_map(|line| line.strip_prefix("function @"))
        .map(str::to_owned)
        .collect()
}

/// Whether `main` still reaches `seen`, which it calls behind a test of a global.
fn is_kept(name: &str, declarations: &str, main: &str) -> bool {
    let program = format!(
        "using Standard\n\
         total: Int = 0\n\
         seen: function () nothing {{\n    total += 1\n}}\n\
         {declarations}\n\
         main: function () nothing {{\n{main}\n}}\n"
    );
    functions(name, &program)
        .iter()
        .any(|function| function == ".root.seen")
}

const FLAG: &str = "flag: @bit32 = 0x0";
const TEST: &str = "if @atomic_load_relaxed_32(ref flag) != 0x0 { seen() }";

#[test]
fn what_only_runs_behind_an_unwritten_global_goes() {
    assert!(!is_kept("never", FLAG, TEST));
    // Whoever writes it has to be alive.
    let writer = format!("{FLAG}\nset: function () nothing {{ flag = 0x1 }}");
    assert!(!is_kept("unused-writer", &writer, TEST));
    // The writer of the second one goes with the first.
    let two = format!(
        "{FLAG}\nother: @bit32 = 0x0\n\
         start: function () nothing {{ @atomic_store_release_32(ref other, 0x1) }}"
    );
    let main = "if @atomic_load_acquire_32(ref flag) != 0x0 { start() }\n\
                if @atomic_load_acquire_32(ref other) != 0x0 { seen() }";
    assert!(!is_kept("chain", &two, main));
    let wide = "flag: @bit64 = 0x0";
    let test = "if @atomic_load_relaxed_64(ref flag) == 0x5 { seen() }";
    assert!(!is_kept("wide", wide, test));
}

#[test]
fn its_first_value_decides() {
    let one = "flag: @bit32 = 0x12345678";
    assert!(is_kept("other-value", one, TEST));
    let equal = "if @atomic_load_relaxed_32(ref flag) == 0x12345678 { seen() }";
    assert!(is_kept("same-value", one, equal));
    let unequal = "if @atomic_load_relaxed_32(ref flag) != 0x12345678 { seen() }";
    assert!(!is_kept("not-unequal", one, unequal));
    let other_side = "if @atomic_load_relaxed_32(ref flag) == 0x0 { } else { seen() }";
    assert!(!is_kept("else", FLAG, other_side));
    assert!(is_kept("else-runs", one, other_side));
}

#[test]
fn what_may_be_written_stays() {
    let store = format!("@atomic_store_release_32(ref flag, 0x1)\n{TEST}");
    assert!(is_kept("store", FLAG, &store));
    assert!(is_kept("assign", FLAG, &format!("flag = 0x1\n{TEST}")));
    let swap = format!("@atomic_swap_acq_rel_32(ref flag, 0x1)\n{TEST}");
    assert!(is_kept("swap", FLAG, &swap));
    // Its address goes somewhere.
    let through = format!("{FLAG}\nset: function (cell: ref @bit32) nothing {{ cell = 0x1 }}");
    assert!(is_kept(
        "argument",
        &through,
        &format!("set(ref flag)\n{TEST}")
    ));
    let cast =
        format!("cell: ref @bit32 = ref flag as ref unknown as ref @bit32\ncell = 0x1\n{TEST}");
    assert!(is_kept("cast", FLAG, &cast));
    let loops = format!(
        "cell: ref @bit32 = ref flag\n\
         loop if total < 2 {{\n    {TEST}\n    cell = 0x1\n    total += 1\n}}"
    );
    assert!(is_kept("held", FLAG, &loops));
    // Another global leads to it.
    let table = format!("{FLAG}\nplace: ref unknown = ref flag as ref unknown");
    let main = format!("cell: ref @bit32 = place as ref @bit32\ncell = 0x1\n{TEST}");
    assert!(is_kept("table", &table, &main));
    // Each thread has its own.
    let own = "flag: thread_local @bit32 = 0x0";
    assert!(is_kept("thread-local", own, TEST));
}
