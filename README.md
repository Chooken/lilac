<div align="center">
    <picture>
        <img 
        src="https://github.com/Chooken/lilac/blob/main/assets/LilacLogo.svg" 
        width="60%">
    </picture>
</div>

## Installing

Lilac installs as a single folder and needs nothing else on the machine: no
C compiler, SDK or C library. It links programs with its own copy of `lld`.

```
bin/lilac(.exe)        the compiler
bin/lilac-lsp(.exe)    the language server, for editors
lib/lilac/             the linker and system stubs it uses
lib/Standard/          the standard library
templates/project/     what `lilac init` copies into a new project
```

Unzip the folder anywhere and add its `bin` folder to your `PATH`. `lilac`
finds `lib/lilac` relative to its own executable, so the folder can live
anywhere as long as it stays together.

### Building the install folder from source

You need Rust and an LLVM 18.1.8 development tree, with
`LLVM_SYS_181_PREFIX` set to that tree (in the environment or
`.cargo/config.toml`). Then run:

```bash
scripts/package.sh
```

The script builds `lilac` and `lilac-lsp` in release mode and assembles the
folder above in `package/`.

### The VS Code extension

With Node.js and npm installed, run:

```bash
scripts/package-vscode.sh
```

It packages `editors/vscode` as `package/lilac-<version>.vsix`. Install it
with `code --install-extension package/lilac-<version>.vsix`; it starts
`lilac-lsp` from your `PATH`.

## Starting a project

```bash
lilac init hello
cd hello
```

`lilac init` creates the folder if needed and copies the project
template into it:

```
hello/lilac.toml        every setting with its default, and the standard library
hello/src/main.lilac    a program printing "Hello, world!"
```

