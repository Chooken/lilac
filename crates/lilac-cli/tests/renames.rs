//! `[renamed]` in a library's `lilac.toml` (`docs/roadmap-done.md` 23.3): a program that says
//! an old name is told the new one, and `lilac fix` writes it.

use std::path::{Path, PathBuf};
use std::process::Command;

const STANDARD: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../lib/Standard");

/// A new folder called `name` with the files `(path, text)`.
fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("renames")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        write(&dir, path, text);
    }
    dir
}

fn write(dir: &Path, path: &str, text: &str) {
    let path = dir.join(path);
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("makes the folder");
    std::fs::write(path, text).expect("writes the file");
}

/// Runs `lilac` in `dir`. Gives whether it succeeded, and all it wrote.
fn lilac(dir: &Path, args: &[&str]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("runs lilac");
    let written = [output.stdout, output.stderr].concat();
    let written = String::from_utf8_lossy(&written).replace('\r', "");
    (output.status.success(), written)
}

/// Runs `lilac fix` in `dir` until its main file is `after`, which a second run leaves so.
fn fixes_to(dir: &Path, after: &str) {
    let (is_good, written) = lilac(dir, &["fix"]);
    let now = std::fs::read_to_string(dir.join("src/main.lilac")).expect("reads the file");
    assert_eq!(now, after, "{written}");
    assert!(is_good, "{written}");
    let (is_good, written) = lilac(dir, &["fix", "--check"]);
    assert!(is_good && written.contains("nothing to fix"), "{written}");
}

