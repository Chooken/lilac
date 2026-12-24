# Globals across threads

`docs/roadmap-done.md` 9.15. **Done** 2026-12-22, with the three
recommendations at the end agreed. "As built" says where it differs.

## The hole

The compiler checks what a thread is *given* (`E100`, `E101`). A global is
not given: any function can name it, on any thread.

```lilac
score: Int = 0

Job: structure {
    run: function (self) nothing { score += 1 }     // on the thread
}

main: function () nothing {
    thread: Thread[Job] = Thread[Job].start(Job {})
    score += 1                                      // at the same time
    thread.join()
}
```

One of the two is sometimes lost. With a `List` or a `String` in place of the
`Int`, it is memory that breaks.

## What programs do today

Measured on the compiler's IR, by following calls, functions taken by
address, format hooks and tables from each thread's entry:

| Program | Globals in the build | Thread code reaches | Of those, plain and changed by someone |
|---|---|---|---|
| The Lost Grammar | 34 | 8 | 4 |
| Waffle's demo | 22 | 8 | 4 |
| Moon garden (match3) | 21 | no threads | - |
| `examples/assets` | 24 | 20 | 4 |

The four are the same ones each time, all `Standard`'s: `default_allocator`,
`borrowed_streams`, `exit_hooks` and `exit_hook_count`. The rest are tables
nobody changes, locks, atomics, words used only through `@atomic_*`, and
`thread_local`s. No game has a plain global that changes. The script did not
follow calls through function values, so it may miss some.

Two things follow. The rule costs today's programs nothing, and Waffle starts
its threads with `Os.spawn`, so the rule cannot hang on `Standard.Threads`.

## The rule

> A global that a thread's code uses may not change once a thread may be
> running, unless it is made for sharing.

It is an error (`E103`) when all three hold:

1. **Thread code uses it**: some function a thread can run reads or changes it.
2. **Something changes it while threads may run**: the thread's own code, or
   any code after the first start.
3. **It is not made for sharing**: its type has no `IS_SYNCHRONIZED` answer
   (`Mutex`, the atomics, `Lazy` and `Once` have one), it is not
   `thread_local`, and it is touched other than by `@atomic_*`.

So these need no lock, and are no error:

```lilac
settings: Settings = Settings.DEFAULT

main: function () nothing {
    settings = load_settings()      // before any thread: setup
    workers.start(…)                // threads only read `settings`
}
```

- a table nothing changes;
- a global filled in before the first thread starts and only read after;
- a global only the main thread uses, however often it changes.

## Before the first start

This is the open question the roadmap named. `Heap.default_allocator` is set
in `@entry` and read by every thread, and a game sets its globals up in
`main` the same way.

The compiler reads the program in order from `@entry`. Each function gets two
more facts in its summary (`stays.rs` has the summaries): *may it start a
thread*, and *which globals does it change before that, and after*. A call of
a function that may start one ends the setup; a loop holding one ends it for
the whole loop. Nothing has to be written in the program.

`join` does not bring the setup back:

```lilac
group.join()
total = 0        // an error, if the group's jobs use `total`
```

No thread is running there, but another may have been started elsewhere, and
the compiler would have to prove none was. The fix is an atomic or a `Mutex`,
or handing the value to the job, which is the better program anyway.

## What a thread's code is

The compiler must know no library, so a library says it: `@starts_thread(entry)`,
an intrinsic that does nothing when it runs. `Os.spawn_with` calls it with
the function it was given, which covers `Standard.Threads`, Waffle's workers
and any other runtime. The value is followed back through parameters to the
`ref f` it came from; where that is lost, it is every function taken with that
exact type, as access hooks do.

