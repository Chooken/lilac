# Lilac language design review

For the agent maintaining Lilac. This records a review of all 18 chapters and
both appendices of [the book](book/README.md), followed by a discussion with
Lilac's author. The author's responses supersede the first review wherever
they differ. Use this as input to design work. The [roadmap](roadmap.md)
still sets priorities and the [specification](../SPEC.md) defines current
behavior. Treat proposed spellings as sketches until a design is agreed.

## Why the author built Lilac

The author wants the everyday experience of writing C# with the ability to
decide where memory comes from and exactly when a group of objects is done.
Ordinary code should get useful defaults and deterministic cleanup. When a
particular workload calls for it, the programmer should be able to take
control of that part while the rest of the application keeps its defaults.

The motivating example was an open-world game engine in C#. The engine
knows when the player leaves a region. At that point it can retire the
region's data, keep assets shared with nearby regions and reuse space for
the next load. The author wanted that decision to govern memory reclamation
directly. Frequent I/O also made the cost of temporary allocations and the
ability to reuse buffers important.

These preferences come from the author's experience writing and debugging
real programs.

- Preserve C#'s ease of getting ordinary work done, especially in library
  APIs. A beginner reading a file should be able to start with one call.
- Keep declarations close to their implementations and builds easy to
  understand. C++ headers and the effort of learning unfamiliar build
  systems were major sources of friction.
- Keep lifetime checking approachable without requiring the programmer
  to write Rust-style lifetime annotations.
- Zig came close to the desired level of control. The author wants to be
  able to put memory management aside for much of the day. Temporarily
  unused variables during debugging should not prevent a build.

## A practical test for Standard

The reviewer suggests using region streaming to evaluate new APIs. This
is a design exercise, separate from the roadmap. Start with a small loader
using ordinary owned values. Then change just the parts whose allocation
behavior matters. Record how many unrelated callers, types and signatures
have to change.

1. **Read the data.** Compare a convenient whole-file read with repeated
   reads into one caller-owned buffer. [File.read](../lib/Standard/Io/file.lilac)
   already takes an `UnsafeSlice[Byte]`. Check how easily application code
   can reuse storage safely, handle short reads and distinguish EOF from
   failure. Measure allocations across the entire load, including decoding
   and parsing.
2. **Load adjacent regions.** Give each region its own storage while
   keeping a shared asset alive independently. Start a background load,
   cancel or fail it midway and check that partially built resources drop.
3. **Unload one region.** Finish work that still borrows its data, retire
   handles and drop region-owned values. Verify that the adjacent region
   can still use the shared asset and that a stale handle cannot silently
   select a replacement object.
4. **Choose reuse or release.** [ArenaAllocator](../lib/Standard/Heap/arena_allocator.lilac)
   checks that tracked allocations are gone before reset or drop. Reset
   keeps ordinary blocks mapped for reuse and unmaps custom blocks. Dropping
   the arena unmaps all its blocks. Explain this distinction in the example.
   Ending an object's lifetime, making bytes reusable and returning pages
   to the operating system are three different events.
5. **Repeat the trip.** Track allocation counts, live bytes, mapped memory
   and frame times across repeated loads and unloads. A steady pool of
   reusable blocks can be intentional. Check for growth across cycles and
   time spent on cleanup as well as peak memory.

## What to protect

The author wants beginners and experts to use the same language. Beginners
should be able to write a useful program with Standard. Experts should be
able to follow that program down to its storage, lifetimes and machine
operations. The most useful test of a convenience is whether the programmer
can still explain what state it creates, who owns it and when it changes.

The review found these strengths worth preserving.

- **Failures belong in signatures.** Named success and failure outputs,
  guards, `else fail`, capture `if` and iterator exhaustion share a small
  vocabulary. `Result[T, E]` has a clear job when an outcome must be stored.
- **Borrowing is approachable.** A reader can follow `readonly`, `ref`,
  scoped views and deterministic drops without spelling lifetime parameters.
  Preserve the ability to change unrelated elements when a reference remains
  valid. Keep the distinction between static checks and runtime checks for
  shared storage visible.
- **The thread model explains ownership.** A job goes to a thread and comes
  back at join. Scoped jobs can borrow. The diagnostics for conflicting loans
  and global access explain which operations could race. Exercise these
  checks in larger programs with callbacks and indirect calls.
