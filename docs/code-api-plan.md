# Code as data: an API for tools that read and change Lilac

> **Agreed** (2026-12-29), as stage 32 of the [roadmap](roadmap.md). The formatter and the notes are built. It stands on stage 31, the compiler as a
> library. The names below are a first try.

Waffle's visual editor shows Lilac code as cards. To do that it reads Lilac by itself, with a lexer, a parser, a guess at
types and an interpreter of its own. Whatever Lilac learns, Waffle has to learn again, and where the
two disagree a card is wrong. The compiler knows all of it already.

The same API serves anything that works on code: a code editor inside Waffle, `lilac fix`, a formatter, a documentation
site, a script that renames things. Nothing in it knows of cards or of Waffle.

## What Waffle does by itself today

| In Waffle | Lines | What it can't know | With the API |
|---|---:|---|---|
| `Flow/tokens`, `Flow/expression` | 940 | New syntax | Goes away |
| `Flow/flow_code` | 1,830 | Types, but as they are written, and only in the same file | Its reading goes away. What a card is stays |
| `Flow/editing`, `Flow/card_run` | 1,210 | Whether the result compiles | Most goes away |
| `Flow/trying` | 1,140 | Everything but numbers, texts and yes or no | Goes away, if step 5 works out |
| `Flow/noted_code` | 190 | It writes calls into a copy of the script and builds that | Goes away: `build.notes` (32.6) |
| `FlowView/value_kinds`, `slot_choices` | 810 | What fits where, but by the name of a type | The guesses go away |
| `Cards/game_words.txt` | 570 | It repeats Waffle's own API by hand, and a test compares the two | Read from the source |
| `tools/format.py` | 770 | It is a second lexer, in Python | `lilac fmt` |

About 7,500 lines touch this. What stays is what only Waffle knows: how code becomes cards, where they lie, and the
words on them.

## How it should feel

- **It never makes a frame wait.** A question gives an answer that comes later. What is known already is there at once.
- **Answers belong to a text.** After an edit, an answer about the text before is never given as today's.
- **Broken code is normal.** One bad line leaves the rest of the file with its types.
- **It gives changes and writes nothing.** The program puts them in its own text, with its own undo.
- **All of a file is in the tree**: comments, empty lines and brackets, each with its place. So a change touches its own words only.
- **A name for each thing.** `node.type()` and not a table to look into.

```lilac
using Lilac

code: Workspace.open("games/lamp") else -> problem: OpenProblem {
    print_line($"{problem}")
    return
}

file: CodeFile = code.file("src/lamp.lilac") else return

// What somebody is typing, which nobody has saved.
file.set_text(text)

// In every frame: what came since the last one.
loop if code.next_news() -> news: News {
    match news {
        .Problems -> found: List[Problem] => show(found)
        .Meaning -> path: String => redraw(path)
        .CompilerFailed -> why: String => show_note($"The compiler had to start again: {why}")
    }
}
```

`.CompilerFailed` is a panic in the compiler, or its program going away (stages 30 and 31). The workspace starts again by itself, and
the last answers stay until there are new ones.

## Reading

A `Node` is a small value to keep in a list. It knows its file and version, so one from before an edit is found
out, and `file.same(node)` finds what it is now.

```lilac
show_cards: function (body: Node) nothing {
    body.children().for_each((statement: Node) {
        match statement.kind() {
            .If => add_split(statement.condition(), statement.lanes())
            .Loop => add_frame(statement.body())
            .Local => add_card(statement.name(), statement.value())
        } else {
            add_card("", statement)
        }
    })
}
```

- **Tree:** `kind`, `parent`, `children`, `text`, `place`, and the parts of each kind by name.
- **Around it:** `comments_before`, `has_empty_line_before`.
- **Places:** `file.node_at(offset)`, and the smallest node around a selection.
- **Declarations:** `file.functions()`, `code.public_items("Waffle.Game")` with documentation. A doc's lines can be asked for by their
  first word (`doc.lines("Card:")`), so Waffle's sentences for cards stay beside the functions they are for. Lilac doesn't know what a card is.

## Meaning

