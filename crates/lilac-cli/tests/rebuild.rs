//! What a build reuses of the last one (`docs/roadmap-done.md` 22.3): the
//! program is byte for byte what a build from nothing makes, whatever was
//! edited in between, and little is written again. The same holds of a compiler
//! that stays open (`lilac build --watch`, 22.4).

mod support;

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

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

    /// `lilac build` into `build_dir`, in ten parts.
    fn command(&self, build_dir: &str, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_lilac"));
        command
            .arg("build")
            .arg(format!("--build-dir={build_dir}"))
            .args(args)
            .current_dir(&self.dir)
            .env("LILAC_SYSROOT", &self.sysroot)
            .env("LILAC_CODEGEN_PARTS", "10");
        command
    }

    /// Builds into `build_dir`, and gives whether it worked and what `lilac`
    /// said.
    fn build_with(&self, build_dir: &str, args: &[&str]) -> (bool, String) {
        let out = self.command(build_dir, args).output().expect("runs lilac");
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
        self.objects_in(&format!("{build_dir}/debug/obj"))
    }

    fn objects_in(&self, folder: &str) -> BTreeMap<String, Vec<u8>> {
        let folder = self.dir.join(folder);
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
        self.run_program(&format!("build/debug/{}", self.name()))
    }

    fn run_program(&self, path: &str) -> String {
        let path = format!("{path}{}", std::env::consts::EXE_SUFFIX);
        let program = self.dir.join(path);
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
    let edits: [(&str, &str, &str, &str, usize); 12] = [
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
        // A comment that the program reads.
        (main, "{square.area() + 1}", "{@type_doc(Square)}", "hello  3 sides", 2),
        (shapes, "Square: structure", "/// A tile.\nSquare: structure", "hello A tile. 3 sides", 2),
        (shapes, "A tile", "A plate", "hello A plate. 3 sides", 1),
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

/// An optimized build's parts hold copies of each other's functions, and each
/// must notice when one of those changes.
#[test]
fn a_rebuilt_release_program_is_a_fresh_one() {
    let Some(project) = Project::new("release_edits") else {
        eprintln!("skipping: no lld");
        return;
    };
    let build = |folder: &str| {
        let (built, said) = project.build_with(folder, &["--mode=release"]);
        assert!(built, "{said}");
        project.objects_in(&format!("{folder}/release/obj"))
    };
    let program = format!("build/release/{}", project.name());
    build("build");
    assert_eq!(project.run_program(&program), "hello 9 2 sides");

    let main = "src/main.lilac";
    let shapes = "src/Shapes/shapes.lilac";
    let edits = [
        (main, "\"hello\"", "\"good day\"", "good day 9 2 sides"),
        (
            shapes,
            "sides.add(4)",
            "sides.add(4)\n    sides.add(5)",
            "good day 9 3 sides",
        ),
        (
            shapes,
            "self.side * self.side",
            "self.side + self.side",
            "good day 6 3 sides",
        ),
    ];
    for (file, old, new, printed) in edits {
        let text = project.read(file);
        assert!(text.contains(old), "{old}");
        project.write(file, &text.replace(old, new));
        let after = build("build");
        let _ = std::fs::remove_dir_all(project.dir.join("fresh"));
        let fresh = build("fresh");

        assert_eq!(after.len(), 10, "{new}");
        assert!(after == fresh, "{new}: an object differs");
        assert_eq!(project.run_program(&program), printed, "{new}");
    }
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

    // What the project or a library says was renamed: a program that failed for an old
    // name may build now, and the other way round.
    let with_library = quiet.replace("[libraries]", "[libraries]\nEdges = \"Edges\"");
    project.write("Edges/shapes.lilac", "NEAR: @bit8 => 0x1\n");
    project.write("lilac.toml", &with_library);
    assert!(compiles(), "a library");
    let list = "[renamed.\"0.3\"]\n\"Edges.CLOSE\" = \"Edges.NEAR\"\n";
    project.write("Edges/lilac.toml", list);
    assert!(compiles(), "a library's list");
    assert!(!compiles());
    project.write("Edges/lilac.toml", &list.replace("CLOSE", "BY"));
    assert!(compiles(), "a change in it");
    assert!(!compiles());
    let own = "\n[renamed.\"0.3\"]\n\"greet\" = \"main\"\n";
    project.write("lilac.toml", &format!("{with_library}{own}"));
    assert!(compiles(), "the project's own list");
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

/// `lilac build --watch` over a project, stopped when it goes.
struct Watch<'a> {
    project: &'a Project,
    lilac: Child,
    said: Receiver<String>,
}

impl Drop for Watch<'_> {
    fn drop(&mut self) {
        let _ = self.lilac.kill();
        let _ = self.lilac.wait();
    }
}

impl<'a> Watch<'a> {
    /// How long a build may take on a machine busy with other tests.
    const PATIENCE: Duration = Duration::from_secs(60);

    fn new(project: &'a Project) -> Self {
        Self::with(project, &[])
    }

    fn with(project: &'a Project, args: &[&str]) -> Self {
        let mut command = project.command("build", args);
        command.arg("--watch");
        let mut lilac = command.stderr(Stdio::piped()).spawn().expect("runs lilac");
        let stderr = lilac.stderr.take().expect("its messages");
        let (sender, said) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    return;
                }
            }
        });
        Self {
            project,
            lilac,
            said,
        }
    }

    /// What it says until it waits for a change.
    fn round(&self) -> Option<String> {
        let mut text = String::new();
        while !text.contains("Watching") {
            text.push_str(&self.said.recv_timeout(Self::PATIENCE).ok()?);
            text.push('\n');
        }
        Some(text)
    }

    /// Waits for a round that says `wanted`. One save may be seen as two.
    fn until(&self, wanted: &str) -> String {
        let mut heard = String::new();
        while let Some(said) = self.round() {
            if said.contains(wanted) {
                return said;
            }
            heard.push_str(&said);
        }
        panic!("never `{wanted}`: {heard}");
    }

    /// Waits until the program is, byte for byte, the one built from nothing.
    fn until_fresh(&self, edit: &str) {
        let project = self.project;
        let _ = std::fs::remove_dir_all(project.dir.join("fresh"));
        let (built, said) = project.build_with("fresh", &[]);
        assert!(built, "{edit}: {said}");

        let fresh = project.objects("fresh");
        loop {
            // The objects are there before the program is.
            self.until("Finished");
            if project.objects("build") == fresh {
                return;
            }
        }
    }

    fn replace(&self, file: &str, old: &str, new: &str) {
        let text = self.project.read(file);
        assert!(text.contains(old), "{old}");
        self.project.write(file, &text.replace(old, new));
    }
}

