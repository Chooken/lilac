# Memory Safety Plan

> Status: agreed, 2026-12-22 ("Decisions", at the end). "Allocators
> and arenas" was decided on 2026-12-21. It replaces "references are
> sharp" (2026-11-02), which left dangling references unchecked, and
> the moves plan's "`@move` is a promise". `docs/roadmap-done.md`'s stage 9
> builds it.
>
> Goal: a program that never writes `unsafe` cannot reach freed memory
> or read one type as another. The worst it can do is panic with a
> message. No lifetime is ever written, and a beginner who copies values
> and passes `ref`s the way the book teaches meets no new idea.
>
> The idea in one line: **a reference may not be stored for later, only
> handed down and back.** Every reference then lives in a function the
> compiler is checking, so it knows when the last one is used, and it
> can stop a change that would break one. Where it cannot see (values
> with several owners), the library checks when the code runs.
>
> Decisions:
> - **References are second-class.** A `ref` or `readonly` lives where
>   a scoped value lives: locals, parameters, outs and scoped
>   structures' fields. An ordinary structure, a payload, an array
>   element and a global never hold one (rule 1).
> - **A call's reference points into what the call was given.** A
>   method's into its receiver, a function's into its reference
>   parameters. Nothing is written in the signature (rule 2).
> - **A reference keeps its place.** While a reference is still going
>   to be used, nothing may move or replace what it points into, except
>   through that reference. Reading is always allowed, and so is
>   writing plain values (rule 3).
> - **`unsafe ref T` is the one way to store a pointer**, for the code
>   that builds `Box`, `List`, `Shared` and C bindings. `grep unsafe`
>   finds every place where the compiler trusts the programmer.
> - **Several owners are checked at run time.** `Shared` counts its
>   active accesses, and a new `Pool` gives out handles with generation
>   numbers. These are library code, with nothing special in the
>   compiler.
> - The language gets smaller. `lent` and the `self: ref T` receiver go
>   away, borrows end at their last use instead of at the end of the
>   scope, and the book's "A word of warning" section is deleted.
>
> Decided (2026-12-21), and needing none of the rules above:
> - **Every allocator is safe on any thread**, and an arena takes a lock
>   like the general allocator. Fast and unchecked is a separate,
>   explicit type.
> - **Allocators hand out owners.** The safe calls give a `Box`, a
>   `List` or another owner that frees itself; `Memory[T]` becomes one.
>   The calls that give a bare address are named `unsafe_`.
> - **An arena panics instead of freeing what is still owned.** It
>   counts its live allocations, in Release too, and `reset` or dropping
>   it while any are alive panics, naming where they were made in Debug.

## Where Lilac stands

A lot is already safe: array and view accesses are checked, an empty
place can't be read (`E063`), a borrowed local doesn't move implicitly
(`E079`), formats and scoped structures stay in their frame
(`E072`, `E080`), `lent` references are never kept (`E084`), `readonly`
is deep, and the views check their container on every access.

What still dangles, with no `unsafe` in sight:

```lilac
// 1. A reference to a local, handed back (the book warns about it).
broken: function () result: ref String {
    text: String = "temporary"
    result = ref text
}

// 2. A reference into a container, kept across a change.
first: ref Int = ref numbers.get(0)
numbers.add(4)          // may move the elements somewhere else
first = 9               // writes to freed memory

// 3. A reference into a payload, kept across a change of variant.
match slot {
    .Some -> item: ref Item {
        slot = .None    // drops the item
        item.count += 1 // writes into a dropped value
    }
}

// 4. A reference stored where the compiler stops looking.
Game: structure {
    log: ref Logger     // nothing says what outlives what
}

// 5. Two owners of one value.
a: Shared[Node] = Shared[Node].new(root)
b: Shared[Node] = a
child: ref Node = ref a.value().children.get(0)
b.value().children.add(other)   // `a` and `b` are one value: `child` dangles
```

`@move` of a borrowed local, a `MutexGuard` handed back from a mutex
that is a local, an `Allocator` made over an arena that is a local, and
two threads changing one global are the same problem in other forms.

