# 1. Getting started

In this chapter you will install Lilac, write the classic first program,
and learn the two commands you will use every day: `lilac init` and
`lilac run`.

## Installing Lilac

Lilac comes as a single folder. It needs nothing else on your machine: no C
compiler, no SDK, no C library. Inside the folder you will find:

```text
bin/lilac          the compiler
bin/lilac-lsp      the language server, for editors
lib/lilac/         the linker Lilac uses
lib/Standard/      the standard library
templates/project/ what `lilac init` copies into a new project
```

Unzip it anywhere and add its `bin` folder to your `PATH`. Check that it
works by opening a terminal and typing:

```bash
lilac help
```

If you see a list of commands, you are ready. (If you are building Lilac
from source, the repository's `README.md` explains how to make this folder
with `scripts/package.sh`.)

### An editor

Lilac has a language server, `lilac-lsp`, and a VS Code extension in
`editors/vscode`. With it your editor shows errors as you type, completes
names after a `.`, and shows the documentation of whatever is under the
cursor. It is worth setting up, but nothing in this book needs it.

## Hello, world!

Make a new project:

```bash
lilac init hello
cd hello
```

`lilac init` created two files:

```text
hello/
  lilac.toml       the project's settings
  src/
    main.lilac     the program
```

Open `src/main.lilac`. It already holds the first program:

```lilac
main: function () nothing {
    print_line("Hello, world!")
}
```

Run it:

```bash
lilac run
```

After a few lines about the build, the program prints:

```text
Hello, world!
```

Congratulations, you have written a Lilac program!

`lilac run` compiles the project, then starts it. The program itself is
`build/debug/hello` (`hello.exe` on Windows), a file you can also run
directly or give to someone. `lilac build` makes it without running it.

## What's in the program

Let's look at it line by line.

```lilac,ignore
main: function () nothing {
```

This declares `main`. Almost everything in Lilac is declared the same way:
a **name**, a **colon**, then **what it is**. Here `main` is a `function`
that takes no parameters `()` and gives back `nothing`. Every program starts
in `main`.

The body of the function goes between `{` and `}`.

```lilac
    print_line("Hello, world!")
```

This calls the function `print_line` with the text `"Hello, world!"`.
`print_line` prints its text followed by a new line. There is also `print`,
which doesn't add the new line.

Where does `print_line` come from? Lilac code lives in *namespaces*.
`Standard` is the standard library, and `Standard.Io` is its part for input
and output: printing, reading lines, files. A file says `using Standard.Io`
to use the names in it directly, so it can write `print_line` instead of
`Standard.Io.print_line`. Your new project says it for every file, in
`lilac.toml`.

Notice there are no semicolons: each statement is on its own line.

## The project file

`lilac.toml` holds the project's settings. The template writes out every
setting with its default and a comment, so you can read it to learn what
can be changed. The important lines are:

```toml
[project]
name = "hello"
root = "src"
usings = ["Standard", "Standard.Io", "Standard.Collections"]

[libraries]
Standard = { bundled = true }
```

`name` is the program's name and `root` is the folder holding the code.
`usings` are the namespaces every file uses without saying so, and
`[libraries]` says the project uses the standard library that came with
Lilac. Chapter 7 covers the rest.

## Compiling a single file

You don't always need a project. `lilac run` also takes a single file:

```bash
lilac run hello.lilac
```

A lone file has no `lilac.toml`, so it has no `usings` and no
`[libraries]` either. It writes its own `using Standard.Io` at the top, and
you tell `lilac` where the standard library is with `--lib`:

```bash
lilac run hello.lilac --lib=Standard=path/to/lilac/lib/Standard
```

The rest of the book uses projects, because they need no extra flags. Its
listings still start with their `using`s, so that each one is complete on
its own. In your project you may leave out the three it already has.

## When things go wrong

Let's make a mistake on purpose. Change `print_line` to `print_lime` and
run it again:

```lilac,fails
// does not compile
main: function () nothing {
    print_lime("Hello, world!")
}
```

```text
error[E021]: unresolved name `print_lime`
 --> main.lilac:3:5
  |
3 |     print_lime("Hello, world!")
  |     ^^^^^^^^^^ not a local, item, or intrinsic
  |
  = help: did you mean `print_line`?
```

Lilac's errors say where the problem is (`main.lilac`, line 3, column 5),
what it is, and often how to fix it. Each error has a code like `E021`;
`lilac explain E021` prints a longer explanation with examples. Appendix B
has more on reading errors.

## Summary

- `lilac init name` makes a project; `lilac run` compiles it into
  `build/debug/` and runs it, and `lilac build` only compiles.
- Declarations look like `name: what-it-is`.
- `main` is where the program starts.
- `using Standard.Io` brings in `print_line` and friends.

Next, let's write a real program.