#[test]
fn a_watched_program_is_a_fresh_one() {
    let Some(project) = Project::new("watched") else {
        eprintln!("skipping: no lld");
        return;
    };
    let watch = Watch::new(&project);
    watch.until("Finished");
    let main = "src/main.lilac";
    let shapes = "src/Shapes/shapes.lilac";

    // Another tree in one file, and lines that moved.
    watch.replace(main, "\"hello\"", "\"good day\"");
    watch.until_fresh("a text");
    watch.replace(
        shapes,
        "Square: structure",
        "// a line\n\nSquare: structure",
    );
    watch.until_fresh("a comment");

    // Files after it get other numbers, and then their old ones.
    let extra = "using Standard\n\nEXTRA: String => \"extra\"\n";
    project.write("src/Extra/extra.lilac", extra);
    watch.replace(main, "using Shapes\n", "using Shapes\nusing Extra\n");
    watch.replace(main, "\"good day\"", "EXTRA");
    watch.until_fresh("a new file");
    watch.replace(main, "EXTRA", "\"back\"");
    watch.replace(main, "using Extra\n", "");
    std::fs::remove_file(project.dir.join("src/Extra/extra.lilac")).expect("removes it");
    watch.until_fresh("a file gone");
    assert_eq!(project.run(), "back 9 2 sides");
}

