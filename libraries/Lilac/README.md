# Lilac

The compiler inside a Lilac program: what is wrong in a project, what a file is made of, what can stand at a place in it,
where a name is declared, and what a function does. It checks again after each change, on threads of its own.

```lilac
code: Workspace = Workspace.open("games/lamp") else -> problem: OpenProblem {
    print_line($"{problem}")
    return
}

// In every frame:
loop if code.next_news() -> news: News {
    match news {
        .Problems -> found: List[Problem] => show(found)
        .CompilerFailed -> why: String => print_line(why)
    }
}
```

What a file is made of, comments and broken code included, is its `CodeTree`:

```lilac
file: CodeFile = code.file("src/lamp.lilac") else {
    return
}

asked: Question[CodeTree] = file.ask_tree()

// Later, when `asked` has its answer:
functions: List[Node] = tree.functions()
statements: List[Node] = functions.read(0).statements()

if statements.first() -> first: ref Node {
    print_line(first.get_text())

    // What it is after an edit, in the file's next tree. Fails when it is gone.
    now: Node = next_tree.same(first) else {
        return
    }
}
```

Code that is still being typed has a tree too, and says where it isn't whole: `node.has_mistake()` for one in the node itself,
`node.contains_mistake()` for one anywhere in it, and `node.has_mistake_in_head()` for one in front of a function's or an `if`'s body.

What a function does with some values, without a build:

```lilac
asked: Question[Trial] = file.ask_try(place, List[String] { "4.0", "Lamp { oil = 2 }" })

// Later, in `trial`: what it gave, and what each line made and how often it went by.
if trial.gives.first() -> light: ref TrialValue {
    print_line($"{light.name}: {light.made}")
}
```

It runs beside your program, never in it: no file is written and nothing is sent. What hangs on such a thing isn't known, and an
endless loop ends.

Code in no file, such as what somebody types into a slot, is read at once by a `CodeReader`.

What the code means is asked for too: `file.ask_meaning()` has the type of each value and what each name stands for, wherever that
is declared, and there are questions about one place.

```lilac
asked: Question[Reply[Fits]] = file.ask_fits(argument, 20)

// Later, when `asked` has its answer:
if reply.is_current {
    fits.all.for_each((fit) {
        menu.add(fit.code)
    })
}
```

| Ask | For |
|---|---|
| `ask_meaning()` | `type_of(node)`, `wanted_at(node)` and `target_of(node)` for all of the file |
| `ask_values(node)` | Every value with a name there |
| `ask_fits(node, most)` | What could stand there, the likeliest first |
| `ask_fitting_places(type)` | Where a value of a type can go, for one that is being dragged |
| `ask_type_members(type)` | What a value has |
| `ask_uses(node)` | Everywhere it is used, and who changes it |
| `ask_flow(first, last)` | What some statements take, make and change, and how they leave |

They are answered at once, from the last check. An answer says whether something was changed since (`is_current`), and one about
what was written after the check says that nobody knows yet.

`file.set_text(text)` gives the compiler what somebody is writing, and `file.replace_text(range, text)` only what they changed, which
takes no longer for a long file.

For somebody who writes code as text, there are questions about a place in it. All of them take what was given with `set_text`, saved
or not.

| Ask | For | Answered |
|---|---|---|
| `ask_members(place)` | What can stand there | From the text of now |
| `ask_call(place)` | The function whose arguments are written there, and which one | At once |
| `ask_description(place)` | What a name is and its documentation, or a value's type | After the check |
| `ask_definition(place)` | Where a name is declared | After the check |
| `ask_corrections(problem)` | What would correct a problem, as changes | After the check |
| `ask_layout()` | The change that `lilac fmt` would make | At once |

A place that a running program names, in a stack trace or a note (`build.notes`), leads to its node: `file.ask_tree_of(text)`
has the tree of the text it was built from, `built.statement_at(line, column)` the statement there, and `tree.same(statement)` finds
that in the text of now.

### Changing it

A change is asked for by the nodes it is about, and comes back as places in the text. Everything else stays as it is, comments
and spaces too, and it is one step to take back.

```lilac
asked: Question[Reply[CodeChange]] = file.ask_change(.replace(value, "speed * 2.0"))

// Later, when `asked` has its answer:
code.apply(change) else -> why: String {
    print_line(why)
    return
}

```

`change.reversed()` is a change too, the one that takes it back.

| Ask | For |
|---|---|
| `ask_change(edit)`, `ask_changes(edits)` | Other code in a node's place, around it, before or behind it; moving and removing one; its comments (`CodeEdit`) |
| `ask_rename(node, name)` | Another name in all files, or why that would change what something means |
| `ask_extract_function(first, last, name)` | A function of some statements, with a call in their place |
| `ask_extract_variable(node, name)` | A name for a value, in a line before |
| `code.ask_would_accept(change)` | The problems that the project would have with it |

`apply` gives the compiler the texts, as `set_text` does. Writing them to the disk is up to you: `file.get_text()` has each.
A program that keeps the texts itself takes `change.files` instead, whose `apply_to(text)` gives the new one.

`examples/workspace` is a whole program. Its README says where the compiler's shared library is looked for.

- **It closes itself** with the last copy of a `Workspace`, and unloads the compiler with it.
- **A mistake in the compiler is news**, and what was known before stays. A crash that is no panic (its memory
  or its stack ran out) still ends the program.
- **It needs memory**: about half a gigabyte for a small game with Waffle, and more than twice that during a check
  after a change.
- **It reads, checks and tries.** `lilac build` builds.
- Each `Workspace`, `CodeFile` and `Question` stays on one thread.
- On Linux the program needs `--libc`.

This folder is mounted like any library. Its `lilac.toml` is for its own tests.
`crates/lilac-c-api` is the shared library, with a header for C.
