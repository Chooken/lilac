//! What a build reuses of the last one (`docs/roadmap-done.md` 22.3): the
//! program is byte for byte what a build from nothing makes, whatever was
//! edited in between, and little is written again.

mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// A project of a few files over `Standard`, written in parts.
struct Project {
    dir: PathBuf,
    sysroot: PathBuf,
}

const MANIFEST: &str = "[project]\nroot = \"src\"\n\n[libraries]\n";

const MAIN: &str = "using Standard
using Standard.Io
using Shapes

GREETING: String => \"hello\"

main: function () nothing {
    square: Square = Square { side = 3 }
    print_line($\"{GREETING} {square.area()} {describe(square)}\")
}
";

const SHAPES: &str = "using Standard
using Standard.Collections

Square: structure {
    side: Int

    area: function (self: readonly Square) size: Int => self.side * self.side
}

describe: function (square: readonly Square) text: String {
    sides: List[Int] = List[Int].new()
    sides.add(square.side)
    sides.add(4)
    text = $\"{sides.get_count()} sides\"
}
";

impl Project {
    fn new(case: &str) -> Option<Self> {
        // Placed once: the linker's age is part of what a build looks at.
        static SYSROOT: OnceLock<Option<PathBuf>> = OnceLock::new();
        let sysroot = SYSROOT.get_or_init(support::sysroot).clone()?;
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("rebuild")
            .join(case);
        let _ = std::fs::remove_dir_all(&dir);
        let project = Self { dir, sysroot };
        let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
        let manifest = format!("{MANIFEST}Standard = '{}'\n", standard.display());
        project.write("lilac.toml", &manifest);
        project.write("src/main.lilac", MAIN);
        project.write("src/Shapes/shapes.lilac", SHAPES);
        Some(project)
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.dir.join(file);
        let folder = path.parent().expect("a folder");
        std::fs::create_dir_all(folder).expect("creates the folder");
        std::fs::write(path, text).expect("writes the file");
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.dir.join(file)).expect("reads the file")
    }

    /// Builds into `build_dir` in ten parts, and gives what `lilac` said.
    fn build_with(&self, build_dir: &str, args: &[&str]) -> (bool, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .arg("build")
            .arg(format!("--build-dir={build_dir}"))
            .args(args)
            .current_dir(&self.dir)
            .env("LILAC_SYSROOT", &self.sysroot)
            .env("LILAC_CODEGEN_PARTS", "10")
            .output()
            .expect("runs lilac");
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        (out.status.success(), said)
    }

    fn build(&self) -> String {
        let (built, said) = self.build_with("build", &[]);
        assert!(built, "{said}");
        said
    }

    /// The objects in `build_dir`, by name.
    fn objects(&self, build_dir: &str) -> BTreeMap<String, Vec<u8>> {
        let folder = self.dir.join(build_dir).join("debug/obj");
        let files = std::fs::read_dir(folder).expect("lists the objects");
        let files = files.map(|file| file.expect("an entry").path());
        let objects = files.filter(|path| {
            let kind = path.extension().and_then(|kind| kind.to_str());
            matches!(kind, Some("obj" | "o"))
        });
        let named = objects.map(|path| {
            let name = path.file_name().expect("a name").to_string_lossy();
            (name.into_owned(), std::fs::read(&path).expect("reads it"))
        });
        named.collect()
    }

    /// What the built program prints.
    fn run(&self) -> String {
        let name = format!("{}{}", self.name(), std::env::consts::EXE_SUFFIX);
        let program = self.dir.join("build/debug").join(name);
        let out = Command::new(program).output().expect("runs the program");
        String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
    }

    fn name(&self) -> String {
        let name = self.dir.file_name().expect("a name");
        name.to_string_lossy().into_owned()
    }

    /// Builds here and from nothing, compares the two, and gives how many
    /// objects were written again.
    fn rebuild(&self, edit: &str) -> usize {
        let before = self.objects("build");
        let _ = std::fs::remove_dir_all(self.dir.join("fresh"));
        let (built, said) = std::thread::scope(|scope| {
            let fresh = scope.spawn(|| self.build_with("fresh", &[]));
            self.build();
            fresh.join().expect("builds from nothing")
        });
        assert!(built, "{edit}: {said}");
        let after = self.objects("build");

        let fresh = self.objects("fresh");
        assert_eq!(after.len(), 10, "{edit}");
        assert!(after.keys().eq(fresh.keys()), "{edit}");
        for (name, bytes) in &after {
            assert!(fresh[name] == *bytes, "{edit}: {name} differs");
        }
        let changed = after
            .iter()
            .filter(|(name, bytes)| before.get(*name) != Some(bytes));
        changed.count()
    }
}