/// A program that shows what its `///` comments say is another one when they
/// say something else. Each other program is not checked as a whole for one.
#[test]
fn a_watched_program_that_reads_comments_is_a_fresh_one() {
    let Some(project) = Project::new("documented") else {
        eprintln!("skipping: no lld");
        return;
    };
    let main = "src/main.lilac";
    let shapes = "src/Shapes/shapes.lilac";
    let documented = SHAPES
        .replace("Square: structure", "/// Four sides.\nSquare: structure")
        .replace("    side: Int", "    /// How long.\n    side: Int");
    project.write(shapes, &documented);
    let watch = Watch::new(&project);
    watch.until("Finished");
    watch.replace(shapes, "Four sides", "Four even sides");
    watch.until_fresh("a comment nobody reads");

    let shown = "{describe(square)} {@type_doc(Square)} {@field_doc(Square, 0x0)}";
    watch.replace(main, "{describe(square)}", shown);
    watch.until_fresh("a reader");
    assert_eq!(project.run(), "hello 9 2 sides Four even sides. How long.");
    watch.replace(shapes, "Four even sides", "A tile");
    watch.until_fresh("a type's comment");
    assert_eq!(project.run(), "hello 9 2 sides A tile. How long.");
    watch.replace(shapes, "    /// How long.\n", "    /// Its edge.\n");
    watch.until_fresh("a field's comment");
    assert_eq!(project.run(), "hello 9 2 sides A tile. Its edge.");
    watch.replace(shapes, "    /// Its edge.\n", "");
    watch.until_fresh("a comment gone");
    assert_eq!(project.run(), "hello 9 2 sides A tile.");

    // The same comment, elsewhere and with other line ends.
    let text = project.read(shapes);
    let windows = text.replace("Square: structure", "Square:   structure");
    project.write(shapes, &windows.replace('\n', "\r\n"));
    watch.until_fresh("other line ends");
    assert_eq!(project.run(), "hello 9 2 sides A tile.");
}

/// The comments may change before anything reads one, or in the same save, and
/// after the last reader is gone.
#[test]
fn a_watched_program_begins_and_ends_to_read_comments() {
    let Some(project) = Project::new("readers") else {
        eprintln!("skipping: no lld");
        return;
    };
    let shapes = "src/Shapes/shapes.lilac";
    let documented = SHAPES
        .replace("Square: structure", "/// First.\nSquare: structure")
        .replace("    side: Int", "    /// Long.\n    side: Int");
    project.write(shapes, &documented);
    let plain = "$\"{sides.get_count()} sides\"";
    let of_type = "$\"{@type_doc(Square)}\"";
    let of_field = "$\"{@field_doc(Square, 0x0)}\"";
    let watch = Watch::new(&project);
    watch.until("Finished");

    // The comment changes alone, which another program isn't made for. A later
    // edit of a body reads it.
    watch.replace(shapes, "First.", "Second.");
    watch.until_fresh("a comment alone");
    watch.replace(shapes, plain, of_type);
    watch.until_fresh("then a reader");
    assert_eq!(project.run(), "hello 9 Second.");

    // The last reader goes, and then the comment changes.
    watch.replace(shapes, of_type, plain);
    watch.until_fresh("no reader");
    assert_eq!(project.run(), "hello 9 2 sides");
    watch.replace(shapes, "Second.", "Third.");
    watch.until_fresh("a comment that was read once");
    assert_eq!(project.run(), "hello 9 2 sides");

    // Both in one save, for a type and for a field.
    let text = project.read(shapes);
    let both = text.replace("Third.", "Fourth.").replace(plain, of_type);
    project.write(shapes, &both);
    watch.until_fresh("a comment and its reader");
    assert_eq!(project.run(), "hello 9 Fourth.");
    let both = both.replace("Long.", "Longer.").replace(of_type, of_field);
    project.write(shapes, &both);
    watch.until_fresh("a field's comment and its reader");
    assert_eq!(project.run(), "hello 9 Longer.");
}

/// The same in one save when no program before it ever read a comment.
#[test]
fn a_watched_program_reads_a_comment_of_the_same_save() {
    let Some(project) = Project::new("one-save") else {
        eprintln!("skipping: no lld");
        return;
    };
    let shapes = "src/Shapes/shapes.lilac";
    let documented = SHAPES.replace("Square: structure", "/// First.\nSquare: structure");
    project.write(shapes, &documented);
    let watch = Watch::new(&project);
    watch.until("Finished");
    let reader = "$\"{@type_doc(Square)}\"";
    let both = documented
        .replace("First.", "Second.")
        .replace("$\"{sides.get_count()} sides\"", reader);
    project.write(shapes, &both);
    watch.until_fresh("a comment and its first reader");
    assert_eq!(project.run(), "hello 9 Second.");
}

