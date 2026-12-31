# Lilac self-hosting plan

> **Proposed** (rewritten 2026-12-29). The compiler and the language server, written in
> Lilac, once the [roadmap](roadmap.md) is done. Nothing here has started.
>
> **Decided** (2026-12-29): it is built around incremental work from the first line. A panic can
> be kept to its thread. Both compilers are kept, and the Rust one builds the Lilac one until we are
> entirely happy with it. There is no date for that.

Changing the colour of a button in Waffle should cost about as much as checking the function
that draws it, writing that part again and linking. Typing `player.` should cost about as much as finding
the type of `player`.

What it is for. The first two count most (decided 2026-12-31):

- **A compiler thought out again, now that we know what Lilac needs from one.** Above all, edits that cost what
  they touch: in Waffle, in `lilac build --watch` and in an editor. That has to be in its shape from
  the first line, which the Rust compiler's isn't.
- **Lilac shown in a large program.** It is the largest test Lilac has: it finds mistakes in the language,
  and what is slow in it gets quicker for everyone.
- **A compiler that is a library**, so that Waffle can hold one, as `lilac` and the
  language server do.

## The rules

- **Two questions, kept apart.** A rewrite that is new, reshaped and incremental at once has one
  danger: when an answer is wrong, nobody knows which of the three did it. So every
  stage has two comparisons, and passes both before the next begins:

  | Compare | Says |
  |---|---|
  | Lilac from nothing, with Rust | whether the port is right |
  | Lilac after an edit, with Lilac from nothing | whether the reuse is right |

- **When reuse is uncertain, do the work again.** A fast answer that accepts an unsafe
  program is the worst bug this project can have.
- **Every stage leaves something used every day**, first of all by Waffle.
- **The Rust compiler decides** what is right, builds the Lilac one, and is the one people use.
- **The language is what it was.** An idea on the way goes on the roadmap.
- **The compiler is ordinary Lilac.** It gets no intrinsic, no exception and no private door into
  `Standard`. What it lacks, `Standard` gets, if other programs want it too.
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

**A panic can end one thread and not the program.** With a copy of `Standard` whose `@exit` hook ends
a marked thread, 100 of 200 threads panicked and the program went on, in Debug and in Release. The
compiler needed no change. Two things were left behind: the memory those threads held, and a
lock one of them had, which nobody could take again. Stage 2 has to answer both. This was tried on
Windows only.

## Built around edits

### Results that know what they read

The compiler is a set of questions. What are this file's declarations? What does this body mean?
What may this function change? Each answer is kept, with a list of the other answers it read.
Asked again after an edit, it is worked out again only if one of those came out different.

```
text → tree → outline ─┬→ names → signatures ─┬→ body → ownership → summary ─┬→ LIR → part → object
                       └ positions            └ hooks, layouts, constants    └ errors that need callers
```

- **An answer that comes out the same stops the work there.** The outline is what a file declares, without
  bodies and positions. So an edit inside a function changes the tree, and nothing that only
  read the outline is looked at.
- **What wasn't found is read too.** Adding `Player.update` can change a `@has_method` that was false,
  and a new `@on_copy` changes who owns what though no field did.
- **Reading without leaving a trace is not possible.** The tables are private to the
  engine. A question gets a scoped `Reader`, the only way to them, and that writes the list. In
  Rust today, 677 methods can change the checker, and nothing would show one that was missed.
- **Errors are part of an answer**, not sent off as they are found. They are put in order at the end. So
  a kept body keeps its errors, and one that failed isn't checked again until something changes.
- **Libraries seldom change.** `Standard` and Waffle, seen from a game, are marked so. An edit in the
  game doesn't even look through their lists.
- **A circle is something that is asked for.** Conditions, array lengths, hooks and layouts can each need
  another, and functions call each other. The engine finds a circle. Each kind of question says what one
  means: an error, or a group that is solved together.
- **The size of a question is a declaration or a function's instance**, not an expression. Smaller
  ones would cost more to look after than to work out.

