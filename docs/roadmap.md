# Lilac roadmap

> Rewritten on 2026-12-24. This is everything still to do, and nothing
> that is done. Stages 0 to 10 are finished: [their
> record](roadmap-done.md) keeps the old step numbers, so new stages start
> at 11.

The goals behind it:

- **A beginner's first programs need no apologies.** The book
  (`docs/book/`) explains nothing away.
- **The compiler favours no library and no operating system.** Someone
  can write another standard library, or an operating system of their own.
- **It is quick where games need it**, without asking a beginner to know
  why.
- **A phone game can be written in Lilac**, and Android can be added later
  without changing games.

## The order

| Stage | What | Needs | Size |
|---|---|---|---|
| 11 | CI passes on every system | one more run | M |
| 12 | The compiler favours no operating system | one CI run | L |
| 13 | Loose ends | nothing | mostly S |
| 14 | Gaps in `Standard` | nothing (14.4 and 14.5 are better after 11) | L |
| 20 | Closures | nothing | XL |
| 15 | Speed: every program, then math | nothing | XL |
| 16 | Vector instructions | 15.3 | XL |
| 17 | iPhone: notifications and purchases | a Mac and a phone | L |
| 18 | Android | 17's surface | XL |
| 19 | Checked builds | nothing | L |

Sizes (S, M, L, XL) compare steps with each other.

**11, then 12.** They go first because code for Linux and macOS is written on
Windows, so only CI shows it working, and 12 changes the riskiest part of
it.

**20 comes right after 14**, out of number so the steps after it keep theirs.
Sorting, work spread over threads and iterators all read better with it.

**After that, nothing is forced.** 13 fits in anywhere. Three steps are worth
doing early. 15.1 speeds up every program. 13.7 and 15.2 change how number
code is written, which costs more the longer it waits, so they go together,
13.7 first. The rest of 14 and 15, and
all of 16, go best when a game asks. 17 and 18 wait for hardware.

Waffle waits for nothing here.

## Ground rules

- A step is one commit (or a few) that passes the `AGENTS.md` gates, and
  `AGENTS.md` and `SPEC.md` change in the step that changes what they say.
- A bug fix lands with a test that failed before it.
- A step that fixes something the book works around also fixes the book:
  the listing and the prose.
- A change to `Standard` is logged in `docs/standard-changes.md`. One
  that renames or changes a signature also updates `libraries/`,
  `examples/`, Waffle, and the guide's engine
  (`docs/graphics-engine/tools/engine`), which is Waffle's copy.
- Snapshots (`tests/ui/*.lir`, `*.ll`) stay byte-identical except where a
  step says otherwise. A re-bless is its own commit.
- A step that claims a speed-up is measured before and after
  (`lilac check --timings`, release compiler, `Standard` mounted).
- The compiler names no library type, function or convention.
- No new warnings. Optional advice is a faded editor hint.
- A plan never picks an error number. The step that adds the error takes
  the next free one in `lilac_error::codes`.
- An intrinsic is one operation that every processor has its own
  instruction for (arithmetic, atomics, vectors), or something only the
  compiler knows (sizes, layouts, reflection). What belongs to one
  operating system or one processor goes in a library, as an `extern` or
  an assembly function.

---

## Stage 11: CI passes on every system

### 11.1 One passing run (M)

`.github/workflows/ci.yml` has run five times, last on 2026-12-22 at commit
`a40e15b5`, and has never passed. In that run, `cargo test` failed on
Windows, Linux and macOS, and the iOS job failed at "Link for a device".
Formatting and clippy passed.

**Started** (2026-12-24). Of the 42 failures in that run, most came from a few
causes, each fixed since:

- GNU `ld` read the `@` of a hook's symbol as a version, so nothing linked
  through a C compiler on Linux. ELF objects spell it `$` now.
- Native Linux programs in Release lacked `bcmp`, which the optimizer calls.
- `--libc` programs on Linux didn't link C's math library.
- SDL's frameworks for iOS lacked CoreMedia.
- The rest were tests that assumed Windows, this machine's line endings, or a
  quick computer. The two macOS crashes were a test taking memory that macOS
  still used.

CI also names the failing tests on the run's page now, where no sign-in is
needed, and uses actions that run on Node.js 24.

The run of `eaf738ad` passed on Windows, Linux and iOS, with nothing skipped on
the first two. On macOS one test program failed, since it expected the words of
Intel's assembler. That is fixed, and waits for the next run.

**Done when** one run is green on every job.

### 11.2 What that run has to show (S)

**Done** (2026-12-24), by the run of `eaf738ad`. These were written on Windows
and had only been linked for the other systems. Each has a test that runs it:

| What | Where it ran |
|---|---|
| Threads, and `thread_local` globals, in a native program | Linux and macOS |
| Loading, swapping and unloading a shared library | Linux and macOS |
| Waiting on an address (`__ulock_wait2`) | macOS |
| `examples/bare` boots | Linux, in QEMU |
| `examples/ios` starts in the Simulator | macOS |

---

## Stage 12: The compiler favours no operating system

Linux is the only system with intrinsics of its own. Windows and macOS are
reached through ordinary `extern`s in `Standard`. This moves Linux's out,
as assembly functions (6.4 in the finished stages).

What stays in the compiler is what it has to know to write a program at all:
the object format, how the system starts a program, and the main thread's
`thread_local` memory, which has to exist before any Lilac code runs. Every
system has its own version of that.

### 12.1 Unused assembly functions are left out