**The root cause is that `ref` is first-class.** Any function given a
reference may store it in a field, a global or another `ref`
parameter, so no function can know when the last copy is gone. That is
why a borrow lasts to the end of the scope today, why `@move` has to be
a promise, and why `lent` had to be invented to say "this one is not
kept". Rust's answer is to put lifetimes in types, so that a stored
reference states what it depends on. Lilac's answer is to not store
references.

## What other languages do

| Language | How references stay valid | What Lilac takes |
|---|---|---|
| Rust | Lifetimes in types; a stored reference needs one, and they spread through every type that holds it. | Nothing from the syntax. Its research version, "borrow checking without lifetimes" (Polonius: an origin is a set of loans), is what Lilac's `Flow::sources` already is. |
| Hylo | No first-class references at all: references exist only at calls (`inout`, `let`), and a container hands out a projection that ends with the access. One mutable binding at a time. | Second-class references; values stay independent. |
| Swift | The law of exclusivity, checked statically for locals and dynamically for class properties and globals. `~Escapable` types (`Span`) have a lifetime dependence, inferred when there is one obvious source. | `~Escapable` is Lilac's scoped structure. Run-time access checks where static ones can't see. |
| Vale | Generational references: every allocation carries a generation number, and a reference checks it before use (2-11% cost in the author's measurements). Planned regions remove the checks. | Generations as a library: `Pool` handles. |
| Inko | One owner; borrows are counted at run time, and dropping an owner that is still borrowed panics. | The panic-not-corruption stance. |
| Mojo | Origins, mostly inferred; values are destroyed at their last use. | Ending at the last use. |
| D | `scope` and `return ref` on parameters, inferred for templates. | Inferring facts from bodies and not making people write them. |
| Graydon Hoare's original Rust | `&` was a way to pass parameters, never a type a field could have. He still calls that the sweet spot. Its known cost is iterators, which need to store references (Borretti, "Second-Class References"). | Lilac's iterators are scoped views, so that cost is already paid. |

Lilac is closest to Hylo plus Swift's non-escapable types, and it
already has most of the pieces: `lent` is a second-class parameter, a
scoped structure is a non-escapable value, `E080` checks what one
borrows, and `liveness.rs` knows each local's last use. What is
missing is to make every reference work this way and to check changes
against the ones still in use.

## Rule 1: references live where scoped values live

A `ref T` or `readonly T` may be a local, a parameter, an out, or a
field of a scoped structure. An ordinary structure's field, an either's
payload, an array element or a global holding one is `E072`, with the
fixes that say what the person meant:

```text
error[E072]: an ordinary structure cannot hold a `ref`
 --> main.lilac:3:5
  |
3 |     log: ref Logger
  |          ^^^^^^^^^^ a `ref` here could outlive the `Logger`
  |
  = help: if a `Game` only lives while its `Logger` does, write
          `Game: scoped structure` (it then lives in locals and parameters)
  = help: to own the logger, hold it: `log: Logger`, or share it:
          `log: Shared[Logger]`
  = help: to refer to one of many, keep a handle: `log: Handle[Logger]`
```

`ref unknown` and function references are not affected. A function's
code lives forever, and a `ref unknown` can't be used until it is cast,
which is already the documented way out.

After this rule, every reference in a running program sits in a local,
a parameter, an out or a scoped value of some function on the stack,
and each of those functions is checked.

## Rule 2: what a call hands back points into what it was given

A `ref`, `readonly` or scoped out of a call may point into:

- for a method, its receiver only;
- for any other function (static functions too), any of its reference
  parameters: `ref`, `readonly`, and scoped values passed by value.

This is Rust's lifetime elision made into the only rule, so there is
nothing to write. The caller tracks the result as borrowing those
arguments (what `call_stores` and `E080` already do for scoped outs),
and the callee is checked against the rule:

```text
error[E080]: `result` points at `text`, which ends when `broken` returns
error[E080]: `find` hands back a reference into `key`; a method's
             reference points into `self` only
  = help: make it a function of the type (no `self`), which may point
          into any of its reference parameters
```

A function with no reference parameters can hand back a reference only
to a global (see phase 5).

Since a callee can no longer keep what it is given, except by handing
it back:

- **`lent` goes away.** Every `ref` parameter behaves like a `lent`
  one: borrowed for the call, or until the last use of whatever the
  call handed back. `E084` merges into `E072`/`E080`. The bare `self`
  and `self: ref T` become the same thing, so the receiver forms are
  bare `self`, `self: readonly T` and `self: T`.
- **A borrow ends at its last use.** A local is borrowed while some
  reference made from it is still going to be used (by `liveness.rs`),
  not until the end of its scope. The statement-scoped borrows that
  `docs/copies-plan.md` rejected as unsound ("a callee may keep a
  `ref`") become sound, and they are also more precise.

## Rule 3: a reference keeps its place

> While a reference is still going to be used, nothing may move or
> replace what it points into, except through that reference.

The ownership pass already tracks the sources of each scoped local.
This rule adds sources to `ref` and `readonly` locals and to arguments
while a call runs, and then checks each operation against the
references that are still live (live meaning some path reads them
again):

- **Moving or ending** a place (`@move(x)`, an implicit move, the end
  of its scope) conflicts with any live reference made from it. `E079`
  becomes a case of this rule: a borrowed local now moves implicitly
  when nothing made from it is used again, and `@move` is no longer a
  promise the compiler takes on trust, since now it can check.
- **Replacing** a place conflicts with a live reference that points
  *into memory the place owns* or *into an either's payload* under it.
  Replacing means assigning a value whose type owns memory (it has an
  `@on_drop` or an `unsafe ref` inside) or is an either, or calling
  something that may replace it.
- **Always allowed:** reading anything; writing a plain value (a type
  with no hooks, no either and no `unsafe ref`, like `Int` or `Point`);
  assigning a place that a reference points *at*, since the place stays
  where it is and the reference sees the new value (`r = ref p.name;
  p = other` is fine); and holding any number of references to one
  thing at the same time.

That last point is where Lilac stays gentler than Rust. Rust forbids
reading `v.len()` while a `&mut v[0]` is live, and forbids two mutable
references to different elements. Neither of those can corrupt memory
in a program with one thread, so Lilac allows both. It stops only the
changes that free memory or change a variant underneath a reference.

```text
error[E099]: `numbers` may move its elements while `first` still points at one
 --> main.lilac:5:5
  |
4 |     first: ref Int = ref numbers.get(0)
  |                      ------------------ `first` points into `numbers` here
5 |     numbers.add(4)
  |     ^^^^^^^^^^^^^^ `add` may replace the memory `numbers` owns
6 |     first = 9
  |     --------- `first` is used again here
  |
  = help: to keep the value rather than the place, copy it:
          `first: Int = numbers.get(0)`
  = help: or take the reference again after the change
```

### What "may replace" means for a call

How the compiler knows `add` may replace the list's memory but `get`
does not: it **infers a summary for each function from its body**, for
each reference parameter (and later each global): *may replace*, *may
move out*, or *only reads and writes plain values*. A body that assigns
an owning or either place reachable from the parameter, or passes it on
to a call whose summary says so, may replace it. Recursion is a fixed
point over the call graph, starting from "replaces nothing". Lilac
already compiles the whole program and checks each generic instance,
so every summary is exact for its instance. A call through a function
value, and an `extern`, may replace every reference parameter.

The editor shows the summary on hover (`may replace self`, `hands back
a reference into self`), so the inference can be read whenever someone
wants to see it, without anyone having to write it.

The out's summary records the same detail: whether what it hands back
points *at* a place inside the argument (`ref self.data`) or *into*
something the argument owns (`ref self.data.get(i)`). That keeps views
working the way they were designed: `list.view()` points at the list's
`Memory` place, which `add` assigns but does not move, so a view
survives growth and checks its count again. `ref list.get(0)` points
into the elements, so it does not survive growth.

### Arguments of one call

A call is checked like the statements around it. Its arguments are
live while it runs, so passing `ref x` to a parameter that may replace
`x`, while another argument points into `x`, is `E099`:

```lilac
f(ref numbers, ref numbers.get(0))   // E099: `f` may replace `numbers`
swap(ref players.get(0), ref players.get(1))   // fine
```

`swap` writes whole `Player`s through both, which replaces what each
one points at, but a `Player` cannot hold another `Player` (the "may
hold" relation of `lent.rs`'s `holds_by_value`, extended through
generic arguments and `unsafe ref` targets). So neither argument can
break the other. This is the "Exclusivity" item that
`docs/views-plan.md` left for later.

## The way out: `unsafe ref T`

Containers, owners and C bindings have to store addresses. `unsafe ref
T` is a reference the compiler does not track:

- It may be declared anywhere a type goes: a field, a payload, a
  global, a local, a parameter or an out. It is still never a generic
  argument.
- It is set from any reference (`self.data = ref block`). The type
  already says `unsafe`, so the assignment doesn't need to say it
  again.
- It reads through like a `ref`. A reference made from it has no
  sources, so it is the programmer's promise. That is all of the
  unsafety, and it sits in the declarations.

```lilac
Box[T]: structure {
    private {
        data: unsafe ref T
    }
    …
}
```

The unchecked surface is then `unsafe ref`, the `Unsafe…` types, casts
from `ref unknown`, `@ptr_add`, `@address_to_ptr`, `@read`, `@write`,
`@drop` and `extern` calls. Searching for `unsafe` and `ref unknown`
audits a library. There are no `unsafe` blocks: the word in a type is
enough, as `UnsafeSlice` already shows.

`Standard` today has about twenty stored references, and each falls
into one of four groups:

| Group | Types | Becomes |
|---|---|---|
| Owners of heap memory | `Box`, `Shared`, `Weak`, `Memory`, `SharedMemory`, `WeakMemory`, `UnsafeSlice`, arena blocks, `GeneralAllocator.classes` | `unsafe ref` |
| Static tables | `Allocator`, `Writer`, `Reader` (`functions`) | `unsafe ref` (they point at constants) |
| Borrowing helpers | `KeyValue`, `MutexGuard`, `ReentrantMutexGuard`, `ByteListWriter`, `StringWriter`, `Padded`, `Formatter`'s sink | `scoped structure` (closing `views-plan.md`'s `MutexGuard` item) |
| C data | `CPointer`, `CString`, `STARTUPINFOW`, and the pointer fields `lilac-bindgen` writes (`next: ref SDL_AssertData`, about 80 in `libraries/`) | `unsafe ref`: bindgen emits it for every pointer field, so C structures read as unchecked |

## What the compiler cannot see: several owners

Rules 1-3 reason about one function and the summaries of what it calls.
They cannot tell that two `Shared` handles are one value (example 5).
This is the one place to check at run time, and it is library code:

- **`Shared` counts its accesses.** Its block holds an access state
  (reading N times, or changing once). A reference handed back by
  `value()` starts a changing access and `read()` a reading one, and
  each ends after the last use of what it handed back. A change that
  overlaps another access panics: "this `Shared` value is already being
  changed through another handle". Swift checks class properties the
  same way. The count is atomic, so two threads changing one `Shared`
  value panic instead of racing. `unsafe_value()` skips the check for
  experts.

  The access has to end where the reference dies, which can be in a
  later statement. There are two ways to spell that, and choosing
  between them is open question 2:
  - **Access hooks (recommended).** A type may define `@on_borrow(self,
    changing: Bool)` and `@on_borrow_end(self, changing: Bool)`. When a
    method of that type hands back a reference or scoped value, the
    compiler calls the first right after the call and the second after
    the last use of everything made from it, which rule 3's liveness
    already knows. The calls are placed like drops, with a flag where
    paths differ. The hooks are generic and work for any type, so
    `Standard` stays unblessed, and the code looks exactly as it does
    today: `node.value().children.add(child)`.
  - **Guards.** `node.edit()` hands back a scoped `SharedEdit[T]` whose
    `@on_drop` ends the access. This needs no compiler change, but every
    access is longer to write.
- **`Pool[T]` and `Handle[T]`** (`Standard.Collections`): Vale's
  generational references as a library. A pool is a list of slots, each
  with a generation number. A handle is an index plus a generation, it
  copies freely, and it can be stored anywhere. `pool.get(handle)`
  checks the generation and fails with `else nothing` for a removed
  value. This is the beginner's answer to "my structure needs to point
  at another one" (parents, graphs, game entities), and Waffle will use
  it.
- **Views keep their checks.** With rule 3 a view's container can no
  longer move its memory away while the view is in use, so the per-access check
  rarely fires. It still protects the `unsafe` code under it, and it
  costs a compare.

## Allocators and arenas

> Decided 2026-12-21. It needs none of rules 1-3, so it can land first:
> `docs/roadmap-done.md`'s 9.2.

### Every allocator is safe on any thread

A `List` can be sent to a thread, and the last `Shared` or `Weak` can
be let go on another, so an allocator is called from any thread, for
frees as much as for allocations. `GeneralAllocator` already takes a
`RawMutex`, `PageAllocator` keeps no state and `CAllocator` is C's.
`ArenaAllocator` takes a lock too. An uncontended lock is a
compare-and-swap and a swap, and an arena still bumps where the general
allocator looks up a size class, so it stays the faster of the two.

`AllocatorTable` states the rule for allocators people write: anything
made into an `Allocator` is safe to call from any thread. Speed for
those who know the risk is a separate type, an unlocked arena (say
`LocalArena`) with no `ALLOCATOR_TABLE`: it never becomes an
`Allocator`, so no `List`, `Box` or `Shared` comes from it, and nothing
of it reaches another thread.

A Debug-only owner check was turned down: it leaves Release racing.

### Owners, not addresses

There are two layers, and only one is for everyone:

- **`AllocatorTable` stays raw.** `allocate_raw`, `reallocate_raw` and
  `free_raw` take and give bytes. That is what someone writing an
  allocator implements, and it is the unsafe tier (`unsafe ref`).
- **The typed calls on `Allocator` are renamed to say what they are.**
  `create`, `destroy`, `allocate`, `reallocate` and `deallocate` give or
  take a bare `ref T` or `UnsafeSlice[T]` that someone must free by
  hand, with the right size and alignment. They become `unsafe_create`
  and so on. Today only `Standard` calls them (`Box`, `Shared`,
  `List.sort`'s scratch space, `Process.arguments`).
- **The safe tier is owners.** `Box[T].new_using(value, allocator)`,
  `List[T].new_using`, `Map.new_using` and `String.new_using` already
  exist. A beginner picks a container, never an allocation.

`Memory[T]` becomes an owner too. Today it has no hooks: a copy shares
its block, so two copies free it twice, and it frees only when `List`'s
`@on_drop` calls `free`. It becomes move-only, with an `@on_drop` that
frees the block. It drops no elements, since its elements are room,
not values (`List`'s count says which are set), and `List`'s drop then
only drops those. An owner remembers its size and alignment, so
`free_raw` always gets the ones it allocated with, which
`GeneralAllocator` picks its size class from.

### An arena panics instead of freeing what is still owned

A `List` built in an arena has two owners: the `List` frees its memory
when it drops, and the arena frees all of it at `reset`. A beginner
given a frame arena by an engine uses an ordinary `List`, so this has
to be safe with no arena-specific types:

```lilac
items: List[Int] = List[Int].new_using(frame_arena)
items.add(1)
frame_arena.reset()
// `items` drops here
```

Today `reset` zeroes the used bytes, and with them the header at the
start of `items`' memory, which holds the `Allocator` it came from
(`Memory.new_using`). When `items` drops, it calls through that zeroed
handle, which crashes, or, once a new allocation has reused the bytes,
calls through garbage.

So the arena counts its live allocations:

- **`allocate_raw` adds one**, under the lock it takes anyway, and
  **`free_raw` takes one away**, atomically, since a `List` may drop on
  another thread. `reallocate_raw` moves one allocation, so it counts
  as neither. A zero-size allocation, which takes no memory, counts
  neither way.
- **`reset` panics while the count is not zero**, and so does dropping
  the arena (its `@on_drop`):

  ```text
  panic: this arena still has 2 allocations alive at `reset`
    made at game.lilac:12:9 in spawn_enemies
    made at game.lilac:31:5 in update
  ```

  Debug builds record where each live allocation was made, from the
  stack trace they already keep, so the message names them. Release
  keeps only the count and says how many.
- **It is always on, in Release too.** The increment happens under a
  lock already held, the decrement is one atomic operation (an arena
  free does nothing today), and `reset` compares once. Measure it with
  the lock. A Debug-only count was turned down: the bug is
  deterministic, but the paths no test runs (a level change, an error
  path, a mod) ship, and Release's failure is a call through a zeroed
  or reused header.
- **`unsafe_reset` skips the check**, for code that takes raw
  `UnsafeSlice`s from the arena (the `unsafe_` calls) and frees them
  all at once.

The example above panics, and rightly: `items` would have crashed at
the end of its scope. The shape that works is the frame's work in a
function of its own, so everything it made has dropped before `reset`.
It is a game loop's shape anyway, and the book teaches it where it
introduces arenas:

```lilac
loop {
    run_frame(ref frame_arena)   // its lists drop when it returns
    frame_arena.reset()
}
```

**The arena's state lives on its own pages.** An `Allocator` handle
points at the allocator, so a handle over an `ArenaAllocator` local
dangles once the local moves. Instead the arena's lock, count and
block lists sit on pages it maps, and `ArenaAllocator` is a handle to
them: moving it moves nothing a `List` points at, and dropping it with
allocations alive panics. That settles phase 6's arena case without an
`unsafe_from`.

### Turned down

- **Checking at `get`.** Each `List`, `String` and `Map` would carry
  where the arena's reset counter is and its value when the memory was
  made, outside the arena (which `reset` wipes). That is two words more
  in every owner and a load and a compare on every `get` in every
  program, arena or not, and it still misses a `ref` taken before the
  reset.
- **Arena-specific scoped types** (`ArenaList[T]` borrowing the arena,
  as Rust's `bumpalo` does with lifetimes). Checked at compile time and
  free, but a beginner given a frame arena writes `List`, and the
  second family of containers is one more thing to learn.
- **Keeping a block alive while it has allocations.** Safe, with no
  panic, but a mistake becomes memory growth no one sees: one small
  value kept from each frame pins a 512 KiB block a frame, 30 MB a
  second at 60 frames. An error is better than a leak.
- **Dropping values at their last use** (Mojo). The same-function
  example would just work, but a `MutexGuard` no one names after
  `lock()` would unlock at once.

## Checked builds (later)

Rules 1-3 make the safe tier safe at compile time. What they cannot see
is the unsafe tier: `unsafe ref` inside `Box`, `List` and `Shared`,
memory C hands back, and the allocators themselves. A checked build
(Debug, or a setting) can make a mistake there a panic rather than
corruption while testing.

- **Not fat references.** Vale's generational references put a
  generation beside the address, so a `ref` grows to two words, or
  three to find a block's header from inside it. Layouts would then
  differ from C's, and between Debug and Release.
- **Not tags in a pointer's unused top bits** (HWASan, Arm's MTE).
  x86-64 faults on a pointer whose top bits are not copies of bit 47,
  unless the OS turns on Linear Address Masking; 5-level paging hands
  out addresses that use more of the bits; Android's `malloc` already
  puts a tag in the top byte of heap pointers and checks it on `free`;
  Apple's arm64e signs return addresses and function pointers there.
  Only pointers we made could be tagged, and each would be stripped
  before C or the OS sees it. The low bits that alignment keeps zero
  are safe but too few (a stale pointer would pass 1 time in 8 or 16).
- **Generations held by owners.** `Pool` handles carry one (above), and
  an owner can keep one as an ordinary field where it is worth its
  bytes, as `RawMutex` keeps a Debug-only `owner`.
- **Freed memory tracked by the runtime** (AddressSanitizer's way).
  Allocators hold freed memory back for a while (a quarantine) and mark
  it in a shadow table, the compiler checks each access through an
  `unsafe ref` against the table, and a large freed block is made
  inaccessible so the hardware traps (Windows' PageHeap). Intrinsics
  (say `@mark_freed(address, size)` and `@mark_live`) keep the compiler
  from naming any allocator, and the checks go in LIR, so a second
  backend gets them. `GeneralAllocator`'s Debug live flags and poisoned
  slots are the start. It costs about what AddressSanitizer does
  (around twice the run time), only in checked builds.

## What a beginner sees

- Nothing new to write, and three errors that each catch a real bug:
  a structure holding a `ref` (`E072`, with fixes), a reference handed
  back to a local (`E080`), and a change under a live reference
  (`E099`, with "copy it" as the first help).
- Less to learn. `lent` goes away. `E079` appears only when a reference
  really is used after the move. The book's "A word of warning"
  becomes "References keep their place". Chapter 15's scoped
  structures become the answer to "a structure that refers to
  something".
- An arena given to them by an engine works with the `List`s they
  already know. Keeping one past `reset` is a panic naming where it was
  made, not corruption.
- Programs that fail today with memory corruption fail at compile time
  instead, or, for `Shared`, with a panic that names the conflict.

## What an expert sees

- No lifetime syntax, no annotations, and no `unsafe` blocks. The only
  new word is `unsafe` in a pointer type.
- Many references at once, reads while changing, and two mutable
  references to two elements (`swap`) are all allowed.
- Zero run-time cost for rules 1-3. `Shared` pays an atomic operation
  per access, and `unsafe_value()` and `unsafe ref` remove even that.
- Inferred summaries, visible on hover.

## Costs

- **Nothing stores a reference except a scoped value.** A token that
  points into the source text keeps a `StringIndex` instead. A parser
  over borrowed text is a scoped structure, so it can't go in a `List`.
  This is the price Hylo pays, and handles and indices are the usual
  answer.
- **A method can't hand back a reference into a parameter other than
  `self`.** It becomes a function of the type.
- **Calls are coarse.** References from two calls on one container
  (`ref list.get(0)`, then replacing `list.get(1)` with a `Player` that
  owns a `String`) count as pointing into the same list. The fixes are
  `swap`, indices or a copy. Rust rejects this too.
- **Inference crosses function boundaries.** If a library function's
  body starts replacing its receiver, callers that held references
  across it stop compiling. The error says which call and why, at
  compile time. Hover shows the summary, and an explicit declaration
  can come later if this turns out to hurt.
- **Self-referencing structures** need `unsafe ref` or indices.
- **Compiler work:** sources for every reference, the replace check,
  summaries, the access hooks, and a `Standard` migration. The analysis
  builds on `places.rs` (`Flow::sources`, `store_sources`,
  `check_stale`), `liveness.rs` and `lent.rs`.

## Phases

Each phase can ship on its own, and each removes one of the examples
above. `docs/roadmap-done.md`'s stage 9 orders them with the threads plan's
phases.

0. **Allocators and arenas** (done 2026-12-22, `docs/roadmap-done.md` 9.2;
   "Allocators and arenas"). The
   arena's lock, its state on its own pages and its live count with the
   `reset`/drop panic (Debug allocation sites, `unsafe_reset`), with
   tests in `tests/standard/src/Heap` and a run test for the panic;
   `Memory[T]` move-only, freeing on drop; the `unsafe_` names for
   `Allocator`'s typed calls; the unlocked arena. Before the threads
   work, whose proof program uses an arena per worker.

1. **`unsafe ref`, and no `ref` in ordinary structures** (rule 1; done
   2026-12-22, `docs/roadmap-done.md` 9.3). Add
   the type modifier (parser, `TypeRef`, symbols, editor). Move
   `Standard`'s stored references by the table above, make
   `lilac-bindgen` emit `unsafe ref` for pointer fields (regenerate
   SDL and its add-ons, Slang and the fixture), and move the hand-written
   wrappers and tests the same way. Then make a `ref` field,
   payload, element or global `E072`. Closes example 4.
2. **Every reference is tracked** (rule 2; done 2026-12-22,
   `docs/roadmap-done.md` 9.9, with handles added). Give `ref` and `readonly`
   locals and outs sources, like scoped locals. Apply the receiver
   rule. Retire `lent` and `E084` (keep `lent` as an alias with a fix
   for a while), and end borrows at their last use. Closes example 1.
3. **A reference keeps its place** (rule 3; done 2026-12-22,
   `docs/roadmap-done.md` 9.10). Track live ranges of
   references, add the replace and move checks with `E099`, infer call
   summaries, check the arguments of one call against each other, and
   show summaries on hover. `E079` becomes the move case. Closes
   examples 2 and 3 and the views plan's exclusivity item.
4. **`Shared` checks its accesses, and `Pool`** (done 2026-12-22,
   `docs/roadmap-done.md` 9.11). Add the access hooks
   (or guards), the atomic state in `SharedData`, `Weak` through the
   same path, and `Pool[T]`/`Handle[T]` with tests in
   `tests/standard`. Closes example 5.
5. **Globals** (done 2026-12-22, `docs/roadmap-done.md` 9.12). A reference into a global is tracked like one into a
   local. Summaries also record the globals a function may replace, so
   holding a reference into `G` across a call that may replace `G` is
   `E099`. Locking a `Mutex` global changes no structure, so standard
   output's lock is unaffected.
6. **Handles over local state** (done 2026-12-22, `docs/roadmap-done.md`
   9.13). `Allocator.from`, `Writer.from` and
   `Reader.from` over a local hide an `unsafe ref` behind a safe-looking
   call. Safe constructors take a global, a stateless type or a
   `Shared`. Over a local, the constructor is `unsafe_from`, or the
   handle is a scoped value when nothing needs to store it. Decide per
   type with the uses in `Standard` and Waffle in hand. `ArenaAllocator`
   is settled by phase 0: its handle points at the arena's own pages.
7. **Threads.** A thread's start data can hold no reference (rule 1),
   and `Shared`'s atomic access state stops races on shared values. A
   scoped thread's job may borrow, and while it runs what it borrows is
   its own (`docs/threads-plan.md`, decisions 5 and 6).
   Globals (done 2026-12-22, `docs/roadmap-done.md` 9.15): one that a thread's
   code uses may not change once a thread may run (`E103`), unless its type
   has threads take turns.
8. **Later, if wanted: checked builds** ("Checked builds"): a
   quarantine and a shadow table of freed memory, checked on each
   access through an `unsafe ref`, so the unsafe tier also gets "panic,
   not corruption" while testing.

The documentation follows each phase: `SPEC.md` §1 (ownership) and §5
(references, `readonly`, `lent`), `docs/errors/` (`E072`, `E079`,
`E080`, the new `E099`, `E084` retired), and the book's chapters 4 and
15.

## Decisions

The open questions were settled on 2026-12-22 (`docs/roadmap-done.md`'s 9.1):

1. **A stored pointer is `unsafe ref T`**, a modifier in the `readonly`
   family. Setting one from a tracked reference writes nothing more:
   the type already says `unsafe`, and searching for it finds every
   declaration.
2. **`Shared` checks its accesses with access hooks**
   (`@on_borrow`/`@on_borrow_end`), so code that uses it reads as it
   does today. Guards and one static region per type were turned down.
   Built narrower (2026-12-22, `docs/roadmap-done.md` 9.11): only a reference
   that another handle's change could break is counted, `@on_change` asks
   before such a change, and threads are not covered.
3. **Summaries are inferred from bodies**, exact per instance, and the
   editor shows them on hover. Declaring them in signatures was turned
   down: it refuses holding two references into one list.
4. **Views keep their per-access check.** It costs a compare and covers
   the `unsafe` code under them.
5. **This plan replaces "references are sharp"** (2026-11-02) and the
   moves plan's "`@move` is a promise": once rule 3 lands, `@move` of a
   place with a live reference is `E099`, not a promise.
