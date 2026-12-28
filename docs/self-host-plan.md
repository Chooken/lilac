# Lilac self-hosting plan

> **Proposed** (rewritten 2026-12-29). The compiler and the language server, written in
> Lilac, once the [roadmap](roadmap.md) is done. Nothing here has started. The first
> version (in this file's history) was about quick incremental checking. That is now
> stages 9 and 10, after a compiler that is known to be right.

Three things are wanted, and each has its place:

1. **A compiler written in Lilac**, that builds itself (stages 0 to 8).
2. **A better shape**, now that we know what Lilac needs ("What changes shape").
3. **Edits that cost what they touch** (stages 9 and 10).

Doing them at once is how rewrites fail: when the new compiler disagrees with the old one,
nobody can tell a port's mistake from a redesign's or a cache's. So the shape is
chosen to *allow* the third, and the third is built last.

## The rules

- **The Rust compiler decides** until the switch (stage 8). A difference is the new
  compiler's mistake, or a bug to fix in both.
- **Every stage leaves something used or tested every day.** No stage ends with "it
  will work once the next one is done".
- **The language is what it was.** No new syntax, no new rule and no new wording of an
  error comes from the port. An idea on the way goes on the roadmap.
- **The compiler is ordinary Lilac.** It gets no intrinsic, no exception and no private
  door into `Standard`. What it lacks, `Standard` gets, if other programs want it too.
- **When reuse is uncertain, run the clean path.** A fast answer that accepts an unsafe
  program is the worst bug this project can have.
- **No new dependencies.** LLVM and `lld` are the ones there are.

## What was measured first

On 2026-12-29, on the development machine while it was in use, so take these as
rough. The experiments were small programs, not a prototype.

**What is there to port:** about 115,000 lines of Rust, tests left out. The checker is
the most of it. Waffle's editor with everything it uses is 167,500 lines of Lilac, so the size
is one the compiler already handles.

**Lilac can drive LLVM.** `lilac-bindgen` read LLVM 18's C headers (4,870 lines of
bindings), and a Lilac program made a module, ran the code generator and wrote a correct
object file. It worked natively with LLVM's DLL, and in a Release build with LLVM linked in
(20.8 MB, one target, through `--libc`). `inkwell` stands on the same C interface.

**Its speed is close to Rust's, but for two things.** The best of 15 runs, in ms:

| | Lilac, Release | `release-unsafe` | Rust, optimized |
|---|---:|---:|---:|
| Scan 13 MB of source for names | 18.7 | 12.7 | 10.7 |
| 10 million nodes into lists | 64.6 | 47.4 | 44.2 |
| A million small lists | 49.5 | 38.7 | 73.7 |
| **4 million lookups by number** | **47.3** | 39.3 | **8.2** with the compiler's own hash, 37.8 with Rust's |

**A Debug build is far too slow to be the compiler.** The same program in Debug:

| | Lilac, Debug | Rust, not optimized | Lilac, Release |
|---|---:|---:|---:|
| Scan | 1,570 | 42 | 18.7 |
| Lookups | 2,860 | 300 | 47.3 |
| Nodes | 1,670 | 148 | 64.6 |

Without stack traces, overflow checks and debug information it is hardly quicker, so it
is the code itself. **And Release is slow to build:** Waffle's editor took 54 s, of which 51 s was
LLVM on one thread. So today a person working on a Lilac compiler could pick between one
that is 26 to 84 times slower and a wait of most of a minute after each edit. Rust avoids that with
`opt-level = 1`, which Lilac has nothing like. This comes first (stage 1).

**Memory:** checking Waffle's editor peaks at 1.0 GB, and building it at 2.0 GB.

## What a compiler needs that Lilac lacks

| Missing | Why the compiler needs it | Stage |
|---|---|---|
| A build that is quick to make *and* to run | Working on the compiler at all | 1 |
| A quick `Map` for small keys | It is most of what a checker does | 1 |
| Starting another program, with its input, output and exit code | The linker, `lilac test`, `lilac run`, iOS's tools | 2 |
| Any environment variable by name | `LILAC_SYSROOT`, `LILAC_LINKER`, `PATH` | 2 |
| The stack size of a `ThreadPool`'s threads | Compiles run on 64 MiB stacks. A `Thread` can ask for that, but a pool only for a count | 2 |
| JSON | The language server and `--error-format=json`. Waffle has a reader to start from | 2 |
| Going on after a mistake in the compiler | Below | 7 |

Two things Rust gives for free have to be arranged:

**A panic ends a Lilac program.** The Rust server catches one, keeps its last answers
and goes on. Lilac will not get that ("Going on after a panic" is on the roadmap's list
of what is not planned), and it needn't. The server becomes two programs. One holds the
documents and talks to the editor. The other compiles, and when it dies it is started again and
the editor is told once. This is safer than today: it also survives a crash inside LLVM,
a stack that ran out and a compile that never ends.