**Turned down** (2026-12-24). Something other than Lilac code may use one: the
linker enters `examples/bare` at its `boot`, and C or a linker script can name
one too. Dropping what Lilac doesn't call would break those. Keeping them costs a
few dozen bytes in a Linux program, and 40 ms in a build that has any, which is
assembling them once to report mistakes.

### 12.2 System calls (S–M)

**Done** (2026-12-24). `@linux_syscall` is `Os.Linux.system_call`, an assembly
function for x86-64 and one for AArch64. Anywhere else it is a `@compile_error`
that `Standard` words, with the calls that led to it. The two small runtimes in
`tests/libs` have their own.

### 12.3 `thread_local` memory, for any system (M–L)

**Done** (2026-12-24). `@linux_tls_size` and the layout that was hidden inside
`@linux_thread_clone` are `@thread_local_size()` and
`@thread_local_setup(area, bytes)`. The layout is LIR now
(`lilac_ir::runtime::thread_locals`), and a backend writes one function for
it: `@image_header`, the address of the ELF header.

- Where the system lays out a thread's memory, the size is 0 and there is
  nothing to set up. So it is on a machine with no system, where a
  `thread_local` is one global: thread-locals on a system of one's own still
  need the compiler to know how that system's programs are laid out.
- Both processors' layouts were run on 30,528 made-up program headers and
  compared with the ABI's rules written in C.

### 12.4 Starting a thread (M)

**Done** (2026-12-24). `@linux_thread_clone` is `Os.Linux.clone_thread`, an
assembly function per processor. **Not yet run on Linux:** it needs a green CI
run, like the rest of this stage.

### 12.5 Tidy up (S)

**Done** (2026-12-24). `E035` is retired and its page says what replaced it,
`Target::has_syscall` is gone, `SPEC.md` §3 says what an intrinsic is, and
`docs/math-plan.md` plans `cpuid` as an assembly function. `@spin_hint` stays:
each processor has its own instruction for it.

---

## Stage 13: Loose ends

None needs another.

### 13.1 `STDLIB.md` describes what exists (M)

It calls itself "design inventory, not implemented". It lists types that
don't exist (`RwLock`, `Unique`, `Rc`, `Arc`), and its "known language gaps"
were mostly closed long ago. Make it a map of the library as it is, and
move anything still wanted here.

**Done** (2026-12-24). It is a map of every namespace, and a test checks that
it names every public type (`crates/lilac-parse/tests/standard_docs.rs`). What
it still wanted is at the end of stage 14.

### 13.2 Bounds panics say the index and the length (S)

**Done** (2026-12-24). "index out of bounds" is "index 7 is out of bounds: the
length is 5". A runtime with no `@format` for `@bit_native` keeps the old words.

### 13.3 An editor hint for `else break` (S)

**Done** (2026-12-24). An `else break` after a `loop if` is faded, and a quick
fix removes it.

### 13.4 Readable values in lldb (S–M)

On Linux and macOS a debugger still shows `Int` as `{data = 9}`. `Standard`
gets lldb formatters like its `.natvis`. It needs a working lldb, so a Linux
or macOS machine, or CI. Also open `Standard`'s `.natvis` in Visual Studio
once, which has only been tried in WinDbg.

