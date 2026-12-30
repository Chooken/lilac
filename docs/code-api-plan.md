# Code as data: an API for tools that read and change Lilac

> **Agreed** (2026-12-29), as stage 32 of the [roadmap](roadmap.md). All of it is built. It stands
> on stage 31, the compiler as a library.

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

Built (step 1), in `libraries/Lilac`. `file.ask_tree()` asks for a `CodeTree`, which comes a moment later and is of one text for good. A `Node`
is a small value to keep in a list, and belongs to its tree. After an edit, `tree.same(node)` finds in the new tree what it is now, or says
that it is gone.

```lilac
show_cards: function (body: Node) nothing {
    statements: List[Node] = body.statements()
    statements.for_each((statement) {
        match statement.get_kind() {
            .If => add_split(statement.lanes())
            .Loop => add_frame(statement.statements())
            .Variable => add_card(statement.get_name(), statement.get_text())
        } else {
            add_card("", statement.get_text())
        }
    })
}
```

- **Tree:** `get_kind`, `parent`, `children`, `get_text`, `get_range`, and the parts of each kind by name: `condition`, `value`, `lanes`, or
  `child_as(.Left)`.
- **Mistakes** (32.9): `has_mistake` for one in the node itself, `contains_mistake`, and `has_mistake_in_head` for one in front of its body. What only
  the checker finds is none. Line breaks end no statement (decided on 2026-12-30:
  the language doesn't depend on spaces), so `x = 1 2` is two statements and has no mistake.
- **Around it:** `comments_before`, `has_empty_line_before`.
- **Places:** `tree.node_at(offset)`, and `tree.node_around(range)` for a selection.
- **Declarations:** `tree.functions()`, `code.ask_public_items("Waffle.Game")` with documentation. A doc's lines can be asked for by their
  first word (`node.get_documentation().lines("Card:")`), so Waffle's sentences for cards stay beside the functions they are for. Lilac doesn't know what a card is.
- **Code in no file**, such as what somebody types into a slot: `CodeReader`, at once and without a project.

### How the tree is made

Looked up on 2026-12-29, before step 1. "Read" is the page or paper itself, "summary" only what a search said of it.

| Who | All of the text | A node after an edit | Cost |
|---|---|---|---|
| [rust-analyzer's rowan](https://github.com/rust-lang/rust-analyzer/blob/master/docs/book/src/contributing/syntax.md) (read) | A tree without places, and one with places made while walking. Spaces and comments are leaves | Nothing: a place, looked up again. [Items have a number](https://github.com/rust-lang/rust-analyzer/blob/master/crates/span/src/ast_id.rs) from their kind, name and parent (read) | Remembering the second tree more than doubled the memory. Reading only a part again "doesn't actually matter much" |
| [Roslyn](https://learn.microsoft.com/en-us/dotnet/csharp/roslyn-sdk/work-with-syntax) (read) | Spaces and comments hang on the token beside them. What is missing is an empty token, what is too much is kept | [`TrackNodes`](https://learn.microsoft.com/en-us/dotnet/api/microsoft.codeanalysis.syntaxnodeextensions) before a change of the tree itself (summary) | |
| [SwiftSyntax](https://sources.debian.org/src/swiftlang/6.2.3-1/swift-syntax/Sources/SwiftSyntax/SyntaxIdentifier.swift) (summary) | As Roslyn | Every change of a tree gives new numbers | |
| [tree-sitter](https://tree-sitter.github.io/tree-sitter/using-parsers/3-advanced-parsing.html) (read) | Leaves with and without a name, spaces are left out | A node that happens to be used again keeps its number, and nobody promises which. [Emacs](https://debbugs.gnu.org/db/60/60656.html) can't bring its nodes along (summary) | |
| [Zig](https://mitchellh.com/zig/parser) (read) | Flat lists: tokens, and nodes that name tokens by number | | A few numbers a node |
| [Hazel, September to December 2026](https://github.com/hazelgrove/hazel/pull/2593) (read) | | Compares the old and the new tree from the top: equal parts first, then what lies between them by its place | 5% of reading. **A review found 60 of 61 `let`s with another one's number**, after one was added in a long list |

[truediff](https://www.pl.informatik.uni-mainz.de/files/2021/06/truediff.pdf) (summary) finds equal parts by a hash of their text, in linear time, also when they moved.
[Wagner's thesis](https://www2.eecs.berkeley.edu/Pubs/TechRpts/1997/5885.html) (summary) says what the best reuse is, for parsers that read a part again.
Nothing newer was found that keeps nodes over edits of text; [tall tylr, 2025](https://arxiv.org/abs/2508.16848) (summary) is about broken code.

What was taken, and what not:

- **Flat lists, as Zig has.** A piece is a token or a comment, and a node is a run of pieces. The text is there once, so every byte is in the
  tree by itself. There is no second tree with places to remember.
- **Comments are pieces of the smallest node around them, and spaces are what lies between.** Roslyn's rule for whose a comment is belongs to
  the question (`comments_before`), not to the tree.
- **The compiler's own parser makes it, by saying where each thing ended.** It says so only when asked. What was finished inside of a broken
  statement is there, which a tree made from the compiler's own wouldn't have.
- **All of a file is read again.** It takes less than sending the answer.
- **A number for each node, kept by comparing**: what nothing changed around first; then equal text, wherever it is now; then what the one
  change is inside of; then what has the same name; then what has most of its words, in the same gap. **When that says nothing, the node is gone.** A wrong one is worse than none, and Hazel's shows how it comes about:
  pairing what is left over by counting.
- **What went away is remembered**, so an undo, a paste, and a line that was half typed for a moment give it its number back.
- Two equal lines next to each other can't be told apart from the text alone. When one goes, the first ones stay.

How well it keeps them, over thousands of random edits whose outcome is known (`crates/lilac-tree/tests/edits.rs`):

| Edits before the next look | Statements that should stay | Lost | Taken for another one |
|---:|---:|---:|---:|
| 1 | 130,000 | 28 | 0 |
| 2 | 145,000 | | 2 |
| 4 | 173,000 | | 13 |
| 8 | 226,000 | | 80 |

An editor asks after each edit. Those programs are of seven words, so that many statements look alike. In real files, a random piece of damage
leaves 97.2% of all nodes their number, and undoing it 99.96%.

What it costs, on Waffle's largest files:

| File | Size | Kept in memory | First | After an edit | In the asking program, from the question to the tree |
|---|---:|---:|---:|---:|---:|
| `scene_editor.lilac` | 142 KB | 1.4 MB | 13 ms | 14 ms | 22 ms |
| `ui.lilac` | 117 KB | 1.2 MB | 7 ms | 9 ms | 19 ms |
| `flow_board.lilac` | 72 KB | 0.7 MB | 4 ms | 7 ms | 11 ms |

The program waits for none of it, but for the 3 to 5 ms of making the tree out of the answer.

## Meaning

Built (step 2), but for `would_accept`:

| Ask | Answer | For |
|---|---|---|
| `meaning.type_of(node)` | The type, or why it isn't known | The shape of a block |
| `meaning.target_of(node)` | What a call or a name means: its declaration, parameters, doc, whether it can fail, whether it starts a thread | A card's words, going to its page |
| `file.ask_values(node)` | Every value there: its name, type, and whether it can be changed | The tree at the left |
| `file.ask_type_members(type)` | Fields and functions, also those of other files | The menu |
| **`file.ask_fits(node, most)`** | What could stand here: values, functions, variants, conversions, the likeliest first | The menu of a slot |
| **`file.ask_fitting_places(type)`** | All places in the file where such a value can go | What glows while one drags |
| **`code.ask_would_accept(change)`** | The problems the project would have with it. Nothing is changed ("Changing") | Whether a block may be dropped |
| `file.ask_uses(node)` | Everywhere it is used, and who changes it | Lighting a value up |
| `file.ask_flow(first, last)` | What some statements take, what they give, and how they leave | Several cards as one function |

The first two are asked of a `Meaning`, which `file.ask_meaning()` gives for a whole file. The others give a `Reply`.
`ask_would_accept` is a real check of the edited function, for when the pointer lets go. Until then the types alone answer.

### How others do it

Looked up on 2026-12-29 and 30, before it was built.

| Who | What it does | What was taken |
|---|---|---|
| [Roslyn's `SemanticModel`](https://learn.microsoft.com/en-us/dotnet/csharp/roslyn-sdk/work-with-semantics) (read) | A model of one file in one compile, which never changes. It is asked about nodes of that file's tree | The same: a `Meaning` is of one text, and has its tree |
| [Its data flow](https://source.dot.net/Microsoft.CodeAnalysis/Compilation/DataFlowAnalysis.cs.html) (read) | For some statements: what is declared in them, flows in, flows out, is read and written | `ask_flow` |
| rust-analyzer: [what fits](https://raw.githubusercontent.com/rust-lang/rust-analyzer/master/crates/ide-completion/src/item.rs) (read), [building a value of a type](https://raw.githubusercontent.com/rust-lang/rust-analyzer/master/crates/hir/src/term_search.rs) (read) | Points: the wanted name +40, the exact type +35, a type that can become it +15, a local +2, something to import −12. The search goes step by step, with a limit | Name and type first, points added up, members two steps deep. But measured, not chosen |
| [GHC's typed holes](https://ghc.gitlab.haskell.org/ghc/doc/users_guide/exts/typed_holes.html) (read) | Six that fit, by how little the types have to be bent. The more exact order is "a lot slower" | Same, converted, generic, `as`. What fits everywhere is left out |
| [Perelman and others, 2012](https://aweirdimagination.net/~perelman//publications/pldi12-partial-expressions-camera-ready.pdf) (summary) | Hides values that real code has, and looks where in the list they are | How the order is measured here |
| [TreeRanker, 2025](https://arxiv.org/abs/2508.02455v1) (summary) | A language model orders what the compiler lists | Not this: it is no small dependency, and slow while dragging |
| [Zig and rust-analyzer on old answers](https://matklad.github.io/2023/05/06/zig-language-server-and-cancellation.html) (summary) | The tree is of now, and what it means may be a little older | The same, but every answer says so |

Nothing was found on editors with blocks, where one drags a value and looks for its place. So `ask_fitting_places` turns the question around: asked once, it
is enough for the whole drag.

### Which text an answer is about

The tree is of now, and a check takes a while. So an answer has a text of its own: the one that the last check read. The compiler makes that
text's tree too, in which each node has the number that it has in the file's own. Three things follow.

- What was there already is known, wherever it has moved to.
- What is new has a reason in place of an answer: "The last check was before this was written".
- `is_current` says whether anything was changed since. Asking again after the next news gives today's.

A node of today is never matched with a place of yesterday by counting bytes.

### How what fits is ordered

Points are added up, and the fewest come first. The numbers were found by trying each one up and down on half of Waffle's files,
and the simplest set that was as good on the other half was kept.

| | Points |
|---|---:|
| Has the name of the parameter, field or variable that wants it | −20 |
| A variable that nothing uses yet | −20 |
| The function names it already, alone; with what leads to it | −10; −6 |
| Each time that twice as many places in the project name it | −1 |
| Each variable declared closer to the place | +1 |
| Stands on the other side already, or in the same call | +16 |
| A constant of the own type; a global or another constant | +6; +14 |
| A field of a variable; a field of that; what a method gives | +14; +6 more; +10 more |
| A function; one that makes the wanted type | +18; +22 |
| In another file; in a library | +8; +10 |
| Becomes the type by itself; by `as` | +20; +40 |

Why these: people name a variable after what it is for, and make it to use it. That a value has the type
exactly matters less than one would think, since most of what is there does.

How often what stands there is found, when it is asked for as if it weren't, for every 12th value. The numbers were found on half of Waffle's
files, so Waffle's own rows look a little better than they are. The Lost Grammar wasn't looked at while finding them:

| | Asked | First | In the first five | In the first ten |
|---|---:|---:|---:|---:|
| Waffle: a name | 3,960 | 72% | 94% | 97% |
| a member | 1,734 | 33% | 71% | 84% |
| a variant | 223 | 30% | 88% | 98% |
| a call | 2,711 | 22% | 60% | 73% |
| The Lost Grammar: a name | 1,542 | 69% | 92% | 97% |
| a member | 592 | 29% | 73% | 90% |
| a variant | 74 | 20% | 77% | 92% |
| a call | 934 | 23% | 62% | 76% |

These are parts of those that are in the list at all. 16% of calls, and of members 12% in Waffle and 21% in The Lost Grammar, aren't: what comes after a call (`list.read(0).size`), what is more than two
steps away, and names that need their namespace before them.
A function that can fail isn't offered either, since it can't stand there without saying what happens then.

| On all of Waffle | |
|---|---:|
| `ask_fits`, the middle one; 99 of 100 are quicker than | 1.2 ms; 8.6 ms |
| All places in a file for a dragged value, the slowest file | 8 ms |
| `ask_meaning` in the compiler, the slowest file | 37 ms |
| A check, with what it keeps for this; without (the quickest of three) | 4.8 s; 4.3 s |
| Memory at its highest, with; without | 1,394 MB; 1,353 MB |

The times are from a computer that did other things as well. The slowest `ask_fits` took 107 ms: the first question about a namespace's types looks them all up.

### Who changes it

The checker works out what each function does to what it is given, to find references that would break. It noted only changes that can break
one, and `self.oil += 1` can't. Now it notes the others too, for who asks. So `ask_uses` knows that `lamp.pour(3)` changes `lamp`, and that `first = 5` changes
`light` when `first` is a reference to it.

While the project has errors, that isn't worked out. Then `is_sure` is false, and a call that gets a `ref` may change it.

### From a note to its card

A note has a file, a line and a column, of the text that the program was built from. The editor keeps that text, and:

```lilac
built: Question[CodeTree] = file.ask_tree_of(text_at_build)

// Later:
statement: Node = built_tree.statement_at(line, column)
now: Node = tree.same(statement) else {
    // Somebody has taken it out since.
    return
}
```

## Changing

**Built** (2026-12-30, `roadmap-done.md`, 32.4). The names are picked to be short where they are used.

```lilac
asked: Question[Reply[CodeChange]] = file.ask_change(.replace(slot, "speed * 2.0"))
asked = file.ask_change(.insert_after(statement, "count += 1"))
asked = file.ask_change(.wrap(slot, "max({}, 0)"))

// A block that is dragged from one place to another: two edits, one change.
asked = file.ask_changes(List[CodeEdit] { .replace(from, "0.0"), .replace(slot, from.get_text()) })

asked = file.ask_rename(function, "light_up")
asked = file.ask_extract_function(first, last, "light_up")
asked = file.ask_extract_variable(value, "speed")

// Later, when `asked` has its answer:
code.apply(change) else -> why: String {
    show_note(why)
    return
}

// To undo all of it, there is `change.reversed()`.
```

- **A `CodeChange` is a list of texts and their places, by file.** Everything else stays, to the last space: it is never written again.
- It knows its own way back, `reversed()`, which is a `CodeChange` too. So any number of edits, in any number of files, is one step to undo.
- `change.node_in(tree)` is what was put there, in the tree of afterwards. All other nodes keep their numbers.
- It fits only the text that it was made for. `apply` says so when somebody has typed since, and then changes nothing in any file.
- What can't be done says why in plain words (`Reply.missing`).
- New code is laid out by `lilac fmt`'s rules, as far in as its neighbours, with their line endings. An empty line is added only where that style wants
  one. **A line that gets too long stays one line**: breaking it would change what nobody asked to change. That is `lilac fmt`'s job.
- What needs a `using` brings it along, when one namespace has the name.

| `CodeEdit` | What it does |
|---|---|
| `replace(node, code)` | Something else in its place, with brackets when it needs them |
| `replace_head(statement, code)` | Another first line for an `if`, a `loop`, a function; what is in its braces stays |
| `wrap(node, code)`, `wrap_statements(first, last, code)` | Puts it where `code` has its first `{}` |
| `insert_before`, `insert_after(node, code)` | A statement, member, arm, argument or field beside another |
| `insert_first`, `insert_last(node, code)` | The same at the beginning or the end of what is in a node, also when that is empty |
| `move_before`, `move_after(node, other)`, `move_first`, `move_last(node, around)` | With its comments |
| `remove(node)` | With its comments, and with one of the two empty lines around it |
| `set_comment(node, text)`, `set_documentation(node, text)` | The `//` or `///` lines above it; an empty text takes them away |
| `invert(node)` | Turns an `if` with an `else` around: `count > 5` becomes `count <= 5`. A NaN is the one value for which both are false |

### How others do it

Looked up on 2026-12-30, before it was built. *Read* is the page itself, *summary* only what a search said of it.

| Who | What it does | What was taken |
|---|---|---|
| [rust-analyzer's `SyntaxEditor`](https://raw.githubusercontent.com/rust-lang/rust-analyzer/master/crates/syntax/src/syntax_editor.rs) (read), after Roslyn's | Collects edits on one tree and does them at once. Nothing adds white space unless asked, and new nodes can be found afterwards | One list of edits on one tree, one change. But two edits at one place are refused here, where there the last wins |
| [recast](https://raw.githubusercontent.com/benjamn/recast/master/README.md) (read) | Prints only what changed, and copies the rest from the old text. What it can't patch it prints anew, in another style | The rest is never printed at all, only cut and put |
| Roslyn (summary) | [Marks new nodes](https://source.dot.net/Microsoft.CodeAnalysis.CSharp.Workspaces.UnitTests/Formatting/FormattingElasticTriviaTests.cs.html) and lays out only those. Comments belong to nodes, so they are lost when somebody forgets to copy them | Only new code is laid out. Comments go with the lines that they are about, and nobody has to remember that |
| [rust-analyzer's extract function](https://raw.githubusercontent.com/rust-lang/rust-analyzer/master/crates/ide-assists/src/handlers/extract_function.rs) (read) | What is used becomes parameters, by reference where it is changed; what is needed later is given back; `return` and `break` become a value that the caller looks at | The first two. Ways out only where the function has them anyway (`fail`, and `return` at the very end): what a card stands for must not be code that nobody would write |
| [Schäfer and others, 2008](https://researchr.org/publication/SchaferEM08) (summary), and [2011](https://dominoweb.draco.res.ibm.com/reports/rc25201.pdf) (summary) | A rename is right when each name still leads where it led. Too few checks change the program, too many refuse good renames | What the new name would hide, or be hidden by, is looked for at each use |
| [518 mistakes in Eclipse, IntelliJ and NetBeans, 2024](https://arxiv.org/abs/2409.14610v1) (summary) | Extracting goes wrong most, 29% of all, mostly since the result is wrong and nobody notices | An extracted function is checked by the compiler before it is offered |
| [Lossless trees and small edits, ECOOP 2026](https://drops.dagstuhl.de/storage/00lipics/lipics-vol372-ecoop2026/html/LIPIcs.ECOOP.2026.5/LIPIcs.ECOOP.2026.5.html) (summary) | A structure and its text stay the same thing only when all white space is kept and the parser has read the result | The result is read again, and has to be the old tree but for what was asked |
| Waffle's `FlowEdit` (read) | Text in, text out, with a table of the signs that need brackets | Its cases are tests here. No table: the parser says whether brackets are needed |

### How it is known to be right

1. The edits become texts and places. Two that overlap are refused.
2. The new text is parsed. Every node that wasn't touched has to be there, in the same place in the tree, and the new code has to be one node where one was asked for. When
   it isn't, a value gets brackets and it is tried again. So `a + b` in `{} * 2` gets them, and in `max({}, 2)` it doesn't.
3. When there are more mistakes in the text than before, the answer is why, in the parser's words.
4. That says nothing about types: `ask_would_accept` does.

### `ask_would_accept`

`code.ask_would_accept(change)` gives the problems that the project would have with a change and doesn't have now. An empty list is a yes. Nothing is changed.

It is a real check, on a thread of its own. When only the insides of functions change, or functions are added, only those are checked with all that they use. When a
declaration changes, it is the whole project. Two things only the check after the change finds, when only functions were looked at: that a caller
holds a reference which the function now makes invalid, and that it meets a thread which another function started. A thread that it starts itself, or that
what it uses starts, is seen.

## Trying a function

**Built** (2026-12-30, `roadmap-done.md`, 32.5). `file.ask_try(place, inputs)` gives what each part made, how often each loop went
around, and which way was taken. The compiler's own evaluator doesn't run loops or change a local, so a small interpreter of LIR
does it (`lilac-interpret`), with memory of its own and a limit on steps. A call that leaves Lilac (an `extern`) makes the value "not
known", as Waffle does today. So nothing is written, sent or started.

A trial came first, since an interpreter of all of LIR might have got large. It didn't: 2,700 lines, all of LIR but arithmetic on floats
of 128 bits, which no processor has. All tests of `tests/language` passed the first time they ran in it.

### How a try is made

1. The function's file gets one more function: a variable for each input, set to the Lilac code that was given for it, then the
   call. So an input can be anything that code can say, and a mistake in one is the compiler's own message.
2. The project is compiled to LIR with the file's notes on ("What a running program made"), and what `@entry` calls is that function.
   Only what it uses is checked: 3,500 functions of Waffle's 27,000, so what is wrong elsewhere doesn't matter either.
3. The interpreter runs it from the start of the program on, so that the default allocator and all else is there.
4. It runs once more, and says what the values are. The first run counts, so only the last value at each place is described.

**The compiler knows no library here either.** Whoever asks sends the two `@note`s, which say what a value is, and a list of
functions that aren't run, each with what comes of it: `Standard.Os.map_pages` gives memory of the interpreter's, what
`Standard.Os.write` gets is kept. `libraries/Lilac` has both for `Standard` (`reporter.txt`, `answers.json`).

**What isn't known** is passed on through numbers and memory. A function of another file that hangs on it is left, and what it
gives isn't known, nor are the variables it was lent; so `now + 1` is not known, and the next line still runs. The
function itself stops where its own way hangs on it. A wrong answer is possible in one case: a function of another file that is left halfway may
have changed what a `Shared` holds, and would have changed it further.

What a program is started with isn't known either: its arguments and its environment, which Linux and macOS hand to `@entry`.
And a foreign function may write to whatever address it gets: as a reference, as a number (Linux' system calls take nothing else), or
inside of a variable that it was given the address of. Each of those variables isn't known afterwards.


### How others run code that isn't compiled

Looked up on 2026-12-30, before the trial. *Read* is the page itself, *summary* only what a search said of it.

| Who | How it runs | What keeps it in | What we take |
|---|---|---|---|
| [Rust's constants](https://rustc-dev-guide.rust-lang.org/const-eval/interpret.html) and [Miri](https://github.com/rust-lang/miri) (read) | Its middle code, instruction by instruction. Each variable is a memory of its own, and an address is which one and how far in it | A call of something foreign is an error. It isn't meant as a sandbox | An address never means one of ours. Not a memory for each variable: that finds mistakes in unsafe code, which isn't asked here |
| [llubi](https://llvm.org/docs/CommandGuide/llubi.html), LLVM's newest interpreter (read) | LLVM's code, to find where it is undefined | 256 calls deep, 4 GB, and as many steps as one says | A limit for each of the three |
| [Zig's `comptime`](https://ziggit.dev/t/what-is-the-eval-branch-quota/7852) (summary) | The checker works values out as it goes | 1,000 jumps back, unless the code asks for more | Nothing. It is slow, and we have code that is already lowered |
| [wasm3](https://github.com/wasm3/wasm3/blob/main/docs/Interpreter.md) (read) | First makes its own flat code, over registers and not a stack. 4 to 15 times slower than compiled code | One memory, whose addresses are numbers from 0 | Flat code over registers, and the one memory |
| [Wasmi 0.32](https://wasmi-labs.github.io/blog/posts/wasmi-v0.32/), in Rust (read) | The same, with a loop around one `match`. Changing from a stack to registers made it nearly twice as quick. A function is made only when it is called | The same, and a count of steps | All of it. It is as quick as wasm3 on some processors, and half as quick on others |
| [Tail calls in Rust](https://mattkeeter.com/blog/2026-04-05-tailcall), 2026 (summary) | A function for each instruction, which jumps to the next: 1.5 times as quick as a `match` | | Not yet: `become` isn't in stable Rust |
| [Wizard](https://arxiv.org/abs/2205.01183) (summary) | The code as it is, with a table beside it. It starts at once | | Nothing. Ours are functions of a few dozen instructions |
| [Hazel](https://arxiv.org/abs/1805.00155) (summary) | Goes on around what isn't known, and says what everything else is | | A value that isn't known is passed on. Only a choice that hangs on one stops it |
| [Projection boxes](https://cseweb.ucsd.edu/~lerner/pb/) (read) | Shows the values of each line, in each round of a loop | | What a part made, and how often. Their advice for a loop that never gets going is to ask for a value to begin it with |

**What goes wrong with them:** an endless loop, a stack or a memory without end (limits); a foreign call that writes where it is told, so that what it
wrote isn't known either (the whole variable it was given isn't); results that aren't the compiled ones, mostly in floats, conversions and shifts
(compared below).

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

## What the library keeps in memory

With Waffle's editor open the compiler's library took 1.1 GB between two checks and 2.8 GB during one, more than the editor itself. What it has to be able to
do is to answer from the last check while the next one runs, and that at once.

Looked up on 2026-12-30, before anything was changed. *Read* is the page itself, *summary* only what a search said of it.

| Who | What it does about memory | What it costs | What was taken |
|---|---|---|---|
| [gopls 0.12](https://go.dev/blog/gopls-scalability) (read) | Kept every symbol of the program, now only the packages that are open, and an index of the rest on disk. A quarter of the memory | Checking is by package, with files that say what each declares | The small index in place of the large thing it was made from. Checking a part alone needs the compiler to be able to |
| [clangd](https://clang.llvm.org/extra/doxygen/TUScheduler_8cpp_source.html) (read) | Keeps the trees of a few files, the last used, and takes an old one away when its text has changed. The [preamble](https://clang.llvm.org/extra/doxygen/Preamble_8h_source.html) (summary) may lie on disk | A question about a tree that is gone builds it again | What goes is let go before the next is made |
| [rust-analyzer](https://rust-analyzer.github.io/blog/2020/12/04/measuring-memory-usage-in-rust.html) (read) | Measures by dropping one thing after the other and asking the allocator each time. What is left over is told too | A test program | The way to measure. The sum below leaves nothing out |
| Roslyn (summary) | [Large files' trees](https://source-hub.etos-pro.ru/dotnet/roslyn/wiki/Performance-considerations-for-large-solutions) go to disk and come back when asked for, and [two versions of a tree](https://learn.microsoft.com/en-gb/archive/blogs/ericlippert/persistence-facades-and-roslyns-red-green-trees) share what didn't change | Disk, and a wait | A file that didn't change has one tree, whoever compiles it |
| [Flat trees](https://www.cs.cornell.edu/~asampson/blog/flattening.html) (summary) | Numbers in one array in place of addresses: half the space for each reference, and quicker | Every pass is written anew | Not now. That the lists were half empty was worth more here |
| [The system's allocator](https://learn.microsoft.com/en-us/windows/win32/api/heapapi/nf-heapapi-heapsetinformation) (read) | Windows keeps what is freed. A program may ask it to give that back (`HeapOptimizeResources`), as `malloc_trim` does on Linux (from memory) | 6 to 48 ms, on the thread that checks | Asked after each check |

Nothing newer was found on what a language server keeps; what turned up is about whole programs that lie on disk.

Who held it, with Waffle's editor (949 files, 42,181 functions with every instance), in MB:

| | Before | After | |
|---|---:|---:|---|
| Checked bodies of all functions | 369 | 0 | Read once, for the lists below. Now they go as soon as these are made |
| Syntax trees | 169 | 123 | Lists had room for four and mostly held one |
| The names each file can see | 87 | 37 | Files of a folder that import the same share them |
| Names, types and places for questions | 149 | 55 | Most lists were there twice, once as the check made them |
| What code means (`lilac/meaning`) | 103 | 41 | The same |
| Everything else | 40 | 33 | Names for a debugger, which nobody asks for in an editor |
| **Between two checks** | **918** | **289** | |

And while one is made:

| | Before | After | |
|---|---:|---:|---|
| At the end of checking | 822 | 610 | The same lists of four, in the checked bodies |
| Code of the program, which only a build needs | 661 | 122 | The checks after it ask who calls whom, and what can't be compiled. Nothing else is kept |
| The trees and texts of the check before | twice | once | |

**What is still there twice while a check runs** are the answers of the last one, 160 MB. They could go first: then nobody could ask anything for the seconds that a
check takes. So they stay.

**What would bring much more** is to check only what an edit can have changed. `lilac build --watch` does (22.5), but not with every arm checked and
a program that has mistakes, which is what an editor always has.

## Two layers

1. **Messages** over the door of stage 31, in the shape the language server has, with names beginning with `lilac/`. Any
   language can use them. A change is the server's `WorkspaceEdit`.
2. **`libraries/Lilac`**, the types above, written over the messages. It checks versions, starts the compiler again, and
   keeps answers until they are out of date.

So the Lilac compiler can take the Rust one's place behind it without Waffle noticing, and each message is also a test that both
can be given.

**It isn't promised to stand still at first.** It gets a version. Waffle is its only user until it has been used for a while.

## Steps

1. **The tree** (M). Done: `roadmap-done.md`, 32.1.
2. **Meaning** (M). Done: `roadmap-done.md`, 32.2.
3. **The formatter** (M). Done: `roadmap-done.md`, 32.3. Waffle's `format.py` can go once Waffle uses it.
4. **Changes** (L), `ask_would_accept` among them. Done: `roadmap-done.md`, 32.4. Waffle's `editing.lilac` can go once Waffle uses it.
5. **Trying** (L, after a trial). Done: `roadmap-done.md`, 32.5. Waffle's `trying.lilac` can go once Waffle uses it.
6. **Notes** (M). Done: `roadmap-done.md`, 32.6. Waffle's `noted_code` and `noted_build` can go once Waffle uses it: the editor gives the
   running game a table from places to cards, and `@note` looks there.

1 and 2 need stage 31 and nothing more. 3 needs nothing at all. Shaders made of cards are written in Lilac with words of their own, so
they come along: their word list is a file like any other.

## Decided

1. **`lilac fmt` has one style, and no settings.** It starts from Waffle's. A few of the guide's rules (whole-word names, for
   one) are for a person and not for a formatter.
2. **A function's words for a card stay in its documentation**, as `/// Card:`. It needs nothing from Lilac, and
   the words are beside what they describe.
3. **A comparison is turned around by its opposite** (2026-12-30): `count > 5` becomes `count <= 5`, for floats too. A NaN is the exception, the one value for
   which both are false, and the documentation says so. `not (…)` is left for a type of a program's own that hasn't the other operator.
4. **What is taken out is called `new_function` and `new_value`** until somebody gives it a name (2026-12-30).
5. **`ask_rename` is asked of the file**, since a node belongs to one (2026-12-30).