/// A note says its line, so what an edit moves is another program, and one more
/// type needs one more `@note`.
#[test]
fn a_watched_program_with_notes_is_a_fresh_one() {
    let Some(project) = Project::new("noted") else {
        eprintln!("skipping: no lld");
        return;
    };
    let manifest = project.read("lilac.toml");
    let notes = "[build]\nnotes = [\"main.lilac\", \"Shapes/shapes.lilac\"]\n\n[libraries]";
    project.write("lilac.toml", &manifest.replace("[libraries]", notes));
    let hooks = "using Standard
using Standard.Io

@note: function (file: @byte_buffer, line: @bit_native, column: @bit_native) nothing {}

@note[T]: function (
    file: @byte_buffer, line: @bit_native, column: @bit_native, made: readonly T
) nothing {
    print($\"{line} \")
}
";
    project.write("src/notes.lilac", hooks);
    let watch = Watch::new(&project);
    watch.until("Finished");
    assert_eq!(project.run(), "8 10 11 14 hello 9 2 sides");

    let main = "src/main.lilac";
    let shapes = "src/Shapes/shapes.lilac";
    watch.replace(shapes, "Square: structure", "// a line\nSquare: structure");
    watch.until_fresh("lines that moved");
    assert_eq!(project.run(), "8 11 12 15 hello 9 2 sides");
    watch.replace(main, "side = 3 }\n", "side = 3 }\n    big: Bool = true\n");
    watch.until_fresh("another type");
    assert_eq!(project.run(), "8 9 11 12 15 hello 9 2 sides");
    watch.replace(main, "    big: Bool = true\n", "");
    watch.until_fresh("a type gone");
    watch.replace("src/notes.lilac", "{line} ", "{line}; ");
    watch.until_fresh("the hook");
    assert_eq!(project.run(), "8; 11; 12; 15; hello 9 2 sides");
}

/// A mistake, in a source or in the manifest, does not end the watch.
#[test]
fn a_watch_goes_on_after_a_mistake() {
    let Some(project) = Project::new("mended") else {
        eprintln!("skipping: no lld");
        return;
    };
    let watch = Watch::new(&project);
    watch.until("Finished");

    let main = "src/main.lilac";
    watch.replace(main, "describe(square)", "missing(square)");
    watch.until("could not compile");
    watch.replace(main, "missing(square)", "describe(square)");
    watch.until("Finished");

    watch.replace("lilac.toml", "root =", "rot =");
    watch.until("E076");
    watch.replace("lilac.toml", "rot =", "root =");
    watch.until("Finished");

    // No text at all: said once, not over and over.
    let broken = project.dir.join("src/broken.lilac");
    std::fs::write(&broken, [0xff, 0xfe, 0xff]).expect("writes the file");
    watch.until("could not compile");
    let again = watch.said.recv_timeout(Duration::from_secs(1));
    assert!(again.is_err(), "{again:?}");
    std::fs::remove_file(&broken).expect("removes it");
    watch.until("Finished");
    assert_eq!(project.run(), "hello 9 2 sides");
}

/// A watch that a program started: it says how each build went, and ends with its
/// input, which the system closes when that program is gone.
#[test]
fn a_watch_ends_with_its_input() {
    let Some(project) = Project::new("attached") else {
        eprintln!("skipping: no lld");
        return;
    };
    let mut command = project.command("build", &["-q", "--watch=until-input-ends"]);
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut lilac = command.stderr(Stdio::null()).spawn().expect("runs lilac");
    let input = lilac.stdin.take().expect("its input");
    let output = lilac.stdout.take().expect("its output");
    let (sender, said) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            let _ = sender.send(line);
        }
    });
    let mut watch = Watch {
        project: &project,
        lilac,
        said,
    };
    // One save may be seen as two.
    let until = |wanted: &str| {
        while watch.said.recv_timeout(Watch::PATIENCE).expect("a line") != wanted {}
    };

    until("build finished");
    assert_eq!(project.run(), "hello 9 2 sides");
    let main = "src/main.lilac";
    watch.replace(main, "describe(square)", "missing(square)");
    until("build failed");
    watch.replace(main, "missing(square)", "describe(square)");
    until("build finished");

    drop(input);
    let started = Instant::now();
    let ended = loop {
        if let Some(status) = watch.lilac.try_wait().expect("asks for it") {
            break status;
        }
        assert!(started.elapsed() < Watch::PATIENCE, "it goes on");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(ended.success(), "{ended}");
}