| Ask | Answer | For |
|---|---|---|
| `node.type()` | The type, or that it isn't known, and why | The shape of a block |
| `node.target()` | What a call or a name means: its declaration, parameters, doc, whether it can fail, whether it starts a thread | A card's words, going to its page |
| `file.values_at(place)` | Every value there: its name, type, and whether it can be changed | The tree at the left |
| `code.members_of(type)` | Fields and functions, also those of other files | The menu |
| **`file.fits(node)`** | What could stand here: values, functions, variants, conversions, the closest first | What glows while one drags |
| **`file.would_accept(change)`** | The problems the project would have with it. Nothing is changed | Whether a block may be dropped |
| `file.uses(node)` | Everywhere it is used, and which of those change it | Lighting a value up |
| `file.reads_and_changes(nodes)` | What some statements take, what they give, and how they leave | Several cards as one function |

The two in bold are what no list of names can do. `would_accept` is a real check of the edited function. It is quick
enough while dragging once a check costs what an edit touched. Before that, `fits` answers from types alone, and
`would_accept` runs when the pointer lets go.

## Changing

```lilac
change: CodeChange = file.replace(slot, "speed * 2.0")
change: CodeChange = file.insert_after(statement, "count += 1")
change: CodeChange = file.move_after(statement, other)
change: CodeChange = file.wrap(slot, "max({}, 0)")
change: CodeChange = code.rename(function, "light_up")

change: CodeChange = file.extract_function(statements, "light_up") else -> why: String {
    show_note(why)
    return
}
```

- A `CodeChange` is a list of texts and their places, by file, and where the new node is afterwards.
- Comments and empty lines stay with what they were at. New code is laid out like the code around it, and nothing else is.
- What needs a `using` brings it along.
- What can't be done says why in plain words.
- `extract_function`, "a name for this part", and turning conditions around are useful in any editor, so VS Code gets them too.

**A formatter** comes first, since new code has to be laid out somehow: `lilac fmt` and `file.formatted()`. `Waffle/docs/style.md` and
`tools/format.py` are where its rules start. It has no settings. Whether a project must be formatted is the project's choice.

## Trying a function

`file.try(function, inputs)` gives what each part made, how often each loop went around, and which way was taken. The
compiler's own evaluator doesn't run loops or change a local, so this needs something new: a small interpreter of LIR,
with memory of its own and a limit on steps. A call that leaves Lilac (an `extern`) makes the value "not
known", as Waffle does today. So nothing is written, sent or started.

It is a step by itself, with a trial before it. If an interpreter of all of LIR gets large, `trying.lilac` stays
and reads its types and trees from here.

## What a running program made

A build calls a hook for each statement of the files that `build.notes` names, with the statement's place and what
it made. The program says what the hook does (`@note`), so the compiler knows no editor. Waffle needn't write calls into a
copy, and it works in every file and not only in scripts. Off, it is no code at all.

**Built** (2026-12-29, `roadmap-done.md`, 32.6), as `SPEC.md`, "Notes", says. The owner chose B below.