| What changed | What is looked at again |
|---|---|
| Where a name is visible | What looked it up |
| A signature, or which hooks there are | Calls, conversions and operators that chose among them |
| A body | That body, and its moves and loans |
| What a closure captures | Its layout, copies, loans and threads |
| A constant or a condition | Layouts and arms that read it |
| What a function does to what it is given (its summary) | Its callers, and theirs if their own changed |
| LIR, or a `=>` body | The parts it is in |
| Only positions | Debug information, traces, the editor's index |

### Kept on disk: a compiled library

A library that is compiled already is its kept answers in a file (decided 2026-12-29). There is no second format
beside them, and the Rust compiler doesn't get one. Three rules hold from the first question on, since they
are hard to add later:

1. **Every kept answer can be saved**, and none depends on the order things were compiled in. What a
   file names, it names by path and by content, never by a number that one run handed out.
2. **A library's answers depend on that library, the ones it uses and the build's settings**, never on the
   program that uses it. What a program asks of a library, such as `List[Player]`, is an answer of the program.
3. **The file is a cache.** It belongs to one version of the compiler, and is made again when anything in it doesn't
   match. A damaged one is made again too, and is never an error. The source is still the library.

It holds whole bodies, since generics and `=>` functions are built in the program, and what each function does to what it is
given. There is one for each system, mode and choice of C library. A library without its source would need a
format that stays the same between versions. That waits until somebody needs it.

**What it is worth** (measured 2026-12-29, one small program in Debug): 433 ms today, 273 ms with `check-unused = false`,
of which 87 ms are loading, names and conditions. So it helps the first build and single commands. A compiler that keeps
running has all of it in memory.

### What has to change shape for that

Only this. All else is carried over as it is, names and comments too, however tempting.

| Today | Then |
|---|---|
| One `Checker` in 46 `impl` blocks, which each body changes | Checking a body reads declarations and **returns** its result: the typed body, its errors, what it asks for |
| Passes rewrite the finished body (moves, drops, access hooks, `+=` in place), so 22.5 has to save originals | A body never changes. Each pass has a table of its own, by expression number, and lowering reads them |
| Positions are places in a file, so a new line at the top moves every body under it | Positions in a body count from its start |
| Conditions, lengths, hooks and layouts are decided when first needed, with state set aside by hand (`type_stack`, `undecided_hooks`) | One way to ask, which finds circles |
| Limits and traces of generics depend on the order bodies were checked in (`E042`, `E051`, `E068`) | They follow from who asks for what |
| Numbers of types and functions depend on the order they were met | Never in a kept answer or a comparison unless they mean the same after an edit |
| What the editor wants is collected in every check | An index of its own, made when asked for |

**What does not change:** the rules of the language, the errors' codes and words, LIR and its
runtime, layouts, symbols, the algorithms behind `E080` and `E099` to `E103`, and a driver that does
all the reading and writing of files.

### Memory

IDs are small numbers of a type of their own, and nodes are in lists by number. No reference is kept in a
table. A slot that is used again has a new generation, so an old ID never names something else. Each
answer owns what it holds, and goes when nobody reads it and no version needs it. Work in progress is in an
arena. What is kept has a limit, and the oldest that costs least to make goes first. `lilac report copies`
is looked at for each pass, since a list copied by accident is the easiest way to be slow in Lilac.

### Several threads

Bodies return their results, so they can be shared out. That is switched on when it pays: in the Rust
compiler it was measured and left (22.5, 180 ms). Results are joined in a fixed order,
and the count of threads changes no error, no symbol and no byte. A test runs with one, two and
eight from the start, so that nothing grows that couldn't be shared.

## A panic that stays in its thread

Today any panic ends the program. For a compiler inside Waffle that would mean that a mistake in the
compiler closes the editor with the work in it.

Built in 30.1.

**What a program sees:**

```lilac
work: ContainedThread[Check] = ContainedThread[Check].start(Check.new(request))

done: Check = work.join() else -> panic: PanicReport {
    print_line($"The check failed: {panic.message}")
    return
}
```