- **Standard carries much of the design.** Numeric wrappers, formatting
  hooks, allocators and platform services are readable Lilac. Prefer an
  ordinary library implementation when it can uphold the same guarantees.
- **Diagnostics teach.** Preserve errors that connect the declaration, the
  operation that caused the conflict and the later use. Keep actionable
  help, editor fixes, `lilac explain`, cross-building and debugger support
  in mind when assessing a change.

## Review criteria

Before adding syntax, try the same example with an existing rule, a Standard
API and an editor improvement. Compare the outcomes on readability, hidden
state, diagnostic location, cost and compatibility. Record the part each
option still leaves awkward. A shorter example alone is weak evidence.

## Evidence from the review

### What a later read changes

The reviewer rebuilt the CLI and ran two versions of the
[chapter 15 Ticket example](book/15-memory.md#copies-and-on_copy) on Windows
in debug mode. Its `@on_copy` prints a message and constructs a ticket with
the original number plus one. Both versions begin with the same lines.

```lilac
first: Ticket { number = 1 }
second: Ticket = first
```

| Final observation | Observed output |
| --- | --- |
| Print only `second.number` | `second is 1` |
| Print both numbers | `copying ticket 1`, then `first is 1, second is 2` |

**Author's decision.** Keep the existing semantics. Document the observable
difference. Do not introduce a logical-equivalence requirement for
`@on_copy` or require explicit copying for types with custom hooks.

The later read makes the earlier assignment a copy. Without it the whole
local moves, so the hook never runs. This follows the specification. The
example exposes a real debugging hazard in a hook that changes the logical
value. [Chapter 4](book/04-ownership.md#copies) overstates the guarantee
when it says nothing can tell the difference.

Teach that a whole local of a copyable type moves on a by-value read when
no path reads it again before reassignment and no reference to it outlived
its call. A loop that can read it again needs a copy. This rule holds in
every build mode. A move skips `@on_copy` and transfers responsibility for
the drop. Show both ticket runs side by side, including the missing log
message, and explain why even adding a debug read can change the result.
When a program needs a new ticket number, an explicit operation makes
that intent independent of whether a copy occurs.

### A stale reference warning in the book

The rebuilt compiler rejected returning a reference to a local `String`
with `E080`, as [chapter 4](book/04-ownership.md#references-never-outlive-their-value)
shows. The final paragraph before the summary in [chapter 15](book/15-memory.md)
says the same program compiles. Correct that paragraph and retain the
compile-fail example. Explain separately where unchecked pointers give up
the guarantee.

### Cost of the search example

[Chapter 12](book/12-search-tool.md) materializes a list with
`contents.lines()`. [MemoryView.next](../lib/Standard/memory_view.lilac)
then returns each element by value, including rejected lines. The
case-insensitive implementation also folds each line. A view borrows its
backing storage, but that alone says nothing about whether a step copies
an element. These are source-level observations. The review did not
benchmark the search or measure allocation counts.

## Decisions from the author's response

1. **Preserve last-use moves.** Moving a `Shared` transfers its ownership
   slot without an increment. A real copy acquires a second share. Removing
   that distinction would also impose avoidable work on strings and lists.
   When testing, count hook calls and drops on both paths. Include a sender
   whose lifetime affects channel termination. Resource lifetime can be
   observable even when a copy represents the same logical value.
2. **Keep explicit local types.** If `load_player()` changes from
   `Box[Player]` to `Shared[Player]`, the declared type should flag the
   disagreement at the binding. An inferred binding could move the error to
   a distant use or silently accept different ownership semantics.
3. **Keep independent list copies.** Copying a list creates independent
   collection storage with each element's own copy semantics. A copied
   `Shared` element still shares its referent. Use references for borrowing
   and improve Standard where the natural reading path copies unnecessarily.
4. **Preserve definite initialization.** A match used as a value needs a
   result on every path. Never invent a default to cover a missing arm.
   Statement matches serve a different purpose, including handling only
   a handful of keys in [the terminal game](book/17-terminal.md).
5. **Retain `=>`.** The author sees a common expression body in a named
   value, a parameterized expression, a closure and a single match arm.
   Keep the existing syntax. Teach the evaluation rule precisely. A fixed
   local is evaluated once when its declaration runs and may use runtime
   input. A top-level constant is computed at compile time and has no
   storage. Inlining must preserve observable evaluation behavior.
6. **Keep `loop` simple.** Explicit iterator state is deliberate. Keep
   the current looping and capture rules. Explore sequential iteration
   conveniences in Standard without introducing compiler-managed iterators.
7. **Keep bare `return` and named outputs.** In whitespace-independent code,
   a following call must remain a separate statement even when someone
   inserts a temporary early return while debugging. Avoid newline rules,
   optional return expressions and a special single-output mode. Expression
   bodies already cover short functions.
8. **Allow overflow checks independently of optimization.** The author
   agreed with this direction. The reviewer suggests a build setting such
   as `overflow-checks` with a matching CLI override, retaining existing
   mode defaults when omitted. Verify optimized checked builds and unchecked
   builds with the same runtime inputs. Cover compile-time evaluation,
   cache invalidation, build fingerprints and explicit arithmetic methods.
   The explicit wrapping, checked, saturating and overflowing operations
   should keep their current meanings. See [chapter 14](book/14-building.md)
   and the generated integer operations in [Standard](../lib/Standard/).

## Standard library experiments recommended by the reviewer

Start with [the search tool](book/12-search-tool.md) and the word count in
[chapter 8](book/08-collections.md). Keep the current examples as baselines.

- Compare the existing `MemoryView.read(i)` with a borrowed step such as
  `next_read()` returning `readonly T`. Explore `next_ref()` only for a
  mutable source where safe mutation can be established. Test advancing
  a view while a previous reference is live, resizing the source, early
  exits, noncopyable items and attempts to escape the source's lifetime.
- Explore borrowing lines directly from the input string. Keep owned text
  where results need to survive the input. Check Unicode case folding,
  empty lines and line endings against the existing search tests.
- Try sequential `for_each` with a scoped callback on lists and ranges.
  Compare the API with [parallel iteration](../lib/Standard/Threads/pool.lilac).
  Make read access easy and mutation deliberate. Keep explicit loops for
  `break`, `continue`, coordinated iterators and custom advancement.
  A callback's `return` leaves the callback. Consider `any`, `all` and
  `find` when real programs show repeated demand.
- Measure allocations, copied elements, peak memory and elapsed time with
  equal outputs on small and large inputs. Include a case with few matches.
  Use results to decide which APIs earn a place in Standard.

## Directions selected for exploration

### Constructor spelling

The author chose to explore target-directed construction.

```lilac
players: List[Player] = .new()
scores: Map[String, Int] = .new()
log: Sync.Mutex[List[String]] = .new(List[String].new())
```

The declared type supplies the owner of the static function. Keep the
explicit type as a check on the initializer. Compare the existing
`players: List[Player].new()` shorthand and its return-type check (`E056`).
Test a failing constructor with a guard, a return-type change, missing
context and ambiguity with contextual either variants. Decide how far
context should propagate into nested arguments before widening the design.

### Missing variants

Try adding `.Reconnecting` to a previously complete connection-state
handler. Compare that with the intentionally partial key handler in
chapter 17. The author chose an **opt-in compiler warning** for incomplete
statement matches on eithers. Leave default compilation unchanged. List
the missing variants and recognize an explicit fallback such as `else {}`
as intentional. Preserve the editor's add-missing-arms action. Keep
numeric and text matches out of this warning and retain `E095` for
incomplete match values.

The current [warning policy](warnings-plan.md) avoids configurable
warnings. Document this specific exception when designing the opt-in.
Verify both settings, complete matches, intentional fallbacks and a newly
added variant. Avoid introducing a general suppression system by accident.

### Generic requirements

The signature of [largest](book/10-generics-and-hooks.md) hides both its
comparison and copy requirements. A body edit can change those requirements
without changing the signature. Keep the two locations in `E042`.

The author selected **both reusable compile-time predicates for `@require`
and inferred requirements in editor hovers**. Explore ordinary Lilac functions
that compose reflection tests. A sketch of the intended use follows.

```lilac
can_duplicate[T]: function () Bool => @is_copyable(T)

duplicate[T]: function (value: T) first: T, second: T {
    @require(can_duplicate[T]())
    first = value
    second = value
}
```

Work out how a successful predicate supplies facts to the generic body,
including facts exposed through another predicate. Check a false predicate,
nested calls, recursion and conditional requirements. Diagnose failure at
the call with the relevant requirement in the definition. Consider how
authors could explain the reason for a constraint.

In hovers, distinguish declared checks from requirements inferred through
operations and calls. Show useful conditions in plain language. A requirement
inside a branch selected by reflection may apply only to some instances.
Mark incomplete summaries clearly and avoid listing duplicate obligations.

Test a type whose operator takes values and one whose operator takes
readonly references. A single exact `@has_hook` signature may reject a type
for which the operator itself works.

### Auditing unchecked operations

The author's concern is friction in expert code. The reviewer's concern
is whether a maintainer can find the places where safety depends on manual
reasoning. The author chose an **audit report with no language changes**.
Leave existing code valid without unsafe blocks or project restrictions.
An opt-in command such as `lilac check --unsafe` could list source
locations and enclosing functions for raw memory operations, erased
pointer casts, unchecked function addresses and unsafe reference fields.
Explain what it covers and where coverage ends. Include both the byte count
in chapter 18's random fill and the lifetime of a loaded function in
chapter 14. A clean report alone cannot prove a program safe.

### Closure captures

[W001 already exists](../crates/lilac-typeck/src/closures.rs). It covers
a kept closure that writes its own copy without reading it. An intentional
private counter reads the copy, so it falls outside that warning. Compare
the [chapter 13](book/13-function-values.md) counter with a scoped callback
that updates the caller. Check the existing [closure tests](../crates/lilac-cli/tests/closures.rs).
**Keep W001 alone.** The author chose to preserve the current behavior.
No new capture syntax, capture hints or broader closure warnings are
requested. The examples above explain why the existing distinction matters.

### Fixed-size arrays

Separate storage, generic arguments and access syntax. Today's
`@array(T, N)` gives inline storage and checked access. The author selected
**integer generic parameters and a Standard.Array wrapper with get/read**.
Explore `Array[T, N: Int]` with `Array[Int, 9]` at use sites.
Distinguish type arguments from compile-time integers using the parameter
declaration. Try a literal, a named constant, a computed length and a
nested generic. Account for parsing, diagnostics and instance identity.

Build on the existing intrinsic and follow the collection conventions.
`board.cells.get(4) = 1` should update in place. `board.cells.read(4)`
should work on a readonly board. Consider `get_count()` for the known
length. Keep brackets for generic application. Preserve inline layout,
compile-time rejection of known bad indices and runtime bounds checks.
Validate negative and excessive lengths. Supporting hooked elements such
as `String` would need separate copy, initialization and destruction rules.
Use matrices, ring buffers and fixed strings to test whether integer
parameters generalize beyond the motivating example.

### Visibility of copies and moves

The author chose to try **both an opt-in compiler report and editor hints**
for implicit copies and moves. Use the same compiler ownership decisions
and source locations for both. Distinguish a borrow, a move, a plain value
copy and a copy that calls a hook. A hook may allocate. A static report
cannot establish that an allocation happened. Verify that the report and
hints agree on the two ticket programs, a list containing strings and a
borrowed read in a loop.

## Book and longer-term validation

The reviewer's main concern is how easily a reader can predict behavior
from a call site. For each example, ask what is copied, what remains
borrowed, when cleanup runs and which changes affect the result.

- Revise the ownership chapters together. Explain where a borrow ends,
  which reads can move, when hooks run and which checks happen at runtime.
  Use `Shared` for the principal copy example and the ticket experiment as
  a caution. Qualify chapter 15's copyability summary for types containing
  move-only fields. A structure containing a `Box` need not declare a drop
  hook of its own to be move-only.
- Add a performance walkthrough using one evolving program. Show measured
  copies and allocations, how to read the evidence and which changes save
  work. Include a case where copying is the right choice.
- Give the book more examples native to Lilac. The guessing game,
  rectangles, coins, Ferris and the search exercise together closely
  follow the Rust book. The pool and handle examples, terminal canvas,
  arena lifetime diagnostics and scoped threads better demonstrate Lilac's
  distinctive choices.
- Spend time building an application large enough for refactors, API
  evolution and performance debugging to matter. Existing candidates
  include [the asset pipeline](../examples/assets/), [hot reloading](../examples/reload/)
  and [the graphics engine guide](graphics-engine/README.md). Record each
  interruption with a minimal example and its actual cost. Revisit the
  proposed changes against that record before expanding the grammar.
