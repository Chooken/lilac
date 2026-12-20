# 12. Project: a search tool

Time to put the last few chapters together. We'll build `seek`, a small
tool that finds the lines of a file that contain some text, like the
classic `grep`. Along the way we'll split the program into a namespace,
handle failures properly, and write the search itself test first.

Here's how it will look when it's done:

```text
$ seek to poem.txt --ignore-case
Are you nobody, too?
How dreary to be somebody!
To tell your name the livelong day
To an admiring bog!
```

The words after the program's name are its **command-line arguments**.

## Setting up

```text
$ lilac init seek
$ cd seek
```

Edit `lilac.toml` so every file gets `Standard` and `Standard.Io`:

```toml
[project]
name = "seek"
root = "src"
usings = ["Standard", "Standard.Io"]
```

And put a file to search next to `lilac.toml`, `poem.txt`:

```text
I'm nobody! Who are you?
Are you nobody, too?
Then there's a pair of us - don't tell!
They'd banish us, you know.

How dreary to be somebody!
How public, like a frog
To tell your name the livelong day
To an admiring bog!
```

## Planning the parts

`main` should be short: it's the hardest function to test, since it talks
to the world outside. We'll put everything else in a namespace, `Search`, in the
folder `src/Search`:

- `config.lilac`: a `Config` structure holding what the user asked for,
  and the code that reads it from the arguments.
- `search.lilac`: `run`, which reads the file and prints the matches, and
  `search`, which finds the matching lines. `search` doesn't print or read
  anything, so it's easy to test.

## Reading the arguments

`Process.arguments()` gives a program its arguments as a `List[String]`,
without the program's own name. Instead of calling it from `Config`, we let
`Config` take any list, so a test can pass one of its own.

`src/Search/config.lilac`:

```lilac
using Standard.Collections
using Standard.Testing

Config: structure {
    query: String
    path: String
    ignore_case: Bool

    from_arguments: function (arguments: readonly List[String]) config: Config else nothing {
        config = Config { query = "", path = "", ignore_case = false }
        words: List[String] = List[String].new()
        view: MemoryView[String] = arguments.view()
        loop if view.next() -> argument: String {
            if argument == "--ignore-case" {
                config.ignore_case = true
            } else {
                words.add(argument)
            }
        }
        if words.get_count() != 2 {
            fail
        }
        config.query = words.get(0)
        config.path = words.get(1)
    }
}
```

`--ignore-case` may come anywhere, so each argument is either that or one
of the words. There must be exactly two: what to look for and where. With
any other number there's nothing sensible to do, so `from_arguments` fails,
with no failure outs: `else nothing`.

Grouping the three settings in one structure means the rest of the program
passes around one `Config` instead of three loose values, and adding a
fourth setting later changes one type, not every function.

Two tests, in the same file:

```lilac
test "the words are the query and the path" {
    arguments: List[String] = List[String].new()
    arguments.add("frog")
    arguments.add("--ignore-case")
    arguments.add("poem.txt")
    config: Config = Config.from_arguments(arguments) else {
        @panic("two words are enough")
    }
    expect_text($"{config.query}", "frog")
    expect_text($"{config.path}", "poem.txt")
    expect(config.ignore_case)
}

test "a missing path fails" {
    arguments: List[String] = List[String].new()
    arguments.add("frog")
    if Config.from_arguments(arguments) {
        @panic("there is no path")
    }
}
```

## Searching, test first

Before writing `search`, let's write down what it should do, as a test.
`src/Search/search.lilac`:

```lilac
using Standard.Collections
using Standard.Testing

search: function (query: readonly String, contents: readonly String) results: List[String] {
    results = List[String].new()
}

test "one result" {
    query: String = "duct"
    contents: String = "Rust:\nsafe, fast, productive.\nPick three."
    found: List[String] = search(query, contents)
    expect_equal[Int](found.get_count(), 1)
    expect_text($"{found.get(0)}", "safe, fast, productive.")
}
```

`search` returns an empty list for now, so the test should fail:

```text
$ lilac test
Search test "the words are the query and the path" ... ok
Search test "a missing path fails" ... ok
Search test "one result" ... FAILED

failures:

---- Search test "one result" at Search/search.lilac:9:6 ----
panic: expected 1, found 0
...
```

Good: the test checks something. Now make it pass:

```lilac
search: function (query: readonly String, contents: readonly String) results: List[String] {
    results = List[String].new()
    lines: List[String] = contents.lines()
    view: MemoryView[String] = lines.view()
    loop if view.next() -> line: String {
        if line.contains(query) {
            results.add(line)
        }
    }
}
```

```text
$ lilac test
Search test "the words are the query and the path" ... ok
Search test "a missing path fails" ... ok
Search test "one result" ... ok

test result: ok. 3 passed; 0 failed; 0 filtered out
```