- **The job is lost with the panic.** It was half changed, so nobody gets to see it. Only
  what it had handed over before is there.
- **No drops run**, as with every panic. There is no unwinding, no cost while nothing goes wrong and
  nothing for a backend to learn. It is all in `Standard`: its `@exit` hook ends the thread where it ended the
  program.
- **It has to be asked for.** An ordinary `Thread` that panics still ends the program, since a bug
  nobody sees is worse.
- **The report** has the message and the trace. Nothing is printed, and exit hooks don't run.

**What must hold**, each with tests:

| Left behind | What happens |
|---|---|
| A lock it held | It is marked broken. Taking it panics, and says which thread left it. What is under it may be half changed. A `Condvar`, `RwLock`, `Once` and `Channel` give the same answer |
| A lock it only read under, a place in a `Semaphore`, standard output | It is given back, since nothing there is half changed |
| A `Shared` it was reading | It stays taken, so a change panics as it does today |
| Threads it started | They may use its stack. They are asked to stop, and it waits for them before it goes. A panic in one of them counts as its own |
| Its memory | It stays taken. That is safe always: something may have been put in a global or a `Shared` that lives on |
| Open files, windows | They stay open |

**Giving the memory back** is what a compiler needs, at up to 1 GB a time. Only the program can know
that nothing got out, so that is the `unsafe` choice: the job gets an allocator of its own, and all of it goes
after a panic. For that, the default allocator can be set for a thread and those it starts.

**What it doesn't catch:** a stack that ran out, a wrong address in unsafe code or in C, C code that
ends the program by itself, and a loop without end. (LLVM asks first, so its fatal errors can be caught.) The compiler's cancel flag stops most of
the last. For the others see below.

## The compiler as a library

`lilac`, the language server and Waffle use one library. Today Waffle starts `lilac` and reads
what it prints (`game_build.lilac`, `code_check.lilac`), which reads and checks everything each time.

- **A workspace** is a project held open. A command opens one for one build. Waffle and the
  server keep it between edits.
- **What is typed and what is saved differ.** Each question sees one fixed state of the
  sources. A build uses what is saved while the editor checks what is typed.
- **The door is small and made for C:** open a workspace, give it a message, take an answer, close
  it. The messages are the language server's own, plus a few of ours for building. So there is one
  thing to test, and any program can use it. The library has its own `Standard` and its own memory,
  so Waffle can be built by another version than the one it holds.
- **It can be here early.** The Rust language server already works on messages in memory, and already
  survives a panic. Given that door, it can be in Waffle long before the Lilac compiler is, and be
  exchanged for it later without Waffle noticing.

**Where LLVM runs** is a choice, and the door hides which was made. LLVM can stop in two ways, and
only one of them stays in a thread:

| | It gives up (it calls a fatal error handler) | It crashes (a wrong address, a stack that ran out) |
|---|---|---|
| In a contained thread | **Safe.** Tried: 20 of 20 ended their thread, and LLVM went on working | Ends Waffle |
| In a contained thread, catching crashes too, as Clang's editor library does | Safe | Usually survives, but the wrong write may have been in Waffle's memory. Nobody can tell |
| In a program beside it | Safe | **Safe.** It is started again |

- **The program beside it is what I would build**, for LLVM alone. It is started once and stays, so it costs no
  start at each build. It gets the changed parts in the complete LIR form, which the tests need anyway. It also keeps
  LLVM's 90 MB out of the editor.
- **The thread is still worth having there**: a fatal error then doesn't even cost a restart.
- **All of it in Waffle** stays possible, through LLVM's DLL. A native Lilac library can't have LLVM linked in, which needs
  a C library. It would suit a small tool that has nothing to lose.
- **Reading and checking are in Waffle** all the same. They are Lilac, where a mistake is a panic, and a panic
  stays in its thread. What is left is a stack that runs out, which the limit on nesting is there for, and the few
  unsafe places.
- Waffle saves what is unsaved every so often whatever is chosen here.