C can call an `export` on a thread of its own (SDL's audio thread). Counting
every `export` would make the whole of an iOS game thread code, since SDL
calls its `main`. So a wrapper that hands C such a function says so with the
same intrinsic: `SDL.Mixer`'s filters would. An `export` nobody marks is not
checked, and `SPEC.md` says so.

## Lending a global

```lilac
job: ScopedThread[Fill] = ScopedThread[Fill].start(Fill { list = ref names })
names.add("x")              // while the job fills it
```

`E101` catches this for a local and not for a global or a `thread_local`.
Its pass (`loans.rs`) gets globals as places too, and a call made while the
job runs counts what its summary says it does to them.

## The error

```text
error[E103]: `score` changes while a thread may be using it
  --> main.lilac:9:5
   |
 4 |     run: function (self) nothing { score += 1 }
   |                                    ----- a thread uses it here
...
 8 |     thread: Thread[Job] = Thread[Job].start(Job {})
   |                           ------------------------- threads may run from here on
 9 |     score += 1
   |     ^^^^^^^^^^ changed here
   |
   = help: make it an atomic: `score: Sync.AtomicInt = Sync.AtomicInt.new(0)`
   = help: or give each thread its own: `score: thread_local Int = 0`
```

For a type with no atomic, the help is `Sync.Mutex[T]`. The compiler can name
none of these itself, so the advice comes from the library, as `E100`'s does.
One error per global, however many places change it.

## The way out

`ref score as ref unknown` is not followed, as everywhere else: code that
arranges its own turns says so there. `Standard` would need it once, in
`@disconnect`, which has checked that no thread is left.

## In `Standard`

- The exit hooks move into one `Sync.Mutex`. This fixes a real race: today
  `run_exit_hooks` reads the list after letting go of its lock.
- `default_allocator` and `borrowed_streams` are set in `@entry` and
  `@connect`, which is setup. No change.

## What it does not see

- C code, an unmarked `export`, and assembly.
- An address made from a number, or kept as `ref unknown`.
- Order between two threads: "set by the loader before it signals" is an
  error, though the program may be right. A `Channel` or `Lazy` says it.
- Code nothing calls, a generic or not: the check starts from what enters
  the program.
- Another system's code behind an `if` inside a function. Behind a top-level
  one, `lilac check` finds it (since 2026-12-24).

## Building it

1. Reads and plain writes of globals in the summaries, and the two setup
   facts.
2. `@starts_thread`, `E103`, and `Standard`'s changes.
3. Globals in `loans.rs`.
4. The table of cases (`tests/globals.rs`), `SPEC.md`, the book's chapter 16
   (its "Warning: globals" goes), and the time a check takes, measured on
   The Lost Grammar before and after.

## Other ways, and why not

| Way | Why not |
|---|---|
| Every plain global that changes is an error (Rust's `static`) | Most programs have one thread; a beginner's `score` would need a `Mutex` from the first day. |
| A lock around every global | A cost on every read, and it hides the design question. |
| Check at run time in Debug | Races happen when the timing is wrong, so a test run rarely shows one. |
| Only say which globals are shared, in the editor | A warning people learn to pass over; memory still breaks. |

## As built

- It is a pass of its own, `lilac-typeck/src/races.rs`, after the constants
  are known, so an arm a constant rules out does not count. It is not part of
  `stays.rs`, whose summaries leave out writes that free nothing.
- Function values are followed through locals, parameters, fields and tables,
  not by type alone: an exit hook and `main` have one type.
- A type made for sharing is not asked for `IS_SYNCHRONIZED`: its methods take
  `self: readonly`, and a change through one of those does not count.
- A panic's hooks are thread code, since any thread may panic, and so are the
  functions given to `at_exit`.
- Each `test` counts as a program of its own.
- A global of a type whose `@shareable` says no (a plain `Shared`) is an error
  as soon as a thread and other code both use it: a read changes its count.
- The help is the last paragraph of the `///` of the function that says
  `@starts_thread`, plus `thread_local`, which is the language's own.

## Questions

1. **Setup before the first thread needs no lock.** *Recommended*: yes, worked
   out by the compiler as above.
2. **After a `join`, is changing such a global still an error?**
   *Recommended*: yes, and the fix is an atomic, a `Mutex` or the job's own
   field.
3. **C's threads are checked only where a library marks the function.**
   *Recommended*: yes, with `SDL.Mixer` marked.