**Done** (2026-12-25), but for the look in Visual Studio. A build with debug
information writes `obj/lilac_<name>.py`, which lldb loads with `command script
import`: it shows the program's eithers, and loads the files libraries name
(`link.lldb`, `Standard`'s is `standard_lldb.py`). It works with a PDB's names and
with DWARF's. Tried live on Windows with the lldb inside Rider; Linux and macOS
run the same test in CI. That test also found that a breakpoint on a local's
line stopped at the start of the function first, with every value still zero.
A function's memory is now set up on its first line.

### 13.5 Globals across threads, everywhere (S–M)

**Done** (2026-12-24). `lilac check` looks for `E103` in each other build that
picks a top-level arm of the project's own. A generic nothing uses needed
nothing: the check starts from what enters the program, so code nothing calls
is never at fault.

### 13.6 `s += x` in a loop (S)

**Measured** (2026-12-24). A local is fixed: ten additions copy nothing, also
with method calls between them. A **field, a global and a `ref` parameter still
copy each time**, so `self.text += line` in a loop is slow.
`self.text.add(line)` is not.

**Needs a yes.** `SPEC.md` says there are no separate in-place hooks, and this
would add them: an optional `@add_assign: function (self, other: T) nothing`
(and one each for `-=`, `*=`, `/=` and `%=`), which `+=` calls where there is
one, and `x = x + e` where not. `String` would have it, and Waffle's vectors
wouldn't need it. Moving the text out of the field and back needs no hook, but
goes wrong when both sides are the same string.

### 13.7 Conversions that have to be asked for (M)

**Done** (2026-12-24). The hook is `@cast`. What follows is the design as agreed.

A `@conversion` runs by itself wherever the type is expected, and `as` is
the same thing written out. So a type can't offer a conversion that only
`as` may use. A second hook does that:

```lilac
@cast: function (from: Float64) Float32 => from.to_float32_rounded()

small: Float32 = big as Float32    // runs it
small: Float32 = big               // E043, and the fix adds `as Float32`
```

- `as` looks for a `@conversion`, then a `@cast`. Nothing else looks for a
  `@cast`: not assignments, arguments, operators or `match`.
- It is one step like a `@conversion`, takes its source by value or
  `readonly`, and cannot fail. Declaring both for one pair of types is an
  error.
- `@has_hook(@cast, …)` finds one, like any hook.
- **In `Standard`, `as` goes between any two number types.** Agreed on
  2026-12-24: whoever writes a cast expects to lose something, so each does
  the usual thing:

  | Cast | What it does | The same as |
  |---|---|---|
  | integer to float, or to a narrower float | rounds to the nearest | `to_floatN_rounded` |
  | float to integer | drops the fraction: `3.9` is 3, `-3.9` is -3. Past the ends it gives the nearest end, and NaN gives 0 | `to_intN_truncated` |
  | integer to a narrower one, or one of the other sign | keeps the low bits: 300 as `Uint8` is 44 | `to_intN_wrapping` |

- The methods stay: the long names for code that wants to say what happens,
  and `to_uint8()`, which fails when the number doesn't fit. `E043` on a
  plain assignment offers `as` first, then those.
- A literal that doesn't fit is still an error: `300 as Uint8` is a mistake,
  not a cast of a value.
- **Not** where a value could be invalid rather than inexact: a number to a
  `Scalar` or to an either still goes through the function that can fail.
- **People can find out exactly what a cast does.** The step isn't done
  without all of these:
  - the book's chapter 3 teaches it: the table above, an example of each row
    with its output (which the book's test runs), and when to use a method
    that can fail instead;
  - appendix A has the full table, for looking up: every pair of kinds, the
    ends of each range, NaN, the infinities and `-0.0`;
  - every `@cast` in `Standard` has a `///` doc saying what is lost, with an
    example;
  - hovering `as` in the editor shows the conversion it runs and that doc,
    for your own types too. Today it shows nothing;
  - the `E043` page explains `@conversion` and `@cast` side by side, and
    `SPEC.md` has the rules.
- `@cast` is a working name.

---

## Stage 14: Gaps in `Standard`

### 14.1 Files and folders (M)

List a folder, create, rename and remove one, and ask a file's size and
times. Waffle gets these from SDL today. `docs/io-plan.md` left them for a
plan of their own, so start with a short one.

**Done** (2026-12-24), as `docs/files-plan.md` says. Removing a folder with all
that is in it is left out: done by path it can be tricked into removing
something else.

### 14.2 What kind of character is this? (M)

`is_letter`, `is_digit`, `is_whitespace` and the rest on `Scalar` and
`Character`, `digit_value`, and comparing and searching text without regard
to case (`docs/string-plan.md`, phase 6).

**Done** (2026-12-24). Every scalar is checked against Unicode's own files.

### 14.3 UTF-16 and C strings (M)

A UTF-16 view, `from_utf16`, and `String` to and from C text
(`docs/string-plan.md`, phase 7). `Os.Windows` then converts in one place.

**Done** (2026-12-24). A number out of a string stays `Int.parse(text)`: a
`to_int` beside it would be a second way to say the same.

### 14.4 `RwLock` and `Semaphore` (S–M)

Many readers or one writer, and a counted limit (`docs/mutex-plan.md`, 7).
Each gets a model that tries every interleaving, as the channel has.

**Done** (2026-12-24). A global may now also be built by a `=>` function whose
body is an `if` value, so `Semaphore.new(0)` is an error at compile time.

### 14.5 Work spread over threads (M)

A thread pool, and `parallel_for` over chunks of a list
(`docs/threads-plan.md`, "Later"). Scoped threads exist, so the work may
borrow the list. The pool is an ordinary value that ends its threads when it
drops: nothing to set up or shut down.

**Done** (2026-12-24): `Threads.parallel(ref list).for_each(work)`, and
`for_each_on(pool, work)` on a `ThreadPool`. A million square roots, twenty deep,
took 4.5 ms on 16 threads against 36 ms on one. For ten thousand items a kept
pool pays (0.07 ms against 0.36) and starting threads does not (0.6 ms).

Its tests found two compiler bugs, both fixed. `mutex.lock().value() += 1`
unlocked before it stored, so additions were lost. More widely, a reference into a
temporary outlived it. And a job that borrows, given to a generic that stores it,
could stop the compiler instead of being an error.

### 14.6 Examples in the docs are tested (S–M)

A `lilac` block in a `///` comment is built and run like the book's
listings, with the same tags (`docs/c-interop-plan.md`).

**Done** (2026-12-24), a little differently: the 59 examples are pieces of
programs, so each is compiled inside a small program that has what it uses, and
none is run. Two showed code that no longer compiled.

### 14.7 String speed (M)

`bench/string` first, against Rust and Swift where they are installed, then
only what it shows (`docs/string-plan.md`, phase 8).

**Done** (2026-12-24), with 15.1, since what `bench/string` showed first was not
about strings. Swift isn't installed, so it compares with Rust. In nanoseconds, a
byte of 100 kB of English text unless it says otherwise:

| | Before | After | Rust |
|---|---|---|---|
| `==` and `compare` | 0.20, 0.46 | 0.03 | 0.01 |
| copying through a `Format` | 0.99 | 0.22 | |
| finding text that isn't there | 0.30 | 0.11 | 0.02 |
| walking scalars | 16 | 1.2 | 0.4 |
| `uppercased` | 1.6 | 0.31 | 0.03 |
| `replacing` spaces | 17 | 9 | 1.2 |
| appending a word (each) | 35 | 21 | 1.9 |
| making a long string (each) | 247 | 86 | 42 |
| sorting 100,000 strings (each) | 4,590 | 490 | 77 |

What was behind it, for every program:

- `memcpy` and its like went one byte at a time on Windows and Linux.
- Copying a slice or list ran a loop over elements even when a copy is only
  bytes. `@copies_bits(T)` tells.
- Small structures were copied as one piece right after being written as two,
  which makes a processor wait.
- `<` on strings copied both of them.

Text still compares by its characters, not its bytes, which is part of what is
left. The rest waits for vector instructions (stage 16). Copy-on-write is not
worth it: a copy of a short string allocates nothing.

### When something needs it

Wanted by the old `STDLIB.md`, and by no program yet: a queue open at both
ends, a priority queue, `binary_search` on a list, times and durations as types
(`Os` counts nanoseconds), reading any environment variable from
`Standard.Process`, and starting another program.

---

## Stage 20: Closures

A function written where it is used, with the variables around it:

```lilac
Threads.parallel(ref pixels).for_each(function (pixel) { pixel.light += amount })
names.sort_by(function (a, b) => a.age < b.age)
```

Agreed on 2026-12-24. It is short for what a program writes today: a structure
with a field for each variable the function uses, and a `run`. So nothing goes on
the heap, and a call to one is inlined like any other.

- **The variables are found, never listed.** What the body uses from around it
  is what it captures.
- **Whoever receives it says whether it may borrow.** A parameter or variable
  of type `scoped function (…) …` takes one that borrows its variables. One of
  type `function (…) …` takes one that owns them, each copied or moved by the
  usual rules. `scoped` means what it does before `structure`.
- **`return` leaves the closure**, not the function around it.

### 20.1 A parameter that takes any function (L)

`work: function (item: ref E) nothing`, with no `ref`, takes a plain function, a
closure, or a structure with a `@call` hook. It is generic without saying so: a
copy is compiled for each. Such a type is an error today (`E077`), so nothing
changes meaning. `ref function` stays the address of one plain function.
`Standard`'s `sort_by`, `parallel` and `ThreadPool.start` take these instead of a
structure with a `run`.

**Done** (2026-12-24): SPEC.md §4, "Closures"; `closures.rs` in `lilac-typeck`. `Once.run`
takes one too. `for_each`'s index is a method of its own, `for_each_with_index`.

### 20.2 Closures that borrow (XL)

`function (…) outs => value` or `{ … }` as a value. Parameter types and outs may
be left out where the type expected says them. It is a `scoped` value, so the
checks for `E072`, `E080`, `E099`, `E100`, `E101` and `E103` have to see its
captures as they see a scoped structure's fields. Each gets a test that fails
without it.

**Done** (2026-12-24): a closure *is* a scoped structure, with a field for each variable, so
no check needed changing; `crates/lilac-cli/tests/closures.rs` has the cases.
Also `name: function (…) … { … }` in a function, a closure with a name.

### 20.3 Closures that own what they use (L)

For a job that outlives the function that made it. A value that only moves is
gone afterwards, and using it is `E063`, which names the closure that took it.
The editor shows on hover what a closure borrows and what it takes.

**Done** (2026-12-24). What only borrows (`self`, a `ref`) cannot be kept: `E106`.

### 20.4 Warnings that can be turned off (M)

A closure that owns `total` and says `total += 1` changes its own copy. That can
be meant (a counter kept from call to call), so it is allowed, but it is easy to
mean the other one. It is worth a warning, and the compiler has none today: what
it notices about style goes to the editor as a faded hint.

So first a short plan: which few things deserve a warning, and how a program says
"this one is meant" at the place itself. A build that prints a warning nobody can
silence is worse than none, and so is one that prints many. Until it is done the
editor's hint says it.

**Done** (2026-12-24): `docs/warnings-plan.md`. The rule is that a warning is never wrong, or
the code has a plain way to say "this is meant", so there is nothing to turn off.
`W001`, the only one, is a closure that sets its copy and never reads it. A
counter reads its copy, which is the sign that it is meant.

### 20.5 The book (M)

A chapter after function values, and shorter listings where a structure with a
`run` was only there to be passed on.

**Done** (2026-12-24): in chapter 13 itself, which now starts from closures and leaves
`ref function` for what is stored.

**Left out for now:** a list of different closures, which needs each one on the
heap behind a common shape.

---

## Stage 15: Speed

15.1 and 15.2 are small and help everyone. The rest makes `sin`, `exp` and
the others as quick as C's while still exactly rounded. Today `Float64.sin`
takes about 300 ns, against 3.5 ns in C. The design is in
[`math-speed-plan.md`](math-speed-plan.md), and the CPU setting in
[`math-plan.md`](math-plan.md), phase 8.

### 15.1 Functions are private to the program (S) [speed 1]

LLVM keeps every call, because it assumes something outside could make it.
Marking functions internal let it inline across the program and made `exp`
40% quicker in a trial.

- Modules are now written in parts at `O0`, which need their functions
  visible to each other. Only a whole module can do this.
- **Measure** Waffle's demo and The Lost Grammar too, and the time a Release
  build takes.

**Done** (2026-12-24), with 14.7. `exp` went from 13 to 7.5 ns and `ln` from 16 to
11. At first the other functions got 15% slower: LLVM had put the big
software multiply-add inside a small, busy function, so that one is now never
inlined. With LLVM's joining of scalar operations (SLP) off as well, every
function is faster, by 14% on average. The demo builds in 8.2 s instead of 9.9 and
is 12% smaller; The Lost Grammar is 20% smaller.

### 15.2 `Float.sin(x)` (S–M) [speed 0]

Agreed on 2026-12-24:

- **`Float` is an alias for `Float64`**, on every target and in every
  project. It is not a setting: a library written for one size could fail to
  compile, or be laid out differently, under the other. Games write `Float32`
  where size matters.
- **What math writes as a function is one of the type's.** `sin(x)` is a new
  value made from `x`, not something `x` has: `Float.sin(x)`,
  `Float.sqrt(x)`, `Float.pow(x, y)`, `Float.atan2(y, x)`.
- **Adjusting a number you have stays a method**, so it reads in a chain:
  `speed.abs().min(limit)`. That is `abs`, `floor`, `round`, `min`, `max`,
  `clamp` and `lerp`, with the questions (`is_nan`) and the conversions.

`math-speed-plan.md`, step 0, has the whole list. It renames about 130 calls
in Waffle and The Lost Grammar, so it is one sitting. The old spelling's
error names the new one.

**Done** (2026-12-24). Integers keep `n.pow(3)`, since their `checked_pow` and
its family are methods too.

### 15.3 Choosing the CPU (M) [math 8]

`build.cpu` and `--cpu=` (`baseline` by default, `native`, or a name), and
`@builtin.Target.Features`, so a library can use an instruction only where
the CPU has it. Needed by 15.7 and stage 16.

**Done** (2026-12-24). It covers x86 and 64-bit Arm; the others build for their
baseline. `lilac check` tries the arms behind a feature both ways. The names and
what each can do come from Clang (`tools/cpu-table/gen.py`).

### 15.4 Shorter polynomials (S–M) [speed 2]

The generator fits minimax polynomials with a certified error. Needed by the
next two.

**Done** (2026-12-24), in `tools/math-reference/minimax.py`.

### 15.5 `Float32`, every function (M) [speed 3]

About 100 times quicker, as quick as C. Each is checked on all 2^32 inputs.
Games use these most, so they come before `Float64`.

**Done** (2026-12-24). Each function's worst error over 3 million inputs is at
least 8 times below the margin it is rounded with; every input was checked once
15.6 made that quick enough.

- Most take 4 to 9 ns, where they took 100 to 3,800. The C library, which does not
  round exactly, takes 2 to 9: it picks code with fused multiply-add while running
  (15.7), and Lilac's baseline cannot.
- `gamma`, `ln_gamma`, `erfc` and `cbrt` are quicker than C's.
- **`@unlikely()`** is new: it marks an arm that seldom runs, so that the slow path
  stays out of the quick one.

### 15.6 `Float64`, one family at a time (L) [speed 4]

Exponentials, logarithms, hyperbolics, trigonometry, inverse trigonometry,
powers and roots, then `erf` and `gamma`. A commit each, within 1.5 times C
on the usual ranges.

**Done** (2026-12-24), all families in one commit, since they share their tables
and pair arithmetic. The target is not met:

- They take 8 to 60 ns on any processor, where they took 125 to 3,800: 10 to 130 times quicker.
- That is 2 to 4 times C for most, and 6 to 11 for `atan`, `asin`, `acos` and
  `log10`. C is off in the last digit now and then, so it needs no pairs, and it
  uses fused multiply-add (15.7). `cbrt`, `gamma` and `ln_gamma` are near C or
  ahead.
- Each function's error was measured over 6 million inputs: at most 2^-63.3, with
  a margin of 2^-62.4. 4,000 fresh rows each agree with the reference.
- `Float32` on every input (15.5) agrees with it, for all 28 functions of one
  number: 25 minutes on 16 cores, `cargo test --release -p lilac-cli --test math
  -- --ignored`.
- **For every program:** a Release build inlines more of the functions that pass a
  small structure. `bench/string` is 10 to 20% faster, for 6% more code and 14%
  more build time.

### 15.7 Fused multiply-add (M) [speed 5]

Used where 15.3 says the CPU has it, with the same results bit for bit.

**Done** (2026-12-24). `Float64`'s functions are 1.5 to 2 times quicker with
`--cpu=native` (`gamma`, `cbrt` and `tan` more), most within 2 to 4 times C.
`x.multiply_add(a, b)`, `floor`, `ceil`, `trunc` and `round_even` are one
instruction there. The tests of numbers run a third time that way.

### 15.8 A setting for fast math (S–M)

**Measured, and not built** (2026-12-24). Rounding a quick result without the
check saves 1 to 2 ns: 10% of a `Float64` function and a quarter of a `Float32`
one. (`erf` would gain more, 26 to 11 ns, since its slow way is very slow.) That is
too little for a setting that changes results. Being as quick as C would take a
second set of functions, less exact by design, and `Float32` is already close.
What follows is the plan it had, in case vectors (16.4) change the answer.

`build.math = "precise"` (the default) or `"fast"`, with a flag and a
constant in `@builtin.Build` for libraries to read. Fast skips the check that
a result is exactly rounded, and the slow path behind it, so the last digit
may differ. Each function's docs give its error in both.

- **After 15.5 and 15.6**, whose quick paths it uses. Until then there is
  nothing to skip to.
- **Measured first, and only built if it is worth it.** `Float32` may be as
  quick as C while exact, and then only `Float64` and vectors gain.
- **It covers the functions of 15.2 only.** `+`, `*` and comparisons never
  change. Letting the compiler rearrange arithmetic, as C's `-ffast-math`
  does, breaks checks for NaN and gives different answers on different
  machines.
- A constant worked out while compiling gives what the program would. A
  shared library and its program have to agree on the setting, so it goes in
  the fingerprint.

---

## Stage 16: Vector instructions

What an intrinsic is for: one operation, and each processor's own
instruction for it. The design is `docs/math-plan.md`, phase 10. A program
that needs 4 lanes runs everywhere, only slower where the CPU lacks them.

### 16.1 `@vector(T, N)` (L)

The type, its layout (the same as C's), how it is passed to C, arithmetic,
comparisons and masks, and loads and stores.

**Done** (2026-12-24), but for passing one to C by value, which is `E028`: C
passes a vector in a register or in memory by the features a file is compiled
with, so there is no one rule to follow. A `ref` crosses.

### 16.2 Moving lanes (M)

Shuffle, select, insert and extract, conversions, and adding a vector up.

**Done** (2026-12-24). A shuffle's lanes are constants after the two vectors:
`@vector_shuffle(a, b, 0, 4, 1, 5)`. The conversions are the scalars'
(`@int_to_float`), and `@vector_reinterpret` reads the same bytes as another
vector. Every operation is compared with the scalar one on generated inputs.

### 16.3 `Standard.Simd` (L)

`Float32x4` and the others, with operators, so a beginner writes `a * b + c`
and never sees an intrinsic.

**Done** (2026-12-25) for `Float32`, `Float64`, `Int32` and `Uint8`, in one
register of 16 bytes and of 32 (`Float32x4`, `Float32x8`); the other widths wait
until something needs them. `WideFloat32` is the one that fills this build's
registers. `load` and `store` take a list's view and check its end, and a
comparison gives a `Mask32x4`, which `select` takes. It is `Standard.Simd`, since
there is no `Standard.Math`. On the way, a literal beside an operand took the
type an overload wants for `==` only; now it does for every operator
(`position * 2.0`). A dot product of two lists of 4,096 `Float32`s takes 0.9 µs
where one number at a time takes 4.3, and 0.5 µs with `--cpu=native`. A program
that uses none of it compiles about 8% slower.

### 16.4 Math on vectors (L)

`sqrt`, `sin`, `exp` and the rest on every lane at once, with the same exact
results, or quicker ones under 15.8's setting. Lanes gain the most from it,
since one that needs the slow path holds up the others.

**Done** (2026-12-25) for the `Float32` vectors: `exp`, `exp2`, `ln`, `sin`, `cos`,
`sin_cos`, `tan`, `asin`, `acos`, `atan`, `atan2` and `pow`, each lane the same bits as
the `Float32` function. `bench/simd every` compared all 4,294,967,296 `Float32`s, and
over a billion pairs for the last two. They are 1.4 to 2 times quicker a number
than one at a time, and 2 to 4 times with `--cpu=native`. They need no table, which
lanes read one by one. The other functions, and those of the `Float64` vectors,
wait until something needs them: `Float64`'s work in pairs of numbers, so lanes
would gain little on a processor with 16-byte registers.

### 16.5 Vectors and matrices for games (M) [math 9]

`Vector2` to `Vector4`, `Matrix3`, `Matrix4` and `Quaternion` in `Standard`.

- **To settle first:** Waffle has its own (`src/Waffle/Math`), so this is
  only worth it if they move here rather than exist twice.
- It needs neither 16.1 nor the rest, so it can come forward.

---

## Stage 17: iPhone

The iOS build is written (`docs/ios-plan.md`) but has never run on a Mac or a
phone. 11.1 covers what CI can show. The rest needs the hardware.

### 17.1 A phone runs a program (S–M) [was 1.5]

- Run `examples/ios` in the Simulator by hand, then on a phone, and fix what
  that finds.
- Check the question App Review may ask: `__ulock_wait2` is a private
  `libSystem` symbol. Its public replacement needs iOS 17.4.

Moderate work, and almost none of it in the compiler: the Objective-C
runtime is a C API, so `extern`s, function values and `export`s reach
every iOS service. The difficulty is Apple's side: delegates, the store's
rules, App Store Connect, and testing on a phone.

Two libraries, neither in `Standard`:

```
libraries/ObjC/        the Objective-C runtime, for any Apple API
libraries/Mobile/
    mobile.lilac         start, poll, Event, Error, open_settings
    Notifications/  Store/
    Apple/               the iOS backend, over ObjC
    Desktop/             a simulated backend (Windows, Linux, macOS)
    tests/               a test project on the desktop backend
```

SDL already covers going to the background, the safe area, opening a web
page, languages, battery, tilt, the camera, save folders, keeping the
screen on, the keyboard and tablet detection. Those get wrappers in
`libraries/SDL` as games need them. Lifecycle events must be handled
inside an `SDL_AddEventWatch` callback, so that wrapper is
`SDL.on_lifecycle(ref handler)`.

### 17.2 `ObjC` (M)

**Written** (2026-12-25), and links for both Macs from Windows. It has not run yet:
its tests need a Mac, which CI has. Two things differ from the list below. A class
is an `ObjC.Object` like any other, and messages go by names such as `ask_int` and
`tell_object`. On macOS it needs no C library, since `[imports]` names `libobjc`.

- **`Object`** is an owned `id`: `@on_copy` retains and `@on_drop`
  releases, so Lilac's ownership does the reference counting.
  `Object.owned(raw)` takes a +1 result and `Object.borrowed(raw)`
  retains a +0 one. A null is an `Optional`.
- **`Class.named`** and **`Selector.named`**. A missing class panics,
  naming the framework to add to `[ios] frameworks`.
- **Messages:** `objc_msgSend` is declared once, and each message shape
  has a private helper that casts it to the method's C signature.
- **`ObjC.string`**, **`ObjC.text`**, and the little of `NSNumber`,
  `NSArray`, `NSDictionary` and `NSError` the backends read.
- **`AutoreleasePool`**, move-only. Under SDL the run loop pass never
  ends, so every backend function and delegate method opens its own.
- **Blocks** are built on the stack with an `export` as `invoke`. An API
  that keeps one copies it.
- **`ClassBuilder`** makes delegate classes with `export`s as methods.
  Delegates are single objects whose state is in Lilac globals.
- **`ObjC.constant(name)`** reads exported values through `dlsym`, since
  Lilac has no `extern` data.
- **Test** (macOS, in CI, linked with `--libc -framework Foundation`): an
  `NSString` round trip, a built class called back, and a block run by
  `enumerateObjectsUsingBlock:`.

### 17.3 `Mobile` and its desktop backend (S)

**Done** (2026-12-25), with the whole surface of 17.4, 17.5 and 17.6 on the
simulated phone. Their iPhone parts are not written: how the store's and the
notifications' delegates get in before the app has launched has to be tried on
a Mac first. No environment variable picks what the store does (`Store.simulate`
does), and nothing checks the thread while running: `E103` does it while compiling.

Rules of the surface:

- A game names only `Mobile`. Each function matches a constant,
  `BACKEND`, with the desktop backend as the `else`, so a platform with
  no backend runs simulated.
- Everything that answers later answers through `Mobile.poll()`, called
  once a frame. Callbacks only push plain data onto a locked queue. Game
  code never runs inside one.
- Calls come from the main thread. Debug checks it.
- `Mobile.start()` goes in `main` before `SDL.run_app`, because Apple
  wants the notification delegate and purchase observer in place before
  launch finishes.
- What fails at once is `else error: Mobile.Error`. What fails later is
  an event. An option only one platform uses is a field the other
  ignores.

```lilac
main: function () nothing {
    Mobile.start()
    SDL.run_app(ref game)
}

game: function () nothing {
    Mobile.Store.add_product("coins_100", .Consumable)
    Mobile.Store.fetch()
    Mobile.Notifications.request_permission()
    ...
    loop if Mobile.poll() -> event: Mobile.Event {
        match event {
            .Purchased -> purchase: Mobile.Purchase {
                save.grant(purchase.product)    // keep it first,
                Mobile.Store.finish(purchase)   // then tell the store
            }
            ...
        }
    }
}
```

The desktop backend lets a game's store and notification logic run, and
be tested, on a PC. It sells the products the game added at made-up
prices. `Store.simulate(.Succeed | .Cancel | .Fail | .Pending)`, or
`LILAC_MOBILE_STORE=cancel`, picks what the next `buy` does.
`Notifications.pending()` lists what is scheduled. Each service prints
one line unless `Mobile.quiet()`.

**Tests:** `libraries/Mobile/tests` covers the queue, every store outcome
and the notification bookkeeping. `ios_link.rs` links a program using
`Mobile` for the three iOS targets.

### 17.4 Notifications (S–M)

The surface:

- `request_permission()` and `check_permission()` answer
  `.NotificationPermission` (`Granted`, `Denied` or `NotAsked`).
- `schedule(id, Notification, Trigger) else error`. A `Notification` has
  `title`, `body`, `sound`, `badge: Optional[Int]`, `data` and `channel`
  (Android only). A `Trigger` is `After(seconds)`, `At(unix_seconds)` or
  `Daily(hour, minute)`. Scheduling an id again replaces it.
- `cancel(id)`, `cancel_all()`, `set_badge(n)` and
  `show_in_foreground(false)`.
- `.NotificationOpened` when the player taps one, including the tap that
  started the app.

On iOS this is `UNUserNotificationCenter`, with a `ClassBuilder`
delegate. Its completion handlers run on a background queue, which is
why the event queue is locked. The badge is `setBadgeCount:` from iOS 16.

### 17.5 The store (L)

The surface:

- `add_product(id, .Consumable | .NonConsumable | .Subscription)`.
- `fetch()` answers `.Products` (localized title, description and price
  text, plus `price_micros` and `currency`, and the ids the store didn't
  know) or `.ProductsFailed`.
- `can_pay()`.
- `buy(id)` answers `.Purchased`, `.PurchasePending`,
  `.PurchaseCancelled` or `.PurchaseFailed`.
- `finish(purchase)`, once the game has saved it. Until then the store
  delivers it again at every launch, and Android refunds it after three
  days.
- `restore()` answers `.Restored` for each, then `.RestoreFinished` or
  `.RestoreFailed`.
- `StoreError` is `NotAllowed`, `Network`, `UnknownProduct`,
  `AlreadyOwned`, `Unavailable` or `Other(String)`. Checking receipts on
  a server is the game's own business.

On iOS this is an `SKPaymentQueue` observer and an `SKProductsRequest`
delegate. Failed and cancelled transactions are finished at once, as
StoreKit requires.

**By hand, on a phone:** `examples/mobile`, with a button per service and
a checklist. Purchases need a sandbox account, an app record and products
in App Store Connect, and the Paid Apps agreement.

**To find out on a Mac first:** that the notification delegate and the
payment observer may be set before `UIApplicationMain` runs. If not,
`start` moves into SDL's `didFinishLaunching`, through a method added to
its delegate class.

### 17.6 The small services (S)

`Haptics` (`impact`, `selection`, `notify`),
`Share` (`text`, `link`, answering `.ShareFinished`),
`Review.request()`, `Mobile.open_settings()`, and `SecureStorage`
(`save`, `load`, `remove`, over the Keychain). On iPad the share sheet
needs a popover anchor, or UIKit raises an exception.

### 17.7 Games (M)

`sign_in`, `submit_score`, `unlock`, `progress`,
`show_leaderboard` and `show_achievements`, over GameKit. It comes with
`[ios] capabilities = ["push", "game-center"]`, which checks the
profile's entitlements before signing and says what to turn on.

### 17.8 Push (S)

`.PushToken`, by adding a method to SDL's app delegate at
run time. Sending a push needs a server and is out of scope.

---

## Stage 18: Android

Its own plan, bigger than iOS was. It starts with a document.

- The targets `aarch64-linux-android` and `x86_64-linux-android`, the
  NDK's sysroot, and a check that Android allows the system calls
  `Standard` makes.
- A shared library, which `lilac build` already writes: SDL's Java activity loads `libmain.so` and
  calls its `SDL_main`.
- A generated Gradle project, since Play Billing and Play Games come from
  Maven, plus a keystore for signing and `adb` for `lilac run`.
- A Java helper in `Mobile/Android`, and JNI from Lilac: `jni.h` through
  `lilac-bindgen`, called through function values.

| `Mobile` | iOS | Android |
|---|---|---|
| `request_permission` | `requestAuthorizationWithOptions:` | `POST_NOTIFICATIONS` (13 and later) |
| `schedule` | `UNNotificationRequest` | `AlarmManager` and a receiver |
| `channel`, `badge` | ignored, the app badge | `NotificationChannel`, ignored |
| `fetch`, `buy` | `SKProductsRequest`, `addPayment:` | `queryProductDetailsAsync`, `launchBillingFlow` |
| `finish` | `finishTransaction:` | `consumeAsync` or `acknowledgePurchase`, by product kind |
| `restore` | `restoreCompletedTransactions` | `queryPurchasesAsync` |
| `Haptics`, `Share` | feedback generators, `UIActivityViewController` | `Vibrator`, `ACTION_SEND` |
| `Review`, `Games` | `SKStoreReviewController`, GameKit | Play In-App Review, Play Games v2 |
| `SecureStorage` | Keychain | Android Keystore |
| push | APNs | needs Firebase, so deferred |

---

## Stage 19: Checked builds

The compiler checks ordinary references. This is for the unsafe tier:
`unsafe ref`, C's memory, and the allocators themselves. In a checked build,
freed memory is held back for a while and marked, and touching it panics
instead of corrupting something else. It costs about twice the run time, and
only there. The design is in `docs/memory-safety-plan.md`, "Checked builds".

- The checks go in LIR, so any backend gets them.
- Two intrinsics mark memory as freed and live, so the compiler names no
  allocator.

Do it when a bug in unsafe code costs real time.

---

## Waiting for a reason

Agreed as worth having, or left possible. Each says what would start it.

| What | Starts when |
|---|---|
| **LIR by index** (L): numbers in place of names inside the compiler | compile time hurts |
| **A second backend.** Its first step is moving the pure float and memory routines out of LLVM text (L); 12.3 does part of that | someone wants one |
| **Async input and output**, as tasks with their own stacks, not `async`/`await` (`docs/threads-plan.md`) | a server with tens of thousands of connections |
| **"stack overflow in thread …"** in place of a plain crash | the crash confuses someone |
| **A build with a data-race detector** | a race that `E100` to `E103` miss |
| **`@on_drop` needs `@on_copy`, or a word for neither** (`docs/moves-plan.md`, phase 5) | beginners still trip over moves |
| **Interfaces**: a named set of `@has_…` tests | tables of functions written by hand hurt |
| **Choosing CPU code while running** | baseline builds are too slow after 15.6 |
| **Networking, JSON, regular expressions, compression** | a program needs one |

## Ideas nobody has agreed to

Found in the older plans, and listed so they aren't lost. Each needs a yes
before it becomes a step.

- **Tools:** a formatter (editor fixes that insert code wait for one), a
  `lilac doc` site, errors and completion inside `lilac.toml`, and lines for
  `//!` docs of a whole namespace.
- **Projects:** package dependencies with versions, several projects in one
  workspace, settings per mode or target, several targets in one build, and
  static libraries.
- **Language:** a number as a generic argument (`Matrix[T, 4, 4]`), slices,
  constants on a generic type that can use its `T`, and a literal
  of several scalars as a `Character`.
- **Numbers:** `Complex`, big integers, `Decimal`, fixed point, and
  arithmetic on `Float128`.

## Not planned

- **`for` loops and `return` with a value.** Declined.
- **C's `-ffast-math`**, or any setting that changes plain arithmetic (15.8).
- **Going on after a panic.** A panic ends the program.
- **Bitwise operators on `Int`.** They belong to the `Bits` types.
- **A compile cache**, until compile times hurt.
- **A control-flow graph between HIR and LIR.** Nothing is broken. Revisit it
  if a fourth pass has to encode loops and early exits.

## Risks

- **12.3 and 12.4 fail badly when wrong**: a crash before `main`, or in a
  new thread, with no stack trace. That is why 11 comes first.
- **15.1 changes what every Release program looks like.** Panic traces have to
  keep naming functions, and exports have to stay visible.
- **15.2 breaks callers.** The compiler finds them all.
- **A cast can hide a wrong number.** `as` in 13.7 may give a different one
  (300 becomes 44). It is only ever written out, and the methods that fail
  are there for numbers from outside.
- **Vectors touch every layer**: types, layouts, C calls, LIR and the
  backend. 16.1 is the test of whether the design holds.
- **Apple could remove StoreKit 1.** Games only see `Mobile.Store`, so the
  backend can move to StoreKit 2 without changing them.
