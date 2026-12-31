//! `--check-unused=off` (`build.check-unused`): the build leaves out what a library
//! declares and nothing uses, and makes the same program as one that
//! checks everything.

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

/// A library with a mistake in a function, a hook, a constant and a generic.
const LIBRARY: &str = "TABLE_SIZE: @bit_native => SMALL
SMALL: @bit_native => 0x3
BROKEN_CONSTANT: @bit32 => missing_constant

double: function (value: @bit32) result: @bit32 {
    result = @i_add_32(value, value)
}

broken: function () nothing {
    missing_function()
}

broken_generic[T]: function (value: T) nothing {
    missing_in_generic()
}

Point: structure {
    x: @bit32
}

@add: function (left: Point, right: Point) sum: Point {
    missing_in_hook()
}
";

const PROGRAM: &str = "using Parts

main: function () nothing {
    size: @bit_native = TABLE_SIZE
    value: @bit32 = double(0x4)
}
";

fn scratch(case: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("check-unused")
        .join(case);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Parts")).expect("creates the scratch folder");
    dir
}

fn standard() -> String {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    format!("--lib=Standard={}", folder.display())
}

/// Whether `lilac` with `args` worked in `dir`, and what it said.
fn lilac(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("runs lilac");
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    (out.status.success(), said)
}

/// Writes [`LIBRARY`] and `program`, with `settings` under `[build]`.
fn project(case: &str, program: &str, settings: &str) -> PathBuf {
    let dir = scratch(case);
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let manifest = format!(
        "[project]\nroot = \"src\"\n\n[build]\nemit = \"object\"\n{settings}\n\n[libraries]\nParts = \"Parts\"\nStandard = '{}'\n",
        standard.display()
    );
    std::fs::create_dir_all(dir.join("src")).expect("creates the project's folder");
    std::fs::write(dir.join("lilac.toml"), manifest).expect("writes the manifest");
    std::fs::write(dir.join("Parts/parts.lilac"), LIBRARY).expect("writes the library");
    std::fs::write(dir.join("src/main.lilac"), program).expect("writes the program");
    dir
}

#[test]
fn a_librarys_unused_mistakes_wait() {
    let dir = project("mistakes", PROGRAM, "check-unused = false");
    let mistakes = [
        "missing_constant",
        "missing_function",
        "missing_in_generic",
        "missing_in_hook",
    ];

    let (built, said) = lilac(&dir, &["build", "-q"]);
    assert!(built, "{said}");

    // The flag is over the setting, and `check` and `test` never leave any out.
    for args in [
        ["build", "--check-unused=on"].as_slice(),
        &["check"],
        &["check", "--check-unused=off"],
        &["test"],
    ] {
        let (worked, said) = lilac(&dir, args);
        assert!(!worked, "{args:?}");
        for mistake in mistakes {
            assert!(said.contains(mistake), "{args:?} {mistake}: {said}");
        }
    }
}

/// Nothing but what the function it is given to says names the type of a closure's
/// parameter, which nobody has asked for yet.
#[test]
fn a_closure_is_the_first_to_use_a_type() {
    let program = "using Parts

main: function () nothing {
    total: @bit32 = 0x0
    visit((place) {
        total = @i_add_32(total, place.x)
    })
}
";
    let dir = project("closure", program, "check-unused = false");
    let library = format!(
        "{LIBRARY}
Place: structure {{
    x: @bit32
}}

visit: function (work: scoped function (Place) nothing) nothing {{
    work(Place {{ x = 0x1 }})
}}
"
    );
    std::fs::write(dir.join("Parts/parts.lilac"), library).expect("writes");
    let (built, said) = lilac(&dir, &["build", "-q"]);
    assert!(built, "{said}");
}

#[test]
fn a_used_mistake_is_found() {
    for (case, used, mistake) in [
        ("function", "broken()", "missing_function"),
        (
            "generic",
            "broken_generic(0x1 as @bit32)",
            "missing_in_generic",
        ),
        (
            "hook",
            "sum: Point = Point { x = 0x1 } + Point { x = 0x2 }",
            "missing_in_hook",
        ),
        (
            "constant",
            "value: @bit32 = BROKEN_CONSTANT",
            "missing_constant",
        ),
    ] {
        let program = format!("using Parts\n\nmain: function () nothing {{\n    {used}\n}}\n");
        let dir = project(case, &program, "check-unused = false");
        let (built, said) = lilac(&dir, &["build", "-q"]);
        assert!(!built && said.contains(mistake), "{case}: {said}");
    }
}