**A `match` that leaves a variant out says nothing.** In Rust, adding a kind of expression
lists every place that has to handle it. In Lilac a statement `match` skips it
silently, which in a compiler means wrong code. `lilac report matches` finds those already. It gets
a flag that fails when there is one, and the compiler's own gate uses it. Each `match`
there names every variant, or has an `else` that is meant.

## What changes shape

Only this. All else is carried over as it is, comments and names too, however tempting.

| Today | Then | Why |
|---|---|---|
| One `Checker` with 46 `impl` blocks, most of its methods changing it | Declarations are worked out first and then only read. Checking a body takes them and **returns** its result: the typed body, its errors, and what it asks for | Bodies can be checked in any order, on any thread, and kept one by one |
| Passes rewrite the finished body (moves, drops, access hooks, `+=` in place), which is why 22.5 has to save originals | A body never changes. Each pass writes a table of its own, by expression number. Lowering reads the tables | A pass can run again alone |
| Positions are places in a file, so a new line at the top moves every body under it | Positions in a body count from its start | A comment costs nothing below it |
| Conditions, array lengths, hooks and layouts are decided as something first needs them, with state set aside by hand (`type_stack`, `undecided_hooks`, `lengths.rs`) | One way to ask for something not known yet, which records who asked and finds circles | The hardest bugs were here |
| What the editor wants is collected during every check | A separate index, made from the checked bodies when asked | Builds stop paying for it |
| Strings as names in LIR | Small numbers, with the text in one table | Memory. It is kept only if it measures well: 22.1 found little time in it |

**What does not change:** the rules of the language, the errors' codes and words, LIR and its
runtime, layouts, symbols, the algorithms behind `E080` and `E099` to `E103`, and one pass
after another with a driver that does all the reading and writing of files.

**How memory is held.** Every ID is a small number of its own type (a file, a declaration, a type,
an expression, an instance), and nodes are in lists by that number. No reference is kept in a table.
Each file's tree, and each body, is owned by one value that goes away whole. A pass's scratch
memory is an arena. `lilac report copies` is looked at for each pass: a list copied by accident
is the easiest way to be slow in Lilac.

**Safety.** `unsafe` things are allowed in one namespace, the one that wraps LLVM's C
interface, as they are in one module today. `lilac report unsafe` over the compiler is
part of its gate.

## How we know it is right

**One set of tests, two compilers.** The tests in `lilac-cli` run `lilac` as a program, but
name the Rust one (62 places). They take the compiler from a variable instead, and then
either can be tested. About 1,040 of the 1,460 Rust tests are inside the crates and call Rust
functions. Each is sorted once: one about what a user sees becomes a case in a file that any
compiler can run, and one about the inside is written again with its part.

**A seam in the middle.** LIR already has a text form (`IR_SPEC.md`). It gets a complete one,
with everything a backend reads: positions, variables, exports, layouts and settings. Both compilers can
write it and read it. So each half is tested against the other's Rust half, on real
programs, long before there is a whole:

```
Rust front  → LIR → Lilac backend     (stage 3)
Lilac front → LIR → Rust backend      (stage 6)
Lilac front → LIR → Lilac backend     (stage 7)
```

It is a tool for tests, never a public format.

**Compared at every seam:** tokens, trees, resolved names, checked bodies, LIR and objects, over
`tests/`, `Standard`, the book, Waffle and The Lost Grammar. Plus `fuzz.rs`'s changed programs, where
both must give the same errors and neither may crash. A difference is made small and kept as a test.

**Speed and memory are gates too**, measured by one script that runs both compilers in turn
on the same projects, since the machine is rarely quiet.

---

## Stage 0: Decide, and make the old compiler ready (M)

- Settle "To decide" below.
- Tests take the compiler from a variable. The complete LIR form is written and read by Rust, and
  every run test passes when its program goes through it.
- The unit tests are sorted, and those about behaviour moved to files.
- CI passes on every system (roadmap 11). A second compiler on top of a CI that has never
  passed would hide where a failure comes from.
- **Record the baseline**, for both Waffle projects and The Lost Grammar: `check`, a clean build,
  a build after an edit, a hover, a completion, and peak memory.
- **Done when** the whole suite passes with a compiler named by a variable, and through the LIR file.

## Stage 1: Lilac is quick enough to write a compiler in (L)

Useful to Waffle whether or not the rest ever happens.

- **Debug code.** Find why it is 35 times slower than Rust's on the simplest loop. Places
  copied through memory and calls for each small step are the suspects. A few cheap passes for each
  part, chosen by measuring, are the likely answer. Stepping through a program and reading its
  variables must stay as they are.
