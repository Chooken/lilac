//! What lldb shows of a program's values, with the file a build writes for it
//! (`obj/lilac_<name>.py`), which loads `Standard`'s (`standard_lldb.py`).
//!
//! It needs an lldb with Python: `LILAC_LLDB`, else `lldb` or `lldb-18` on
//! `PATH`. LLVM's own for Windows comes without the Python it wants, so there the
//! test runs only where `LILAC_LLDB` names one, such as the one that
//! comes with Rider.

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

const PROGRAM: &str = r#"
using Standard
using Standard.Collections
using Standard.Io

Shape: either { Dot, Circle: Float32, Label: String }

Point: structure {
    x: Int
    y: Float64
}

main: function () nothing {
    point: Point = Point { x = -7, y = 2.5 }
    small: Uint8 = 200
    mask: Bits8 = 0b1010
    yes: Bool = true
    letter: Scalar = 'é'
    short: String = "héllo"
    long: String = "a text that is longer than what fits inline"
    dot: Shape = .Dot
    circle: Shape = .Circle(1.5)
    label: Shape = .Label("named")
    some: Optional[Int] = .Some(9)
    none: Optional[Int] = .None

    numbers: List[Int] = List[Int].new()
    numbers.add(3)
    numbers.add(-4)

    ages: Map[String, Int] = Map[String, Int].new()
    ages.add("ada", 36)

    names: Set[String] = Set[String].new()
    names.add("bob")

    things: Pool[Int] = Pool[Int].new()
    first: Handle[Int] = things.add(5)
    boxed: Box[Point] = Box[Point].new(point)
    shared: Shared[Point] = Shared[Point].new(point)

    print_line("here")
    print_line($"{point.x} {small} {mask} {yes} {letter} {short} {long}")
    print_line($"{numbers.get_count()} {ages.get_count()} {names.get_count()} {things.contains(first)}")
    print_line($"{boxed.read().x} {shared.read().x} {some.is_some()} {none.is_some()}")
    use(ref dot)
    use(ref circle)
    use(ref label)
}

use: function (shape: ref Shape) nothing {

    match shape {
        .Dot { print_line("dot") }
        .Circle -> radius: Float32 { print_line($"{radius}") }
        .Label -> text: String { print_line($"{text}") }
    }
}
"#;

/// Each variable as shown, after its type.
const SHOWN: &[&str] = &[
    "point = { x = -7 y = 2.5 }",
    "small = 200",
    "mask = 0b00001010",
    "yes = true",
    "letter = 'é'",
    "short = \"héllo\"",
    "long = \"a text that is longer than what fits inline\"",
    "dot = Dot",
    "circle = Circle(1.5)",
    "label = Label(\"named\")",
    "some = Some(9)",
    "none = None",
    "numbers = count=2 { [0] = 3 [1] = -4 }",
    "ages = count=1 { [\"ada\"] = 36 }",
    "names = count=1 { [0] = \"bob\" }",
    "things = count=1 { [0] = 5 }",
    "first = slot 0, generation ",
    "boxed = {...} { x = -7 y = 2.5 }",
    "shared = {...} (owners: 1) { x = -7 y = 2.5 }",
];

/// An lldb that runs Python.
fn lldb() -> Option<PathBuf> {
    let named = std::env::var_os("LILAC_LLDB").map(PathBuf::from);
    let known = ["lldb", "lldb-18"].map(PathBuf::from);
    named.into_iter().chain(known).find(|path| {
        let out = Command::new(path)
            .args(["--batch", "-o", "script print(6 * 7)"])
            .output();
        out.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains("\n42"))
    })
}

#[test]
fn lldb_shows_values_as_lilac_writes_them() {
    if !cfg!(any(windows, target_os = "linux", target_os = "macos")) {
        return;
    }
    let Some(lldb) = lldb() else {
        if !cfg!(windows) {
            eprintln!("skipping: no lldb with Python");
        }
        return;
    };
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return;
    };

    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("lldb");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates the folder");
    std::fs::write(dir.join("some-values.lilac"), PROGRAM).expect("writes the source");
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let built = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["build", "-q", "some-values.lilac"])
        .arg(format!("--lib=Standard={}", standard.display()))
        .current_dir(&dir)
        .env("LILAC_SYSROOT", sysroot)
        .output()
        .expect("runs lilac");
    let errors = String::from_utf8_lossy(&built.stderr);
    assert!(built.status.success(), "{errors}");

    let stop = PROGRAM.lines().position(|line| line.contains("\"here\""));
    let stop = stop.expect("the line to stop at") + 1;
    let program = format!("build/debug/some-values{}", std::env::consts::EXE_SUFFIX);
    let shown = Command::new(&lldb)
        .args(["--batch", "--no-lldbinit"])
        .args([
            "-o",
            "command script import build/debug/obj/lilac_some_values.py",
        ])
        .args([
            "-o",
            &format!("breakpoint set -f some-values.lilac -l {stop}"),
        ])
        .args(["-o", "run", "-o", "frame variable", "-o", "kill"])
        .arg(program)
        .current_dir(&dir)
        .env("PYTHONIOENCODING", "utf-8")
        .output()
        .expect("runs lldb");
    let text = String::from_utf8_lossy(&shown.stdout).into_owned();
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let missing: Vec<&&str> = SHOWN
        .iter()
        .filter(|line| !one_line.contains(&format!(") {line}")))
        .collect();
    let errors = String::from_utf8_lossy(&shown.stderr);
    assert!(
        missing.is_empty(),
        "not shown: {missing:#?}\n{text}\n{errors}"
    );
}