#[test]
fn a_watch_knows_its_one_value() {
    let output = Command::new(env!("CARGO_BIN_EXE_lilac"))
        .args(["build", "--watch=forever"])
        .output()
        .expect("runs lilac");
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{said}");
    assert!(said.contains("until-input-ends"), "{said}");
}

/// Files the program embeds are watched too, and an editor's own are not.
#[test]
fn a_watch_sees_what_a_build_reads() {
    let Some(project) = Project::new("embedding") else {
        eprintln!("skipping: no lld");
        return;
    };
    project.write("src/word.txt", "one");
    let main = MAIN.replace("\"hello\"", "@embed_file(\"word.txt\")");
    project.write("src/main.lilac", &main);
    let watch = Watch::new(&project);
    watch.until("Finished");
    assert_eq!(project.run(), "one 9 2 sides");

    project.write("src/word.txt", "two");
    watch.until("Finished");
    assert_eq!(project.run(), "two 9 2 sides");

    project.write("src/main.lilac~", "an editor's");
    let again = watch.said.recv_timeout(Duration::from_secs(1));
    assert!(again.is_err(), "{again:?}");
}

const PARTS: &str = "using Standard
using Standard.Collections
using Tools

Holder: structure {
    items: List[Int]

    settle: function (self) nothing {
        self.items.add(1)
    }
}

look: function (holder: ref Holder) total: Int {
    first: ref Int = ref holder.items.get(0)
    measure(ref holder.items)
    total = first
}
";

const TOOLS: &str = "using Standard
using Standard.Collections

Ticket: structure {
    number: Int

    @on_drop: function (self) nothing {}
}

Weight: structure {
    grams: Int

    @add: function (a: Weight, b: Weight) sum: Weight => Weight { grams = a.grams + b.grams }
}

measure: function (items: ref List[Int]) nothing {
    count: Int = items.get_count()
}

weigh: function () grams: Int {
    both: Weight = Weight { grams = 2 } + Weight { grams = 3 }
    grams = both.grams
}

largest[T]: function (a: T, b: T) result: T {
    result = a
    if b > a {
        result = b
    }
}
";

const PARTS_MAIN: &str = "using Standard
using Standard.Collections
using Standard.Io
using Tools

SIZE: Int => 4