- **Release in parts.** LLVM on several threads, as Debug has, with the small functions
  of other parts at hand. It may be a mode between the two, if Release loses speed by it.
- **`Map`.** A quick way for keys of a few bytes. The compiler's own hash and Rust's table
  show that five times is there to gain. Measured on Waffle too.
- **Done when** a program the size of the compiler builds after an edit in under 10 s and runs within 3
  times of Release, and the lookups above take under 15 ms.

**This is the first place to stop.** If those can't be reached, the new compiler would be
miserable to work on, and it is better to know now.

## Stage 2: What `Standard` lacks (M)

- Starting programs, environment variables, a stack size for a `ThreadPool`, and JSON, each
  as any program would want them, with tests on all three systems.
- The compiler's small tables: IDs and lists by ID, and text kept once. They belong to the
  compiler until something else wants them.
- **Done when** a small Lilac program starts `lld`, reads what it says, and passes on its exit code on
  Windows, Linux and macOS.

## Stage 3: The backend (L)

The first big part, since it can be tested against finished programs from the first day, and because
LLVM is the largest unknown.

- `libraries/Llvm`: the bindings, as `SDL` and `Slang` have them, and a thin safe layer over them. One
  function (`LLVMConstIntOfArbitraryPrecision`) has to be bound by hand.
- Lowering to LLVM, the C interface rules, debug information, parts, and kept objects.
- Linking LLVM in on each system. On Windows it was built for the C library's DLL, so the
  link has to name that one.
- **Done when** `Rust front → Lilac backend` passes the run suite, `c_abi.rs` and the debugger
  tests, for all six native targets, and the LLVM text is the same as Rust's or each
  difference is explained.

**The second place to stop.** By now there is a real part of the compiler in Lilac, and its
speed, its memory and the pleasure of writing it are known, not guessed.

## Stage 4: Reading source (M)

- The lexer, the parser with its recovery, the files of a project, `lilac.toml`, names and
  conditions, and the messages (text and JSON).
- **Done when** trees, names and errors are the same as Rust's for every source there is and
  for 100,000 changed ones, and a parse is no slower.

## Stage 5: Checking (XL)

The heart, and the only stage where the shape changes much. In steps, each compared
with Rust's checked bodies:

1. Types, layouts, constants and conditions, with the one way of asking.
2. Bodies: expressions, calls, hooks, generics, reflection and closures.
3. Ownership: moves, copies, drops and flags.
4. References: `E080`, `E099`, `E101`, then `E100` and `E103`.
5. What a generic's errors say (`E042` and its traces).

- **The language stands still** while this stage runs. A fix goes into both compilers, in
  one commit with one test. A new feature waits. If that takes too long for Waffle, the
  step is too big and is cut.
- The tables of cases (`stays.rs`, `loans.rs`, `closures.rs`, `references.rs`, `globals.rs`) are what
  this is written against, before the code.
- **Done when** every program is accepted or refused as Rust does, with the same errors in the
  same order, and no accepted one differs in a move, a drop or a check.

## Stage 6: Lowering (M)

- HIR to LIR, the runtime, pruning, live errors, stack traces and the verifier.
- **Done when** `Lilac front → Rust backend` gives the same LIR, but for names of temporaries.

## Stage 7: A whole compiler, and the editor (L)

- The command line: `build`, `check`, `run`, `test`, `report`, `explain`, `calls`, `init`, and
  `fix` if 23.3 is there by then. iOS is last, since only a Mac can test it.
- The language server as two programs. `lilac-lsp`'s tests run against it as they are, once
  they start a program instead of calling functions.
- `--watch`, by checking everything again at first.
- **Done when** the suite passes with the Lilac compiler alone, and killing the compiling
  half while somebody types loses nothing but a moment.

## Stage 8: It builds itself, and takes over (M)

1. The Rust compiler builds the Lilac sources: **A**.
2. A builds the same sources: **B**. B builds them again: **C**.
3. **B and C are the same, byte for byte**, on each system. Lilac's builds don't depend on
   paths, time or the order of a table, so any difference is a bug.
4. A, B and C each pass the whole suite. A and B make the same program from any source, which
   shows that the Rust compiler hid nothing in them.

**Then both ship for a while.** The Lilac compiler is the default for The Lost Grammar first, then for
Waffle, with the Rust one a flag away. CI compares the two on every push.

**The switch happens when** all of this has held for a month of ordinary work:

- No program was accepted that Rust refused for safety, and no wrong code was found.
- `check` and builds take at most 1.2 times what Rust's take, and no more memory. (Stages 9 and 10 are
  what makes it quicker. Being as good is enough to switch.)
- Every system Lilac runs on has a compiler that CI built.
- Somebody has built it from nothing by following the written steps.