**What Waffle gets from it:** names, types and errors in its code editor and on its cards while typing,
and a check after an edit that costs what the edit touched. **What it doesn't:** linking, starting the game
module and LLVM's time stay as they are. The memory is Waffle's then, and checking Waffle's own
editor takes 1 GB today, so its size is a goal of its own.

**Whether it is safe enough** to be in Waffle at all is asked again at stage 5. The same door works with
the library in a program of its own, so the choice can be changed in a day.

## What else Lilac lacks for it

| Missing | Why | Stage |
|---|---|---|
| A build that is quick to make *and* to run | Working on the compiler at all | 1 |
| A quick `Map` for small keys | It is most of what a checker does | 1 |
| Starting another program, with its input, output and exit code | The linker, the backend's program, `lilac test`. Waffle uses SDL's | 2 |
| Any environment variable by name | `LILAC_SYSROOT`, `LILAC_LINKER`, `PATH` | 2 |
| The stack size of a `ThreadPool`'s threads | Compiles run on 64 MiB stacks. A `Thread` can ask for that, a pool only for a count | 2 |
| JSON | The server's messages, `--error-format=json`. Waffle has a reader to start from | 2 |
| Saving any type by itself | Kept answers go to disk, and a field that is forgotten would be a wrong build | 2 |

**A `match` that leaves a variant out says nothing.** In Rust, a new kind of expression
lists every place that has to handle it. In Lilac a statement `match` skips it silently, which in a compiler
means wrong code. `lilac report matches` finds those already. It gets a flag that fails when there is
one, and the compiler's own gate uses it.

**Unsafe code** is allowed in the namespaces that wrap LLVM and the C door, as it is in one module today.
`lilac report unsafe` is part of the gate.

### Libraries

What the compiler needs and other programs want too is a library of its own, with its own tests and docs,
never a folder inside the compiler (2026-12-31).

| Library | Where | What for | From stage |
|---|---|---|---|
| Command line options (roadmap 35.1) | `Standard` | `lilac`'s commands and flags, help, "did you mean" | 4 |
| TOML, read and written | `libraries/Toml` | `lilac.toml`. Each key keeps its place in the text, for messages | 4 |
| LLVM: bindings and a thin safe layer | `libraries/Llvm` | The backend | 8 |
| The language server protocol: its messages, and the loop that reads and answers them | `libraries/LanguageServer` | `lilac-lsp`, and a server for any other language | 9 |

`lilac-bindgen` stays in Rust, so libclang needs none.

## Two compilers side by side

- **Both live in this repository**, the Lilac one as the project `compiler/`, and share every test, `SPEC.md`
  and `Standard`.
- **The Rust compiler builds the Lilac one**, always. So its sources may use whatever Lilac has today, and
  nobody needs an older compiler to start from.
- **A new feature goes into Rust first.** The language doesn't wait for the port. The Lilac compiler may be
  behind, but never without saying so: a test it can't pass yet is on a list, with a reason, and a test on
  the list that passes is an error. The length of the list is how far there is to go.
- **A safety fix goes into both**, with one test, as soon as the Lilac one checks that rule.
- **It costs more the longer it lasts.** That is accepted. What keeps it small is that a rule is
  written down as cases first (`stays.rs`, `loans.rs`, `closures.rs`), and those are for both.

## How we know it is right

**One set of tests.** The tests in `lilac-cli` run `lilac` as a program but name the Rust one (62
places). They take the compiler from a variable instead. About 1,040 of the 1,460 Rust tests are inside the crates and
call Rust functions. Each is sorted once: one about what a user sees becomes a case in a file that any compiler
can run, and one about the inside is written again with its part.

**A seam in the middle.** LIR has a text form (`IR_SPEC.md`). It gets a complete one, with everything a
backend reads: positions, variables, exports, layouts and settings. So Lilac's front runs with Rust's
backend, and the other way round, long before there is a whole. The program beside Waffle's library uses it too.

