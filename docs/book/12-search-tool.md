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
        loop if view.next() -> argument: readonly String {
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
    expect_equal(found.get_count(), 1)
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
    lines: StringLineView = contents.line_view()

    loop if lines.next() -> line: StringView {
        if line.contains(query) {
            results.add(line.to_string())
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

`line_view()` walks the lines of `contents`. Each `StringView` borrows
its text from the file contents. A line that misses the query costs no
copy. For a match, `to_string()` gives the result list its own copy, so
the results can live longer than `contents` does.

## Running the search

Still in `search.lilac`, `run` puts the pieces together:

```lilac
run: function (config: readonly Config) nothing else error: Error {
    contents: String = read_file(config.path) else fail
    matches: List[String] = search(config.query, contents)
    view: MemoryView[String] = matches.view()
    loop if view.next() -> line: readonly String {
        print_line(line)
    }
}
```

`run` can fail the same way `read_file` can, so `else fail` passes the `Error` on.
It doesn't decide what to tell the user; that's `main`'s job.

`src/main.lilac`:

```lilac,ignore
using Standard.Process as Process
using Search

main: function () nothing {
    config: Config = Config.from_arguments(Process.arguments()) else {
        print_error_line("usage: seek <text> <file> [--ignore-case]")
        Process.exit(1)
    }
    run(config) else -> why: Error {
        print_error_line($"couldn't read {config.path}: {why}")
        Process.exit(1)
    }
}
```

When something goes wrong, `main` prints a message to the error output
and exits with code 1, the convention for "this didn't work".
`Process.exit` never comes back, so the guards need no `return`.

```text
$ lilac run -q -- frog poem.txt
How public, like a frog

$ lilac run -q -- frog nope.txt
couldn't read nope.txt: not found

$ lilac run -q
usage: seek <text> <file> [--ignore-case]
```

Arguments are split at spaces; quotes keep one together:
`lilac run -- "How dreary" poem.txt`. What comes after `--` goes to the
program, and `-q` leaves out the lines about the build. Someone with the
built program, `build/debug/seek`, writes `seek frog poem.txt`.

## Ignoring case

Last, the `ignore_case` setting. First the tests: searching for `duct`
shouldn't find `Duct`, and searching for `rUsT` while ignoring case should
find both `Rust` and `Trust`.

```lilac
test "case sensitive" {
    query: String = "duct"
    contents: String = "Rust:\nsafe, fast, productive.\nPick three.\nDuct tape."
    found: List[String] = search(query, contents)
    expect_equal(found.get_count(), 1)
}

test "case insensitive" {
    query: String = "rUsT"
    contents: String = "Rust:\nsafe, fast, productive.\nPick three.\nTrust me."
    found: List[String] = search_case_insensitive(query, contents)
    expect_equal(found.get_count(), 2)
    expect_text($"{found.get(1)}", "Trust me.")
}
```

A view can also search while ignoring case. It compares whole characters
and keeps the original spelling for the lines we print.

```lilac
search_case_insensitive: function (query: readonly String, contents: readonly String) results: List[String] {
    results = List[String].new()
    lines: StringLineView = contents.line_view()

    loop if lines.next() -> line: StringView {
        if line.contains_ignoring_case(query) {
            results.add(line.to_string())
        }
    }
}
```

It works for every script, not only A to Z: `straße` finds `STRASSE`,
since the capitals of `ß` are `SS`. To show text in one case rather than
compare it, there are `lowercased` and `uppercased`.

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
$ lilac run -q -- to poem.txt --ignore-case
Are you nobody, too?
How dreary to be somebody!
To tell your name the livelong day
To an admiring bog!
```

## One line at a time

If all you need is to print matches as they arrive, you can reuse one
string even for a file too large to fit in memory. This version does a
case-sensitive search.

```lilac
print_matches: function (path: readonly String, query: readonly String) nothing else error: Error {
    file: File = File.open(path) else fail
    input: BufferedReader = BufferedReader.over(file.reader())
    line: String = .new("")

    loop {
        line.clear()
        input.read_line(ref line) else -> problem: Optional[Error] {
            if problem.get() -> cause: Error {
                error = cause
                fail
            }
            break
        }
        if line.contains(query) {
            print_line(line)
        }
    }
}
```

`read_line` appends to the string, leaving out the line ending. Clearing
it first keeps its space for the next line. A long line can still grow it.
At the end of the file the reader gives us `.None`. A read error comes
back as `.Some`, so we can pass it to the caller.

## A whole folder

`list_folder` gives what is in a folder, in order of name. Each `FolderEntry`
has a `name` and a `kind`, so a program can go through every file of a folder:

```lilac
using Standard
using Standard.Io
using Standard.Collections

add_poems: function (folder: String) nothing else error: Error {
    create_folder($"{folder}/drafts") else fail
    write_file($"{folder}/bog.txt", "I'm Nobody! Who are you?") else fail
    write_file($"{folder}/axe.txt", "Hope is the thing") else fail
}

remove_poems: function (folder: String) nothing else error: Error {
    remove_file($"{folder}/bog.txt") else fail
    remove_file($"{folder}/axe.txt") else fail
    remove_folder($"{folder}/drafts") else fail
    remove_folder(folder) else fail
}

show_files: function (folder: String) nothing else error: Error {
    entries: List[FolderEntry] = list_folder(folder) else fail
    view: MemoryView[FolderEntry] = entries.view()

    loop if view.next() -> entry: readonly FolderEntry {
        if entry.kind == .File {
            text: String = read_file($"{folder}/{entry.name}") else fail
            print_line($"{entry.name}: {text}")
        }
    }
}

show_poems: function (folder: String) nothing else error: Error {
    add_poems(folder) else fail
    show_files(folder) else fail
    remove_poems(folder) else fail
}

main: function () nothing {
    show_poems("poems") else -> why: Error {
        print_line($"something went wrong: {why}")
        return
    }
}
```

```text
axe.txt: Hope is the thing
bog.txt: I'm Nobody! Who are you?
```

An entry has only its name, so the path is the folder's and then the name.
`/` works on Windows too.

`create_folder` also makes the folders above the one you name, and doesn't mind
one that is there already. `remove_folder` only removes an empty folder, so it
can't take your files with it. There are also `rename`, `exists`, and
`path_info`, which gives a file's size and when it last changed.

## Starting another program

Many tools let another program do a part of the work. `Process.Command` is a
program to run, with what you want to tell it. Its arguments are a list, and each
of them arrives just as it is. No shell looks at them, so a space, a quote or a `*`
in a file's name can't do any harm.

This one starts itself, so that you can try it anywhere:

```lilac
using Standard
using Standard.Collections
using Standard.Io
using Standard.Process as Process

main: function () nothing {
    arguments: List[String] = Process.arguments()

    if arguments.get_count() > 0 {
        print_line($"you said {arguments.read(0)}")
        Process.exit(3)
    }

    command: Process.Command = Process.Command.new(
        Process.program_name(),
        List[String] { "two words" }
    )

    result: Process.ProgramResult = command.capture() else -> error: Process.CommandError {
        print_error_line($"{error}")
        Process.exit(1)
    }

    print($"It printed: {result.output_text()}")
    print_line($"Its exit code: {result.code}")
}
```

```text
It printed: you said two words
Its exit code: 3
```

`capture` waits until the program has ended, and gives you its exit code, what it printed and its
errors. With `run` the program prints on the screen, like yours. A program
that ends with another code than 0 isn't a failure of either: they fail when
the program can't be run at all, such as when there is none by that name.

A `Command` also has the `folder` the program runs in, its `input` (such as
`.Text("some text")`), and `set_variable`, which gives it an environment variable. Your own
program reads one with `Process.environment_variable("EDITOR")`, which fails when there is none.

To do something else while the program runs, use `start`. You get a `ChildProcess`, which you
can write to, read from and `wait` for. If you drop it, the program is ended, so
none is left behind by mistake.

## Results other programs can read

People read what our tool prints, but another program would rather have JSON. A `JsonWriter`
puts in the commas and quotes. A `JsonReader` goes the other way and believes nothing: whatever is
wrong with a text, it says where. When you don't know what is in a text, or want only a little of
it, `JsonValue` reads all of it at once:

```lilac
using Standard
using Standard.Io
using Standard.Json

main: function () nothing {
    out: JsonWriter = JsonWriter.new()
    out.begin_object()
    out.name("file")
    out.text("poem \"one\".txt")
    out.name("lines")
    out.begin_array()
    out.int(3)
    out.int(14)
    out.end_array()
    out.end_object()

    text: String = out.to_string()
    print_line($"{text}")

    found: JsonValue = JsonValue.parse(text) else -> problem: JsonError {
        print_line($"{problem}")
        return
    }

    if found.find_text("file") -> file: String {
        print_line($"It is in {file}")
    }

    if JsonValue.parse("[1, 2,]") {
    } else -> problem: JsonError {
        print_line($"{problem}")
    }
}
```

```text
{"file":"poem \"one\".txt","lines":[3,14]}
It is in poem "one".txt
line 1, column 7: there has to be a value here
```

Most often you have a structure, though, and want it in a file and back. Then nothing has to be written at all.
`Json.save` writes a value with all that is in it, and `Json.load` makes one again:

```lilac
using Standard
using Standard.Collections
using Standard.Io
using Standard.Json as Json
using Standard.Saving

Mark: structure {
    file: String
    line: Int
    remark: Optional[String]
}

main: function () nothing {
    marks: List[Mark] = List[Mark] {
        Mark { file = "poem.txt", line = 3, remark = .Some("nice") },
        Mark { file = "poem.txt", line = 14, remark = .None }
    }

    text: String = Json.save(marks)
    print_line($"{text}")

    again: List[Mark] = Json.load[List[Mark]](text) else -> problem: LoadError {
        print_line($"{problem}")
        return
    }

    print_line($"{again.get_count()} marks, the last in line {again.read(1).line}")

    if Json.load[List[Mark]]("[{\"file\": \"poem.txt\", \"line\": \"three\"}]") -> _marks: List[Mark] {
    } else -> problem: LoadError {
        print_line($"{problem}")
    }
}
```

```text
[{"file":"poem.txt","line":3,"remark":"nice"},{"file":"poem.txt","line":14,"remark":null}]
2 marks, the last in line 14
[0].line: this has to be a number (line 1, column 31)
```

A type with private fields says that it wants to be saved, with two methods that are a line each. What can't be saved, such
as an open file or a reference, is an error when you build, and it names the field. `Saver` in `Standard.Saving` has both.

`Archive.save` and `Archive.load`, in `Standard.Archive`, do the same with bytes, which are smaller and much quicker. As with
JSON, a save can still be loaded when a type has other fields by then, so it is right for a saved game. `Bytes.save` and
`Bytes.load` are for a type that is still the same. To write bytes by hand, `ByteWriter` and `ByteReader` in `Standard.Bytes`
write the numbers as they are in memory, with nothing to say
what each one is, so a program has to read them in the order they were written.

## What we did

- `main` only talks to the world outside and decides the exit code.
- The settings travel together as one `Config`.
- `run` passes failures on; `main` reports them.
- `search` is pure (it only computes), so its tests are short and run
  fast, and we wrote them before the code.

Some ideas to try on your own: count the matches and print the count at
the end; print each match with its line number; search every file of a
folder, and the folders in it.