main: function () nothing {
    holder: Holder = Holder { items = List[Int].new() }
    holder.settle()
    print_line($\"{look(ref holder)} {weigh()} {largest(2, SIZE)}\")
}
";

/// What a compiler that stays open checks again (22.5): after an edit inside
/// functions only the edited files, and after any other the whole program.
/// Either way it says and makes what a build from nothing does.
#[test]
#[allow(clippy::too_many_lines)] // One table of edits, each from the last.
fn a_watch_checks_what_an_edit_reached() {
    let Some(project) = Project::new("partly") else {
        eprintln!("skipping: no lld");
        return;
    };
    let (main, parts, tools) = ("src/main.lilac", "src/parts.lilac", "tools/tools.lilac");
    let manifest = format!("{}Tools = 'tools'\n", project.read("lilac.toml"));
    project.write("lilac.toml", &manifest);
    project.write(main, PARTS_MAIN);
    project.write(parts, PARTS);
    project.write(tools, TOOLS);
    let watch = Watch::with(&project, &["--timings"]);
    watch.until("Finished");
    assert_eq!(project.run(), "1 5 4");

    // The file, the edit, the error it makes, and whether all is checked.
    let edits: [(&str, &str, &str, Option<&str>, bool); 17] = [
        (
            main,
            "holder.settle()\n",
            "holder.settle()\n    holder.settle()\n",
            None,
            false,
        ),
        (
            main,
            "largest(2, SIZE)",
            "largest[Float](2.5, 1.5)",
            None,
            false,
        ),
        // Its last use: a generic nothing uses is checked on its own.
        (main, "largest[Float](2.5, 1.5)", "7", None, true),
        (main, " {7}", " {largest[Int](9, 8)}", None, false),
        // A library's file, which also changes the fingerprint.
        (tools, "both.grams", "both.grams + 1", None, false),
        (
            tools,
            "Weight { grams = 2 } + Weight { grams = 3 }",
            "Weight { grams = 2 }",
            None,
            false,
        ),
        (
            tools,
            "Weight { grams = 2 }\n",
            "Weight { grams = 2 } + Weight { grams = 5 }\n",
            None,
            false,
        ),
        // What `measure` does breaks a reference in a file nobody edited.
        (
            tools,
            "count: Int = items.get_count()",
            "items.add(5)",
            Some("E099"),
            false,
        ),
        (
            tools,
            "items.add(5)",
            "count: Int = items.get_count()",
            None,
            true,
        ),
        (
            parts,
            "total = first",
            "total = second",
            Some("E021"),
            false,
        ),
        (parts, "total = second", "total = first + 1", None, false),
        (main, "SIZE: Int => 4", "SIZE: Int => 5", None, true),
        (
            tools,
            "weigh: function () grams: Int",
            "weigh: function () grams: Int8",
            Some("E0"),
            true,
        ),
        // Back to what the last good build knew.
        (tools, "grams: Int8", "grams: Int", None, false),
        // A list no build had, whose copy hook its element rules out.
        (
            tools,
            "grams = both.grams + 1\n",
            "tickets: List[Ticket] = .new()\n    moved: List[Ticket] = tickets\n    \
             grams = both.grams + 1 + moved.get_count()\n",
            None,
            false,
        ),
        (
            tools,
            "= tickets\n",
            "= tickets\n    tickets.clear()\n",
            Some("E063"),
            false,
        ),
        (tools, "    tickets.clear()\n", "", None, false),
    ];
    for (file, old, new, error, is_whole) in edits {
        watch.replace(file, old, new);
        let said = watch.until(if error.is_some() {
            "could not compile"
        } else {
            "Finished"
        });
        let (built, fresh) = project.build_with("fresh", &[]);
        assert_eq!(built, error.is_none(), "{new}: {fresh}");
        if let Some(error) = error {
            assert!(said.contains(error), "{new}: {said}");
            assert_eq!(errors_in(&said), errors_in(&fresh), "{new}");
            continue;
        }

        assert_eq!(said.contains("conditions"), is_whole, "{new}: {said}");
        for (name, bytes) in project.objects("fresh") {
            let same = project.objects("build")[&name] == bytes;
            assert!(same, "{new}: {name} differs");
        }
    }
    assert_eq!(project.run(), "2 8 9");

    // A closure is a type its body makes.
    watch.replace(
        main,
        "    holder.settle()\n    holder.settle()\n",
        "    repeat(2, () { holder.settle() })\n",
    );
    let repeat =
        "\nrepeat: function (times: Int, work: scoped function () nothing) nothing {\n    work()\n}\n";
    project.write(tools, &(project.read(tools) + repeat));
    watch.until_fresh("a closure");
    watch.replace(
        main,
        "holder.settle() })",
        "holder.settle()\n        holder.settle() })",
    );
    watch.until_fresh("a closure's body");
    assert_eq!(project.run(), "2 8 9");

    // What saves a type and makes it again is written by the compiler.
    let grams = "grams = both.grams + 1 + moved.get_count()\n";
    let saved = "grams = both.grams + 1 + moved.get_count()\n    \
                 text: String = Standard.Json.save(both)\n    \
                 if Standard.Json.load[Weight](text) -> again: Weight { grams += again.grams }\n";
    watch.replace(tools, grams, saved);
    watch.until_fresh("a type that is saved");
    assert_eq!(project.run(), "2 15 9");
    watch.replace(tools, "Json.save(both)", "Json.save_indented(both)");
    watch.until_fresh("the same, saved otherwise");
    assert_eq!(project.run(), "2 15 9");
}

/// The diagnostics in what a build said, without its progress.
fn errors_in(said: &str) -> String {
    let start = said.find("error[").expect("an error");
    let end = said.rfind("error: could not").expect("the end");
    said[start..end].trim_end().to_owned()
}
