# Command line options

> **Agreed** (2027-01-01), as step 35.1 of the [roadmap](roadmap.md): help from `///`, `UNNAMED` and `LETTERS`, and the name
> `CommandLine`. The compiler's part is built.

A program says which options it takes, and gets them as an ordinary value: checked, with help and good errors. It is what
the docs and the book show. `main` takes nothing, and `Process.arguments()` stays for whoever wants the raw text (decided).

**Limits.** No new syntax. No name of `Standard` in the compiler. A mistake of the user is a sentence, never a panic. It
works without a C library, on every system, and a program that doesn't use it has none of it.

## What others do

Read: clap's [reference][clap], ArgumentParser's [articles][swift] on declaring and on help, the
[Command Line Interface Guidelines][clig] on arguments and commands, [POSIX, chapter 12][posix], and the
[measurements of Rust's parsers][rosetta]. Only as a search told of it: [GNU's rules][gnu], [Optique][optique].

| Way | Who | Good | Bad |
|---|---|---|---|
| A structure says it, with marks on the fields | clap's `derive` (Rust), ArgumentParser (Swift) | Typed, nothing said twice, help from the comments (Rust) | Marks with a language of their own. clap adds about 600 KiB, which `argh` does in 38 |
| Calls build it (`add_option("width", …)`) | Python's `argparse`, clap's builder | No language feature | Names twice, values without types until they are read |
| Parsers put together | Optique (TypeScript), bpaf (Rust) | Says which options exclude each other, in types | Hard to read for a beginner |
| A loop over the arguments | `lexopt`, and our own `lilac` | Small | No help, and each program does it a bit differently |

Nothing newer was found that measures how people get on with one or another: one search for papers of 2024 and 2025 gave
guides, not studies.

**The first way fits:** `@build` and `@fields` make a structure from anything already, as `Json.load` does.

## What goes wrong with them

| Fault | Here |
|---|---|
| `--foo` works before a command and not after it | It works in both places |
| `--wid` for `--width` works until there is `--widget` (GNU allows it) | Not allowed. The error says "did you mean `--width`?" |
| `-5` is taken for an option | It is a number where a number is wanted |
| A file is called `-x` | After `--` nothing is an option |
| `--output --quiet` takes `--quiet` as the name of a file | An error. `--output=--quiet` means it |
| Help goes to standard error, or an error exits with 0 | Help: standard output, 0. An error: standard error, 2 |
| A password is an option, and everyone sees it in the list of processes | The docs say so |

## How it looks

```lilac
/// Makes pictures smaller.
Options: structure {
    /// The pictures to make smaller.
    pictures: List[String]
    /// How wide they are at most, in pixels.
    width: Int
    /// The folder they go to. Beside the old ones when it is left out.
    output: Optional[String]
    /// Says nothing while it works.
    quiet: Bool

    DEFAULT: Options =>
        Options { pictures = List[String].new(), width = 800, output = .None, quiet = false }

    UNNAMED: String => "pictures"
    LETTERS: String => "w -> width, o -> output"
}

main: function () nothing {
    options: Options = CommandLine.read[Options]()
    …
}
```

```text
$ smaller --help
Makes pictures smaller.

Usage: smaller [options] <pictures>...

  <pictures>...          The pictures to make smaller.

Options:
  -w, --width <number>   How wide they are at most, in pixels. [800]
  -o, --output <text>    The folder they go to. Beside the old ones when it is left out.
      --quiet            Says nothing while it works.
  -h, --help             Shows this.

$ smaller --widht=300 cat.png
error: there is no option `--widht`. Did you mean `--width`?
`smaller --help` says which there are.
```

- **The type says the rest.** `Bool` is there or not. `Optional` may be left out. A `List` takes several. Numbers are
  checked. An `either` without payloads is one of its names. Any type with a function `parse` works.
- **`DEFAULT`** is what is left out, as in `Json.load`. In a type without one, whatever isn't a `Bool`, an `Optional` or a
  `List` has to be given.
- **`UNNAMED`** are the fields given without a name, in order. **`LETTERS`** are the short ones. A name in there that no field has is
  a mistake of the program. Whether that can be an error when compiling has to be tried.
- **`read`** shows help and errors and ends the program. `parse[Options](arguments)` does neither and fails with a
  `CommandLineError`, for tests and for whoever wants to say it differently.

**Commands** are an either, so a `match` says what each one does:

```lilac
Command: either {
    /// Builds the program.
    Build(BuildOptions)
    /// Builds it and runs it.
    Run(RunOptions)
}

match CommandLine.read[Command]() {
    .Build -> options: BuildOptions => build(options)
    .Run -> options: RunOptions => run(options)
}
```

**What belongs to another program**, as in `lilac run -- <arguments>`, goes to a field of the type `CommandLine.Rest`.

## What the compiler needs

**The help is what `///` says.** Until now no program could read its own docs. Built: `@type_doc(T)`, `@field_doc(T, index)` and
`@variant_doc(T, index)`, each a constant (SPEC, "Comments as text"). They name no library, and only the texts asked for are in the program.
Without them every text stands in the structure a second time, or the help has none.

- **A field's number** is its place among those that `@fields` walks from the same code. So a visitor that counts its calls has the right text,
  and a private field that can't be reached doesn't shift the others.
- **The text is as it was written**, without `///` and one space, with `\n` between lines on every system. clap joins the lines of a paragraph and takes
  the last period away; that is for the library to decide, so the compiler doesn't.
- **A comment is now part of the program that reads it.** `lilac build --watch` checked only functions' blocks again after an edit, and took
  another comment for nothing: now it compares them too, for a program that reads one. The others were right already, since they go by
  a file's whole text (`unchanged.rs`, `@builtin.Build.fingerprint`) or by the constants in the program (`kept.rs`, `test_inputs.rs`), and
  `lilac fmt` changes no comment. Each has a test.

## Later

Completion for shells, options from environment variables, and options that exclude each other (an either as a field may do for that).

## Done when

`tools/profile` reads its options with it, tests have each row of "What goes wrong", and what it adds to a program is measured: `argh`'s
38 KiB is the goal. `lilac`'s own flags are its large test, in the compiler written in Lilac.

[clap]: https://docs.rs/clap/latest/clap/_derive/index.html
[swift]: https://github.com/apple/swift-argument-parser/tree/main/Sources/ArgumentParser/Documentation.docc/Articles
[clig]: https://clig.dev/
[posix]: https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap12.html
[rosetta]: https://github.com/rosetta-rs/argparse-rosetta-rs
[gnu]: https://www.gnu.org/software/libc/manual/html_node/Argument-Syntax.html
[optique]: https://github.com/dahlia/optique