What others do (read through summaries of the pages, but for Waffle's own code):

| | What it does | What we take |
|---|---|---|
| [Swift's playgrounds](https://github.com/swiftlang/swift/blob/main/lib/Sema/PlaygroundTransform.cpp) | The compiler writes calls after declarations, assignments and calls, with value, name and place; the logger is a library's. A copy of each value is made, so what can't be copied isn't logged. | Calls the compiler writes, a library that keeps them. We lend the value, so what only moves is noted too. |
| [Its options](https://github.com/swiftlang/swift/blob/main/include/swift/Basic/PlaygroundOptions.def) | Scopes and parameters are left out when speed matters. | No scopes and no parameters at first. |
| [Wallaby](https://wallabyjs.com/docs/intro/config.html) | At most 5,000 elements, 5 levels deep, for a value beside the code. | Limits belong to who keeps the notes. |
| [Learnable Programming](https://worrydream.com/LearnableProgramming/) | What a line computes should be seen, each round of a loop, and as what it is (a colour as a colour). | The hook should know the value's type, not only its text. |
| [LiveRec, 2024](https://ir.cwi.nl/pub/34130) | Steps through the program with a debugger, no compiler change; how fast depends on the debugger. | Not this: a game has to keep its speed. |
| [SpaceTime Programming, 2026](https://arxiv.org/html/2603.18735) | Keeps the whole state after each line of Python: about 40 times slower on small programs. | Only what a statement made, only in the files named. |

Waffle's copy says three things today: a function begins, a card runs, and a card made this (`note_function`, `note_card`,
`note_made[T]`). The last is generic, and there is the question: a top-level hook may not be generic (`SPEC.md` section 7, `E052`).

| | The value is given as | For | Against | A million rounds, two notes each |
|---|---|---|---|---|
| **A** | text to be written, `made: Format`, as `@compiler_print` gets it | No rule changes. | Only text, and nothing for a type with no `@format`. To know the last value, a loop must write every one. | 88 ms |
| **B** | itself, `@note[T]: function (…, made: readonly T) nothing` | The type is known: a colour can be shown as one, fields be walked. A number's bits can be kept, and written when somebody looks. It is the function Waffle has. | One exception to the rule. One more function for each type noted. | 11 ms with the bits kept |
| **C** | itself, one `@note` for each type | No rule changes. | Every type of every game needs one, or shows nothing. | as B |

Measured in Release with calls written by hand, the best of five; the loop alone takes 0.2 ms, and A takes no longer than that when
the hook doesn't read the text. In Debug it is 560 to 600 ms for A, 110 to 170 for B, 1.5 for the loop.

**B it is.** The rule is there because hooks are found by type, where a generic one could fit anything. There is one `@note`
and nothing to find. `@from_values`, which no type picks either, may be generic already. With it:

```lilac,ignore
/// A statement or a function begins.
@note: function (file: @byte_buffer, line: @bit_native, column: @bit_native) nothing

/// What the statement there made: a new variable, or a place that was set.
@note[T]: function (file: @byte_buffer, line: @bit_native, column: @bit_native, made: readonly T) nothing
```

- **Two calls, not one after each statement**, as this plan first said: nothing comes after a `return`, or after a statement that
  panics, and the first call shows where a program stopped.
- **The calls are written in last**, where those of the access hooks are: moves, drops and borrows are decided by then, as if
  there were no notes. The value is lent where it lies.
- **Nothing runs twice**: `list.get(0) = x` begins and isn't said to have made anything, since asking again would be a call. The same
  for a view and other scoped values, which can't be a generic argument.
- **The hook's own code is the only thing that is added.** A `@format` that prints does so when the hook writes the value.
- **`build.notes = ["ball.lilac"]`**, from the project's root on, and `--notes=` for one run, so that Waffle need not change
  a game's `lilac.toml`. Files named with no `@note` in the program are an error.
- **`Standard` defines none.** There can be one in a program, so one in `Standard` would keep a game from having its own.

## Two layers

1. **Messages** over the door of stage 31, in the shape the language server has, with names beginning with `lilac/`. Any
   language can use them. A change is the server's `WorkspaceEdit`.
2. **`libraries/Lilac`**, the types above, written over the messages. It checks versions, starts the compiler again, and
   keeps answers until they are out of date.

So the Lilac compiler can take the Rust one's place behind it without Waffle noticing, and each message is also a test that both
can be given.

**It isn't promised to stand still at first.** It gets a version. Waffle is its only user until it has been used for a while.

## Steps

1. **The tree** (M). All of a file, with comments and places, and nodes that outlive an edit. *Done when* every file of `Standard`,
   Waffle and The Lost Grammar comes back from its tree byte for byte, and `Flow/tokens` and `Flow/expression` are gone.
2. **Meaning** (M). Everything in the table but `would_accept`. *Done when* the flow tool takes every type from here,
   and a card of a function in another file has its real words.
3. **The formatter** (M). Done: `roadmap-done.md`, 32.3. Waffle's `format.py` can go once Waffle uses it.
4. **Changes** (L), `would_accept` among them. *Done when* a thousand random changes from each function here to real files compile, or say
   why not, and nothing but the chosen words differs.
5. **Trying** (L, after a trial). *Done when* it agrees with the compiled function on every one in `tests/language` it can run.
6. **Notes** (M). Done: `roadmap-done.md`, 32.6. Waffle's `noted_code` and `noted_build` can go once Waffle uses it: the editor gives the
   running game a table from places to cards, and `@note` looks there.

1 and 2 need stage 31 and nothing more. 3 needs nothing at all. Shaders made of cards are written in Lilac with words of their own, so
they come along: their word list is a file like any other.

## Decided

1. **`lilac fmt` has one style, and no settings.** It starts from Waffle's. A few of the guide's rules (whole-word names, for
   one) are for a person and not for a formatter.
2. **A function's words for a card stay in its documentation**, as `/// Card:`. It needs nothing from Lilac, and
   the words are beside what they describe.