#[test]
fn a_rebuilt_program_is_a_fresh_one() {
    let Some(project) = Project::new("edits") else {
        eprintln!("skipping: no lld");
        return;
    };
    project.build();
    assert_eq!(project.run(), "hello 9 2 sides");

    // The most objects each edit may write, of ten.
    let main = "src/main.lilac";
    let shapes = "src/Shapes/shapes.lilac";
    let new_file = "Extra: structure {\n    number: Int\n}\n";
    let edits: [(&str, &str, &str, &str, usize); 9] = [
        (main, "\"hello\"", "\"good day\"", "good day 9 2 sides", 1),
        (main, "using Shapes\n", "using Shapes\n\n// a line\n", "good day 9 2 sides", 1),
        (main, "side = 3", "side = 5", "good day 25 2 sides", 1),
        (shapes, "sides.add(4)", "sides.add(4)\n    sides.add(5)", "good day 25 3 sides", 1),
        // An inlined function changes where it is called too.
        (shapes, "self.side * self.side", "self.side + self.side", "good day 10 3 sides", 2),
        (shapes, "    side: Int\n", "    side: Int\n\n    double: function (self: readonly Square) size: Int => self.side * 2\n", "good day 10 3 sides", 2),
        // A type nothing had needs functions of `Standard`'s.
        (shapes, "    sides.add(5)", "    flags: List[Bool] = List[Bool].new()\n    flags.add(true)\n    sides.add(flags.get_count())", "good day 10 3 sides", 10),
        (main, "{square.area()}", "{square.area() + 1}", "good day 11 3 sides", 1),
        (main, "good day", "hello", "hello 11 3 sides", 1),
    ];
    for (file, old, new, printed, most) in edits {
        let text = project.read(file);
        assert!(text.contains(old), "{old}");
        project.write(file, &text.replace(old, new));
        let written = project.rebuild(new);
        assert!(written <= most, "{new}: {written} objects");
        assert_eq!(project.run(), printed, "{new}");
    }

    project.write(
        "src/Shapes/extra.lilac",
        &format!("using Standard\n\n{new_file}"),
    );
    assert_eq!(project.rebuild("a file nothing uses"), 0);
}

#[test]
fn an_unchanged_program_is_not_built_again() {
    let Some(project) = Project::new("unchanged") else {
        eprintln!("skipping: no lld");
        return;
    };
    let compiles = || project.build().contains("Compiling");
    assert!(compiles());
    assert!(!compiles(), "nothing changed");

    // Each is a reason to look again, and the build after it has none.
    let main = project.read("src/main.lilac");
    project.write("src/main.lilac", &main.replace("hello", "bye"));
    assert!(compiles(), "an edit");
    assert_eq!(project.run(), "bye 9 2 sides");
    assert!(!compiles());

    project.write("src/new.lilac", "using Standard\n\nNEW: Int => 5\n");
    assert!(compiles(), "a new file");
    assert!(!compiles());
    std::fs::remove_file(project.dir.join("src/new.lilac")).expect("removes it");
    assert!(compiles(), "a file gone");
    assert!(!compiles());

    let manifest = project.read("lilac.toml");
    let quiet = manifest.replace(
        "[libraries]",
        "[build]\nstack-traces = false\n\n[libraries]",
    );
    project.write("lilac.toml", &quiet);
    assert!(compiles(), "a setting");
    assert!(!compiles());

    // The program was deleted, and then was cut short.
    let name = format!("{}{}", project.name(), std::env::consts::EXE_SUFFIX);
    let program = project.dir.join("build/debug").join(name);
    std::fs::remove_file(&program).expect("removes it");
    assert!(compiles(), "no program");
    let bytes = std::fs::read(&program).expect("reads it");
    std::fs::write(&program, vec![0; bytes.len()]).expect("spoils it");
    assert!(compiles(), "a program of zeros");
    assert_eq!(project.run(), "bye 9 2 sides");

    // Asked for otherwise, by a flag.
    let (built, said) = project.build_with("build", &["--stack-traces=on"]);
    assert!(built && said.contains("Compiling"), "{said}");
}

/// A mistake is reported each time, and never taken for a built program.
#[test]
fn a_mistake_is_reported_every_time() {
    let Some(project) = Project::new("mistake") else {
        eprintln!("skipping: no lld");
        return;
    };
    project.build();
    let main = project.read("src/main.lilac");
    project.write(
        "src/main.lilac",
        &main.replace("describe(square)", "missing(square)"),
    );
    for _ in 0..2 {
        let (built, said) = project.build_with("build", &[]);
        assert!(!built && said.contains("missing"), "{said}");
    }

    project.write("src/main.lilac", &main);
    project.build();
    assert_eq!(project.run(), "hello 9 2 sides");
}

/// Object files something spoiled, as a power cut does, are written again.
#[test]
fn a_spoiled_object_is_written_again() {
    let Some(project) = Project::new("spoiled") else {
        eprintln!("skipping: no lld");
        return;
    };
    project.build();
    let whole = project.objects("build");
    let folder = project.dir.join("build/debug/obj");
    for (name, bytes) in &whole {
        std::fs::write(folder.join(name), vec![0; bytes.len()]).expect("spoils it");
    }
    let text = project.read("src/main.lilac");
    project.write("src/main.lilac", &text.replace("hello", "back"));
    project.rebuild("after spoiling");
    assert_eq!(project.run(), "back 9 2 sides");

    let record = folder.join(format!("{}.kept", project.name()));
    std::fs::write(&record, "\0\0\0\0").expect("spoils the record");
    project.write("src/main.lilac", &text);
    project.rebuild("after spoiling the record");
    assert_eq!(project.run(), "hello 9 2 sides");
}