/// What `Standard` renamed lately. `ByteReader` is also a new type in another namespace,
/// which is not what was meant.
#[test]
fn a_program_follows_what_standard_renamed() {
    let manifest = format!(
        "[project]\nroot = \"src\"\n\n[libraries]\nStandard = \"{}\"\n",
        STANDARD.replace('\\', "/")
    );
    let program = |reader: &str, view: &str, get_or: &str, get_error: &str, repeat: &str| {
        format!(
            "using Standard
using Standard.Io

first_of: function (view: {view}[Int]) first: Int else nothing {{
    first = view.read(0)
    fail
}}

main: function () nothing {{
    reader: {reader}.over(\"ab\")
    line: Standard.Io.{reader} = {reader}.over(\"cd\")
    some: Optional[Int] = .Some(3)
    result: Result[Int, Int] = .Error(4)
    count: Int = some.{get_or}(1) + result.{get_or}(2)

    if result.{get_error}() -> error: Int {{
        print_line(String.{repeat}($\"{{error}}\", count))
    }}
}}
"
        )
    };
    let before = program(
        "ByteReader",
        "Standard.Memory.MemoryView",
        "unwrap_or",
        "error",
        "repeating",
    );
    let after = program(
        "MemoryReader",
        "Standard.MemoryView",
        "get_or",
        "get_error",
        "repeat",
    );
    let dir = folder(
        "standard",
        &[("lilac.toml", &manifest), ("src/main.lilac", &before)],
    );
    fixes_to(&dir, &after);
}

const SHAPES: &str = "Point: structure {
    across: Int
    down: Int

    ORIGIN: Point => Point { across = 0x0, down = 0x0 }

    of: function (across: Int, down: Int) Point => Point { across = across, down = down }
    length: function (self: readonly Point) Int => self.across
}

Int: alias @bit32

Side: either {
    Near
    Far: Int
}

area: function (point: readonly Point) Int => point.down
";

const SHAPES_LIST: &str = "[renamed.\"0.4\"]
\"Shapes.Dot\" = \"Shapes.Point\"
\"Shapes.Dot.x\" = \"Shapes.Point.across\"
\"Shapes.Dot.ZERO\" = \"Shapes.Point.ORIGIN\"
\"Shapes.Dot.new\" = \"Shapes.Point.of\"
\"Shapes.Point.size\" = \"Shapes.Point.length\"
\"Shapes.Side.Close\" = \"Shapes.Side.Near\"
\"Shapes.surface\" = \"Shapes.area\"

[renamed.\"0.3\"]
\"Shapes.Colors\" = \"Shapes.Paint\"
\"Shapes.Colors.tint\" = \"Shapes.Paint.shade\"
\"Shapes.blend\" = \"Shapes.Paint.mix\"
\"Shapes.make\" = \"Shapes.Point.of\"
";

const PAINT: &str = "shade: function () nothing {}\nmix: function () nothing {}\n";

/// A project with the library `Shapes`, mounted as `mount`.
fn with_shapes(name: &str, mount: &str, main: &str) -> PathBuf {
    let manifest = format!("[project]\nroot = \"src\"\n\n[libraries]\n{mount} = \"Shapes\"\n");
    folder(
        name,
        &[
            ("lilac.toml", &manifest),
            ("src/main.lilac", main),
            ("Shapes/lilac.toml", SHAPES_LIST),
            ("Shapes/shapes.lilac", SHAPES),
            ("Shapes/Paint/paint.lilac", PAINT),
        ],
    )
}

const OLD_MAIN: &str = "using Shapes
using Shapes.Colors
using Shapes.Colors as Hue

draw: function (dot: readonly Dot, side: Side) nothing {
    match side {
        .Close => tint()
        .Far -> _far: Int => Hue.tint()
    }
}

main: function () nothing {
    dot: Dot { x = 0x1, down = 0x2 }
    dot.x = dot.size()
    dot = Dot.ZERO
    dot = Shapes.Dot.new(0x1, surface(ref dot))
    dot = make(0x1, Shapes.surface(ref dot))
    draw(ref dot, .Close)
    draw(ref dot, Side.Close)
    blend()
    Shapes.blend()
    Shapes.Colors.tint()
}
";

const NEW_MAIN: &str = "using Shapes
using Shapes.Paint
using Shapes.Paint as Hue

draw: function (dot: readonly Point, side: Side) nothing {
    match side {
        .Near => shade()
        .Far -> _far: Int => Hue.shade()
    }
}

main: function () nothing {
    dot: Point { across = 0x1, down = 0x2 }
    dot.across = dot.length()
    dot = Point.ORIGIN
    dot = Shapes.Point.of(0x1, area(ref dot))
    dot = Point.of(0x1, Shapes.area(ref dot))
    draw(ref dot, .Near)
    draw(ref dot, Side.Near)
    mix()
    Shapes.Paint.mix()
    Shapes.Paint.shade()
}
";

/// Namespaces, types, functions and members, however the program says them.
#[test]
fn every_kind_of_name_is_followed() {
    let dir = with_shapes("kinds", "Shapes", OLD_MAIN);
    let (_, written) = lilac(&dir, &["check"]);
    let help = "`Shapes.Colors` is `Shapes.Paint` since 0.3";
    assert!(written.contains(help), "{written}");
    fixes_to(&dir, NEW_MAIN);
}

/// A library may be mounted under another name than its own.
#[test]
fn a_library_mounted_as_another_name_works_alike() {
    let mounted = |text: &str| text.replace("Shapes", "Forms");
    let dir = with_shapes("mounted", "Forms", &mounted(OLD_MAIN));
    fixes_to(&dir, &mounted(NEW_MAIN));
}

/// A name that moved to a namespace the file doesn't use gets the `using` too.
#[test]
fn a_name_that_moved_brings_its_using() {
    let before = "using Shapes\n\nmain: function () nothing {\n    blend()\n}\n";
    let after = "using Shapes\nusing Shapes.Paint\n\nmain: function () nothing {\n    mix()\n}\n";
    let dir = with_shapes("moved", "Shapes", before);
    fixes_to(&dir, after);
}

/// A file that has a use for the new name already gets the whole path.
#[test]
fn a_taken_name_is_said_in_full() {
    let text = |call: &str| {
        format!("using Shapes\n\nmix: function () nothing {{}}\n\nmain: function () nothing {{\n    {call}()\n}}\n")
    };
    let dir = with_shapes("taken", "Shapes", &text("blend"));
    fixes_to(&dir, &text("Shapes.Paint.mix"));
}

/// Errors that a missing `using` hid are no reason to take its fix back.
#[test]
fn a_using_stays_fixed_when_other_errors_show() {
    let before =
        "using Shapes.Colors\n\nmain: function () nothing {\n    tint()\n    one()\n    two()\n}\n";
    let dir = with_shapes("hidden", "Shapes", before);
    let (is_good, written) = lilac(&dir, &["fix"]);
    assert!(!is_good && written.contains("2 errors"), "{written}");
    let now = std::fs::read_to_string(dir.join("src/main.lilac")).expect("reads the file");
    assert_eq!(
        now,
        before.replace("Colors", "Paint").replace("tint", "shade")
    );
}

/// A project can list what it renamed itself, for its own files.
#[test]
fn a_projects_own_list_works_alike() {
    let manifest = "[project]\nroot = \"src\"\n\n[renamed.\"1.2\"]\n\"Tools.old_tool\" = \"Tools.tool\"\n\"start\" = \"begin\"\n";
    let main = |tool: &str, begin: &str| {
        format!("using Tools\n\nbegin: function () nothing {{}}\n\nmain: function () nothing {{\n    {tool}()\n    {begin}()\n}}\n")
    };
    let dir = folder(
        "project",
        &[
            ("lilac.toml", manifest),
            ("src/main.lilac", &main("old_tool", "start")),
            ("src/Tools/tools.lilac", "tool: function () nothing {}\n"),
        ],
    );
    fixes_to(&dir, &main("tool", "begin"));
}

/// Checks a program with the library `Shapes` after the list was changed to `list`. Gives
/// the errors, one a line.
fn list_errors(name: &str, list: &str) -> String {
    let dir = with_shapes(name, "Shapes", "main: function () nothing {}\n");
    let (is_good, written) = lilac(&dir, &["check"]);
    assert!(is_good, "{written}");

    write(&dir, "Shapes/lilac.toml", list);
    let (is_good, written) = lilac(&dir, &["check"]);
    assert!(!is_good, "{list}");
    let (is_built, _) = lilac(&dir, &["emit-ir"]);
    assert!(
        is_built,
        "a mistake in a library's list stops no program: {list}"
    );
    let errors = written.lines().filter(|line| line.starts_with("error["));
    errors.flat_map(|line| [line, "\n"]).collect()
}

#[test]
fn a_list_that_is_wrong_is_an_error() {
    let list = "[renamed.\"0.3\"]
\"Shapes.surface\" = \"Shapes.space\"
\"Shapes.area\" = \"Shapes.Paint.mix\"
\"Shapes.Point.size\" = \"Shapes.area\"
\"Shapes.Dot\" = \"Shapes.Spot\"
\"Shapes.Spot\" = \"Shapes.Point\"
\"Shapes.Paint\" = \"Shapes.Side\"
";
    assert_eq!(
        list_errors("wrong", list),
        "error[E076]: there is no `Shapes.space`
error[E076]: `Shapes.area` is still there
error[E076]: `Shapes.Point.size` was in `Shapes.Point`, and `Shapes.area` is not
error[E076]: there is no `Shapes.Spot`
error[E076]: `Shapes.Paint` is still there
"
    );
}

#[test]
fn a_list_keeps_two_releases() {
    let entry = "\"Shapes.surface\" = \"Shapes.area\"";
    let list = format!(
        "[renamed.\"0.10\"]\n{entry}\n[renamed.\"0.9\"]\n{}\n[renamed.\"0.8\"]\n{}\n",
        entry.replace("surface", "field"),
        entry.replace("surface", "extent"),
    );
    assert_eq!(
        list_errors("releases", &list),
        "error[E076]: the names renamed in 0.8 are two releases old\n"
    );
}

#[test]
fn a_librarys_paths_start_with_its_name() {
    let list =
        "[renamed.\"0.3\"]\n\"Shapes.surface\" = \"Shape.area\"\n\"field\" = \"Shapes.area\"\n";
    assert_eq!(
        list_errors("names", list),
        "error[E076]: `Shape.area` is no name in `Shapes`
error[E076]: `field` is no name in `Shapes`
"
    );
}

/// A name that one system alone has is there, on every system.
#[test]
fn a_name_in_another_systems_arm_is_there() {
    let dir = with_shapes("arms", "Shapes", "main: function () nothing {}\n");
    let both = "if @builtin.Target.os == .Windows {
    window: function () nothing {}
} else {
    surface_of: function () nothing {}
}
";
    write(&dir, "Shapes/both.lilac", both);
    let list = "[renamed.\"0.3\"]\n\"Shapes.a\" = \"Shapes.window\"\n\"Shapes.b\" = \"Shapes.surface_of\"\n";
    write(&dir, "Shapes/lilac.toml", list);
    let (is_good, written) = lilac(&dir, &["check"]);
    assert!(is_good, "{written}");
}
