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
