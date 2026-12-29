//! The library through its header, from a C program (`program.c`), and what it is made of.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The library as cargo built it for this test: beside it.
fn library() -> PathBuf {
    let own = std::env::current_exe().expect("a path");
    let name = format!(
        "{}lilac_compiler{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    own.with_file_name(name)
}

/// The tools of the LLVM tree, else those on `PATH`.
fn tool(name: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::var_os("LLVM_SYS_181_PREFIX")
        .map(|tree| Path::new(&tree).join("bin").join(file))
        .filter(|path| path.is_file())
        .or_else(|| {
            let runs = Command::new(name).arg("--version").output().is_ok();
            runs.then(|| name.into())
        })
}

#[test]
fn a_c_program_uses_every_function() {
    let Some(clang) = tool("clang") else {
        println!("skipping: no clang");
        return;
    };
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("c-api");
    let project = scratch.join("project");
    std::fs::create_dir_all(&project).expect("creates the project");
    let manifest = "[libraries]\nStandard = { bundled = true }\n";
    std::fs::write(project.join("lilac.toml"), manifest).expect("writes");
    let code = "main: function () nothing {\n    no_such_name()\n}\n";
    std::fs::write(project.join("main.lilac"), code).expect("writes");

    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let program = scratch.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let mut compile = Command::new(clang);
    compile
        .args(["-Wall", "-Wextra", "-Werror", "-Wno-unused-parameter"])
        .args(["-Wno-deprecated-declarations", "-o"])
        .arg(&program)
        .arg(here.join("tests/program.c"));
    if !cfg!(windows) {
        compile.args(["-pthread", "-ldl"]);
    }
    let compiled = compile.output().expect("runs clang");
    let said = String::from_utf8_lossy(&compiled.stderr);
    assert!(compiled.status.success(), "{said}");

    let folder = file_uri(&project);
    let libraries = here.join("../../lib").display().to_string();
    let ran = Command::new(program)
        .arg(library())
        .arg(folder)
        .arg(libraries.replace('\\', "/"))
        .output()
        .expect("runs the program");
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{}\n{said}", ran.status);
    assert_eq!(String::from_utf8_lossy(&ran.stdout).trim(), "well");
}

/// `path` as a `file:` URI. Test folders have no letters that need more.
fn file_uri(path: &Path) -> String {
    let path = path.display().to_string().replace('\\', "/");
    format!("file:///{}", path.trim_start_matches('/'))
}

/// It shows its own functions and none of what it is made of, such as an allocator.
#[test]
fn it_shows_nothing_but_the_header() {
    // A DLL has a list of them, and the others symbols.
    let (name, asked): (_, &[&str]) = if cfg!(windows) {
        ("llvm-readobj", &["--coff-exports"])
    } else if cfg!(target_os = "macos") {
        (
            "llvm-nm",
            &["--format=just-symbols", "--extern-only", "--defined-only"],
        )
    } else {
        (
            "llvm-nm",
            &["--format=just-symbols", "--dynamic", "--defined-only"],
        )
    };
    let Some(tool) = tool(name) else {
        println!("skipping: no {name}");
        return;
    };
    let read = Command::new(tool)
        .args(asked)
        .arg(library())
        .output()
        .expect("runs it");
    let text = String::from_utf8_lossy(&read.stdout);
    let header = include_str!("../include/lilac_compiler.h");
    let shown: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter_map(|line| {
            if cfg!(windows) {
                line.strip_prefix("Name: ")
            } else {
                Some(line)
            }
        })
        .collect();
    assert_eq!(shown.len(), 8, "{shown:?}");
    for name in shown {
        let name = name.trim_start_matches('_');
        assert!(header.contains(&format!("{name}(")), "{name}");
    }
}

/// It reads and checks. What builds is a program beside it.
#[test]
fn it_has_no_llvm_in_it() {
    let listed = Command::new(env!("CARGO"))
        .args(["tree", "--offline", "-e", "normal", "-p", "lilac-c-api"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("runs cargo tree");
    let tree = String::from_utf8_lossy(&listed.stdout);
    assert!(tree.contains("lilac-typeck"), "{tree}");
    assert!(
        !tree.contains("llvm") && !tree.contains("inkwell"),
        "{tree}"
    );
}