Then `lilac build` builds `build/debug/hello`. See
[Projects](#projects-lilactoml) for the settings.

`lilac init` never changes a `lilac.toml` that is already there, and keeps
any other file it would have written. The template is the install
folder's `templates/project/` (or `$LILAC_TEMPLATE_DIR/project/`): edit
it to change what every new project starts with. In its files,
`{{name}}` becomes the project's name, `{{host}}` this machine's triple,
and a line holding `{{libraries}}` one line per bundled library.

## Building a program

```bash
lilac build hello.lilac
```

`lilac build` compiles, links and writes an executable, printing its
progress as it goes. It takes a single file, or a project folder (every
`.lilac` file in it is one namespace). With no argument it builds the
current folder. The program needs a `main` function.

The executable goes in a `build` folder next to the project (or in the
current folder, for a single file), with one subfolder per mode:

```
build/debug/hello(.exe)
build/release/hello(.exe)
build/<triple>/debug/hello(.exe)    when cross-compiling
```

Common flags:

| Flag | What it does |
| --- | --- |
| `--release` | Optimized build (`--mode=release`); `--mode=release-small` optimizes for size. |
| `-o <path>` | Write the executable to `<path>` instead of the build folder. |
| `--target=<triple>` | Cross-compile, for example `aarch64-apple-darwin` or `x86_64-unknown-linux-gnu`; `host` is this machine. |
| `--cpu=<name>` | Build for this processor and newer ones, for example `x86-64-v3` or `apple-m1`; `native` is this machine's. |
| `--lib=<Name>=<dir>` | Mount a library folder as namespace `Name`. |
| `--link-arg=<arg>` | Pass an argument to the linker, for example a library to link. |
| `--libc[=on\|off]` | Link through a C compiler and the C library (see below). |
| `--stack-traces=on\|off` | Print a stack trace when the program panics; on by default in debug builds. |
| `--debug-info=on\|off` | Write debug information, so a debugger can step through the code; on by default in debug builds. |
| `--watch` | Stay open and build again each time a file is saved (`lilac build` only). |
| `--watch=until-input-ends` | The same for a program that starts `lilac`, such as an editor: it stops when its standard input ends, and prints `build finished` or `build failed` on standard output after each build. |
| `--frame-pointers=on` | Keep in every function where its caller is, so that a profiler on Linux and macOS can say who called whom. |
| `--check-unused=off` | Leave out the parts of libraries the program doesn't use when checking: a quicker build. `lilac check` and `lilac test` always check everything. |
| `--notes=<file>` | Have this file say what it does as it runs, by calling the program's `@note`: for an editor that shows it. May be given again for more files; `--notes=` alone notes none. |
| `-q`, `--timings` | Print nothing, or print how long each stage took, and which generics and functions are the biggest. |
| `--verify-ir` | Check the code the compiler makes before writing it: finds compiler bugs, never the program's. On in a compiler built for debugging. |

A project folder records its settings, and the libraries it uses, in a
`lilac.toml` (see [Projects](#projects-lilactoml)), so none of this needs
retyping. A single file mounts the standard library with a flag:

```bash
lilac build hello.lilac --lib=Standard=<install>/lib/Standard
```

Programs build for Windows, Linux and macOS, on x86-64 and 64-bit Arm, from
any of those machines.

### Panics

`@panic("message")` stops the program. It prints the message and where each
active function was, innermost first, to stderr, and exits with code 101:

```
panic: index 3 is out of range
  at check (main.lilac:13:9)
  at middle (main.lilac:18:5)
  at main (main.lilac:23:5)
```

Debug builds record the trace; release builds print only the panic's own
location. `--stack-traces=on|off` overrides either default.

### Native builds and `--libc`

By default a program talks to the operating system directly
(`kernel32` on Windows, system calls on Linux, `libSystem` on macOS), so it
does not link a C library. Shared C libraries still work: declare their
functions with `extern` and pass the library with `--link-arg=`. A
system library's functions need no file at all: list the namespace that
declares them under `[imports]` in `lilac.toml`, and the build writes
the import stub.

A library that renames something says so in its `lilac.toml`, and programs that use the old
name are told the new one, which `lilac fix` writes:

```toml
[renamed."0.3"]
"Shapes.Dot" = "Shapes.Point"
"Shapes.Point.size" = "Shapes.Point.length"
```

An entry for a namespace or a type covers what is in it. Each entry is under the release that
renamed it, and only the last two releases that renamed anything are kept. `lilac check` of a project that uses the library
finds an entry whose new name isn't there, or whose old one still is.

`--libc` links through a C compiler (`cc` or `clang` on `PATH`, or
`--linker=<path>`) with the C library instead. Use it to link static C
libraries, or code that still uses `Standard.C`.

## Projects: `lilac.toml`

A folder with a `lilac.toml` is a project. `lilac build`, `check`,
`emit-ir` and `emit-llvm` read it when given the folder, or when run in it
with no argument, so they all build and check the same program:

```toml
[project]
name = "hello"
root = "src"
usings = ["Standard", "Standard.Io as Io"]

[build]
mode = "release"
target = "host"
stack-traces = true
dir = "build"

[libraries]
Standard = { bundled = true }
Util = "vendor/Util"
Json = { path = "../json/lib" }

[link]
libc = true
linker = "clang"
args = ["-lm", "vendor/libgreet.a"]
```

| Setting | Value | Default | Flag |
| --- | --- | --- | --- |
| `project.name` | letters, digits, `-`, `_`, `.` | the folder's name | none |
| `project.root` | the folder holding the code | `"."` | none |
| `project.usings` | `using`s every project file has: `"A.B"` or `"A.B as Name"` | `[]` | none |
| `build.mode` | `"debug"`, `"release"`, `"release-small"` | `"debug"` | `--mode=`, `--release` |
| `build.target` | a triple, or `"host"` | `"host"` | `--target=` |
| `build.stack-traces` | `true` or `false` | on in debug builds only | `--stack-traces=` |
| `build.notes` | files that say what they do as they run, by calling the program's `@note`, such as `"Enemies/bat.lilac"` | `[]` | `--notes=` |
| `build.dir` | where builds go | `"build"` | `--build-dir=` |
| `build.emit` | `"program"`, `"library"` (a shared library showing only its `export`s), `"object"` | `"program"` | `--emit=` |
| `build.code-model` | `"small"`, `"kernel"`, `"medium"`, `"large"` | the target's | `--code-model=` |
| `build.cpu` | the oldest processor it runs on: `"baseline"`, `"native"` or a name such as `"x86-64-v3"` | `"baseline"` | `--cpu=` |
| `libraries.<Name>` | `"folder"`, `{ path = "folder" }` or `{ bundled = true }` | none | `--lib=Name=dir` |
| `link.libc` | `true` or `false` | `false` | `--libc[=on\|off]` |
| `link.linker` | a program on `PATH`, or a path | `LILAC_LINKER`, else `cc` or `clang` | `--linker=` |
| `link.args` | an array of strings | `[]` | `--link-arg=` |
| `link.natvis` | how Windows debuggers show the types declared here: a `.natvis` file, put in the PDB | none |  |
| `link.script` | a linker script, for ELF targets | none | `--link-script=` |
| `link.entry` | the symbol the program starts at | `.lilac.native_entry` | `--link-entry=` |

- **Flags win, for one run.** A flag beats the manifest, and the manifest
  beats the default. `--lib=Name=dir` replaces the manifest's `Name`,
  `--link-arg=`s come after `link.args`, and the linker is `--linker=`,
  then `LILAC_LINKER`, then `link.linker`.
- **Paths** in the manifest are relative to its folder. In a double-quoted
  TOML string `\` starts an escape, so write Windows paths with `/` or in
  single quotes (`'C:\libs\Util'`). The linker runs in the manifest's
  folder, so `link.args` paths are relative to it too.
- **Global `using`s.** Each of `project.usings` is in every file of the
  project, after the file's own `using`s; a mounted library's files do not
  get them. A file's own declarations and aliases come first: a global
  alias yields to a name the file declares or reaches.
- **Bundled libraries.** `Standard = { bundled = true }` mounts the
  `Standard` installed with Lilac (`lib/Standard`, or the folder
  `LILAC_LIB_DIR` names), so the manifest holds no path on your machine,
  and the library always matches the compiler.
- A file argument reads no manifest, and nothing searches parent folders.
  A folder below the project's root with its own `lilac.toml` is another
  project and is not loaded.
- A mistake in the manifest is an error (`E075` for TOML Lilac does not
  read, `E076` for an unknown setting or a wrong value), and nothing
  builds until it is fixed.

`lilac run` builds the program, then runs it with the arguments after
`--` (`lilac run -- input.txt`), and exits with its code.

`lilac profile` builds the program in release mode, runs it and says where
its time went, with `--live` while it runs. After a change, `lilac profile --compare` says whether it
made the program quicker ([chapter 14](docs/book/14-building.md)).

## iOS apps

With an iOS target (`aarch64-apple-ios`, or `aarch64-apple-ios-simulator`
and `x86_64-apple-ios-simulator` for the Simulator), `lilac build` makes
an app, `build/<triple>/debug/<name>.app`, on a Mac with Xcode:

1. It links against Xcode's SDK (`SDKROOT`, else `xcrun`).
2. It writes `Info.plist` and compiles the icon (`actool`).
3. It copies in the resources and the embedded frameworks.
4. It signs the app: ad hoc for the Simulator, else with your
   development certificate, the provisioning profile Xcode installed for
   the bundle identifier, and that profile's entitlements.

`lilac run` installs the app and launches it, in the Simulator (booting
one if needed) or on the connected device, and shows its output.
`[ios]` in `lilac.toml` describes the app:

```toml
[ios]
bundle-id = "com.example.game"
display-name = "Game"
icon = "icon.png"
resources = ["assets"]
frameworks = ["UIKit", "Metal"]
link-args = ["sdl/{sdk}/libSDL3.a", "-ObjC"]
team = "ABCDE12345"
```

| Setting | Value | Default |
| --- | --- | --- |
| `ios.bundle-id` | reverse-DNS, such as `"com.example.game"` | none: an iOS build needs one |
| `ios.display-name` | the name under the icon | the program's name |
| `ios.version`, `ios.build-number` | `"1.2"`, `"7"` | `"1.0"`, `"1"` |
| `ios.minimum-version` | the oldest iOS it runs on | `"15.0"` |
| `ios.devices` | `"iphone"`, `"ipad"` or `"universal"` | `"universal"` |
| `ios.orientations` | `"landscape"`, `"portrait"`, `"portrait-upside-down"` | `["landscape"]` |
| `ios.icon` | a 1024x1024 PNG | none |
| `ios.resources` | files and folders copied into the app | `[]` |
| `ios.frameworks` | system frameworks to link | `[]` |
| `ios.embed` | frameworks and dylibs copied into `Frameworks/` and signed | `[]` |
| `ios.link-args` | more linker arguments; `{sdk}` is `iphoneos` or `iphonesimulator` | `[]` |
| `ios.team` | the signing team's ID | none |
| `ios.identity` | the signing certificate | `"Apple Development"` |
| `ios.profile`, `ios.entitlements` | files of your own | the installed profile, and its entitlements |
| `ios.info` | more `Info.plist` keys, such as `NSCameraUsageDescription = "why"`: text, `true`/`false` or a list of text | `{}` |
| `ios.device` | the device or Simulator `lilac run` uses (`--device=`) | the one connected, or a booted Simulator |

`examples/ios` is an SDL3 game that runs on both, step by step.

## Testing a program

A `test` block is a named piece of code that `lilac test` runs; it passes
when it returns and fails when it panics. `Standard.Testing` has the
expectations:

```lilac
using Standard
using Standard.Testing

test "adding two numbers" {
    x: Int32 = 1
    expect_equal[Int32](x + 2, 3)
}
```

```bash
lilac test --filter=adding
```

`lilac test [<file-or-dir>]` builds the program's tests (no `main`
needed; `lilac build` leaves them out) with `lilac build`'s options, runs
each in its own process, in parallel, and prints each result, the output
of every failure and a summary; it exits 1 when one fails. `--filter=TEXT`
(repeatable) runs only the tests whose name or namespace contains a
`TEXT`. A test that passed is skipped while nothing it reaches changes,
nor any file or folder it looks at,
unless it reads something else outside the program (a clock, the
environment, C): the summary counts the skipped ones, `--all` runs them too,
and `--timings` lists why the others run. A test
can try made-up inputs (`Testing.for_any`): `--seed=N` picks others and `--inputs=N` so many. Tests of mounted libraries are not run. `Standard`'s own tests
are `tests/standard`.

## Checking a program

`lilac check [<file-or-dir>]` reports errors without building, and takes the
same `-q`, `--timings` and `--lib=` flags. Every error has a code; `lilac
explain <code>` prints its page:

```bash
lilac explain E042
```

`lilac fix [<file-or-dir>]` makes every fix the compiler is sure of: a missing `ref`,
the `using` of a name that only one namespace has, a keyword's old name (`object`,
`enum`, `lent`), and a few other slips of the pen. It compiles again after each round, since one error hides
others, prints a line for each fix, then the errors that are left for you. A guess ("did you
mean ...?") and a fix that gives something up (`as`, `@move`, `unsafe`) are never made.

- `--check` writes nothing: it shows what would be done, and exits 1 when there is anything,
  or an error is left.
- Only the project's own files change, never a mounted library's; given a file, only that
  one. A file keeps its line endings, and is written whole or not at all.
- If the fixes leave more errors than there were, they are taken back.
- What a library renamed is followed too, when its `lilac.toml` says so (below).

Commit first, so you can look at what changed.

`lilac fmt [<file-or-dir>]` lays out code in the one style there is, and has no settings:
one statement on a line, blank lines around blocks, lines of at most 100 characters. It prints
each file it changes with the first line that does.

- `--check` writes nothing: it names what would change, and exits 1 when there is anything.
- White space changes, a comma that a line break makes needless (or its lack needed), and the place of a
  comment that is too long for its line. Each file is read again before it is written,
  and left alone unless it is the same program.
- A file that doesn't parse is left alone, with its error, and so is one whose first line starts with
  `// Generated by`.
- Build folders, mounted libraries and projects inside the project are not its files.

`lilac calls <from> <to> [<file-or-dir>]` prints every way one function
reaches another, such as from a game's `draw` to `List.add`. Calls through
function values are listed, not followed.

`lilac report <what> [<file-or-dir>]` lists places worth a look now and then, none of
them a mistake: `matches` that leave variants out with no `else`, `unsafe` places whose
safety rests on who wrote them, and `copies` that run an `@on_copy`, with the moves
nobody wrote. It lists the project's own; `--verbose` adds the libraries'.
