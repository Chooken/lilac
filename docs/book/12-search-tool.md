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

- `config.lilac`: a `Config` structure, which says what the user can ask for.
- `search.lilac`: `run`, which reads the file and prints the matches, and
  `search`, which finds the matching lines. `search` doesn't print or read
  anything, so it's easy to test.

## Reading the arguments

A structure says which options the program has, and `CommandLine.read` fills it from
the arguments. `src/Search/config.lilac`:

```lilac
using Standard.Collections
using Standard.CommandLine as CommandLine
using Standard.Testing

/// Finds the lines of a file that contain some text.
Config: structure {
    /// What to look for.
    query: String
    /// The file to look in.
    path: String
    /// Finds `Frog` for `frog` too.
    ignore_case: Bool

    UNNAMED: String => "query, path"
    LETTERS: String => "i -> ignore_case"
}
```

- **Each field is an option.** `ignore_case` is `--ignore-case`, and since it is a `Bool`, it is
  there or not.
- **`UNNAMED`** lists the fields that are given without a name, in order. So it's `seek frog poem.txt`,
  not `seek --query=frog --path=poem.txt`.
- **`LETTERS`** gives an option a short name: `-i`.
- **The `///` comments are the help.** You write them anyway, and `seek --help` shows them.

Grouping the three settings in one structure also means the rest of the program
passes around one `Config` instead of three loose values, and adding a
fourth setting later changes one type, not every function.

`CommandLine.read` ends the program when something is wrong. A test wants to know what
came of it instead, so it calls `CommandLine.parse`, which takes any list and can fail. Two tests, in the same file:

```lilac
test "the words are the query and the path" {
    arguments: List[String] = List[String] { "frog", "--ignore-case", "poem.txt" }
    config: Config = CommandLine.parse[Config](arguments) else -> _error: CommandLine.CommandLineError {
        @panic("two words are enough")
    }
    expect_text($"{config.query}", "frog")
    expect_text($"{config.path}", "poem.txt")
    expect(config.ignore_case)
}

test "a missing path fails" {
    arguments: List[String] = List[String] { "frog" }
    if CommandLine.parse[Config](arguments) -> _config: Config {
        @panic("there is no path")
    } else -> error: CommandLine.CommandLineError {
        expect_text($"{error.text}", "`<path>` is missing.")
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
using Standard.CommandLine as CommandLine
using Standard.Process as Process
using Search

main: function () nothing {
    config: Config = CommandLine.read[Config]()
    run(config) else -> why: Error {
        print_error_line($"couldn't read {config.path}: {why}")
        Process.exit(1)
    }
}
```

When the file can't be read, `main` prints a message to the error output
and exits with code 1, the convention for "this didn't work".
`Process.exit` never comes back, so the guard needs no `return`.
`CommandLine.read` doesn't come back either when the arguments are wrong: it says why, and exits with code 2.

```text
$ lilac run -q -- frog poem.txt
How public, like a frog

$ lilac run -q -- frog nope.txt
couldn't read nope.txt: not found

$ lilac run -q -- frog poem.txt --ignore-csae
error: there is no option `--ignore-csae`. Did you mean `--ignore-case`?
`seek --help` says what there is.

$ lilac run -q -- --help
Finds the lines of a file that contain some text.

Usage: seek [options] <query> <path>

  <query>             What to look for.
  <path>              The file to look in.

Options:
  -i, --ignore-case   Finds `Frog` for `frog` too.
  -h, --help          Shows this.
```

Arguments are split at spaces; quotes keep one together:
`lilac run -- "How dreary" poem.txt`. What comes after `--` goes to the
program, and `-q` leaves out the lines about the build. Someone with the
built program, `build/debug/seek`, writes `seek frog poem.txt`.

## More about options

A field can be more than text or a `Bool`. A number is checked, and what an `Optional` or a
`List` doesn't get is no mistake. An `either` is one of its names. `DEFAULT` says what is left out:

```lilac
using Standard
using Standard.Collections
using Standard.CommandLine as CommandLine
using Standard.Io

Quality: either {
    Low
    High
}

/// Makes pictures smaller.
Options: structure {
    /// The pictures to make smaller.
    pictures: List[String]
    /// How wide they are at most, in pixels.
    width: Int
    /// How good they look.
    quality: Quality
    /// The folder they go to. Beside the old ones when it is left out.
    output: Optional[String]

    DEFAULT: Options => Options {
        pictures = List[String].new()
        width = 800
        quality = .High
        output = .None
    }

    UNNAMED: String => "pictures"
    LETTERS: String => "w -> width, o -> output"
}

try: function (arguments: readonly List[String]) nothing {
    options: Options = CommandLine.parse[Options](arguments) else -> error: CommandLine.CommandLineError {
        print_line($"{error}")
        return
    }

    print_line($"{options.pictures} at most {options.width} wide")
}

main: function () nothing {
    try(List[String] { "cat.png", "-w300", "dog.png" })
    try(List[String] { "cat.png", "--width", "wide" })
    try(List[String] { "cat.png", "--quality=hihg" })
    try(List[String] { "--", "-cat.png" })
}
```

```text
[cat.png, dog.png] at most 300 wide
`--width` is wrong: `wide` is no whole number.
`--quality` is wrong: `hihg` is none of `low`, `high`. Did you mean `high`?
[-cat.png] at most 800 wide
```

After `--` nothing is an option, so a file may be called `-cat.png`.

A tool with several things to do, as `lilac` has `build` and `run`, has a **command** for each. That is
an `either` too, with the options of each command in its variant, and `match` says what to do:

```lilac
using Standard
using Standard.Collections
using Standard.CommandLine as CommandLine
using Standard.Io

/// Looks after your poems.
Command: either {
    /// Adds a poem.
    Add: AddOptions
    /// Lists them all.
    List
}

AddOptions: structure {
    name: String
    /// Where in the list it goes.
    place: Optional[Int]

    UNNAMED: String => "name"
}

main: function () nothing {
    arguments: List[String] = List[String] { "add", "frog", "--place=2" }

    command: Command = CommandLine.parse[Command](arguments) else -> error: CommandLine.CommandLineError {
        print_line($"{error}")
        return
    }

    match command {
        .Add -> options: AddOptions => print_line($"adding {options.name}, {options.place}")
        .List => print_line("listing")
    }

    print($"{CommandLine.help[Command]("poems", 80)}")
}
```

```text
adding frog, Some(2)
Looks after your poems.

Usage: poems <command> [options]

Commands:
  add    Adds a poem.
  list   Lists them all.

`poems <command> --help` shows the options of one.
```

Don't make a password an option: everybody on the computer can see what a program was started with.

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
