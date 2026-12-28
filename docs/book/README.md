# The Lilac Programming Language

Welcome! This book teaches you Lilac from the very first program. It is
written for people who have never used Lilac, and it doesn't assume you know
a systems language like C or Rust. If you have written a little code in any
language, you have all you need.

Lilac is a compiled language. You write `.lilac` files, the `lilac` tool
turns them into a program for your computer, and that program runs on its
own: no interpreter, no runtime to install. Lilac programs are fast and
small, and the language checks a lot of your work before the program ever
runs.

The book is in three parts:

- **Part one: the friendly parts.** Chapters 1 to 12 use the standard
  library (`Standard`) for everything: printing, reading input, text, lists,
  files, errors and tests. You will build a guessing game and a small
  search tool along the way.
- **Part two: going further.** Chapters 13 to 18 cover function values,
  build settings, how memory works, threads, the terminal, and the vectors of
  games.
- **Part three: under the hood.** Chapter 19 is where the raw machine
  types, compiler intrinsics and C interop live. You don't need any of it
  to write useful programs, and it comes last on purpose.

## Contents

1. [Getting started](01-getting-started.md)
2. [Programming a guessing game](02-guessing-game.md)
3. [Common programming concepts](03-common-concepts.md)
4. [Ownership: copies, moves and references](04-ownership.md)
5. [Structures](05-structures.md)
6. [Eithers and `match`](06-eithers.md)
7. [Projects, folders and namespaces](07-projects.md)
8. [Collections: lists, strings, maps and sets](08-collections.md)
9. [Errors](09-errors.md)
10. [Generics and hooks](10-generics-and-hooks.md)
11. [Writing tests](11-testing.md)
12. [Project: a search tool](12-search-tool.md)
13. [Function values](13-function-values.md)
14. [Building and shipping](14-building.md)
15. [Memory in depth](15-memory.md)
16. [Threads](16-threads.md)
17. [The terminal](17-terminal.md)
18. [Vectors and movement](18-vectors.md)
19. [Under the hood](19-under-the-hood.md)

Appendices:

- [A: Keywords, operators and hooks](appendix-a-reference.md)
- [B: Reading compiler errors](appendix-b-errors.md)

## How to read the code in this book

Every complete program in this book (every listing with a `main` function)
compiles and runs with the Lilac in this repository. When a listing is meant
to fail, it starts with the comment `// does not compile`, and the text
shows you the error you will see.

When the book shows output, it looks like this:

```text
Hello, world!
```
