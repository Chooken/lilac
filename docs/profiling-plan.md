# Profiling: where the time and the memory go

> **Agreed** (2026-12-29), as stage 33 of the [roadmap](roadmap.md). Steps 1, 2, 3, 5 and 6 are
> [done](roadmap-done.md) (33.1 to 33.3, 33.5, 33.6). Most of the rest exists in Waffle
> (`src/Waffle/Profiling`, 2,600 lines) and works on Windows. It moves here, for every program and every system, and Waffle's
> window becomes one way to look at it.

## How it should feel

Without changing the program:

```
$ lilac profile
    Finished release in 0.9s
     Running search

2.41 s, 2,204 looks at 5 threads, 1.02 s of it waiting

Where the time went                         itself     with calls
  count_words            words.lilac:41      38.2%        61.0%
  String.contains        Standard             17.5%        17.5%
  ...
Memory                                       now     at most
  owned by the process                     41 MB       212 MB
  held by allocators                       18 MB       180 MB
  used by the program                       3 MB       171 MB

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

## Memory

One number for "memory" answers no question. There are four, each a part of the one above it, and what lies between two of them is
what one looks for:

| | What it is | Where it comes from |
|---|---|---|
| **Reserved** | Addresses the process keeps for itself. Costs nothing yet | the system |
| **Owned** | What the system has promised the process: what the task manager blames it for | the system |
| **Held** | What Lilac's allocators took from the system | `Os.map_pages`, by who asked |
| **Used** | What the allocators have given out and not got back | each allocator |

Beside them is what is **in RAM** right now, which the system decides, and the **highest** each has been.

- **Owned but not held** is everything that isn't Lilac's heap, by kind: the program's code and globals, each thread's stack, mapped files,
  and what C libraries and drivers took for themselves. In a game that is often most of it, and today nothing shows it.
- **Held but not used** is what the allocators keep back, and why: slots that are free now, the rest of a slot that was larger than
  asked for, space at a block's end, and headers. `GeneralAllocator` never gives back the memory of small blocks, so after a
  peak this stays high. The profiler shows by size which blocks keep it, and whether giving some back would be worth building.
- **Used but empty**: a `List` with room for 1,000 and 3 in it. The collections know both numbers.

**Every allocator by its name.** `ArenaAllocator.new()` takes a name (`.named("level")`), and each shows what it holds, uses and has used at most, as a tree: an
arena stands under the allocator its blocks came from, so nothing counts twice. An allocator of one's own joins with two functions,
`get_used` and `get_capacity`, which `Standard`'s have already.

**Who has it**, for what is in use now and for what passed through:

- by function and line, with those that called it;
- by type (`Enemy`, `List[Tile]`), which `unsafe_create[T]` and the others know and no profiler for C can;
- by size, and by how long it lived. Much that lives for less than a frame is what an arena is for, and the advice says so;
- by thread, and how much one thread frees of what another took.

**What changed.** A snapshot now and one later: what came and stayed, by function and type. That is how a slow leak is found. At the end of a
program, what is still in use is listed the same way, if one asks.

**All or some.** Counts and sums are exact. The way to each allocation is noted for one in so many bytes (a large one always, small ones by chance in proportion),
which stays honest about bytes where "every 61st" isn't. `--memory=all` notes every one, for finding a leak. The recorder's own
memory is counted apart, and never shown as the program's.

## Time

- **Which function each thread is in**, about a thousand times a second. The thread stands still only while its stack is copied, and
  nothing may allocate or lock then. Waffle sees the main thread only. This sees all, with the names `Threads.set_name` gave them.
- **The whole way there**, not only the function: who called it, as a tree and as a flame graph. The same function is slow from one
  place and quick from another. Waffle keeps one's own functions and what they call.
- **Generics together or apart**: `List[Int].add` and `List[Tile].add` are one function to a reader of code, and two to the processor.
- **Parts with names**, on any thread, one inside the other. When nobody records, one costs a look at one global. For each name: how often, the middle one, the
  slowest of a hundred, and the slowest of all. An average hides what a player notices.
- **Rounds**: `Profiling.begin_frame()` for a game's frames, or a server's requests. The slow ones are kept whole with all their samples, so that the one
  frame in a thousand that took 40 ms can be opened.
- **Before and after**: how long it took until `main`, and until the first round.

## Waiting

A thread that waits costs no processor, so a list of busy functions leaves out half of the slow programs. For each thread, over time:

| It is | Known from |
|---|---|
| working | samples |
| waiting for a lock: which one, who had it, and where that one was | `Sync`, when a lock is taken |
| waiting for a thread, a channel or a `Condvar` | `Threads` and `Sync` |
| reading or writing: which file, how many bytes, how long | `Os` |
| asleep by its own wish | `Os.sleep` |
| ready, and waiting for a core | what is left over: its processor time says so |

From that: the locks by the time lost at them, how many of the threads in a pool really work, and tasks too small to be worth sharing out.

## The computer

- Processor time of the program and of each thread, cores used, page faults (memory touched for the first time, which a frame feels), and
  how often a thread lost its core: *How much each thread worked*, below.
- **Cache misses, wrong guesses at branches and instructions in a cycle**, by function, where the system lets a program ask: some Linux
  systems do, Windows only for an administrator, macOS only the instructions and cycles. Where it can't, it says so and shows no zero. **Not built**, and why: see below.
- **Numbers over time** of one's own: `Profiling.count("enemies", 40)`, drawn above the frames.

## Numbers one can trust

- **How sure it is.** A thousand samples say "38%, give or take 3". Two runs that differ by less than chance aren't called quicker: `--compare` runs both
  several times, in turn.
- **What measuring costs** is measured too, and shown.
- **What it doesn't know, it says**: a function in a C library without names is "in d3d12.dll", not "?", and time nobody saw is listed as that.
- Which build, processor and system it was, in every profile.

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

**Counting memory from the first allocation.** `count_memory()` had to come first in `main`, since it puts a counter in front of the allocator. That goes. The runtime sets it
up, or `GeneralAllocator` asks one global on each call: whichever measures as free. The numbers of step 2 need neither, since the allocators keep them already.

**How `lilac profile` turns it on.** As `lilac test` picks its test: an environment variable that `Standard.Runtime`'s entry reads, in a build made
for it only (a constant in `@builtin.Build`). An ordinary program has none of it. The compiler learns no name in `Standard`, and
another runtime can do the same.

**Release, with names.** `lilac profile` builds in Release with debug information, since a Debug build is slow in other places.

## Steps

1. **Parts, rounds and numbers** (M): `Standard.Profiling`, the profile's format and Chrome's. From Waffle's `timeline` and `profiler`.
   *Done when* a part costs under 2 ns while nobody records and under 50 ns while somebody does, eight threads record at once,
   and a program that uses none of it is no byte larger.
2. **How much memory, and whose** (M): the four numbers and what lies between them, the kinds of memory that aren't Lilac's, allocators by name, and
   types and sizes. It needs no stacks, so it comes early. *Done when* the numbers agree with the system's own tools within 1% on each system, each byte held is
   either used or has a reason, and `bench/arena` and `bench/threads` are no slower while nobody records.
3. **Which function** (L): the sampler for all threads on the three systems, frame pointers, unloaded libraries. *Done when* a program whose shares are
   known by design is measured within 2% of them on each system in CI, and a program that allocates and locks on eight threads
   while it is sampled for ten minutes never hangs.
4. **Who allocates, and who waits** (M): the way to each allocation, lifetimes, snapshots and what changed; locks, threads, channels and files. *Done when* a planted leak of 16
   bytes in a million allocations is named by function and type, and a planted lock that everybody waits for by its holder.
5. **The reader** (L): the library `Profile`: names and lines from `.pdb` and DWARF, inlined functions too, trees, sums, how sure they are, and the
   advice. *Done when* it agrees with `llvm-symbolizer` on every function of `tests/standard`, on each system.
6. **`lilac profile`** (M, and `scripts/package.sh` then copies the library `Profile`, which `lilac init` writes as a commented line: agreed on 2026-12-30): build, run, say it in words, keep it, compare two. It is written in Lilac: the first tool here that
   is, built by `scripts/package.sh`, and `lilac profile` starts it. In Rust the reader would have to be written twice. *Done when* the book's chapter that makes a program
   faster uses it.
7. **Live** (M; [done](roadmap-done.md), 33.7): the same profile over a pipe while the program runs. *Done when* a second program shows the first one's functions half a
   second later.
8. **Waffle** (M, in its own repository; what it needs of the library is [done](roadmap-done.md), 33.8): `Waffle.Profiling` keeps the card, its kinds and its advice. The window becomes a program
   of its own too, with pages for memory, waiting and the tree. *Done when* it shows a Lilac program that has nothing of Waffle, and the editor's profiler can do all it does today.
9. **How much each thread worked** (M): processor time, page faults, lost cores. The processor's own counters were to come here, and are left out.

1 and 2 need 30.3 (bytes), and 6 and 7 need 30.2 (starting a program). None waits for the others in stages 31 and 32. The names of `Profiling`'s functions are
settled in step 1: `start`, `measure`, `measure_as`, `begin_frame`, `count`, `count_float`, `add_part` and `now`, and a `Recording` with `report`, `timeline`, `save` and
`save_trace`.

**Not here:** measuring how long one small function takes, over and over, as `bench/` does by hand. It is another tool (a `bench` beside `test`), and can use
the same recorder later. iOS and Android come with their stages.

## What others do (looked up on 2026-12-29, for step 1)

| | How | What we take |
|---|---|---|
| [Tracy](https://github.com/wolfpld/tracy/blob/master/manual/tracy.tex) (parts of the manual read) | The processor's counter (`rdtsc`), a fixed address for each place, 2.25 ns a zone in its own test. A zone ends on its thread, inside the one around it. Without a viewer it can fill gigabytes | The counter. A literal's address finds its name at once. Not the gigabytes: a limit |
| [Perfetto](https://perfetto.dev/docs/concepts/buffers) (read) | Each thread writes into a block of its own, and gives it away when it is full. Names are written once and then numbered. What is lost is counted and shown | All three |
| [Go's tracer](https://go.googlesource.com/proposal/+/refs/heads/master/design/60773-execution-tracer-overhaul.md) and its [flight recorder](https://go.dev/blog/flight-recorder) (read) | Blocks of a thread, sections that can be read alone, and the last seconds kept instead of everything. It left the processor's counter, which wasn't in order between cores, except on Windows, whose clock was too slow | The newest is kept, the oldest goes. Records with a length in front, so a reader can pass over what it doesn't know |
| [BTrace, ASPLOS 2025](https://mingmfu.github.io/papers/btrace.pdf) (its first pages read) | A ring for each core or thread loses the newest of a busy one while a quiet one keeps old things. One store of blocks, given to who needs them, kept twice as long a stretch without a gap | One store of blocks for all threads |
| [Windows' clock](https://learn.microsoft.com/en-us/windows/win32/sysinfo/acquiring-high-resolution-time-stamps) (read) | It ticks every 100 ns now, and Microsoft advises against the processor's own counter, which isn't steady everywhere: old processors, virtual machines that move | The counter only where the processor says that it is steady, tied to the system's clock at the beginning and the end. Else the system's clock |
| [Chrome's trace format](https://perfetto.dev/docs/getting-started/other-formats) in Perfetto (read) | Called [a legacy format](https://github.com/google/perfetto/blob/main/docs/faq.md), and kept. Parts have to lie inside each other | It stays our second format. Perfetto's own can be written from the same data if Chrome's ever goes |

ETW ([read](https://learn.microsoft.com/en-us/windows/win32/etw/about-event-tracing)) needs a session that somebody controls, and exists on Windows only. Superluminal marks parts through its own library on
Windows. No comparison of today's tracers by nanoseconds was found.

Measured here: Windows' clock takes 20 ns and the processor's counter 9. A native Linux program asks its clock with a system call. So the counter
isn't only finer: without it a part couldn't cost under 50 ns.

**How step 1 works.** Each record has 16 bytes: when, what and which name. A thread claims a log with its outermost part and lets it go with that, so a
thread that ends leaves nothing behind, and thousands of short ones share a few logs. A log fills blocks of 64 KiB, from pages and not from an allocator, since a
contained thread's allocator may go away. How far a block is written is published with each record, so that a report can be made while
the others go on, with no lock for them. When the memory allowed is full, the oldest block is used again, but not those of the slowest frames.

## Memory: what others do (looked up on 2026-12-30, for step 2)

Needed: off, an allocation costs nothing one can measure and no program is a byte larger. On, few enough nanoseconds to leave it on. Each byte in
use has a type or "no type said", and each byte held is used or has a reason. `Standard` stays replaceable.

| | How | What we take |
|---|---|---|
| [TCMalloc's statistics](https://google.github.io/tcmalloc/stats.html) (read) | In use, then each cache that holds free memory, then its own tables: they add up to what it took from the system. The peak is a snapshot from when it held the most | All adds up, or the report is wrong. What was used at most is looked at whenever more is taken from the system |
| [jemalloc](https://jemalloc.net/jemalloc.3.html) (read) | Counts for each size class, kept where the class is, behind its lock. `stats.*` are only as new as the last `epoch` | Counting behind the lock that is held anyway. All locks held at once for a look, so the numbers belong together |
| [Go](https://pkg.go.dev/runtime/metrics) (read) | `/memory/classes/*` add up to a total by definition. The profiler's own memory is a class of its own. Sizes: taken and freed for each class | The profiler's memory apart; taken and given back for each size |
| [Linux's own allocator profiling](https://docs.kernel.org/mm/allocation-profiling.html), new in 6.10 (read, with [its costs](https://lwn.net/Articles/974380/)) | The place of the call is put in the task before the allocator is called, and the allocator counts for it: 7% on small ones. Off for good when it isn't chosen at boot. Memory from before it was on brings warnings when it is freed | Exactly this way for the type: put where the thread keeps it, and counted by who gives the memory. So types and bytes can't disagree |
| [.NET](https://learn.microsoft.com/en-us/dotnet/fundamentals/diagnostics/runtime-garbage-collection-events) (read) | The type of the allocation that crosses each 100 KB | No: exact counts cost us little, since the lock is held |
| [C++26's typed allocation](https://www.open-std.org/jtc1/sc22/wg21/docs/papers/2025/p2719r5.html) (read) | The type is a parameter of `operator new`. Its reason is safety, not measuring | Nothing: a parameter in `AllocatorTable` would break everyone's allocators |
| [dhat for Rust](https://docs.rs/dhat/latest/dhat/) (read) | A counting allocator around the real one. Memory from before is left out, but counts when it is resized. Slow, for the ways to each place | Around the real one is how Waffle does it now, and it has to be first in `main`. We say what was taken before instead |
| [Tracy](https://github.com/wolfpld/tracy/blob/master/public/client/TracyProfiler.hpp) (that file read) | Each allocation is an event behind one lock, with named pools, and a pool can be thrown away whole. Nothing is noted while no viewer is there | An allocator's name, and that all of one can go at once. Not an event each |
| [heaptrack](https://github.com/KDE/heaptrack) (read) | Every `malloc` with its way there. A pool of one's own shows only when its code says so | That is step 4. An allocator of one's own says so here too |
| [`perf`](https://www.brendangregg.com/FlameGraphs/memoryflamegraphs.html) (read) | It has no allocations. Page faults, `brk` and `mmap` are cheap and show who grows; probes on `malloc` made a program 4 times slower | Nothing for this step. Page faults are for step 9 |
| [Characterizing a Memory Allocator at Warehouse Scale](https://people.csail.mit.edu/delimitrou/papers/2024.asplos.memory.pdf), ASPLOS 2024 (its parts on waste read) | In Google's programs 22% on top of what is in use is waste: most of it free memory that is kept, 15% of it rounding | Both are shown apart, by size, since the cure isn't the same |

From the system: [Windows](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex) calls what is owned the *commit charge*, and `VirtualQuery` says what each region is. Linux
says it in [`/proc/self/status`](https://man7.org/linux/man-pages/man5/proc_pid_status.5.html), whose numbers for memory in RAM are [slightly off](https://www.man7.org/linux/man-pages/man5/proc_pid_statm.5.html), and
`/proc/self/maps`. macOS has `phys_footprint`, which [Chromium](https://chromium.googlesource.com/chromium/src/+/d68025ec/base/process/process_metrics_mac.cc) and others take too, and a tag for each region.
Unreal's page on its memory tracker can't be read without a browser: only a search's summary says that it keeps two sets of counts, the engine's and the system's, and shows
the difference as untracked. Bytehound's documentation was opened, but not the part on memory. From memory alone: Instruments' Allocations lists what is alive by size and type, and Superluminal looks at time, not memory.

**What goes wrong,** and so has a test: memory taken before somebody looked and freed later (a count below zero), freed on another thread, resized in place or moved, and given back
whole. Also numbers that don't belong together since the threads went on between them, and a profiler that counts itself.

**How step 2 works.** An allocator keeps no more than before until somebody looks. Then it gets a *ledger*, pages beside it: a count for each size, and for each type that a call named. Both are
changed behind the lock that the allocator holds anyway. How much was in use when the ledger began is noted at the same moment, so for each lock *before + taken - given back = in use*, always.
The type's name is left in a `thread_local` by `unsafe_create[T]` and the others, and by `Memory[T]`, for the call that follows.

No program is larger for it because of a rule in the compiler that knows nothing of memory: **a global that nothing alive ever writes is its first value**. So `if
watching != 0` is no test and no code in a program that never starts to watch, in Debug too.

## Which function: what others do (looked up on 2026-12-30, for step 3)

Needed: about a thousand looks a second at every thread of the program, from inside it, on three systems. It may never hang or crash the program, needs no rights that
an ordinary user lacks, and costs nothing in a program that nobody samples.

| | How | What we take |
|---|---|---|
| [`SuspendThread`](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-suspendthread) (read), and [Microsoft's own warning](https://devblogs.microsoft.com/oldnewthing/20250411-00/?p=111066) (read) | A stopped thread keeps its locks. Who stops it and then wants one of them waits forever, and walking a stack takes one | Between stopping and letting go there are only calls into the kernel and copying |
| [Firefox](https://bugzilla.mozilla.org/show_bug.cgi?id=1839299) (read) | It hung for years in `RtlLookupFunctionEntry`, which takes two locks of `ntdll`. It now finds these locks by single steps, and tries them first | Not that. The stack is copied, the thread goes on, and only then does anybody look for callers |
| Chromium's sampler, on [Windows and macOS](https://chromium.googlesource.com/chromium/src/+/refs/heads/main/base/profiler/stack_copier_suspend.cc) and on [Linux](https://chromium.googlesource.com/chromium/src/+/refs/heads/main/base/profiler/stack_copier_signal.cc) (read) | Copies registers and stack, resumes, and turns what points into the stack to the copy. "No heap allocations" in between. On Linux by `SIGURG`, whose handler copies; it waits for that without a limit | The same on Windows. `SIGURG` too: it does nothing when it comes too late. But a limit to the waiting |
| [async-profiler](https://github.com/async-profiler/async-profiler/blob/master/docs/CpuSamplingEngines.md) (read) | Three ways on Linux. `perf_events` is best, and often forbidden in containers. `setitimer` favors some threads. A timer for each thread is as coarse as the kernel's own tick, 4 to 10 ms | A signal to one thread at a time, so no thread is favored, and as fine as we like |
| [Go](https://felixge.de/2022/02/11/profiling-improvements-in-go-1.18/) (read) | With `setitimer` it said 2.4 busy cores where there were 20, since signals don't queue. A timer for each thread cured it | Each look is waited for before the next |
| [`perf_event_open`](https://docs.kernel.org/admin-guide/perf-security.html) (read) | The kernel samples, so nothing is stopped and no call is cut short. At level 2 a program may look at its own threads. Some distributions go higher and allow nothing (from memory) | Not needed. It stays the way out if signals make trouble |
| [samply](https://docs.rs/crate/samply/0.13.1/source/src/mac/thread_profiler.rs) (read) | On macOS it asks first how long the thread has worked. When that didn't change, the thread is where it was, and isn't stopped | Taken for all systems. It also means that a signal seldom cuts a waiting call short |
| [framehop](https://docs.rs/framehop/latest/framehop/) (read) | Follows frame pointers, but looks at the instructions when a function has just begun or is about to end | Taken for Linux and macOS |
| [What frame pointers miss](https://developers.redhat.com/articles/2024/10/30/limitations-frame-pointer-unwinding) (read) | 5 to 6% of the samples are at a function's beginning, where the caller is skipped. So it is in assembly functions | Both cases are known here, and cured |
| [What frame pointers cost](https://www.brendangregg.com/blog/2024-03-17/the-return-of-the-frame-pointers.html) (read) | Mostly under 1%, now and then 2%, 10% at worst | Measured on `bench/` before anybody gets them |
| [Superluminal](https://www.superluminal.eu/docs/documentation.html) (most of it read) | 8,000 looks a second through Windows' own tracing, which needs an administrator (that part from memory). A stack that can't be followed to its end is shown as such | A sample says when it isn't whole |
| Java's newest, [JEP 509](https://openjdk.org/jeps/509) and [518](https://openjdk.org/jeps/518) (only summaries; the pages refused) | 509 samples by processor time on Linux, since the older sampler was only roughly right | How long the thread worked is in each sample |

**How right are profilers?** Four for Java [didn't agree](https://stefan-marr.de/downloads/mplr23-burchell-et-al-dont-trust-your-profiler.pdf) which method was the hottest (a summary). [The cure of 2025](https://stefan-marr.de/2025/10/can-we-know-whether-a-profiler-is-accurate/) (read) is a
program whose answer one knows, by making one part slower by a known amount. So the test here has parts whose shares are known. Looking at even times can fall into step with a program that works in even
rounds, so the times between two looks vary by chance. Linux may get another way without frame pointers, [SFrame](https://lwn.net/Articles/1029189/) (a summary), which wasn't part of the kernel by the newest message found.

**What it can't avoid.** A look takes the function that was at work, after the compiler put functions into each other: which one was inlined is for the reader (step 5). And who is looked at is stopped, so it runs a
little slower than without.

**How step 3 works.** One thread looks. It asks the system which threads there are, so those of C libraries are in it too, and no thread has to say that it began. Of each it asks whether it runs. One that runs is
stopped and copied, and goes on. Then the callers are found, and where the thread was becomes one number: all ways that a thread can be reached at are kept as a tree, so each call is kept once, with the file its code is in.
A library that is unloaded waits until the look is over, and so does a program that ends.

| System | Stopping | Who called |
|---|---|---|
| Windows | `SuspendThread`, copy registers and stack, `ResumeThread` | Every function says there how to find its caller, so **Windows needs no frame pointers**. These tables are read by our own code: it takes no lock, and nothing it finds on a broken stack can crash it |
| macOS | `thread_suspend`, `thread_get_state`, copy, `thread_resume` | Frame pointers, on the copy. Apple's libraries all have them |
| Linux | `SIGURG` to that thread. Its handler is an `assembly function` that copies, and takes no lock and no memory. After a tenth of a second nobody waits for it any more | Frame pointers, on the copy. Without them a sample has the function alone |

**What came out otherwise than thought.**

- *Time by processor time is wrong for a thread that waits a lot.* One that works for 50 µs in each millisecond is nearly always found waiting, and all of its work would go to where it waits. So
  a sample stands for the time since the last look when the thread runs right then, and for none when it waits.
- *Windows' cycle counter needn't be asked.* The system says whether one thread runs, and how often it was switched. A stop adds exactly two, so a waiting thread is looked at once.
- *Frame pointers alone aren't enough.* LLVM leaves them out on the usual way through a function whose rare ways need one, small loops too: 473 of 59,003 instructions had none. They are told to set them first. All of it costs about 2% (1.6% by the best runs of `bench/`, 2.2% by the middle ones), so it stays off unless asked for.
- *The backend's own `memset` had no table on Windows*, so the callers ended there. It has one now, which debuggers need too.
- *A sample's time is taken while the thread stands still*, not when somebody asks it to stop: it still works for a while after that. With the time from before, 16 of 100 samples were in the wrong part of 15 µs, and now it is 2.
  Not after it went on either: on a busy Linux whoever asked got its processor so late that 20 of 100 were wrong. So the signal's handler reads the processor's counter itself, as [async-profiler](https://github.com/async-profiler/async-profiler/blob/master/src/perfEvents_linux.cpp)
  and [Go](https://github.com/golang/go/blob/master/src/runtime/tracecpu.go) do (both read).
- *Two libraries can begin with the same 512 bytes.* On Linux and macOS nothing in them says which build it is when their sources differ in one text. After one was unloaded, another at its place was taken for it. Now the system is asked
  for the file again when a library went.
- *A coarse clock* (a Mac's ticks every 42 ns) does samples no harm: all are in one log, so those with the same time keep their order. One right at a part's edge may be from either side.
- *A key press on Linux:* waiting for one with a time limit became waiting without one when a signal came. It goes on waiting now.

## On a computer with more to do than cores (2026-12-30, after step 3)

**What was wrong.** On 16 cores with 16 other busy threads a sampled program took 18 times as long, and there were 3 looks a second in place of 1,000. Copying took 3 to 4 µs at any load, but `GetThreadContext` took 13 ms in the middle and 85 at worst. It waits
until the thread itself has answered, and a thread that is stopped has lost its processor. So it queued up for one to answer, and again to go on. The sampling thread's own priority doesn't matter for that.

| Who | What they do about it |
|---|---|
| [Go](https://github.com/golang/go/blob/master/src/runtime/os_windows.go) (read) | Its sampling thread goes first. It says that `GetThreadContext` waits, and nothing about for how long |
| [Chromium](https://chromium.googlesource.com/chromium/src/+/refs/heads/main/base/profiler/suspendable_thread_delegate_win.cc) (read) | Keeps the system from favoring the thread when it goes on |
| Firefox, [here](https://bugzilla.mozilla.org/show_bug.cgi?id=1688135) and [here](https://bugzilla.mozilla.org/show_bug.cgi?id=1736513) (summaries) | Has reports of a sampler that gets few turns and slows the thread down, and no cause for the first |

**What it does now.**

- *A thread goes first while it is held,* and gets its own priority back right after. A stop then takes 18 µs in the middle at any load, and 0.19 ms was the longest.
- *It takes no turn from others.* Going first renews a thread's turn, so with samples it got 3.3 times as much done as the same program beside it. One that has run for 12 ms gets its priority back before it goes on, and stands at the end of the queue
  if there is one. One that waits for a processor isn't looked at. With both, a sampled program of 24 threads had as much done as without samples.
- *At most 2 of 100 of a thread's time go to stops.* After each stop a thread is left alone for fifty times what its stops cost on average. `SamplerUse.left_out` says how often.
- *The shares stay right.* A sample stands for the time since the last look, so fewer looks don't matter, as long as the pause doesn't depend on where the last sample was. The first try did that: a pause for fifty times the last stop. With a stop ten times as dear in one function,
  that one had 23 of 100 where 34 were right, since the long pause often ended in the other. With the average over some 64 stops it was 33.0 to 33.4 for 33.3 to 33.9, with three of four looks left out.

**On Linux** nobody is stopped. A thread answers once it has a processor anyway, so only its handler counts, by the processor's counter. **On macOS** `thread_get_state` needs nothing of the stopped thread as far as we know (from memory), so a stop is short. But a thread may lose its
turn when it goes on, as on Windows, and there is no priority to lend it that lasts.

**Names of macOS' own libraries** (2026-12-31). Some are files, for several processors in one (`libsystem_kernel`, `libsystem_platform`): of those the program with the profile's identity is read. Most are only in the
system's cache (`libsystem_c`), and their functions have no names. *Not built:* the program could ask `dladdr` for each call into such a library when it saves, and write the names in a section of their own. It knows exported names, and calls
others `<redacted>` (from memory, not looked up). That is about 150 lines by estimate: the section, its reader, `FunctionNames` and the live view, and it can only be tried on a Mac. First see how much is still missing with the files.

**What a Mac showed** (2026-12-30, Apple M1 with 8 cores, macOS 15.7.3):

- *The shares went wrong beside other tests*, up to 15.6 where 10 is right, in 5 of 20 runs. macOS says that a thread runs while it waits for a processor, so its samples stood for that time too, all at one place. On Windows, with
  a queued thread treated the same way, 12 of 12 runs were wrong beside 40 busy threads, by up to 11, and 12 of 12 were right without that. Now a sample there stands for what the thread worked, by the kernel's account, which is read while the thread stands still. One that did nothing since the last
  sample has none.
- *A sample's length and its time were of two moments*, so the samples of the last 10 ms added up to 10.39. Both are now of the moment when the thread stood still, on every system.
- *Sampling cost 5.0 of 100* (3.9 to 6.0) with 16 busy threads beside it, and 1.3 without: some 94 µs for each stop, of which the thread stood still for less than 30. The rest is most likely the turn that it loses. Nobody says how long that takes, so where less than a tenth
  of all processors' time is left over, a stop is taken to cost four times as long as the thread stood still. That was to make 2 of 100, and doesn't.
  Measured on an M1 on 2026-12-31: 1.2% slower with nothing beside it, and 4 to 6% beside 16 busy threads, with 1, 4, 16, 64 or 256 in place of four. Only looking costs nothing that shows.
  macOS moves a thread that was stopped to the slow cores (95% of its work there, 42% without a recording). That alone doesn't explain it: a C program that stops a thread as often has the same move and is 0.4% slower. What the rest is isn't known.
  A signal in place of the stop, as on Linux, keeps the thread on its cores, but was no quicker (1.3%), and its answer takes 3.8 ms on average.

**Threads that work for a moment and sleep again** (2026-12-31, `tests/sampling/bursts.lilac`: a millisecond of work in two equal halves, then a sleep). The second half should have 50 of 100:

- *What the thread worked is no length for a sample* while there are free processors. Each stop would count what was worked since the last one, so what comes after it is lost and the end of a burst has too much: 63 to 66 of 100, and
  all samples together said 36 to 39 of 100 of the work. By the clock the shares are right: 50.5 to 51.2 on Linux. Only macOS needs the other way, while all processors are busy, since there one that queues looks like one that runs.
- *On a full computer the clock says too much.* Whoever looks is late himself, and then finds a thread at work more often than it is: two to three times what it worked. Never letting a thread's samples say more than it had worked brought the first mistake back (57 and 60 of 100).
  Now all of a thread's samples are made shorter by the same part, by what it worked lately, so no place in a burst is favoured. On Linux they say 99.6 to 100 of 100 of the work then. Windows doesn't say what a thread worked in nanoseconds, so there it isn't done.
- *On a Mac* (2026-12-31, M1 with 8 cores) it is right while there are free processors, and was wrong in 6 of 6 runs on a full one:

  | | Second half, of 100 | Samples, of 100 of the work |
  |---|---|---|
  | Debug, free Mac | 49.8 to 50.3 (before: 53.4 to 53.9) | 99.9 to 100.0 (92.6 to 93.4) |
  | Release, free Mac | 51.6 to 53.4 (65.7 to 67.6) | 99.4 to 100.1 (76.8 to 78.3) |
  | Debug, beside 40 busy threads | 69.8 to 76.9 | 95.7 to 97.3 |
  | Release, beside 40 busy threads | 57.4 to 62.7 | 74.4 to 79.6 |

  "Before" is `4ec1ff5d`, which wasn't measured on a full Mac. There what the thread worked is a sample's length, so the ends of short bursts have too much, as the first point says. Threads that work for longer are right on a full Mac too: `known_shares` in 24 of 24 runs and `full_computer` in 6 of 6,
  with 107 to 116 µs for a stop in Release and 129 to 142 in Debug, and 0.5 of 100 of the time stopped. So `sampling_alone.rs` runs the bursts with no other test beside them, and
  `bursts.lilac` asks how busy the processors were: on a Mac that something else fills, a wrong share isn't counted as a mistake.
  *Not tried:* while a thread runs, the kernel says what it had worked when it entered it last, and once it is stopped, all of it. So where the count of the look and that of the stop are the same, or nearly, the thread was waiting for a processor, and needs no sample.
  All others could have their length by the clock and be made shorter by one part, as on Linux. A Mac would have to show first how far the two counts are apart for one that waits.
- *In a virtual Mac* (CI's `macos-15`, 3 cores, 2027-01-01) a Release build had 31.6 and 32.5 of 100, though nothing ran beside it and the samples said 99 of 100 of the work. A Debug one was right. Most likely waits end there on a coarse beat, for whoever looks and for the
  thread that sleeps: with looks 0, 1 and 2 ms after a burst of a bit over 2 ms began, two of three are in its first half. That is a guess, since nobody has measured that computer's waits: `bursts.lilac` does now, whenever it is wrong. The same fault was made on Linux, with every wait made to end on a beat:

  | Beat | Second half, of 100 |
  |---|---|
  | none | 49.7 to 50.5 |
  | 0.1 to 0.4 ms | 46.6 to 53.6 |
  | 0.5 ms | 36.9 to 37.7 |
  | 1 ms | 39.5 to 62.0, by how long a burst is |

  The samples lay at two to four places of a burst, and their sum was right. *Tried, and left out:* looks spread over the beat, by a busy wait of a random length after each. That gave 51.5 to 54.5 with a beat of 1 ms, for more than half of a core. Only 125 looks a second, all spread, gave 50.3 to 53.8 for a twentieth
  of a core, but then a thread has an eighth of its samples. With one core neither helped (77 to 99), and on Windows it made things worse (59 to 68, where the beginnings of bursts have too little for another reason that isn't known). So `sampling_alone.rs` doesn't count a wrong share where half of all waits end more than 0.2 ms late.
- *A thread is left alone after every look*, not only after a stop. Before, one that slept was looked at more often than one that worked, so each burst was caught at its beginning. On Windows the samples then said 61 to 69 of 100 of the work, and 80 to 94 after.
- *On one processor* whoever looks has to get it first. On Linux 6.12 and later it asks for short turns (`sched_setattr`), and an older system takes no notice. Bursts of a millisecond had 53.6 to 56.4 there
  with that, and those of a quarter of one 72 to 74, so one core isn't in the test.
- *On Windows with every processor busy* (2026-12-31) three things kept samples away, and on one processor a program had none at all. A new thread queues up for its first turn, so whoever begins a recording waits until somebody looks.
  Whoever looks takes the processor of a thread that worked until then, and found it queued: now its cycles say that it worked. And a stopped thread had a higher priority than whoever looks, so one that was let go could keep the processor
  from it for 85 to 350 ms, and from every other program. A thread that was pushed off is counted when it worked for at least half of the time since the last look, so on one processor the beginnings of short bursts are left out. On one processor the known shares are right now, and a test with six recordings on two processors failed in 12 of 36 runs before and in 0 of 36 after.
- *On Windows* every wait ends on one beat of half a millisecond. A burst that begins with the end of a wait is looked at in the same two or three places each time: 0, 0.5 and 1.0 ms after its beginning. In the test that made 31 to 42 of 100,
  so there a part of less than a millisecond right after a wait can be off by a third. `Profiling.measure` is exact there, so such a part is better measured than sampled. Two halves of 3 ms had 52. Now a Debug build of the test is right (50.0 to 50.7 in 12 runs, and 51 to 54 on two processors), and a Release one has 54 to 65 in 12 (56 to 77 on two processors), so the test is still left out there. Tried, and left out: a look that waits for a part of the half millisecond by chance, in a busy loop. The samples were spread out then, but the second half still had only
  41 to 42, and it would take about a quarter of a core. [py-spy](https://docs.rs/py-spy/0.4.2/src/py_spy/timer.rs.html) varies its pauses by chance, as is done here, which can't reach below the beat, and Firefox says of its
  [busy loop](https://bugzilla.mozilla.org/show_bug.cgi?id=1574815) what it costs (both read only in a search's summary).
- *Threads that sleep* are asked about in each look. Fixed work of half a second took 1.2 to 3.1 of 100 longer with 1,000 looks a second, and 2.7 to 3.7 beside 50 sleeping threads (Windows, 16 cores). On one core 50 made it 5.5 to 7.8 of 100, and 300 made it 19 to 23. In Linux 300 cost
  half of a core or more, and the runs with 50 scattered too much to tell them from those with none. A game has 20 to 60 threads, so nothing is done about it. For a program with hundreds, one that did nothing for many looks could be asked in every eighth look only:
  the beginning of its next work would be missed for up to 8 ms, which its samples would then have to make up for.
- *In a virtual machine* (WSL 2) the processor's counter and the system's clock went apart in 4 of 10 runs, by up to 25 ms in 4 s, with no profiler at all. Times of parts go by the first and lengths of samples by the second, so there they may differ by that.

## Who allocates and who waits: what others do (looked up on 2026-12-30, for step 4)

**Needed:** for each allocation by whom and of what, how long it lived, and what stayed between two moments; for each wait where, for what, and who was to blame.
A recording that doesn't ask for it pays one load more for an allocation or a lock, and a program that never records pays nothing.

| | How | Cost | What it gets wrong |
|---|---|---|---|
| [TCMalloc](https://github.com/google/tcmalloc/blob/master/docs/sampling.md) (read) | one in 2 MiB by chance: a number drawn anew each time counts down by each size. Sampled ones lie on pages of their own, so that `free` knows them. Lifetimes too | a subtraction | a leak of few bytes is seen late |
| [jemalloc](https://github.com/jemalloc/jemalloc/blob/dev/doc_internal/PROFILING_INTERNALS.md) (read) | the same, 512 KiB. The chance to be taken is 1 - e^(-size/rate), so each counts for one divided by that | the same | its own tool once added up first and corrected then: 64 MB where there were 8 TB |
| [heapprofd](https://github.com/google/perfetto/blob/main/docs/design-docs/heapprofd-sampling.md) (read) | the same | the same | first took all above the rate as exact, so sizes near it were wrong |
| [DHAT](https://valgrind.org/docs/manual/dh-manual.html) (a summary) | every allocation and every access, in a machine that is made up | some 50 times slower | nothing, but nobody runs a game in it |
| [Go](https://github.com/golang/go/blob/master/src/runtime/mprof.go) (read) | waits: those longer than a rate all, shorter ones by chance. Locks: noted by the one that *unlocks*, so what the others lost is at the holder's place | nothing on the quick way | not which waiter lost it |
| [Tracy](https://github.com/wolfpld/tracy/blob/master/public/client/TracyLock.hpp) (read) | a lock type of its own: wait, have and release are events | three clock reads, also when nobody waits | only locks that were changed for it |
| [Superluminal](https://www.superluminal.eu/docs/documentation.html) (read) | the system's events of who stops and who wakes whom, with both stacks | the system's own trace, and rights for it | nothing of what a lock is called, and no allocations |
| [wPerf](https://www.usenix.org/system/files/osdi18-zhou.pdf) (OSDI 2018, parts read) | a graph of who waits for whom: only a circle that nobody leaves is worth mending | 5% | needs the kernel. A wake that didn't help has to be known |
| [Blocked samples](https://www.usenix.org/conference/osdi24/presentation/ahn) (OSDI 2024, parts read) | a sampler that also takes those who don't run: one record for a wait, however many looks it lasted | 1.6% | needs a change of the kernel |

Nothing newer was found on either (searched for 2024 to 2026 in several words). Nobody was found who shows the room in a collection that is never used, but
for WebKit, which wrote it into its own `Vector` ([a bug report](https://bugs.webkit.org/show_bug.cgi?id=186698), a summary), and GCC's libstdc++, which once had such a mode.

**Chosen for memory: TCMalloc's way, with jemalloc's sum,** each one corrected by itself. Go's and TCMalloc's trick to know a noted allocation when it is freed
needs pages of its own. Every allocator of Lilac may be noted here, so there is a table by address and a filter before it: one more load for what isn't in it. With a distance of 1 every
allocation is noted, which is what finds one of 16 bytes among a million.

**Chosen for waits: Go's, on both sides.** A waiter notes how long and where. One who unlocks while others wait notes where it was: that is the holder. A reader puts the two together by the lock and the time, so it also
knows which waiter lost what to whom. Not each one is noted, but what goes on at the end of each stretch of about a millisecond: the waits that lie across it, and the first unlock after it. So a long wait is always noted, a
short one by chance, in proportion to its length, and a lock that is waited for a million times a second costs as much as one with a thousand.

**What goes wrong,** and so has a test: a block that is freed on another thread, that moves, or whose arena goes as a whole; sizes near the distance and far above it; the sum in place of each; a recording
that ends or begins while a thread waits; a lock that several had while one waited; a wait inside another one (a channel is a lock and a signal); the recorder's own locks, which would note themselves without end;
a thread that ends while it notes something.

**Used but empty.** Every allocator gives zeroed memory, so what is still zero at the end of a block was never written, or zeros were. That is a guess that costs nothing until somebody looks, and it
needs no word from the collection. What it doesn't find: a list that was full once. The report says "never written" and not "unused".

### What to say of it in words (added to step 6 on 2026-12-31)

- **A leak** can be told by growth or by age. LeakBot and Cork go by types that grow, which is wrong for a type that only grows for a while; SWAT and Hound by memory that nobody touched for long, which needs a look at each access (summaries
  of the papers, not read). JFR keeps when each sampled object was taken. Here it is growth over the whole time, by function: some of what is there is from each quarter of it. A
  sixteenth is enough for one, since a full computer gave a program that did the same all the time between 11 and 40 of 100 for a quarter. The sentence says what was seen and that it may be right so.
  A program can begin slowly, so the first quarter doesn't count when the place allocated for less than 60 of 100 of it. The other three always do: where two were enough, a cache looked like a leak more often (simulated, for places that begin anywhere in the first half: one that evicts at random 99 of 100 before and 68 after while it fills for at least half of the time, one that is emptied three times 5.2 and 2.1). The price is a leak that begins after 35 of 100 of the time: it isn't told. Each of those quarters needs three noted allocations and 1/32 of all that is there. With 1/16 and the first quarter counted from half of it on, a program that leaked all the time was told nothing in 8 of 96 runs at the lowest priority on a full computer, and in none with this.
- **A wait** is only a problem when a thread had something to do. For a lock and a file that is so. For a signal or a channel nobody can tell from outside, so nothing is said.

### What came out otherwise (step 4)

- **The slow way of a lock is no place to take one's time.** The first version noted every wait of 10 microseconds or more, and asked for the clock three times for each. Eight threads that use one lock every 1.2 microseconds
  took 8 times as long. Without a counter that all of them change it was 1.5 times, with the processor's counter in place of the system's clock 1.2, and with nothing left to do once a thread has the lock 1.01. What counts is the
  thread that just woke: its cache has nothing of the recorder's, and everybody waits for it.
- **Blame needs a beginning.** At first whoever unlocked was blamed for all the time since the unlock before, so one that was missing gave 200 ms to somebody who had the lock for microseconds, and who had waited too. (On a full
  computer the holder lost its processor right after it woke the first one, and all were gone by the time it looked whether anybody waits.) Now that is decided before it wakes anybody, and it notes since when it had the lock.
- **Memory that grows in place** is as if it had always been that large. Counted as given back and taken again, a list that grows a little a million times was a million allocations.
- **What the recorder itself allocates isn't noted,** nor what it waits for: a report would be the first line of the next one.
- **Only a lock that has a type is noted.** Allocators and the recorder have locks too, and to note a wait for those takes memory and locks. The slow way of a lock looks whether it was told a type.
- **"Ready, and waiting for a core" isn't here.** Windows says so for each thread, the others don't. It is what is left over in a timeline.
- **Tasks too small to share out** are a number for each thread, how long it goes on between two waits, and no sentence yet.

## Decided

1. **`lilac profile` is written in Lilac.** Waffle needs the reader in Lilac anyway. It is also the first real test of 30.2, and of a tool in
   the package that isn't Rust.
2. **The recorder is in `Standard`**, since `Sync`, `Heap`, `Os` and `Runtime` have to talk to it. **The reader is a bundled library**, `Profile`, so that `Standard` doesn't
   grow by a debug format.
3. **Parts in a loaded library belong in the program's recording** (2026-12-30). The program hands its recorder over when it loads a library, as it does
   with standard output. Part of step 3.
4. **"Used but empty" waits for step 4** (2026-12-30): an allocator doesn't know how full a list is, and step 4 knows each allocation. Done: what is still
   zero at the end of a block was never written.
5. **A recording takes no samples unless it is asked to** (2026-12-30). Looked at again once CI has run the sampler on Linux and macOS.
6. **No normal build keeps frame pointers** (2026-12-30). `lilac profile` turns them on for the builds that it makes itself.
7. **`lilac profile` shows two tables** (2026-12-30): your own functions, each with what libraries did for it, and all functions. All places in a file without
   names are one row there, called like the file (`ntdll.dll`).
8. **`--compare` runs both programs in turn** (2026-12-30). Two kept profiles aren't compared: from one run of each nobody can tell how much runs differ by
   themselves. It takes the program that was profiled last, or `--compare=<program>`.
9. **Ctrl+C on Windows** (2026-12-30): `lilac` waits until the profile is told, by one call of the system's in a crate of its own, `lilac-interrupt`, and only while the
   profiled program runs.

## How a reader finds names and lines (looked up on 2026-12-30, for step 5)

**Needed:** from an address in a program to its function, file and line, and to the functions inlined there, for what `lilac` writes on each
system. A few thousand different addresses out of one large file, in well under a second. Nothing in the file is believed.

| | How | Known faults | What we take |
|---|---|---|---|
| [`pdb-addr2line`](https://docs.rs/crate/pdb-addr2line/latest/source/src/lib.rs) (source read), which samply uses through [`wholesym`](https://docs.rs/wholesym/) (summary) | At the start only which part of the code came from which module, and the public names. A module is read at its first address, a function's inlined ones at its first. Inlined pieces are sorted by depth, then by place, so each level is one binary search | Modules whose code interleaves are refused. One bad bound in a file is a panic | All of the laziness, and the order by depth. No panic |
| [`addr2line`](https://docs.rs/crate/addr2line/latest/source/src/unit.rs) over `gimli` (source read) | The same for DWARF: each unit's ranges at the start, its functions and lines when they are asked for | `.debug_aranges` can leave units out, so all of them have to be looked at anyway. Two units can claim one address | `DW_AT_ranges`, else low and high, else the unit's functions. No `.debug_aranges`: `lilac` writes none. Where units overlap each is asked |
| `llvm-symbolizer` ([native reader's inline sites](https://llvm.org/docs/doxygen/NativeInlineSiteSymbol_8cpp_source.html), source read) | Everything about a unit at once | [An address that is in no unit made it walk all of them](https://discourse.llvm.org/t/llvm-symbolizer-has-gotten-extremely-slow/67262) (read): 3 times slower for a year | It is what we compare with. A miss looks at the symbol table and at no unit |
| [`perf`](https://patchew.org/linux/20251122093934.94971-1-irogers@google.com) (first half read), 2025 | Starts `addr2line` for each address: 54 minutes for one recording. With the file kept open: 6 | The new reader disagreed with LLVM on libc, and nobody had a test that compares | One reader stays open. The test compares every function |
| [RAD Debugger](https://github.com/EpicGamesExt/raddebugger/releases/tag/v0.9.9-alpha) (release notes read) | Turns a whole PDB into a format of its own, on all cores: 8 GB in 30 s on 64 of them | A second file to keep, and nothing before it is done | Nothing: it is for a debugger, which needs types too |
| [GSYM](https://discourse.llvm.org/t/searching-for-gsym-documentation/85185) and [blazesym](https://docs.rs/crate/blazesym/latest) (summaries) | DWARF made small beforehand, only for names and lines | One more step after each build | Nothing yet. It would pay for programs of gigabytes |
| Superluminal ([version history](https://superluminal.eu/version-history/), summary) | Closed. It has a PDB reader of its own as an option, said to be quicker than Microsoft's | How isn't published | – |

The newest research is about whether compilers write the truth: [how much of a program's variables the information covers](https://arxiv.org/html/2402.04811v1) (2024,
summary). About finding lines quicker no paper of the last three years was found.

**The formats.** LLVM's pages on the [container](https://llvm.org/docs/PDB/MsfFile.html), the [list of modules](https://llvm.org/docs/PDB/DbiStream.html),
[a module](https://llvm.org/docs/PDB/ModiStream.html), [names](https://llvm.org/docs/PDB/PdbStream.html) and [types](https://llvm.org/docs/PDB/TpiStream.html) (read). They
leave out the tables of lines and of inlined functions, which LLVM's headers have. DWARF 4 and 5 are from the standards, from memory, and compared with `llvm-dwarfdump`. On macOS
the program names its object files, and says where each function went
([Apple's note](https://wiki.dwarfstd.org/Apple's_%22Lazy%22_DWARF_Scheme.md), read); a `.dSYM` beside it is read too.

**What goes wrong,** so what the tests have to have: code that the linker left out keeps its entries at address 0, or at
[the highest](https://lists.llvm.org/pipermail/llvm-branch-commits/2020-December/015141.html) (summary); several lines at one
address, where the last counts in DWARF and the first in a PDB, as every reader of each has it; line 0, for code that belongs to no line; a `.pdb` of another build; and in a damaged file two things that point to each other, a
count of things that take no bytes, or many small entries that all point at one large one.

**So nothing is made larger than the file.** A stream of a PDB can't be larger than the file is, nor all together. Each list of
addresses belongs to one entry, so all of them together have a limit, and names have one too.

## From samples to functions (looked up on 2026-12-30, for step 5)

**Needed:** for each function how long it worked itself and with all it called, how sure that is, and never a wrong name.

| | How | Known faults | What we take |
|---|---|---|---|
| [pprof](https://github.com/google/pprof/blob/main/internal/graph/graph.go) (source read) | Walks each sample from the outermost call inwards. A set for each sample has a function that calls itself count once. An inlined function is one of its own. What has no name is the file's name in brackets | Its table says nothing of how sure a number is | The counting, the inlined ones too. The adding goes over the tree of calls once, not over each sample's calls: a file made up to be long can't make it slow |
| [Visual Studio](https://learn.microsoft.com/en-us/visualstudio/profiling/cpu-usage) (read) | "Self" and "total". What isn't one's own code is one node | It needs to know what one's own code is | Both numbers. Instead of the node, a function says for whom it worked: "93% in `Float64.@add`" helps nobody without "for `work`" |
| [samply](https://docs.rs/samply-symbols/0.24.1/src/samply_symbols/lib.rs.html) (source read) | Asks for names by the build's identity. A file with another one is passed over, and the error says so | A build without an identity gets no names | The same. Without an identity a file has to be older than the profile |
| [`gprof`](https://sourceware.org/binutils/docs/gprof/Sampling-Error.html) (read) | *n* samples are off by the root of *n* | Only for samples that don't hang together, and it says so in its manual, not beside the numbers | It stands beside each number |
| [NIST's note 1826](https://nvlpubs.nist.gov/nistpubs/TechnicalNotes/NIST.TN.1826.pdf) (conclusions read), 2014 | Measured how far profiles really are off | The formulas in use didn't fit: mostly the true error is far smaller. Where a program does its work in many small pieces it comes nearer. How it is can't be seen in the samples | So ours is rather too wide than too narrow, and doesn't claim more than it is |
| [Blink](https://www.usenix.org/system/files/osdi26-devsot.pdf), 2026 (partly read) | Shows that samples by the processor's counters can be wrong each time in the same way: a slow instruction gets those of its neighbours | More samples don't cure it | Ours are by time and for functions, so it is about a few instructions. It is a reason to say nothing about single lines yet |

**How sure.** A share is a part of the samples, so it has Wilson's interval, which is right with few samples and near 0 and 100 too. Two things make samples
say less than their number: they are of different length, and threads that are looked at together often do the same. So all of one look count as one, and
[Kish's formula](https://en.wikipedia.org/wiki/Design_effect#Effective_sample_size) (read) says how many equal ones they are worth. It is about this one run. Whether the next one is the same is another question, which
`--compare` answers by running several times.

**Never a wrong name.** A path in a profile is somebody else's choice. One that leads to another computer isn't opened, since asking tells that computer who asks, and neither is a device.

## One function, and the trees (looked up on 2026-12-31, for step 8)

**Needed:** for a window: a function's slowest lines, its callers and callees, and the tree both ways, for any stretch of time and any threads. It asks again for each step of a drag over
the recording, so the whole answer has to be there within a frame or two.

| | How | Known faults | What we take |
|---|---|---|---|
| [Superluminal](https://www.superluminal.eu/docs/documentation.html) (read) | A list of functions, and for the chosen one two trees: *called by* and *calls*. Its lines are beside it. A stretch of time and the chosen threads count for all of them | One that calls itself is a long way down the tree. A button folds it into one node | The three together, and that all go by the same choice. Folding is the window's |
| [Instruments](https://developer.apple.com/documentation/xcode/analyzing-cpu-profiles-with-call-tree-views) (read) | *Top Functions* has each function once, with a tree of who called it or of what it calls beside it | None said | The same, and the tree of one function |
| [Firefox](https://github.com/firefox-devtools/profiler/blob/main/src/profile-logic/call-node-info.ts) (source, by a summary) | Makes a node of the turned round tree when somebody opens the one around it | Made whole it takes too long: there can be far more nodes than calls | That, for both ways. Ways that meet again further out are put together, so opening a node never takes longer than there are calls |
| [pprof](https://github.com/google/pprof/blob/main/internal/graph/graph.go) (source read for step 5) | A sample counts once for each function and once for each pair of caller and callee | It leaves out that a function calls itself | The counting. A function that calls itself is among its own callers, since that says something |
| [Visual Studio](https://learn.microsoft.com/en-us/archive/blogs/mgoldin/why-function-callees-sum-up-with-more-than-100-in-callercallee-view) (read) | The same lists | People asked why the callees are more than 100% together. It is right: with recursion a sample lies in several | The documentation says so. In a tree each sample is in one place, so what is inside a node and its own time are always its total |
| [`gprof`](https://www.sourceware.org/binutils/docs/gprof.html) (read) | Makes one entry of all functions that call each other in a circle | Their own numbers are left blank | Not that |

Nothing newer was found on this than what these programs do.

**How.** `FunctionNames` keeps the names, and answers a question with a `FunctionWork`. That has the table, `detail` for one function, and what a `FunctionTree` is made of. A sample
stands for the time before it, so at the edge of a stretch only that part of it counts, and two stretches beside each other have as much work as both in one.

**How sure.** A function is as sure as its own samples are. A thousand short samples elsewhere don't make its one long sample surer.

**Lines.** In an optimized program a slow instruction can count for the one after it, and so for the next line. The documentation says so. Advice names a line only when it has half of
the function's own time.

**What it costs** (`bench/profile-reader`, 8 threads, 3,000 functions, on a Ryzen 7700X): with 1,000,000 samples in 100,000 different calls 25 ms for all of it, 17 ms for a tenth of the
time and 12 ms for a hundredth. With 100,000 samples in 20,000 calls it is 7, 5 and 4 ms. One function takes 1 to 6 ms more, and the tree down to a thousandth of the work 3 to 9. The names
came from the program the first time, in 30 ms.

**What a thread was in at each moment** is `FunctionNames.functions_at`: the functions of one call, with the numbers of the table, and the call around it. For 100,000 different calls it takes
40 to 70 ms the first time, and about 1 ms after that, since nothing is made or copied.

## What a reader says in sentences (looked up on 2026-12-30, for step 5)

| | How | Known faults | What we take |
|---|---|---|---|
| Visual Studio's [performance rules](https://learn.microsoft.com/en-us/previous-versions/visualstudio/visual-studio-2017/profiling/dotnet-framework-usage-performance-rules?view=vs-2017) (summary) | About 50 rules with numbers of their own, such as "much time in `String.Split`" | They say "a significant proportion" and not how much. Later versions dropped them, and began again with [a few](https://devblogs.microsoft.com/visualstudio/cpu-usage-tool-improvements/) | Few rules, each with its limit written down |
| Chrome's [insights](https://developer.chrome.com/docs/performance/insights) (summary) | One for each known fault of a page. One that finds nothing is folded away as passed | Only about pages | Nothing is said when nothing is wrong |
| [Coz](https://hpcforge.eng.uci.edu/publication/sigmetrics19-coz+/sigmetrics19-coz+.pdf) (summary) | Slows everything else down for a moment, to see what a quicker line would bring | It has to run the program, for long | Nothing yet. A saving is named as arithmetic: twice as quick saves half of the part's own time |
| Uber's [PerfInsights](https://www.uber.com/en-GB/blog/perfinsights/) (2025, summary) | A language model reads the profile and the code | By their own count more than 80% was wrong before other models voted on it | A sentence only says what was measured |

So a rule speaks about something that is so, and has the numbers in it. **The limits:** a part that takes half of the measured time by itself, when there are others; a
frame ten times as long as the middle one, of ten at least, with the part that took most of what it was longer; measuring that took a twentieth of the time;
an allocator that holds twice what is used and 16 MiB more; 64 MiB and half of the process that are no allocator's; 16 MiB more of a type than when the
recording began, with less than a tenth given back. A Debug build, a file without its end and missing records are said first, since they are about whether to believe the rest.

**By samples:** a function that takes half of the work by itself, with how sure that is and for whom it worked. With so few samples that a half may be off by 10 of 100, it says that instead. A
tenth of the work in a file without names is said too, with the reason.

## Comparing two versions (looked up on 2026-12-30, for step 6)

**Needed:** did my change make it quicker, by how much, how sure is that, and which function did it. Two runs of one program differ by themselves.

| | How | Known faults | What we take |
|---|---|---|---|
| [`benchstat`](https://pkg.go.dev/golang.org/x/perf/cmd/benchstat) (read) | The middle of 10 runs or more, 20 better, with an interval, and a rank test. `~` where nothing is sure. It advises to run both in turn | One question in twenty is answered wrong by chance, so among many benchmarks some always are | Ten runs of each in turn. With many functions each has to be surer (Bonferroni) |
| [Kalibera and Jones](https://ar5iv.labs.arxiv.org/html/2007.10899) (the first two fifths read), 2020 | How much quicker, with an interval, instead of only whether | With no smallest size that counts, up to 60% false alarms (from a search's summary) | An interval beside each number, and a change under a hundredth isn't told |
| [Differential flame graphs](https://www.brendangregg.com/blog/2014-11-09/differential-flame-graphs.html) (read) | The new profile, colored by what grew and shrank | What is gone can't be seen. Functions without names look like differences | What is new or gone is said. Functions without names are one line together |
| [FBDetect](https://tangchq74.github.io/FBDetect-SOSP24.pdf), SOSP 2024 (its parts on functions and on moved cost read) | Compares by function, since one function varies less than a program. It throws out what only moved from one function to another | Needs a fleet of servers | Both. Each function of yours has what it calls in libraries with it, so a function that the compiler puts into another one moves nothing |
| [Isolated pairs](https://arxiv.org/html/2511.03533v1), 2025 (summary) | Both versions at the same moment on one machine, so that both have the same trouble | They disturb each other | One right after the other instead, and the difference of each pair is what counts |
| Firefox's profiler ([a bug of its](https://bugzilla.mozilla.org/show_bug.cgi?id=2047692), read) | A view of two profiles with how sure each difference is, planned | – | The same wish |
| [Coz](https://hpcforge.eng.uci.edu/publication/sigmetrics19-coz+/sigmetrics19-coz+.pdf) (summary, for step 5) | What a quicker function would bring, before anybody writes it | Another question | Nothing here |

**How it works.** `lilac profile` builds `<name>-profile`, and `lilac profile --compare` builds `<name>-profile-new` beside it, so the version before is still there with its names. Each runs once
for nothing, then ten times in turn, the first of each pair changing. A frame is what is compared in a program that has frames, since a game does as much as somebody plays.

*The length, the work and the memory* are compared by how many times as much each pair has, with an interval by
[signed ranks](https://en.wikipedia.org/wiki/Wilcoxon_signed-rank_test) (from memory, its limits compared with tables). Times are skewed: a run that something held up can take
twice as long, and none takes half. When nothing changed, more and less are equally likely in a pair whatever the times are like, and that is all that the ranks ask for. On made-up times with one
run in five held up, it said "changed" wrongly in 3.5 of 100 comparisons of 6 pairs, and in 5.1 of 100 with 10. Fewer than 6 pairs can't be sure of anything. *A function* can be new or gone,
so there it is the difference of each pair, with an interval by Student's t: ranks can't be sure enough for many questions at once.

*The work is what the system counted*, and samples only share it out. By samples alone the same program worked for 174 ms once and 76 ms another time on a computer with all cores taken: a sample stands
for the time since the last look, if the thread has a core just then, and the sampler itself often took that core away (33.3 has made that rarer since). Windows' times for a process are no help, since they go up 64 times a second:
off by 11% for the same work, where the count of cycles was off by 1%.

**Ending a program.** [samply](https://docs.rs/crate/samply/0.13.1/source/src/shared/ctrl_c.rs) (read) goes on when Ctrl+C is pressed, and the program ends. The same here, but the program records itself, so it must
end by itself too: on Windows [a function is called on a new thread](https://learn.microsoft.com/en-us/windows/console/handlerroutine) (read), with no limit to what it does. On Linux and macOS
all threads keep the signal from themselves, and one takes it when it looks, so no handler runs at all.

## The processor's own counters (looked up on 2026-12-30, for step 9)

**Needed:** why work is slow, not only where: more instructions, or slower ones, because of memory or wrong guesses. Without administrator rights, without
anything to install, and no number that says more than is known.

**What each system gives a normal program**

| | What | What stands in the way |
|---|---|---|
| Windows | Nothing. [`QueryThreadCycleTime`](https://learn.microsoft.com/en-us/windows/win32/api/realtimeapiset/nf-realtimeapiset-querythreadcycletime) (read) says "cycles" and means ticks of a clock. [`EnableThreadProfiling`](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-enablethreadprofiling) (read) needs a driver that sets the counters up | The system's own trace has them, for [administrators](https://learn.microsoft.com/en-us/windows/win32/api/evntrace/nf-evntrace-starttracea) (read). [pmctrace](https://raw.githubusercontent.com/gmh5225/pmctrace/main/README.md) (read) gets them so while a program runs, and calls it careful abuse |
| Linux | [`perf_event_open`](https://man7.org/linux/man-pages/man2/perf_event_open.2.html) (read): instructions, cycles, wrong guesses and cache misses of one's own threads, outside the kernel, at [level 2](https://docs.kernel.org/admin-guide/sysctl/kernel.html), the kernel's default | Ubuntu has a level 4 of [its own](https://lists.snapcraft.io/archives/kernel-team/2025-November/164446.html) that refuses them without a right for it (read; that it is the default there, and 3 on Debian, is from memory). Virtual machines often have none |
| macOS | Instructions and cycles, no more: [`proc_pid_rusage`](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/sys/resource.h) for the program, and [`thread_selfcounts`](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/sys/resource_private.h) for a thread, large and small cores apart. The [kernel's code](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/kern/sys_recount.c) asks for no right (all read) | The one for threads is in a private header, so it may go. [Not in a virtual machine](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/doc/observability/recount.md). Cache misses and wrong guesses need root |

Measured here (Windows 11, Ryzen 7700X, no administrator):

- `QueryThreadCycleTime` takes 297 ns and counts 0.997 ticks for each tick of the steady clock, while the core did 1.33 cycles. So instructions in a cycle worked out from it would be a third too high.
- `EnableThreadProfiling` says that all went well, and has no counters. Reading one directly (`rdpmc`) is refused.

**What others show**

| | What | What we learn |
|---|---|---|
| [Tracy](https://github.com/wolfpld/tracy/blob/master/manual/tracy.tex) (that part read) | Instructions in a cycle, and the shares of wrong guesses and of cache misses. Linux only. It also weighs a share by how many there were, since 10 misses of 10 don't matter | It warns that they are two random counts, so there may be more wrong guesses than branches |
| [Instruments](https://developer.apple.com/tutorials/data/documentation/xcode/addressing-cpu-bottlenecks.md) (read) | No raw counts at first: useful, waiting for instructions, waiting for data, thrown away. Then what to do about it | The best answer there is, from counters that only Apple's tool may use. It says to mend everything else first |
| [PerfView](https://learn.microsoft.com/en-us/archive/blogs/vancem/perfview-hard-core-cpu-investigations-using-cpu-counters-on-windows-10) (read) | Its author finds the number of instructions the most useful: 10% slower with 10% more of them is another problem than with as many | This is the question that people act on |
| [Rust's own measurements](https://internals.rust-lang.org/t/what-is-perf-rust-lang-org-measuring-and-why-is-instructions-u-the-default/9815) (read) | Two runs of the same: instructions mostly within 0.2%, time often off by more than 1%, and by up to 9.7% | Instructions are for comparing two versions |
| [Blink](https://www.usenix.org/system/files/osdi26-devsot.pdf), 2026 (parts read), and [Weaver](https://web.eece.maine.edu/~vweaver/projects/perf_events/overhead/2015_ispass_overhead.pdf), 2015 (parts read) | A sample by a counter lands on the wrong function, each time the same way. Reading a counter through the kernel takes thousands of cycles on old processors | |

VTune and Superluminal weren't found out: VTune's page wasn't read, and nothing was found on counters in Superluminal.

**What could be said, and what not**

- **The program, and each thread: yes.** One reading at the beginning and one at the end. It costs nothing while the program runs.
- **A part: hardly.** Two readings for each, and a part may cost 50 ns. On macOS and through the kernel on Linux each is a system call.
- **A function: no, not with our samples.** What was counted between two looks a millisecond apart belongs to every function that ran then. Two that take turns quicker than that would both show the
  average, and look alike when one waits for memory all the time. It takes the kernel's own samples, by counter: Linux only, a second sampler, and Blink's mistake.

**So that a number isn't read as more than it is:** a counter that was shared out (`time_running` less than `time_enabled`) is left out, not scaled up. Large and small cores have a line each, never one average. "Cache misses" names which cache, or isn't
shown, as the kernel's general name means another one on each processor. No "good" or "bad" beside instructions in a cycle: a lock that spins has many. Where there are none, one sentence says why, and no zero.

**Ways to go on**

| | What | Size | Where |
|---|---|---|---|
| A | No counters. This section says why, and the book names the tools of each system | none | |
| B | Instructions and cycles of the program, for `--compare`: "12% fewer instructions", or "as many, but slower ones" | S to M | macOS and Linux, on real machines that allow it |
| C | B, and wrong guesses and cache misses by function with the kernel's own sampler | L | Linux, where it is allowed |
| D | The system's trace, started as administrator | L | Windows |
| E | The first line of *The computer* instead, which no step has built: processor time of the program and each thread, page faults, and how often a thread lost its core | S to M | all three, with no rights |

**Decided** (2026-12-30): A and E. Counters would show nothing on Windows, where Waffle is made, nor most likely on an Ubuntu as it comes, and CI runs in virtual machines, so nobody would notice when they break.
**B comes when somebody measures on a Mac or on Linux.** E answers a question that a frame does feel, everywhere.

## How much each thread worked (looked up and measured on 2026-12-30, step 9)

`recording.work()` says it, section 17 of a file has it, and `SavedProfile.work` in `Profile`. What a system doesn't say is none, never 0.

| | Windows | Linux | macOS |
|---|---|---|---|
| **Worked**: how long it had a core | Each thread, by `QueryThreadCycleTime` and the length of a tick | Each thread, by its own clock | Each thread. Of another one that runs just now, as of its last turn |
| **Page faults**: memory that the system had to put there first | The program | Each thread | The program |
| ... of those that read from a disk | no | Each thread | The program |
| **Lost its core** though it had more to do | no | Each thread. `yield_thread` counts too | no |
| **Waited for a core** | no | Each thread, if the kernel was built to count it | The program: the time it could run, less the time it did |

**Numbers that exist and would mislead,** so they are left out:

- *Windows' times* (`GetThreadTimes`) go up 64 times a second. A thread that worked 10 ms had 0, one with 20 ms had 31. By cycles they had 10.06 and 19.40. Only Windows on Arm, whose cycles are the core's real ones, falls back on them.
- *macOS's involuntary changes of threads* (`ru_nivcsw`) are [all changes less those of one kind of wait](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_resource.c) (read), so a thread that waits for a lock counts as one that lost its core.
- *Windows' count of changes* for a thread doesn't say why. Its trace does, for administrators.
- *Page faults that read from a disk* are in a [structure of Windows'](https://learn.microsoft.com/en-us/windows/win32/api/winternl/nf-winternl-ntquerysysteminformation) whose field is said to be reserved.

Linux counts a `sched_yield` as a lost core, since [its thread could still run](https://github.com/torvalds/linux/blob/v6.12/kernel/sched/core.c) (read).

**A thread that ends** says what it did right before (`thread_notes.lilac`), since nobody can ask later. So each one is there that `Os` started, a contained one that panics and a library's too. After 4,096 the
others are one sum. A thread that a C library started can't say it: the report has its work as "threads that ended and said nothing", from the program's count.

**What it costs.** A program that never records is as large as before, to the byte. A recorded thread costs what it did (65 µs to start and end one, and no difference beside that). A look takes 38 µs, and 6 more for each thread. A part costs nothing more.

**What `lilac profile` says of it** (since 2026-12-31): for more than one thread "3.4 of 16 cores on average", and how long they waited for one where the system says it; the page faults under the memory's table, with those that read from a
disk. Under *Worth a look*: more than a tenth of the work waited for a core, and the threads wanted a tenth more than all cores have. With less, other programs had the cores: then it only says that times are less sure. And more than 1,000 page faults in a frame. Nothing about what the system doesn't say.

**Left out:** a word on more than 100 page faults that read from a disk, since a healthy program has those when it starts for the first time. And a table of threads with `--threads`, `WorkReport`'s own: it needs a flag, and isn't built.

## Live (looked up on 2026-12-30, built until 2026-12-31, step 7)

A program shows what it does while it runs, to another program or in a panel of its own.

| | Who connects to whom | Before somebody comes | When the reader is slow or gone | Names |
|---|---|---|---|---|
| [Tracy](https://github.com/wolfpld/tracy/blob/master/manual/tracy.tex) (parts read, and of its client's code) | The viewer to the program: TCP port 8086 on all of the computer's networks, and a broadcast that says so. Nobody is asked who he is | It keeps everything in memory, gigabytes. Or, when built so, nothing | It keeps on. A program that ends waits for the viewer | The viewer asks for each |
| [Unreal's Trace](https://dev.epicgames.com/documentation/en-us/unreal-engine/trace-in-unreal-engine-5) (read) | The program to a server that somebody runs | The last 4 MB, and events that come once are kept for who comes late | Not said | With the events |
| [`perf`](https://docs.kernel.org/userspace-api/perf_ring_buffer.html) (read, and [`perf record`](https://man7.org/linux/man-pages/man1/perf-record.1.html)) | A reader maps the kernel's ring | Nothing | What doesn't fit is lost, counted, and a record says how much | A record for each file that is loaded |
| [.NET](https://github.com/dotnet/diagnostics/blob/main/documentation/design-docs/ipc-protocol.md) (read) | The viewer to the program: a named pipe or a socket with the process's number in its name | Nothing | The newest events are dropped | With the events |
| [Perfetto](https://perfetto.dev/docs/concepts/buffers) (read) | The program to a service | The service's ring | Lost and counted. Names come again from time to time | Once, then numbers |

Of Superluminal only the pages on its command line were found: it makes a file first. The page on Java's flight recorder that says why it streams couldn't be opened. No paper of the last years is about this.

**How it works.** `Profiling.allow_live()` has one thread wait at a pipe that only this user can open: on Windows a named pipe whose rights are the owner's alone, elsewhere a socket in a folder that only the user
may enter. No port, so nothing outside of the computer. **It goes one way**: the program reads nothing from who watches, so there is nothing to believe or to get wrong.

- **While nobody watches** nothing is recorded, and the thread sleeps in the system. A program that doesn't call it is as large as before, to the byte.
- **When somebody comes,** the recording that goes on is shown, from the oldest record that is left. Without one, one begins with samples, allocations and waits, and ends when they go.
- **The recorder's ring is the only store.** Ten times a second the thread copies what is new, at most 256 KiB while it holds the recorder's lock, and writes it after that. So a slow viewer
  keeps nobody waiting and takes no memory: the oldest records are used again, and the viewer is told how many it missed.
- **Names, calls and files** come before the first record that names them, since the viewer can't ask.
- **At the program's end** the viewer has half a second to take the rest. A viewer that goes away is noticed, and the next one can come. A second one at the same time is told that somebody watches already.
- **Who waits behind whom.** On Linux and macOS a second viewer stands in a line until the program sends it away. The program once did that only between two looks, so a first viewer that read nothing left the second one there for ever. Now it does
  so while it waits for room too, at least every 50 ms when it gets its turn. The first one may be as slow as it likes. Connecting never waits either: when the line is full, the program is busy.
- **A program that says nothing** for 15 seconds after it let a viewer connect is given up (`LiveError.NoAnswer`). It may stand still in a debugger, or have an older `Standard` and a first viewer that reads nothing: from outside both look the same, so
  the sentence names both. It isn't less than that, since a program on a full computer once needed five seconds for one step.
- **A name that somebody took before** is refused: the program makes the pipe as its first or not at all, and the viewer checks that the one it reached belongs to the same user and is the process that it asked for.
- **A socket's file** is removed when the program ends. One that was killed leaves it, and the next program that lets others watch removes those whose process is gone.
- **The thread counts for nothing else**: not as one that could end a deadlock, not in the count that a library's end looks at, in no recording, and not for the check of globals.

**The viewer** (`LiveProfile`) keeps the records as they came, 16 bytes each and 256 MiB at most, and adds up functions and parts while they come. What was added up stays right when old records go. For a stretch of time it
builds a timeline of the blocks in it alone. A panel in the program itself takes `Profiling.OwnView` in place of the pipe, and both can look at once.

**The command** (agreed on 2026-12-31). `lilac profile --live` has the terminal, so what the program prints goes to a file and is shown at the end. The program gets no input. One that needs the terminal runs in one of its own, and
`lilac profile --live=<name or number>` watches it: each program that `lilac profile` built lets others do that when somebody starts it by hand. At the end both say what `lilac profile` says. What is kept of a program that ran already is what
came over the pipe, 512 MiB at most.

**How late it is.** Another program saw 20 parts, and the work in them, 7 to 110 ms after each began.

**What it costs** (Windows, 16 cores, others working meanwhile). A part costs 0.4 to 0.7 ns while nobody watches, and 28 to 43 ns while somebody does, as in any recording. With 2,160,000 parts of four threads, 66 MB: 0.46 s to
take them all in, functions and parts in less than 0.1 ms each time after the first, a stretch with 1,000 parts in 1.4 ms, with 110,000 in 19 ms, and all of it in 0.33 s.

**What went wrong on the way.** A thread with ten million parts a second always had full blocks to send, so the blocks that others were still filling never had their turn, and the samples with them: the table stood still. Threads
without such a backlog go first now, up to half of what one look can send. And `List.add_view` made room for exactly what came each time, so putting a timeline together copied 43 GiB for 66 MB. `lilac profile` said so. It doubles now, as `add_slice` did.

**Not here:** a program of another user, or one with administrator's rights, for a viewer without them. Watching from another computer. A program that never asked for it. On Linux it was run and tried by hand (Ubuntu 24.04), root's viewer can connect to anybody's program there, and nobody else's. On macOS it only compiles so far: nobody has run it there.