`lines()` splits the text into lines, and we keep each line that
`contains` the query. The query and the contents are `readonly String`s:
`search` only reads them, so they're never copied, and the caller passes
its strings as they are.

## Running the search

Still in `search.lilac`, `run` puts the pieces together:

```lilac
run: function (config: readonly Config) nothing else error: Error {
    contents: String = read_file(config.path) else -> why: Error {
        error = why
        fail
    }
    matches: List[String] = search(config.query, contents)
    view: MemoryView[String] = matches.view()
    loop if view.next() -> line: String {
        print_line(line)
    }
}
```

`run` can fail the same way `read_file` can, so it passes the `Error` on.
It doesn't decide what to tell the user; that's `main`'s job.

`src/main.lilac`:

```lilac,ignore
using Standard.Process as Process
using Search

main: function () nothing {
    config: Config = Config.from_arguments(Process.arguments()) else {
        print_error_line("usage: seek <text> <file> [--ignore-case]")
        Process.exit(1)
        return
    }
    run(config) else -> why: Error {
        print_error_line($"couldn't read {config.path}: {why}")
        Process.exit(1)
        return
    }
}
```

When something goes wrong, `main` prints a message to the error output
and exits with code 1, the convention for "this didn't work". (Lilac
doesn't know that `Process.exit` never comes back, so the guard still
ends with a `return`.)

```text
$ lilac build
$ build/debug/seek frog poem.txt
How public, like a frog

$ build/debug/seek frog nope.txt
couldn't read nope.txt: not found

$ build/debug/seek
usage: seek <text> <file> [--ignore-case]
```

Arguments are split at spaces; quotes keep one together:
`seek "How dreary" poem.txt`. `lilac run -- frog poem.txt` builds and runs
in one step, and passes on what comes after `--`.

## Ignoring case

Last, the `ignore_case` setting. First the tests: searching for `duct`
shouldn't find `Duct`, and searching for `rUsT` while ignoring case should
find both `Rust` and `Trust`.

```lilac
test "case sensitive" {
    query: String = "duct"
    contents: String = "Rust:\nsafe, fast, productive.\nPick three.\nDuct tape."
    found: List[String] = search(query, contents)
    expect_equal[Int](found.get_count(), 1)
}

test "case insensitive" {
    query: String = "rUsT"
    contents: String = "Rust:\nsafe, fast, productive.\nPick three.\nTrust me."
    found: List[String] = search_case_insensitive(query, contents)
    expect_equal[Int](found.get_count(), 2)
    expect_text($"{found.get(1)}", "Trust me.")
}
```

The plan is to lowercase both the query and each line, then compare.
`Standard` doesn't have a lowercase function yet, so we write a small one
that handles the letters A to Z. It walks the string's scalars and shifts
each capital letter down to its lowercase partner, which in Unicode is 32
places further on:

```lilac
search_case_insensitive: function (query: readonly String, contents: readonly String) results: List[String] {
    results = List[String].new()
    lowered: String = lowercase(query)
    lines: List[String] = contents.lines()
    view: MemoryView[String] = lines.view()
    loop if view.next() -> line: String {
        if lowercase(line).contains(lowered) {
            results.add(line)
        }
    }
}

private {
    lowercase: function (text: readonly String) result: String {
        result = ""
        scalars: StringScalarView = text.scalars()
        loop if scalars.next() -> scalar: Scalar {
            if scalar >= 'A' and scalar <= 'Z' {
                lower: Scalar = Scalar.from(scalar.value() + 32) else {
                    @panic("a letter's lowercase is always a scalar")
                }
                result.add($"{lower}")
            } else {
                result.add($"{scalar}")
            }
        }
    }
}
```

`Scalar.from` fails for numbers that aren't Unicode scalars. We know
`a` to `z` are, so failing here would be a bug in our program: a panic.

Finally, `run` picks the search by the setting, with an `if` value:

```lilac
    matches: List[String] = if config.ignore_case
        then search_case_insensitive(config.query, contents)
        else search(config.query, contents)
```

```text
$ lilac test
Search test "the words are the query and the path" ... ok
Search test "a missing path fails" ... ok
Search test "one result" ... ok
Search test "case sensitive" ... ok
Search test "case insensitive" ... ok

test result: ok. 5 passed; 0 failed; 0 filtered out
$ lilac build
$ build/debug/seek to poem.txt --ignore-case
Are you nobody, too?
How dreary to be somebody!
To tell your name the livelong day
To an admiring bog!
```

## What we did

- `main` only talks to the world outside and decides the exit code.
- The settings travel together as one `Config`.
- `run` passes failures on; `main` reports them.
- `search` is pure (it only computes), so its tests are short and run
  fast, and we wrote them before the code.

Some ideas to try on your own: count the matches and print the count at
the end; print each match with its line number; take several files and
search each one.
