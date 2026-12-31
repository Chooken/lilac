# Command line options

> **Agreed** (2027-01-01), as step 35.1 of the [roadmap](roadmap.md): help from `///`, `UNNAMED` and `LETTERS`, and the name
> `CommandLine`. Built, but for what "Left open" says.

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
`smaller --help` says what there is.
```

- **The type says the rest.** `Bool` is there or not. `Optional` may be left out. A `List` takes several. Numbers are
  checked. An `either` without payloads is one of its names. Any type with a function `parse` works.
- **`DEFAULT`** is what is left out, as in `Json.load`. In a type without one, whatever isn't a `Bool`, an `Optional` or a
  `List` has to be given.
- **`UNNAMED`** are the fields given without a name, in order. **`LETTERS`** are the short ones. A name in there that no field has is
  a mistake of the program, and panics at every start, whatever was typed. Tried as an error when compiling: the constant evaluator
  can't read a text, not even how long one is.
- **`read`** shows help and errors and ends the program. `parse[Options](arguments)` does neither and fails with a
  `CommandLineError`, for tests and for whoever wants to say it differently.

**Commands** are an either, so a `match` says what each one does:

```lilac
Command: either {
    /// Builds the program.
    Build: BuildOptions
    /// Builds it and runs it.
    Run: RunOptions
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

## What was decided on the way

| Case | Here |
|---|---|
| A private field | An error when compiling (`E031`): nobody could fill it |
| A type that no text can be | An error when compiling, which names the field and says what function it needs |
| An `either` with something in a variant, as an option | An error when compiling. It is for commands only |
| Two fields with one letter, a letter that isn't one, a field called `help` | A panic at once, as for a name that isn't there. For a program with commands, those of all commands |
| A `List` in `UNNAMED` that isn't the last | A panic at once. So `cp a b c to` is one list, whose last one the program takes |
| An option given twice | An error, as in clap. Python takes the last one, which hides a mistake. Turning the same thing on twice does no harm |
| `--output=`, or an empty argument | An empty text. A number says that there is none |
| A value that isn't UTF-8 | An error. `Process.arguments` puts U+FFFD there, and a file by that name wouldn't be found, or would be another one. So a real U+FFFD is refused too |
| `--output -5` | An error: only an option that takes a number takes that. `--output=-5` means it |
| `-` alone | A value, since many programs mean standard input by it |
| `-output=a` | An error with "did you mean `--output`?". By POSIX it would be `-o` with `utput=a` |
| A `Bool` that is `true` in `DEFAULT` | `--no-colors` turns it off, and so does its letter. The help shows `--no-colors` |
| `--help` with a mistake beside it | The help. Whoever asks for it may well have a mistake in the rest |
| An option before its command | It belongs to the command. When two commands mean something else by it, one with a value and one without, it has to stand after the command |
| No terminal | 100 columns, so that a file doesn't depend on who made it |
| A narrow terminal | Below 30 columns of room beside the options, what they do stands under them. A word is never broken |
| What of a comment is shown | All of the type's. Of a field and a command the first paragraph, so the rest can be for whoever reads the code |
| Wide letters | Chinese, Japanese, Korean and pictures count as two columns, by their first byte. `Terminal.width` is exact, but its tables are larger than all of this |

## What it costs

Windows x86-64, 2027-01-01. The example above against a program that has a number, a list and the same line of output, and reads its arguments with no names:

| | Without | With | Difference |
|---|---|---|---|
| Release | 62,976 bytes | 142,848 bytes | 78 KiB |
| Release-Small | 54,272 bytes | 115,200 bytes | 60 KiB |
| Compiling in Debug | 0.76 s | 0.92 s | 0.16 s |
| Compiling in Release | 1.21 s | 2.23 s | 1.0 s |

- **`argh`'s 38 KiB isn't reached.** The library's own functions are 42 KB in Release-Small and 66 KB in Release, and the rest is what they use of `List` and
  `String`. Marking what only makes errors with `@unlikely()` took 1 KB off, and wasn't worth the lines.
- **Texts are compared by bytes** in there. With `==` it was 116 KB more in Release, since that needs Unicode's tables. A program that compares a text itself has them anyway: the same options read by
  hand with `remove_prefix` and `==` are 182,784 bytes, more than with the library.
- **Compiling in Release** is nearly all LLVM's time, for a program of one part. One with three commands and seven more fields takes as long.
- `lilac profile`'s tool grew from 2,242,560 bytes to 2,354,176, and lost 30 lines. It has a help now.

## Left open

- **One option that has to be given, among others with a default.** `DEFAULT` says all or nothing, so `lilac profile`'s tool still checks for `folder` itself. A
  constant `REQUIRED: String => "folder"` would do it.
- **Options that all commands have** stand in each one's structure. A field that is a structure of options itself could be shared.
- **The words of the help are English.**
- Completion for shells, options from environment variables, `--version`, and options that exclude each other.

`lilac`'s own flags are its large test, in the compiler written in Lilac.

[clap]: https://docs.rs/clap/latest/clap/_derive/index.html
[swift]: https://github.com/apple/swift-argument-parser/tree/main/Sources/ArgumentParser/Documentation.docc/Articles
[clig]: https://clig.dev/
[posix]: https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap12.html
[rosetta]: https://github.com/rosetta-rs/argparse-rosetta-rs
[gnu]: https://www.gnu.org/software/libc/manual/html_node/Argument-Syntax.html
[optique]: https://github.com/dahlia/optique