**Compared from nothing:** tokens, trees, names, checked bodies, LIR and objects, over `tests/`, `Standard`, the
book, Waffle and The Lost Grammar. Plus `fuzz.rs`'s changed programs, where both must give the same
errors and neither may crash.

**Compared after edits:** a list of edits by hand, and random ones: deleted, renamed, broken, mended, undone,
cancelled halfway, with one thread and several. `--verify-reuse` works out every kept answer again and compares. It is on
in every test, as `--verify-ir` is, and can be switched on in Waffle for a day of real work.

**Counted, not only timed:** how many files were read, bodies checked and parts written after each edit of the
list. The machine is rarely quiet, and a count doesn't care. A test fails when one grows. For any
repeated work the compiler can say why it was done.

---

## Stage 0: Make the old compiler ready (M)

- Tests take the compiler from a variable, and there is the list of tests a compiler may miss.
- The complete LIR form, written and read by Rust. Every run test passes through it.
- The unit tests are sorted.
- CI passes on every system (roadmap 11). A second compiler over a CI that has never passed would hide
  where a failure comes from.
- **The baseline**, for Waffle's projects and The Lost Grammar: a check, a clean build, a build after each edit of the
  list, a hover, a completion, and peak memory.
- **Done when** the suite passes with a compiler named by a variable, and through the LIR file.

## Stages 1 to 3: on the roadmap

Each is worth it without a new compiler, so they are stages of the [roadmap](roadmap.md) now (decided 2026-12-29):

| Here | There |
|---|---|
| 1. Lilac is quick enough to write a compiler in | 29 |
| 2. Panics that stay in their thread, and what `Standard` lacks | 30 |
| 3. The library, with the Rust compiler in it | 31 |

**29 is the first place to stop.** If its goals can't be reached, the new compiler would be miserable to work on.
[An API for tools](code-api-plan.md) (32) follows from 31. Its messages are tests that both compilers can be given.

## Stage 4: The engine, and reading source (L)

- The engine: questions, what they read, versions, circles, cancelling, limits on memory, and `--verify-reuse`. It is
  tested alone first, with made-up questions and random changes.
- The lexer, the parser with its recovery, outlines, projects, `lilac.toml`, names, and error messages.
- Answers are saved and read back from here on. A test does so after every change, and wants the same answers.
- **Done when** trees, names and errors are the same as Rust's for every source there is and for 100,000
  changed ones; an edit in a body reads one file and leaves every outline; and asking through the engine costs
  at most a tenth more than not keeping anything.

**The second place to stop.** By now the engine, the speed, the memory and the pleasure of writing it are
known, not guessed.

## Stage 5: Meaning (XL)

Types, layouts, constants, conditions and bodies, in steps, each with both comparisons:

1. Signatures, types, layouts and constants, with the circles between them.
2. Bodies: expressions, calls, hooks and closures.
3. Generics, reflection, and what their errors say.
4. **Members, hovers and definitions**, asked for one place at a time: a body that is being typed in, with the rest of the
   project broken, still answers.

- **Done when** what is accepted, refused and said is Rust's, but for the rules of stage 6. A changed literal
  checks one body, and a new hook checks what it reaches and nothing else. Waffle and VS Code get their members and
  hovers from it, behind a setting.

This is the stage Waffle feels most.

## Stage 6: Safety (L)

- Moves, copies, drops and flags, then `E080`, `E099` and `E101`, then `E100` and `E103`.
- **Summaries are the dangerous part.** Keep `NUMBERS.for_each(ref drain)` as it is, and change `drain` from
  clearing `OTHERS` to clearing `NUMBERS`. No signature changed, and the caller must now give `E099`. Undo it, and
  the error must go. Functions that call each other are solved together from the start, above all when a call
  goes away. `E103` stays a check of the whole program over kept facts until its pieces are shown to agree.
- An incomplete or cancelled answer proves nothing, and is never kept as a good one.
- **Done when** no program is accepted that Rust refuses, no move, drop or check differs, and 10,000 random edits each
  say what a check from nothing says.

## Stage 7: Lowering (M)

