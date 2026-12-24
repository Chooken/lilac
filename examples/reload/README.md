# Changing a game while it runs

Two projects: `game`, a small terminal game built as a shared library, and
`host`, the program that stays up. The host loads the game, holds its
state, and every second looks whether the library changed. When it has,
the host loads the new one and goes on with the same state: change a line
in the game, build it, and the running program shows it.

## Running it

Build the game, then the host, then start the host with the game's
library (`game.dll` on Windows, `libgame.dylib` on macOS, `libgame.so` on
Linux):

```powershell
cd examples/reload/game
lilac build
cd ../host
lilac build
build/debug/host ../game/build/debug/game.dll
```

On Linux, build the host with `lilac build --libc`: only the C library's
loader loads a library there.

Now change `GREETING` in `game/src/game.lilac`, or the ball's `"O"`, and
run `lilac build` in `game` again from another terminal. Within a second
the host shows the change, the version in its last line goes up, and the
ball goes on from where it was. Esc or Ctrl+C quits.

`host --check <first> <second>` is what CI runs, with no terminal: three
frames of one library, then three of the other over the same state,
printing what each says about it.

## How it works

`Standard.Runtime.load` loads the library, and the library uses the
host's runtime while it is loaded: its allocator, its standard output and
its exit hooks. So the state the game makes is allocated by the host and
outlives the code that made it. Dropping the `Library` gives all that back
and unloads it.

The host loads a numbered copy of the library (`game.dll.2`), never the
file itself: Windows keeps a loaded library's file from being written, and
the game's build has to write it again. A library half written when the
host looks is refused, and loaded once it is whole. A library built by
another compiler, in another mode or from other library sources is refused
too, with a note in the last line.

On Windows a debugger attached to the host keeps the game's `game.pdb` open.
The build then writes `game.1.pdb` instead, so you can change the game while
you debug it.

On macOS the system never takes an unloaded Lilac library out of its
memory, since each has `thread_local` memory. Loading the same file again
would give the old code back, which the numbered copies avoid too, and each
reload costs the size of the library until the host ends.

## What a library may leave behind

When a library is unloaded, its code and its constants go. What it made
stays, and the next version uses it, so it must not point into that code.

It **may** leave:

- Anything allocated with the default allocator: the program's, so the
  state, and the `String`s, `List`s and `Map`s in it (empty ones too).
- Plain values: numbers, structures and eithers of them, `Character`s,
  terminal `Style`s.

It **may not** leave:

- **A function reference** (`ref some_function`) to its own code, or one it
  found in itself. The host's `frame` and `describe` are found again in
  each version for this reason.
- **A table of functions** made from its own code: an `Allocator`,
  `Writer`, `Reader` or `Formatter` over a type it defines, or over one
  of `Standard`'s made in the library (an `ArenaAllocator` it created
  holds the library's copy of the table).
- **Text that points at a literal**: a `@byte_buffer` constant such as
  `GREETING`, a `Format`, a `Gathered`, a `CString.literal`. Copy it into a
  `String` first; `String.new` does.
- **A running thread.** Join every thread it started before it is
  unloaded: unloading panics otherwise, since that thread's code is about
  to go.

And the state must keep its shape. Change what the game does as you like,
but change `State`'s fields and the old state no longer fits the new
code: start the host again. Its exit hooks are taken back when it is
unloaded. Standard input and the process arguments are still the
library's own, so leave reading them to the host.
