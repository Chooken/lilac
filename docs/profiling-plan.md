# Profiling: where the time and the memory go

> **Wanted** (2026-12-29), as stage 33 of the [roadmap](roadmap.md). Nothing is built yet. Most of it exists in Waffle
> (`src/Waffle/Profiling`, 2,600 lines) and works on Windows. It moves here, for every program and every system, and Waffle's
> window becomes one way to look at it.

## How it should feel

Without changing the program:

```
$ lilac profile
    Finished release in 0.9s
     Running search

2.41 s, 2,204 looks at 5 threads

Where the time went                         itself     with calls
  count_words            words.lilac:41      38.2%        61.0%
  String.contains        Standard             17.5%        17.5%
  ...
Look at words.lilac:47: it asks for memory 120,000 times a second, in a loop.
Kept in build/profile/search.profile
```

`lilac profile --compare before.profile` says what became quicker or slower. `lilac test --profile` is left for later.

To see a part by its name, one line says so. It ends with its block:

```lilac
find_paths: function (self) nothing {
    _part: Profiling.Part = Profiling.measure("Finding paths")
    ...
}
```

A program that shows its own numbers, as a game does, asks for them: `Profiling.start()`, then `profiler.report()`.

## Three parts that don't know each other

| Part | Where | What it does |
|---|---|---|
| **The recorder** | `Standard.Profiling`, in the program | Notes addresses, times and sizes, and nothing else. No name is looked up, so it is small, and quick enough to leave on |
| **The profile** | a file, or a pipe while the program runs | All that was noted, and which build it was. One format for every viewer |
| **The reader** | a library beside `Standard`, used by viewers | Gives addresses their functions and lines from the debug information, adds up, and says in sentences what matters |

So a program from another computer, or one that has crashed, can be looked at later. A viewer needs no access to the program.
`lilac profile` is a viewer, Waffle's window another. The profile can also be written as Chrome's trace format, which
several free viewers read: there is something to look at from the first step on.

## What is recorded

- **Which function each thread is in**, about a thousand times a second. The thread stands still only while its stack is copied, and
  nothing may allocate or lock then. Waffle sees the main thread only. This sees all, with the names `Threads.set_name` gave them.
- **Parts with names**, on any thread, one inside the other. When nobody records, one costs a look at one global.
- **Rounds**: `Profiling.begin_frame()` for a game's frames, or a server's requests. A viewer can then show the slow ones instead of
  an average.
- **Memory**: how often, how much, by whom, and what is still in use. `count_memory()`, which had to come first in `main`, goes:
  the runtime sets it up, or `GeneralAllocator` asks one global on each call, whichever measures as free.
- **Waiting**: for a lock and which one, for a thread, a channel or the disk. `Sync` knows, and a sampler alone can't tell waiting from working.
- **Numbers over time**: `Profiling.count("enemies", 40)`.
- **What the program needs of the computer**: processor and memory.

## What stays in Waffle

- The graphics card's times. The recorder takes *tracks* from outside: a name, and parts with their times. Waffle fills one.
- What a part is for (game, editor, drawing, waiting). Here a part has a free word for its kind, and Waffle gives it those four.
- Its advice about players and frames. General advice is the reader's: a function that takes half the time, memory that only grows, a
  round ten times as long as the others, threads that wait for one lock.
- The window. As a program of its own it opens a profile, or starts a program and shows it live, for any Lilac program. Waffle ships it.
  `lilac profile --open` gives the file to whatever the system opens `.profile` files with, so `lilac` names no viewer.

## The hard parts

**Finding who called whom.** On Windows every function says how to find its caller, and Waffle uses that. Elsewhere that takes
an interpreter for a small language. Instead the backend keeps frame pointers wherever it writes debug information: then the way up is
a list of addresses on every system. That costs a register: it is measured on `bench/`, and may be 2% at most. It also makes the place
of an allocation cheap to note everywhere.

**Stopping a thread.**

| System | How |
|---|---|
| Windows | `SuspendThread`, as Waffle does |
| macOS | `thread_suspend` and `thread_get_state`, which a program may use on its own threads |
| Linux | A signal to the thread, whose handler copies the stack. A native program has no C library, so the handler and its way back are an `assembly function`. Every call to the system has to be begun again when a signal cuts it short. If a trial shows trouble there, the kernel's own sampler (`perf_event_open`), which some computers forbid |

**Names and lines.** Windows reads a `.pdb` with a library it always has. For Linux and macOS the reader reads DWARF 4 itself: the tables of lines,
functions and what was inlined into what. It is the largest new piece, and only a viewer needs it.

**Code that goes.** A library that is unloaded takes its functions with it. Waffle has to say so today (`code_goes`, `code_came`). `Runtime.load` and `unload`
know it already, so they say it themselves.

**How `lilac profile` turns it on.** As `lilac test` picks its test: an environment variable that `Standard.Runtime`'s entry reads, in a build made
for it only (a constant in `@builtin.Build`). An ordinary program has none of it. The compiler learns no name in `Standard`, and
another runtime can do the same.

**Release, with names.** `lilac profile` builds in Release with debug information, since a Debug build is slow in other places.

## Steps

1. **Parts, rounds, numbers and memory** (M): `Standard.Profiling`, the profile's format and Chrome's. From Waffle's `timeline`, `profiler` and
   `allocations`. *Done when* a part costs under 2 ns while nobody records and under 50 ns while somebody does, eight threads record at once,
   and a program that uses none of it is no byte larger.
2. **Which function** (L): the sampler for all threads on the three systems, frame pointers, unloaded libraries. *Done when* a program whose shares are
   known by design is measured within 2% of them on each system in CI, and a program that allocates and locks on eight threads
   while it is sampled for ten minutes never hangs.
3. **The reader** (L): names and lines from `.pdb` and DWARF, inlined functions too, the sums and the advice. *Done when* it agrees with
   `llvm-symbolizer` on every function of `tests/standard`, on each system.
4. **`lilac profile`** (M): build, run, say it in words, keep it, compare two. It is written in Lilac: the first tool here that
   is, built by `scripts/package.sh`, and `lilac profile` starts it. In Rust the reader would have to be written twice. *Done when* the book's chapter that makes a program
   faster uses it.
5. **Live** (M): the same profile over a pipe while the program runs. *Done when* a second program shows the first one's functions half a
   second later.
6. **Waffle** (M, in its own repository): `Waffle.Profiling` keeps the card, its kinds and its advice. The window becomes a program
   of its own too. *Done when* it shows a Lilac program that has nothing of Waffle, and the editor's profiler can do all it does today.

1 needs 30.3 (bytes), and 4 and 5 need 30.2 (starting a program). None waits for the others in stages 31 and 32. The names of `Profiling`'s functions are
settled in step 1.

**Not here:** measuring how long one small function takes, over and over, as `bench/` does by hand. It is another tool (a `bench` beside `test`), and can use
the same recorder later. iOS and Android come with their stages.

## To decide

1. **`lilac profile` is written in Lilac.** Recommended, for the reason in step 4. It is also the first real test of 30.2, and of the package without a Rust program for each tool.
2. **Is the profiler part of `Standard`, or a bundled library beside it?** Recommended: the recorder in `Standard`, since `Sync`, `Heap` and
   `Runtime` have to talk to it. The reader is a bundled library (`Profile`), so that `Standard` doesn't grow by a debug format.