- HIR to LIR, the runtime, pruning, live errors, traces and the verifier, by function.
- **Done when** Lilac's front with Rust's backend passes the run suite, with the same LIR but for names of
  temporaries, and the changed parts alone are handed over after an edit.

## Stage 8: The backend (L)

- `libraries/Llvm`: the bindings, as `SDL` and `Slang` have them, and a thin safe layer over them. One function
  (`LLVMConstIntOfArbitraryPrecision`) has to be bound by hand. On Windows, LLVM was built for the C library's DLL, so the
  link has to name that one.
- Lowering to LLVM, the C interface rules, debug information, parts, and kept objects. It can begin at any
  time after stage 2, since Rust's front can feed it.
- **Done when** it passes the run suite, `c_abi.rs` and the debugger tests for all six native targets, and its LLVM text is
  the same as Rust's or each difference is explained.

## Stage 9: A whole compiler (L)

- `Standard` and other libraries are kept on disk, compiled.
- The commands, `--watch`, the language server and the program beside it. iOS is last, since only a Mac can test it.
  Linking for the web too, if the Rust compiler has it by then (roadmap 36).
- **Goals for Waffle's editor**, 95 times out of 100, set again from stage 0's numbers:

| | Goal |
|---|---:|
| Hover, go to definition | 2 ms |
| Members, syntax errors | 10 ms |
| Errors in the function being typed in | 30 ms |
| Errors in the project after an edit | 100 ms |
| Watch: from saving to a program | 250 ms |
| A check from nothing | 500 ms |
| A Debug build from nothing | 1.5 s |

- **Done when** the list of missed tests is empty and the goals are met, or what is in the way is written down.

## Stage 10: Side by side, for as long as it takes

The Rust compiler goes on building the Lilac one, and stays the one that ships. The Lilac one is used where a
mistake costs little first: the editor's answers, then The Lost Grammar's builds, then Waffle's.

**It builds itself as a test**, never as the way it is made:

1. The Rust compiler builds the Lilac sources: **A**. A builds the same sources: **B**. B builds them: **C**.
2. B and C are the same, byte for byte, on each system. Lilac's builds don't depend on paths, time or the order of
   a table, so a difference is a bug.
3. All three pass the whole suite.

It is the hardest program there is to compile, and it is always at hand.

**Being happy with it** is the author's to say. What there should be to look at then:

- Months of daily work on Waffle and The Lost Grammar without a program wrongly accepted, wrong code, or
  `--verify-reuse` finding anything.
- Checks and builds from nothing at most 1.2 times what Rust's take, with no more memory, and far less after an edit.
- The self-build passing on every system.

**Only then** is there more to plan: which release builds the next one, a compiler kept for each system, and a
script that goes from the last Rust compiler to today's. Until that day none of it is needed.
`lilac-bindgen` stays in Rust either way: it runs when a header changes, and nothing else needs it.

---

## Risks

- **Reuse that is wrong once in a thousand edits.** It is the bug that costs a day and can't be repeated. Hence one way
  to read, the second comparison from the first stage, and random edits kept by their seed.
- **The engine costs more than it saves**, in time or in memory. Stage 4 measures it before anything stands on it.
- **Two compilers to keep alike**, for a long time. The list of missed tests shows when that slips.
- **A contained panic hides a bug.** Hence it is asked for, and always reports.
- **A crash that isn't a panic** in Waffle's own program. Hence LLVM outside, and the same door with a program behind it.
- **The people.** Waffle and The Lost Grammar come first. The stages are cut so that stopping after any of
  them leaves nothing half done.

## To decide

1. **Which build the compiler ships as.** I would take Release, with its checks. `release-unsafe` was up to a third quicker, but an
   index out of range would become wrong code.
2. **Whether `@note` stays in the language** (agreed on 2026-12-30: asked again at stage 9). Something has to say what a running program makes, and that isn't
   the compiler. But when it is a Lilac library, an editor could hand it the code that reports, as a try of a function has its own today. Then no program
   defines the hook, and there needn't be one of it for each.