**Afterwards: how a compiler is built without one.**

- Each release is built by the one before it. So the compiler's sources use only what
  the last release knows, and `Standard` is the one beside them.
- Each release keeps a compiler for every system, with its fingerprint. A new
  system's first compiler is made by cross-compiling.
- The last Rust compiler is tagged and kept. A script goes from it, through the releases,
  to today, and CI runs it now and then. So nobody ever has to trust a file they can't make.
- The Rust sources leave the main branch then, but for `lilac-bindgen`. It uses libclang
  through a Rust crate, runs only when a header changes, and nothing in the chain needs it.

## Stage 9: Keep what an edit didn't change (XL)

Now the shape pays off. One worker, in memory, for `--watch` and the editor.

- A **workspace** holds the project between edits. The command line opens one for a single
  build. Each request sees one fixed state of the sources, and a watch build uses what is saved
  while the editor checks what is typed.
- **Each result records what it read**, and what it looked for and didn't find: adding
  `Player.update` can change a `@has_method` that was false.
- **When a result comes out the same, nothing after it is done again.**

| What changed | What is looked at again |
|---|---|
| Where a name is visible | What looked it up |
| A signature, or which hooks there are | Calls, conversions and operators that chose among them |
| A body | That body, and its moves and loans |
| What a closure captures | Its layout, copies, loans and threads |
| A constant or a condition | Layouts and arms that read it |
| What a function does to what it is given (`Summary`) | Its callers, and theirs if their own changed |
| LIR, or a `=>` body | The parts it is in |
| Only positions | Debug information, traces, the editor's index |

- **Summaries are the dangerous part.** Keep `NUMBERS.for_each(ref drain)` as it is, and change
  `drain` from clearing `OTHERS` to clearing `NUMBERS`. No signature changed, and the caller must now
  give `E099`. Undo it, and the error must go. Functions that call each other are solved
  together from the start, above all when a call goes away. `E103` stays a check of the
  whole program over kept facts until the pieces are shown to agree.
- An incomplete or cancelled result proves nothing, and is never kept as a good one.
- **Kept on disk?** Not at first. The kept objects of 22.3 stay.
- **Done when** a changed literal checks one body, a new hook checks everything it reaches,
  and 10,000 random edits (deleted, renamed, broken, mended, undone, cancelled halfway) each give
  what a build from nothing gives.

## Stage 10: Answers while typing (L)

- **Parse at once, answer what was asked first**, then the rest. Members after a `.` need the type of
  one expression, not the project.
- Ownership errors and those of the whole program come when they are ready. Until then the last
  ones are not shown as today's.
- **Several threads** for bodies, if it pays. For the Rust compiler it was measured and
  dropped (22.5): 180 ms, for a type table several threads agree on. Here bodies return their results,
  so it costs less. Results are joined in a fixed order, and the count of threads changes no error,
  no symbol and no byte.
- **Goals**, for Waffle's editor, 95 times out of 100. They are set again from stage 0's numbers:

| | Goal |
|---|---:|
| Hover, go to definition | 2 ms |
| Members, syntax errors | 10 ms |
| Errors in the function being typed in | 30 ms |
| Errors in the project after an edit | 100 ms |
| Watch: from saving to a program | 250 ms |
| A check from nothing | 500 ms |
| A Debug build from nothing | 1.5 s |

---

## Risks

- **Two compilers to keep alike.** The cost grows with every month between stages 4 and 8.
  Hence the still language in stage 5, and no feature in only one of them.
- **A bug that builds itself.** Wrong code in the compiler can make a compiler that hides it. The
  Rust compiler stays able to build the Lilac one until the switch, and the chain from it is kept after.
- **It is slower or bigger than hoped.** Stages 1 and 3 are early to find that out, and what
  they leave is useful anyway.
- **`Standard` changes under the compiler.** A mistake there now breaks the compiler too. The last
  release still works, and builds the fix.
- **LLVM moves on.** 18 is kept through the port. A newer one is a change of its own, after it.
- **The people.** Waffle and The Lost Grammar come first. The stages are cut so that stopping
  after any of them leaves nothing half done.

## To decide

Each with what I would do.

1. **Where the sources live.** In this repository, as the project `compiler/`, one namespace for
   each of today's crates. The tests are shared, so apart they would drift.
2. **How much the shape changes during the port.** The table above and nothing more. The other choice, a
   plain port and then a second pass over the checker, is safer and writes the hardest part twice.
3. **How long the language stands still.** Stage 5 only. Features before it are fine, but each
   makes the port longer.
4. **Which build the compiler ships as.** Release, with its checks. `release-unsafe` was up to a third
   quicker in the measurements, but an index out of range would become wrong code.
5. **When the Rust compiler stops being kept up.** At the switch. It stays in the history, tagged.