#[test]
fn the_projects_own_unused_mistakes_are_found() {
    let program = format!("{PROGRAM}\nunused: function () nothing {{\n    missing_of_mine()\n}}\n");
    let dir = project("own", &program, "check-unused = false");
    let (built, said) = lilac(&dir, &["build", "-q"]);
    assert!(!built && said.contains("missing_of_mine"), "{said}");
}

/// A cycle among a library's constants is found from the one that is used.
#[test]
fn a_used_constant_cycle_is_found() {
    let dir = project(
        "cycle",
        "using Parts\n\nmain: function () nothing {\n    value: @bit32 = FIRST\n}\n",
        "check-unused = false",
    );
    let cycle = "FIRST: @bit32 => SECOND\nSECOND: @bit32 => FIRST\n";
    std::fs::write(dir.join("Parts/parts.lilac"), cycle).expect("writes the library");
    let (built, said) = lilac(&dir, &["build", "-q"]);
    assert!(!built, "{said}");
    assert_eq!(said.matches("error[E022]").count(), 1, "{said}");
}

/// The program in the dump `path`, piece by piece: the functions, globals,
/// constants and layouts, sorted. Constants are numbered in the order they are met,
/// so their numbers are left out.
fn pieces(path: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(path).expect("reads the dump");
    let mut pieces: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut line = line.to_owned();
        for name in ["!c", "!fmt", "!.lilac.table.", "!.lilac.site."] {
            let mut parts = line.split(name);
            let mut kept = parts.next().unwrap_or_default().to_owned();
            for part in parts {
                kept.push_str(name);
                kept.push_str(part.trim_start_matches(|digit: char| digit.is_ascii_digit()));
            }
            line = kept;
        }

        match pieces.last_mut() {
            Some(piece) if line.starts_with([' ', '}']) => {
                piece.push('\n');
                piece.push_str(&line);
            }
            _ => pieces.push(line),
        }
    }
    pieces.sort();
    pieces
}

#[test]
fn the_program_is_the_same() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let programs = [
        "tests/run/stdlib",
        "tests/run/exit_hooks_before_panic.lilac",
        "examples/terminal/canvas",
        "examples/assets",
        "examples/bare",
        "examples/options",
    ];
    support::parallel(&programs, |program| {
        let name = program.replace(['/', '.'], "-");
        let dir = scratch(&name);
        let path = root.join(program);
        let source = path.to_string_lossy();
        // A folder with a manifest mounts what it uses.
        let has_manifest = path.join("lilac.toml").exists();
        let mounts = if has_manifest {
            Vec::new()
        } else {
            vec![standard()]
        };

        let dumped = ["on", "off"].map(|setting| {
            let folder = dir.join(setting);
            let unused = format!("--check-unused={setting}");
            let dump = format!("--dump-lir={}", folder.display());
            let output = format!("--build-dir={}", dir.join("build").display());
            let mut args = vec![
                "build",
                &source,
                "-q",
                "--emit=object",
                &unused,
                &dump,
                &output,
            ];
            args.extend(mounts.iter().map(String::as_str));
            let (built, said) = lilac(&dir, &args);
            assert!(built, "{program} {setting}: {said}");

            let files = std::fs::read_dir(&folder).expect("reads the dumps");
            let mut paths = files.map(|file| file.expect("reads an entry").path());
            let last = paths.find(|path| path.to_string_lossy().ends_with(".final.lir"));
            pieces(&last.expect("a dump of the program"))
        });

        let [all, used] = dumped;
        assert!(all.len() > 20, "{program}: {} pieces", all.len());
        for (whole, left) in all.iter().zip(&used) {
            assert_eq!(whole, left, "{program}");
        }
        assert_eq!(all.len(), used.len(), "{program}");
    });
}
