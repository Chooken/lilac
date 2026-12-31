# Standard changes for the engine

What the engine work ([the engine plan](engine-plan.md), "Standard
additions") added to or changed in `Standard`, one entry per change, so
each can be reviewed apart from the engine. Every one is beginner
friendly, names no engine, SDL or Slang concept, and is tested in
`tests/standard` in Debug and Release.

## `Standard.CommandLine`: the options of a program (35.1)

- **What.** `CommandLine.read[Options]()` fills a structure from the program's arguments. A `Bool`, a number, a text, an `Optional`, a `List` and an
  `either` need nothing more, and any other type a function `parse`. An `either` of structures is a program with commands. The help is
  what the `///` comments say. `parse` is for tests, and `Rest` for what belongs to another program.
- **Why.** Each program read its arguments with a loop of its own, with no help and a different idea of what is wrong.
- **Beside it.** `Optional`, `List`, `String` and `Bool` have two functions more, `option_shape` and `from_option`.
- **In the compiler.** `@type_doc`, `@field_doc` and `@variant_doc` give a program its own comments, and a condition that compares
  `@variant_count(T)` rules out code as `@sees_all_fields(T)` does.
- **Tests.** `tests/standard`'s `CommandLine`, `tests/run/command_line_*`.

## A panic's first line is written at once

- **What.** `panic: `, the message and the line's end go to standard error in one write, up to what a pipe takes whole (4,096 bytes, 512 on macOS), and
  the rest after it. When writing the message panics too, what there was of it is written first; before, that was lost.
- **Why.** They were three writes, so other threads that wrote there got in between, and `expect_panic` failed a good test.
- **Tests.** `crates/lilac-cli/tests/files_tests_read.rs`, `tests/run/panic_in_message`, `tests/run/panic_message_no_text`.

## `Testing.tell_look`: other libraries say what they look at (23.5)

- **What.** A library that has C or the system open its files says so with `Testing.tell_look(.Contents, path)`, and names its function under
  `[test] repeatable` in its `lilac.toml`. Then a test that uses it is skipped while those files are as they were. `Testing.Look` has
  what it can say.
- **Why.** Only `Standard` could say this, so every test that loaded a file through SDL ran each time.
- **Tests.** `crates/lilac-cli/tests/files_tests_read.rs`, `a_library_says_what_it_looks_at`.

## `Testing.Look.Variable`: which environment variable a test reads (23.7)

- **What.** `Process.environment_variable` tells `lilac test` the variable's name, so a test that uses it is skipped while that has the same value. `Testing.tell_look(.Variable, name)`
  is for a library that reads one in another way. A `match` over a `Look` with no `else` needs the new arm.
- **Why.** Every test that read one ran each time.
- **Tests.** `crates/lilac-cli/tests/skipped_tests.rs`, `a_variable_counts_for_the_tests_that_read_it`.

## Which function each thread is in: `Profiling.samples_per_second` (33.3)

- **What.** With `samples_per_second` in the `RecordingOptions`, somebody looks where every thread is, those of C libraries too, and at who
  called whom. The `Timeline` has the samples, the calls and the files, `docs/profile-format.md` says how they are written, and the report
  says how long the threads worked in the program and in each library. The library `Profile` gives them the names of functions.
- **At most 2 of 100** of a thread's time go to being stopped, however busy the computer is. On a full Mac it is an estimate, since nobody says how long a thread then waits to go on. `SamplerUse.left_out` says how often a thread was left alone for that.
- **Off unless asked for**, and then there is nothing of it.
- **A library that was loaded records with its program** now. What it measures is in the program's recording, and it can't start one of its own.
- **`Threads.set_name` tells the system**, so debuggers show the name too. Linux keeps 15 bytes of it.
- **Changed.** `RecordingOptions` has a field more, for whoever writes all of them out.
- **Below**, `Os` can look at other threads (`each_thread`, `thread_activity`, `copy_thread`, `lock_looks`), read memory that may not be there (`read_memory`), say
  which file code is from (`find_code`), name this thread (`name_this_thread`) and wait for a millisecond (`PaceTimer`).
- **Mended.** On Linux, waiting for a key with a time limit became waiting without one when a signal came. And a recording took more and more memory while somebody
  looked at it, whatever `most_memory` said: now it is twice that at most.
- **Mended on Linux.** A program on one core had hardly a sample with a length, since whoever looks takes the core away. `Os.thread_pause` says now
  why a thread doesn't run, and the thread that looks asks for short turns, so that it comes in time.
  On every system a thread is now left alone after each look, not only after a stop: before, the beginnings of
  short bursts of work had too large a share. On Windows, bursts that begin with the end of a wait and are shorter
  than a millisecond still are measured roughly, since every wait there ends on one beat of half a millisecond. And a stack is copied by the kernel, which stops where memory ends.
- **Tests.** `tests/standard`'s `Profiling` (`samples.lilac`), `crates/lilac-cli/tests/sampling.rs` with `tests/sampling`, and `shared_library.rs`.

## How much each thread worked: `Recording.work` (33.9)

- **What.** `recording.work()` says how long each thread had a core, how many page faults there were, and how often a thread lost its core, by the system's own count. Printed, it is a
  table. A thread that ended is in it. What the system doesn't say is `.None`: Windows has only the times, and the page faults of the program.
- **In a file too**, and `Profile`'s `SavedProfile` has a field more, `work`.
- **Below**, `Os` has `program_counts`, `own_counts`, `own_work` and `thread_counts`, and `process_work`.
- **Tests.** `tests/standard`'s `Profiling.Working`, `tests/profile` (`Reading/work.lilac`), and `shared_library.rs`.

## `Profile` answers a window's questions (33.8)

- **What.** `FunctionNames` looks each name up once, and says how long the threads worked in any stretch of time and on any threads (`WorkFilter`). Its answer, a `FunctionWork`, has the
  table of functions as before, and for one of them its lines, callers and callees (`FunctionDetail`). `FunctionTree` is the tree of functions, both ways.
- **What a thread was in at each moment:** `FunctionNames.functions_at` has the functions of one call (`CallFunctions`), to draw them beside the parts.
- **`Advice` says where:** a line (`place`), a stretch of the recording (`moment`) and a function (`function_number`), where they are known.
- **Changed.** `FunctionTime` has three fields more (`number`, `slowest_line`, `busiest_line`), `Advice` those three, and `NamedWait` one (`longest`), for whoever writes all of them out.
- **Mended.** A file with a very deep way through one library without names took time by the square of its depth.
- **Tests.** `tests/profile` (`Telling/working.lilac`), `bench/profile-reader`.

## Replacing a value behind a lock in a `Shared` (9.11)

- **Mended.** `Shared[Mutex[T]]` could panic with "a `Shared` value changes while a reference into it is still in use" in a program that is right: when another thread waited for the
  lock, and when a reference into the old value was still there but not used any more.
- **What it still finds.** A change by the thread that uses such a reference itself, as with `get_unlocked` through a second handle. Not when another thread waits at that moment.
- **In `Standard.Os`.** `thread_mark` and `is_mark_alone`: a sum that says whether it is one thread's.
- **What it costs.** Two locks with a reference into each value and two changes: 27.6 ns before and 28.4 after, about as much as two runs differ.
- **Tests.** `tests/standard`'s `Sync/shared_lock.lilac`, `Os/thread_mark.lilac` and `Memory/shared_access`.

## Names of a profile are read once (33.5)

- **What.** `FunctionTimes`, `FunctionNames`, `AllocationPlaces` and `WaitPlaces` of one `SavedProfile` read its programs once, together, also from several threads. Nobody has to do anything for it.
- **Changed.** `SavedProfile` has a field more, `names`, for whoever writes all of them out: `ReadNames.new()`. What was read stays in memory as long as the profile or a copy of it does.
- **Less is read.** Of a Windows library only what leads to its `.pdb`.
- **Tests.** `tests/profile`'s `Reading/opened.lilac`.

## Which thread is the main one (33.8)

- **What.** `TimelineTrack.is_main` and `ThreadWork.is_main` mark the thread that the program began with, also where it only waits. Without a name of its own it is called
  "main thread" in place of "thread 1". The saved file and the live view say it too. In a file from before no track is marked.
- **In `Standard.Os`.** `first_thread_id`. On Linux it is the process's number, on Windows and macOS the oldest thread.
- **Changed.** Both structures have a field more, for whoever writes all of them out. On Linux the main thread is no longer called like the program's file, which is the system's name for it.
  `SymbolError.NoNames` is "" when a program doesn't say which file has its names.
- **Mended.** In `Profile`'s sentences names come in one pair of backticks each, also those that have some themselves. In the live view a thread that got another name had two tracks.
- **Tests.** `tests/profile`'s `Reading/main_thread` and `Telling/marks`, `tests/standard`'s `Os/first_thread`, `shared_library.rs`.

## Who allocates and who waits: `Recording.allocations` and `Recording.waits` (33.4)

- **What.** With `bytes_per_allocation_sample` in the `RecordingOptions`, `recording.allocations()` says who allocated what, what is still there, how long it lived, and how much of it was
  never written. With `watches_waits`, `recording.waits()` says what the threads waited for and who kept them waiting. Both are in the `Timeline` or the file, and the
  library `Profile` names the functions (`AllocationPlaces`, `WaitPlaces`).
- **Off unless asked for.** A program that never records has nothing of it.
- **Changed.** `RecordingOptions` has two fields more and `Timeline` two lists, for whoever writes all of them out.
- **Below**, `Os` can say who called this function (`own_calls`) and which file a handle is (`handle_path`).
- **Mended.** `PageAllocator`'s and `CAllocator`'s typed functions (`allocate[T]` and so on) didn't compile when a program used them.
- **Tests.** `tests/standard`'s `Profiling.Noting`, `tests/profile` (`notes.lilac`), `crates/lilac-cli/tests/sampling.rs` with `tests/noting`.

## Named parts, frames and numbers: `Standard.Profiling` (33.1)

- **What.** `Profiling.start()` records until its `Recording` drops. `Profiling.measure("a name")` measures until its block ends, on any
  thread. `begin_frame`, `count`, `count_float` and `add_part` add frames, numbers, and parts that no thread did.
- **Out of it** come a `report()`, which prints as a table, a `timeline()` to draw, a trace for Chrome's viewers, and a profile in
  [a format of its own](profile-format.md).
- **Off, it is one look at a global.** A program that uses none of it has none of it.
- **The memory has a limit**, 64 MiB unless you say otherwise. Then the oldest goes, but not the eight slowest frames, which may keep half of it.
- **Below**, `Os` has `processor_ticks` and `has_steady_ticks`, the processor's own counter, and `libraries_gone`.
- **Tests.** `tests/standard`'s `Profiling`, `crates/lilac-cli/tests/profiling.rs`, `bench/profiling`.

## How much memory, and whose: `Profiling.look_at_memory` (33.2)

- **What.** `Profiling.look_at_memory()` gives a `MemoryReport` at any time, and `recording.memory()` one with the sizes and types that were taken and given back
  since the recording began. It prints as tables. `RecordingOptions.watches_memory` turns the counting off, and is on by itself.
- **Names.** `ArenaAllocator`, `LocalArena` and `GeneralAllocator` have `named("level")`. An allocator of your own is shown by a
  `Heap.AllocatorListing`, which needs `get_used` and `get_capacity` of it.
- **Off, there is nothing of it** in a program, whether it is built for Debug or Release.
- **Changed.** The first block of an arena has a little less room for the program: 16 to 24 bytes.
- **Below**, `Os` has `process_memory` and `each_region`, which say what the system knows. `Threads.ThreadName` can be compared.
- **Tests.** `tests/standard`'s `Profiling` (`memory.lilac`), `crates/lilac-cli/tests/profiling.rs`, `bench/profiling`.

## A list prints as its elements (32.5)

- **What.** `print_line($"{list}")` writes `[1, 2, 3]` for a `List` whose elements have a `@format`, as an `Array` and a `MemoryView` do.
- **Test.** `tests/standard/src/Collections/list/list_searching.lilac`.

## Starting programs, and environment variables (30.2)

- **What.** `Process.Command` is a program to run: its name or path, its arguments as a list,
  the folder, input, output and environment. `run` waits for it, `capture` also gives back what it wrote, and
  `start` gives a `ChildProcess` to write to, read from, `wait` for, `kill` or `detach`. No shell is
  involved, so a Windows batch file is refused.
- **Nothing locks up.** While a program is waited for in any way, what it writes is taken and kept.
- **Nothing is inherited** but the three streams. On Linux before 5.11, a file that C code left open for it is.
- **Dropping a `ChildProcess` ends its program**, and returns when that is gone.
- **Why it failed** is a `CommandError`, which prints as a sentence with the program's name.
- `Process.environment_variable` gives any variable as a `String`, and fails when there is none.
  `Process.find_program` says what a name would run, and `Process.join_command_line` is `split_command_line` the
  other way round.
- `ThreadPool.with_options` starts a pool's threads with `ThreadOptions`, so with a stack of any size.
- **Below**, `Os` has `start_program`, `wait_program`, `kill_program`, `create_pipe` and the other functions of `Os/program.lilac` and
  `Os/pipe.lilac`, and `environment_length` and `read_environment`.
- **Tests.** `crates/lilac-cli/tests/start_program.rs`, `tests/standard/src/Process` and `Threads/pool.lilac`.

## Threads whose panic doesn't end the program (30.1)

- **What.** `Threads.ContainedThread[T]` is a `Thread` whose `join` gives the job back or fails with a
  `PanicReport`: the message, the thread's name and the trace. `unsafe_start_in_own_memory` gives it a
  default allocator of its own, all of which goes after a panic. `Threads.is_stopping()` says whether a
  thread is asked to stop. An ordinary thread's panic ends the program, as before.
- **Locks can be broken.** A contained thread that ends with a lock in hand breaks it, and taking it panics.
  `is_broken()` on `Mutex`, `ReentrantMutex`, `RwLock` and their raw locks says so. `ReentrantMutex.new_always_whole` makes one
  that is given back instead, as standard output's is.
- **New for libraries.** `RawMutex.lock_briefly` and `try_lock_briefly`, for a stretch that can't panic;
  `Heap.get_program_allocator`, for what outlives a thread; `GeneralAllocator.is_unused` and
  `unsafe_free_everything`; `Os.exit_thread` and `Os.wait_on_address_unless`.
- **What changes.** A `SemaphorePass` stays on the thread that took it, like the guards. The allocators panic with
  their locks given back, and `Threads.join_finished` also gives back memory that contained threads left.
- **Tests.** `Threads/contained.lilac`, `tests/contained` and `tests/run/contained_*`. `lock_models.rs` and
  `channel_model.rs` model a thread that dies.

## `Io.current_folder` (31.1)

The folder that a program works in, for telling another program, or a library, where a file is. `Os.current_folder`
is the call below it. See `tests/standard/src/Io/folders.lilac`.

## `UnsafeSlice.unsafe_get` (29.2)

An element without a check, for code that has just made one. `List.get` and `List.read` use it, so they check an index
once and not twice. Their panics say what they said.

## A quicker `Map` (29.1)

- **What.** Finding a number takes about 4 ns, from 14, and filling a map half the time. Text is found
  in 34 ns, from 60. `Map` keeps its keys in groups of eight now, and `Hash.hash_of` hashes values of up to 48
  bytes a word at a time (`Wyhash.of_word`).
- **`get`, `read` and `contains` take the key `readonly`**, so a text isn't copied for a look.
  Calls stay as they were.
- **What changes.** The order a map is walked in, which was never promised, and the hash of
  small values and `Hash.mix`. `Wyhash.hash`, and so the hash of a text, is what it was.
- **Tests.** `Collections/map/groups.lilac`. `bench/map` has the times.

## Collections of what only moves (24.2)

`List`, `Map`, `Set` and `Pool` hold values that cannot be copied, such as files,
and then only move themselves (`if @is_copyable(T)` around their `@on_copy`).
`add_slice`, `add_view`, `replace_range` and `Set.iterator` copy elements, so they
stay errors there. `Hash.hash_of` calls a `hash` that takes its value by copy only
where it copies. See `Collections/list.lilac`, `Collections/map.lilac` and the tests
in `Collections/move_only`.

## Walking a map or a pool (28.2)

`Map.iterator` gives a `MapIterator[K, V]` and `Pool.iterator` a
`PoolIterator[T]`, in place of `Iterator[KeyValue[K, V]]` and
`Iterator[PoolItem[T]]`. `KeyValue` and `PoolItem` are scoped, so the
compiler refuses one used after its map or pool changed, which read freed
memory before. A `KeyValue`'s key is `readonly`. A pair may now be removed
during the walk, after its last use. `Set.iterator` and `Range.iterator` are
as they were. See `Collections/map.lilac` and `Collections/pool.lilac`.

## Adding a format to a string (28.1)

`String.add` with holes writes past the end of the text, or into a longer
copy once that is full, and counts it at the end (`StringAppender` in
`string.lilac`). The holes still read the text as it was, with no temporary
string. A `@format` that changes the very string it is added to panics.

## Testing the ends of borrowed text (27.4)

`StringView.is_empty()` checks the byte range in constant time.
`starts_with` and `ends_with` accept a `Format` and use the same character
boundaries as `String`. See `string.lilac`, `string_view.lilac` and
`tests/standard/src/Strings/string_view.lilac`.

## Searching without regard to case (27.2)

`String.find_ignoring_case` and `StringView.contains_ignoring_case`
skip impossible ASCII starts in `string.lilac`. Whole-character
matching still applies. See the Kelvin sign and accent tests in
`tests/standard/src/Strings/string_view.lilac` and `bench/views`.

## Finding line breaks (27.1)

`String.lines()` and `StringLineView.next()` now scan for the same breaks
in UTF-8 bytes. See `string.lilac`, `string_view.lilac` and the offset
tests in `tests/standard/src/Strings/string_view.lilac`.

## Appending text that reads the destination (26.2)

`String.add` and `add_line` finish formatting holes before changing the
destination. Literals and fresh constructors still write directly.
Formatted writes through `Io.StringWriter`, including a buffered writer
over it, also read the original string. See `string.lilac`, `Io/writer.lilac`
and `tests/standard/src/Strings/self_append.lilac`.

## Borrowed text (roadmap 25.2)

`String.view()` borrows the whole string. `line_view()` and
`split_view(separator)` give a `StringLineView` or `StringSplitView`.
Each step lends a `StringView` so the search in chapter 12 copies only
the lines it keeps. The split walk owns the separator. The existing
`lines()` and `split()` keep their signatures and results.

See `lib/Standard/string.lilac`, `lib/Standard/string_view.lilac`
and `tests/standard/src/Strings/string_view.lilac`.

## Sequential iteration (roadmap 25.3)

`List` and `Array` pass each element by reference to `for_each`.
`MemoryView` passes a readonly reference to each remaining element
without advancing. `Range` passes the integers in order. Each runs a
scoped callback on the calling thread. Use `loop if` to stop early.

See `Collections/list.lilac`, `Collections/array.lilac`,
`memory_view.lilac` and `range.lilac` in `lib/Standard`,
and `tests/standard/src/Collections/for_each.lilac`.

## `Optional.take`

- **What.** `take: function (self) value: Optional[T]` moves the value
  out and leaves `None` in its place; a `None` gives `None`. Like Rust's
  `Option::take`.
- **Why.** A value that cannot be copied cannot be moved out of a field
  through `self` (`E064`), so a type holding one in an `Optional` field
  had no way to hand it on. Waffle's `Uploader` keeps a transfer buffer's
  `Mapping` (move-only) between `begin` and `end`, and `end` must give it
  back to `TransferBuffer.unmap`.
- **Files.** `lib/Standard/optional.lilac`.
- **Tests.** `tests/standard/src/Optional/optional.lilac`: "take moves the
  value out of a field and leaves None", "take drops the value once, where
  the taker drops it".

## `Map.clear` compiles again

- **What.** A fix, not an addition: `Map.clear` bound a bucket with
  `bucket: ref MapBucket[K,V] = self.data.get(index)`, which the rule that
  a `ref` variable is set with `ref` turned into an error (`E010`, folded
  into `E042` at every use). It now writes `ref self.data.get(index)`, as
  `@on_copy` and `@on_drop` beside it do.
- **Why.** Waffle's `ShaderLayout` rebuilds its map of names, and nothing
  had called `clear` since the rule landed, so the break went unseen.
- **Files.** `lib/Standard/Collections/map.lilac`.
- **Tests.** `tests/standard/src/Collections/map/map.lilac`: "clear drops
  each value once and leaves the map empty".

## `CPointer.is_null` reads a readonly pointer

- **What.** `CPointer[T].is_null` and `CVoidPointer.is_null` take
  `self: readonly …`, so a pointer held through a `readonly` reference
  (a `readonly` parameter, or a field reached through one) can be tested.
- **Why.** `SDL.GPU.SwapchainTexture` keeps SDL's texture as a
  `CPointer` (null when the window is minimized), and its readers take
  `self: readonly SwapchainTexture`. Testing never changed the pointer.
- **Files.** `lib/Standard/C/c_pointer.lilac`.
- **Tests.** `tests/standard/src/C/c_pointer.lilac`: "is_null reads a
  readonly pointer".


## `Map` and `Set` can be walked, and take any key

- **What.** `Map.iterator()` gives an `Iterator[KeyValue[K, V]]`, whose
  `next` fails at the end. A `KeyValue` refers to the pair in the map, so
  writing its `value` changes the map. `Set` gains `iterator()` (a copy of
  each item), `get_count()` and `clear()`. `Iterator[T]` is scoped, and
  `Iterator.from` makes one for any type. A key with no `hash` method is
  hashed by its bytes, so `Map[Int, V]` works. One with its own `@eql` and
  no `hash` is a compile error, since equal keys could be lost.
- **Why.** The book listed both as limits, and Waffle needs to walk a map.
- **Files.** `lib/Standard/Collections/iterator.lilac`, `map.lilac`,
  `set.lilac`.
- **Tests.** `tests/standard/src/Collections/map/map.lilac`,
  `tests/run/FAILS_map_key_without_hash.lilac`.


## Friendlier names: `get_or`, `get_error`, `String.repeat`, a failing `pop`

- **What.** `Optional`'s and `Result`'s `unwrap_or`, `unwrap_or_default` and
  `unwrap_or_panic` are `get_or`, `get_or_default` and `get_or_panic`.
  `Result.error` is `get_error`, and `Result.is_error` is new.
  `List.pop` fails on an empty list instead of giving an `Optional`, so
  `loop if list.pop() -> item: T { … }` works. `String.repeating` is
  `String.repeat`. `Debug.assert(condition, message)` no longer takes an
  expected value.
- **Why.** `get` already was the name for taking a value out. The rest were
  friction for a beginner.
- **Tests.** `tests/standard/src/values.lilac`, and the list, string and
  run tests that used the old names.


## `==` and `!=` take a number literal

- **What.** Every integer and float type has `@eql` with its bit or float
  container on either side, so `n % 2 == 0` and `x != 0.5` compile with no
  `0 as Int`. Float `==` still compares bits (`equals` is the IEEE one).
- **Why.** `<` already took a literal, and the book had to explain the
  difference.
- **Files.** `scripts/numeric_types.pl` and the number files it writes.
- **Tests.** `tests/standard/src/Numbers/equality.lilac`.


## Small things beginners reach for

- **What.**
  - `Int.parse` and every other `parse` take a `Format`, so a `String`, a
    literal or an f-string. `parse_bytes` takes bytes.
  - `Process.exit` takes an `Int32`, so `Process.exit(1)` works.
  - `Box` has `value()`, `read()` and `set`.
  - `Character` converts from a character literal and from a `Scalar`, and
    compares with a literal.
  - `List` has `first`, `last`, `contains`, `index_of`, `clear`, `reverse`,
    `sort` (by `<`) and `sort_by`. Both sorts are stable, and move the
    elements without copying them.
  - `Range.iterator()` gives an `Iterator[Int]`.
  - `Testing.fail_with(message)` fails a test.
  - `MemoryView` is in `Standard`, no longer in `Standard.Memory`.
- **Why.** Each was a workaround in the book.
- **Tests.** `tests/standard/src/Collections/list/list_searching.lilac`,
  `values.lilac`, `Numbers/parse.lilac`, `Collections/range.lilac`.


## Equality and hashing through the parts

- **What.**
  - `List`, `Map` and `Set` have an `@eql` over what they hold, and `List` a
    `hash`.
  - `Hash.hash_of[T](value)` is how a `Map` finds a key: the type's `hash`,
    else its bits when `==` compares bits, else a compile error.
    `Hash.mix` joins the hashes of several parts.
  - The `@eql`s of `String` and `Character` take `readonly` operands, so
    comparing long text no longer copies it.
- **Why.** `==` on a structure holding a `String` compared where the text
  was kept, and a `Map` missed a key whose `@eql` mixed its operands.
- **Tests.** `tests/standard/src/Equality/equality.lilac`.


## Float `==` is IEEE equality

- **What.** `==` on `Float16`, `Float32` and `Float64` is what `equals` was:
  `0.0 == -0.0`, and a `NaN` equals nothing. `equals` is gone, and
  `@mem_eql` compares the bits. The floats have a `hash`, so they are still
  `Map` keys. A `NaN` key panics in Debug.
- **Why.** `x == 0.0` was false for the `-0.0` that `-speed` gives at rest.
- **Tests.** `tests/standard/src/Floats/comparison.lilac`,
  `tests/run/nan_map_key_panics.lilac`.


## `Standard.Random`

- **What.** `Random`, a wyrand generator: `new` (seeded by the operating
  system), `seeded(seed)` (the same numbers every time), `next`,
  `int_in(range)`, `float`, `bool`, `shuffle`, `pick`, and
  `Random.int(from, to)` over a generator the program shares.
- **Why.** The book's guessing game filled a `Uint` through `ref unknown`
  and took a remainder, which is also slightly uneven.
- **Tests.** `tests/standard/src/Random/random.lilac`.


## Command-line arguments

- **What.** `Process.arguments()` is the program's arguments as a
  `List[String]`, without its name, which is `Process.program_name()`.
  `Process.split_command_line` splits a Windows command line as
  `CommandLineToArgvW` does. `Os` has `command_line_length` and
  `read_command_line` under it.
- **Why.** The book's search tool had to ask its questions.
- **Tests.** `tests/standard/src/Process/arguments.lilac` (a table made with
  Windows' own function), `tests/run/process_arguments*.lilac`.


## Case mapping

- **What.** `String.lowercased`, `uppercased` and `case_folded` are
  Unicode's full mappings: `ß` gives `SS`, and a `Σ` that ends a word gives
  `ς`. `Scalar.to_lowercase` and `to_uppercase` are the one-scalar ones.
  `Unicode.map_case` is under them. None follows a language's own rules.
- **Why.** The book's search tool wrote its own, for A to Z only.
- **Tests.** `tests/standard/src/Strings/case.lilac`, and every scalar in
  `crates/lilac-cli/tests/unicode.rs`.


## Empty collections in a global

- **What.** `List.new`, `Map.new` and `Set.new` allocate nothing and are
  constant, and so is `String.EMPTY`, so
  `Sync.Mutex[List[T]].new(List[T].new())` can start a global. They look up
  the default allocator when they first grow. `Memory.empty` and
  `Memory.empty_like` are under them.
- **Why.** Shared state needed an `Optional` set up on first use. `new` also
  allocated a header (and a map its 16 buckets) for a list never filled.
- **Tests.** `tests/standard/src/Collections/empty_globals.lilac`.


## Tests that expect a panic

- **What.** `Testing.expect_panic(message)`: the test passes when it then
  panics with exactly `message`.
- **Why.** A panic could only be checked by a run test of the compiler's.
- **Tests.** `crates/lilac-cli/tests/testing.rs`,
  `tests/standard/src/Collections/panics.lilac`.


## Conditions are `Bool`

- **What.** `@condition: alias Bool`, beside `Bool`: `not`, `and`, `or`, `!=`
  and a built-in `==` give a `Bool` as a value.
- **Why.** `$"{not x}"` printed `1`, where `$"{x}"` printed `true`.
- **Tests.** `tests/language/src/condition_values`.


## Functions that never return

- **What.** `Process.exit`, `Os.exit`, the `@exit` hook, `C.exit`,
  `Windows.ExitProcess`, macOS's `exit`, `_exit` and `abort`, and
  `Testing.fail_with` have the out `never`.
- **Why.** A guard that exits needed a `return` after it.
- **Tests.** `tests/language/src/never_returns`.


## Standard says what it links

- **What.** `lib/Standard/lilac.toml` names the system library of each
  namespace's `extern`s (`[imports]`). `WaitOnAddress` and the wakes moved
  to `Os.Windows.Synchronization`, and `ProcessPrng` to
  `Os.Windows.BcryptPrimitives`, one namespace per DLL.
- **Why.** The link stubs in `toolchain/` listed Standard's functions by
  hand, so another library calling one more system function did not link.
- **Tests.** `crates/lilac-cli/tests/{sync_link,terminal_link,numeric_link}.rs`,
  `tests/run/library_imports.lilac`.


## An empty `Memory` points at nothing

- **What.** A `Memory` that has allocated nothing holds the address 0,
  where it pointed at `empty_block`, a global; its header keeps only the
  allocator, and its elements are found at a fixed offset from the block.
  `Terminal.Control` keeps its final byte instead of a literal. The docs
  of `Allocator`, `Writer`, `Reader`, `Formatter`, `Gathered` and
  `CString.literal` say that they point into the code that made them.
- **Why.** A shared library's empty `List` pointed into the library, and
  dangled once it was unloaded (`docs/roadmap-done.md` 7.2).
- **Tests.** `crates/lilac-cli/tests/shared_library.rs`
  (`an_empty_list_outlives_its_library`); `bench/list` measures `add`,
  `get`, `read` and views, none slower.


## A library uses the program's runtime

- **What.** `Runtime.load` loads a shared library and gives a move-only
  `Library` (`find`, `is_loaded`, `unload`; dropping it unloads), with
  `LoadError`. `Runtime` defines the `@connect` and `@disconnect` hooks a
  library build exports, so a library loaded this way uses the program's
  default allocator, standard output and exit hooks without asking.
  Underneath: `Os.LibraryHandle`, `load_library`, `find_symbol` and
  `unload_library`; `Io.SharedStreams`, `shared_streams`, `use_streams`,
  `uses_streams` and `stop_using_streams` (the raw pieces the hooks use),
  which the standard output functions, `at_exit`, `run_exit_hooks` and
  `flush_standard` forward to; `Io.remove_exit_hook`; `Os.thread_count`,
  the threads spawned and not yet joined.
- **Why.** A shared library had its own allocator, standard output and
  exit hooks, so its lines mixed with the program's and a panic in it left
  the terminal as it was (`docs/roadmap-done.md` 7.3). Connecting by hand was
  one more thing every library and program had to remember, so loading
  does it.
- **Tests.** `crates/lilac-cli/tests/shared_library.rs`
  (`a_library_uses_the_program_runtime`,
  `a_panic_in_a_library_ends_the_program_cleanly`,
  `a_library_built_differently_is_refused`,
  `unloading_with_a_thread_running_panics`); `tests/standard`'s `Io` (`a
  removed exit hook does not run`) and `Sync.threads`.


## Allocators hand out owners; arenas count

- **What.** `ArenaAllocator` takes a lock and counts its live
  allocations; `reset`, and dropping it, panic while any is alive (a
  Debug build names where each was made), and `unsafe_reset` skips the
  check. Its lock, count and blocks live on its own pages, and
  `allocator()` is its `Allocator`, so the arena may move while lists
  made from it live; it has no `ALLOCATOR_TABLE` (`Allocator.from` would
  point at the handle) and gained `get_live`. `LocalArena` is the
  unlocked arena, with no `Allocator`. The typed calls on `Allocator` and
  every allocator are renamed `unsafe_create`, `unsafe_destroy`,
  `unsafe_free`, `unsafe_allocate`, `unsafe_reallocate` and
  `unsafe_deallocate`. `AllocatorTable` says each function must be safe
  from any thread. `Memory[T]` is move-only and frees its block when it
  drops (`free` now also empties it), so `List` and `Map` no longer free
  it themselves.
- **Why.** A `List` made in an arena had two owners: the arena's `reset`
  wiped the header the list frees through, and the list then called
  through it (`docs/memory-safety-plan.md`, "Allocators and arenas";
  `docs/roadmap-done.md` 9.2). An error beats a crash or a leak. A copied
  `Memory` freed its block twice.
- **Tests.** `tests/standard`'s `Heap.arena_counts` (the count, `reset`,
  a moved arena, frees from other threads) and `Heap.arena_allocator`
  (now over `LocalArena`, the blocks both share); `tests/run/arena_reset_alive`
  and `_release`. `bench/arena` measures it: an allocation and its free
  through an `Allocator` take 11.0 ns, 7.8 before the lock and count,
  against `GeneralAllocator`'s 17.2.


## Stored references are `unsafe ref`; guards are scoped

- **What.** Every reference a `Standard` structure keeps is `unsafe
  ref`: `Box`, `Shared`, `Weak`, `Memory`'s block, `SharedMemory`,
  `WeakMemory`, `UnsafeSlice`, `KeyValue`, `CPointer`, `CString`, the
  arenas' and `GeneralAllocator`'s blocks, `Heap`'s private `Link`, the
  `Allocator`, `Writer` and `Reader` tables, and `Os.Windows`'
  `STARTUPINFOW` pointers. `MutexGuard`, `ReentrantMutexGuard`,
  `ByteListWriter`, `StringWriter` and `Padded` are scoped structures: a
  guard or writer lives in locals and parameters, never in a field.
- **Why.** Rule 1 of `docs/memory-safety-plan.md`: an ordinary
  structure's `ref` field is `E072` (`docs/roadmap-done.md` 9.3). A guard
  kept in a structure could outlive its mutex.
- **Tests.** The whole `tests/standard` project; `tests/run/FAILS_stored_ref`
  and `tests/language`'s `unsafe_refs` for the rule.


## `Standard` says what may cross threads

- **What.** `Box`, `Memory` (so `List`, `Map`, `Set` and `String`),
  `Shared`, `Weak`, `Allocator`, `ArenaAllocator`, `LocalArena` and
  `GeneralAllocator` declare `@sendable` and `@shareable`; a `Mutex[T]`
  and a `ReentrantMutex[T]` are shareable when `T` is sendable, and their
  guards are never sendable. `Shared[T]` can be sent only over a type
  that synchronizes itself, which says so with the constant
  `IS_SYNCHRONIZED: Bool => true` (the locks, `Condvar` and the atomics
  do). `lock`, `try_lock`, `lock_timeout`, `unlock`, the atomics' changes,
  `Condvar`'s waits and wakes and `Os`'s `wait_on_address`/`wake_*` take
  `readonly`, so a lock or an atomic reached through a `readonly` can be
  used. Nothing that compiled stops compiling: only
  `@require_sendable`/`@require_shareable` refuse a type, and `Standard`
  calls neither before `Standard.Threads` (`docs/roadmap-done.md` 9.6).
- **Why.** `docs/roadmap-done.md` 9.5: two threads that change one value must
  take turns, and the error has to say how.
- **Tests.** `tests/standard`'s `Sync.thread_safety`, `tests/language`'s
  `thread_safety`, `tests/run/FAILS_send_*` and `FAILS_thread_hook_shape`.


## `Standard.Threads`

- **What.** A new namespace: `Thread[T]`, `ThreadGroup[T]`,
  `ScopedThread[T]`, `ScopedThreadGroup[T]`, `ThreadOptions`, `ThreadId`,
  `current_id`, `sleep` (in milliseconds), `available_parallelism` and
  `join_finished`. A thread runs a job, a structure with a `run`, and
  `join` hands it back. Unloading a shared library first joins its
  detached threads that have finished.
- **Why.** `Os.spawn` takes a `ref unknown` and checks nothing
  (`docs/roadmap-done.md` 9.6). The two groups are beside the plan: a scoped
  handle cannot go in a `List`, so many borrowing threads need one, and
  the owning one is its twin.
- **Tests.** `tests/standard`'s `Threads`; `tests/run/FAILS_thread_*`;
  `crates/lilac-cli/tests/loans.rs`; `sync_link.rs` on all six native
  targets; the book's chapter 16.


## Channels and the rest of `Standard.Sync`

- **What.** `Channel[T]` with `Sender[T]` and `Receiver[T]`, `WaitGroup`,
  `Barrier`, `Once`, `Lazy[T]`, an atomic for each of the ten integer types
  (generated by `scripts/numeric_types.pl`, `AtomicInt` now too, with its
  functions unchanged) and `MemoryOrder` for their `_with` functions.
- **Why.** `docs/roadmap-done.md` 9.7: a channel is the simplest way for threads
  to work together, and a `Lazy` global needs no setup call to forget.
- **Tests.** `tests/standard`'s `Sync.channel`, `Sync.once`, `Sync.groups`
  and `Sync.atomics`; `crates/lilac-cli/tests/channel_model.rs`;
  `sync_link.rs`; the book's chapter 16.


## `GeneralAllocator` in shards

- **What.** In Release it is 16 shards, each with a lock and size classes
  of its own; a thread uses one no other does while there is one. Its
  functions are unchanged. Debug keeps one shard and every check. Memory
  is zeroed outside the locks.
- **Why.** `docs/roadmap-done.md` 9.8: threads that allocated at once spent
  their time waiting for its one lock.
- **Tests.** `tests/standard`'s `Heap.general_allocator_handoff` (memory
  freed on another thread is used again) and `general_allocator_threads`;
  `bench/threads` measures it.


## A Debug build notices a deadlock

- **What.** When every thread waits for another with no time limit, for two
  seconds, a Debug build panics. `Os.expect_outside_threads` turns it off
  for a program whose waits a foreign thread may end; one with an `export`
  has it off already.
- **Why.** Joining a thread that waits for your own channel sender hangs,
  silently, and is easy to write (`docs/roadmap-done.md` 9.8).
- **Tests.** `tests/run/deadlock_*`.


## `lent` is `ref`

- **What.** `iterator`, `writer`, `reader`, `allocator` and the other methods
  written `self: ref T` take the bare `self`, which now means the same. No
  signature takes `lent`. Calls are unchanged.
- **Why.** `docs/roadmap-done.md` 9.9: every `ref` parameter lends for the call.
- **Tests.** `crates/lilac-cli/tests/references.rs`;
  `tests/language`'s `ref_parameters`.


## `Pool` and `Handle`

- **What.** `Collections.Pool[T]` keeps values that a `Handle[T]` finds: an
  index and a generation, so a handle to a removed value finds nothing, even
  when its place is used again. `add`, `get`, `read`, `contains`, `remove`,
  `take`, `clear`, `get_count`, `iterator` (of `PoolItem`s).
- **Why.** `docs/roadmap-done.md` 9.11: a structure cannot hold a `ref`, and game
  entities, graphs and parents have to point at each other.
- **Tests.** `tests/standard`'s `Collections.pool`; the book's chapter 8.


## `Optional.get` moves

- **What.** `get` moves the value out of the optional it was given; it copied
  it and dropped the original.
- **Why.** The copy ran `@on_copy` for nothing.
- **Tests.** `tests/standard`'s `Collections.pool` counts the copies.


## `Shared` notices a change under a reference

- **What.** `Shared` has the access hooks `@on_borrow`, `@on_borrow_end` and
  `@on_change`: growing or replacing something in the value through one
  handle, while a reference into it made through another is in use, panics.
  `SharedData` has one count more. No call changes.
- **Why.** `docs/roadmap-done.md` 9.11: the reference would point at freed memory,
  and only the running program knows that two handles are one value.
- **Tests.** `tests/standard`'s `Memory.shared_access`.


## Writers, readers and formatters are scoped

- **What.** `Writer`, `Reader`, `BufferedWriter`, `BufferedReader` and
  `Formatter` are scoped structures: locals, parameters and outs hold one, a
  field, a list or a global does not (`E072`), and one never outlives its
  target (`E080`). `SharedStreams.output` is a function that gives the writer.
- **Why.** `docs/roadmap-done.md` 9.13: each hid an address behind a safe call.
- **Tests.** `crates/lilac-cli/tests/stays.rs`; `tests/standard`'s `Io`.


## `GeneralAllocator` may move, and panics when dropped in use

- **What.** Its state is on its own pages and `allocator()` points there.
  Dropping it while anything it gave out is in use panics. `keep_forever`
  gives an `Allocator` for the rest of the program. It has no
  `ALLOCATOR_TABLE` any more. `Allocator.from`, `over` and `from_raw` are
  `unsafe_from`, `unsafe_over` and `unsafe_from_raw`.
- **Why.** `docs/roadmap-done.md` 9.13: a list could outlive the allocator, or the
  allocator move away from under it, and point at nothing.
- **Tests.** `tests/standard`'s `Heap.general_allocator_moves`;
  `tests/run/general_allocator_dropped_in_use`.


## Threads have names, and thread ids are asked for once

- **What.** `Threads.set_name(name)` names the calling thread,
  `current_name()` reads it, `ThreadOptions.with_name(name)` starts one named,
  and a panic there says `panic in thread "name": `. `ThreadOptions` has a new
  field, `name`. `Os.current_thread_id` keeps its answer in a `thread_local`.
  A library's threads have their whole name in the program that loaded it too (`shared_names`,
  `use_names`, `stop_using_names`, which `Runtime` calls): Linux keeps only 15 bytes of one.
- **Why.** `docs/roadmap-done.md` 9.14.
- **Tests.** `tests/standard`'s `Threads.thread_locals`;
  `tests/run/panic_in_named_thread`.


## The exit hooks are behind one `Mutex`

- **What.** `Io.run_exit_hooks` takes each hook off the list under the lock and
  runs it without. Nothing in the interface changed. `Os.spawn_with` says
  `@starts_thread`, so every thread's code is checked for `E103`.
- **Why.** `docs/roadmap-done.md` 9.15. The check found it: the list was read after
  its lock was let go, so an `at_exit` on another thread could change it.
- **Tests.** `tests/standard`'s `Io.exit_hooks`;
  `crates/lilac-cli/tests/globals.rs`.


## Linux's system calls and threads are assembly functions

- **What.** `Os.Linux.system_call(number, a, b, c, d, e, f)` and
  `Os.Linux.clone_thread(...)` replace the compiler's `@linux_syscall` and
  `@linux_thread_clone`. `Os.spawn` lays a thread's `thread_local` memory out
  with `@thread_local_size` and `@thread_local_setup`. Nothing a program using
  `Os`, `Threads` or `Sync` sees has changed.
- **Why.** `docs/roadmap-done.md` stage 12: the compiler favours no operating system.
- **Tests.** Every run test on Linux; `tests/standard`'s `Sync` and
  `Threads.thread_locals`; `crates/lilac-cli/tests/sync_link.rs`.


## `as` between any two number types

- **What.** 113 `@cast` hooks, one for each pair of number types with no exact
  `@conversion`: `count as Uint8`, `price as Int`, `x as Float32`. Each is the
  method it calls (`to_uint8_wrapping`, `to_int_truncated`,
  `to_float32_rounded`), which all stay. Every conversion between numbers has
  a doc, which the editor shows on `as`.
- **Why.** `docs/roadmap-done.md` 13.7: whoever writes a cast expects to lose
  something.
- **Tests.** `tests/standard`'s `Numbers.casts`, one check per cast.


## Folders, and what is at a path

- **What.** `Io.list_folder`, `create_folder`, `remove_folder`, `rename`,
  `path_info` and `exists`, with `FolderEntry`, `PathInfo` and `PathKind`. Below
  them, `Os.open_folder`, `next_entry` and `close_folder`, and an `Os` function for
  each of the others.
- **Why.** `docs/roadmap-done.md` 14.1, `docs/files-plan.md`. Only SDL gave these
  before.
- **Tests.** `tests/standard`'s `Io` folder tests, and the search tool in the
  book's chapter 12.


## What kind of character it is, and text without regard to case

- **What.** `Scalar` and `Character` have `is_letter`, `is_digit`, `digit_value`,
  `is_number`, `is_whitespace`, `is_punctuation`, `is_symbol`, `is_uppercase` and
  `is_lowercase`; `Scalar` a `general_category` (`Unicode.GeneralCategory`);
  `Character` an `uppercased` and `lowercased`. `String` has
  `equals_ignoring_case`, `contains_ignoring_case` and `find_ignoring_case`.
- **Why.** `docs/roadmap-done.md` 14.2, `docs/string-plan.md` phase 6.
- **Tests.** `tests/standard`'s `Strings.properties`, and every scalar in
  `crates/lilac-cli/tests/unicode.rs`.


## UTF-16, and text from C

- **What.** `String.utf16()` (a `StringUtf16View`), `String.from_utf16` and
  `from_utf16_lossy`, and below them `Unicode.encode_utf16`, `decode_utf16` and
  `utf16_length`. `CString.to_string()` copies C's text into a `String`.
- **Why.** `docs/roadmap-done.md` 14.3, `docs/string-plan.md` phase 7.
- **Tests.** `tests/standard`'s `Strings.utf16`, every scalar both ways.


## `Sync.RwLock` and `Sync.Semaphore`

- **What.** `RwLock[T]` has `read`, `write`, `try_read` and `try_write`, whose
  `ReadGuard` and `WriteGuard` unlock when they drop. `Semaphore` has `enter` and
  `try_enter`, whose `SemaphorePass` gives the place back when it drops.
- **Why.** `docs/roadmap-done.md` 14.4. Eight threads reading at once took a third of
  the time of a `Mutex` or less.
- **Tests.** `tests/standard`'s `Sync.rw_lock` and `Sync.semaphore`, and models
  over every interleaving in `crates/lilac-cli/tests/lock_models.rs`.


## `Threads.ThreadPool` and `Threads.parallel`

- **What.** `Threads.parallel(ref list).for_each(work)` has several threads work
  on a list, and `for_each_on(pool, work)` does it on a `ThreadPool`, which also
  runs single jobs (`start`).
- **Why.** `docs/roadmap-done.md` 14.5: eight times as fast on 16 threads for a
  million items.
- **Also.** `mutex.lock().value() += 1` now holds the lock for the whole addition.
  It used to unlock first, so additions could be lost.
- **Tests.** `tests/standard`'s `Threads.pool`, `tests/language`'s
  `kept_temporaries`, and the cases in `crates/lilac-cli/tests/references.rs`.


## Faster strings and copies

- **What.** No names changed. `String`'s `<`, `<=`, `>` and `>=` (and
  `Character`'s) take their operands by `readonly`, so comparing copies nothing.
  A `String` on the heap keeps its text in a `Memory[Byte]` rather than a `List`.
- **Why.** `docs/roadmap-done.md` 14.7, which has the numbers.
- **Also.** `UnsafeSlice.copy_to`, under every list's copy, is one memory copy
  when `@copies_bits(T)`. `List.add_slice` grows by doubling.
- **Tests.** `tests/standard`'s `Memory.byte_functions`, `tests/language`'s
  `memory_routines`, `tests/run/native_memory_compare`, and every scalar in
  `crates/lilac-cli/tests/unicode.rs`.

## Functions that take closures

- **What.** `List.sort_by`, `Sync.Once.run`, `ThreadPool.start` and
  `parallel(…).for_each`, `for_each_on` take any function (`function (…) …` or
  `scoped function (…) …`). `ref name` still works. New: `for_each_with_index` and
  `for_each_with_index_on`, in place of a `run` with an `index`.
- **What breaks.** `ThreadPool.start` and `for_each` took a structure with a `run`.
  Give them a closure, or name its method `@call`.
- **Why.** `docs/roadmap-done.md`, stage 20.
- **Tests.** `tests/language`'s `closures`, `crates/lilac-cli/tests/closures.rs`,
  and `tests/standard`'s `Threads.pool`.

## `Float`, and `Float.sin(x)`

- **What.** `Float` is an alias of `Float64`. What math writes as a function is one
  of the type's: `Float.sin(x)`, `Float32.sqrt(x)`, `Float.pow(x, y)`,
  `Float.atan2(y, x)`, `Float.log(x, base)`. What adjusts a number is still a
  method: `x.abs()`, `x.round()`, `x.min(y)`.
- **What breaks.** `x.sin()` and the rest are `E022`, which names the new spelling.
- **Why.** `docs/roadmap-done.md`, 15.2.
- **Tests.** `crates/lilac-cli/tests/math.rs`, `tests/standard`'s `Floats`.

## Quick math

- **What.** No names or results changed. `Float.sin(x)` and the rest are 10 to 130
  times quicker, and `Float32`'s 20 to 600: each tries a short way first, and falls
  back on the exact one when the last digit is in doubt.
- **Why.** `docs/roadmap-done.md`, 15.5 and 15.6.
- **Tests.** `crates/lilac-cli/tests/math.rs`, `bench/math`.

## `+=` copies nothing

- **What.** `x += y` works on the value in `x` itself, wherever that is. No names or
  results changed. `self.text += line` in a loop is no longer slow, so there is no
  need for `self.text.add(line)` there.
- **Why.** `docs/roadmap-done.md`, 13.6.
- **Tests.** `tests/language`'s `compound_in_place`.

## `Standard.Simd`

- **What.** `Float32x4` and seven more, vectors of numbers with the operators of the
  numbers themselves, and their masks (`Mask32x4`). `WideFloat32` is the one that
  fills this build's registers.
  `Float32x4.sin(x)`, `exp`, `ln`, `pow`, `atan2` and more give each lane exactly what
  the `Float32` function does.
- **Also.** Beside a value of another type, a number written in the code takes the
  type an operator wants there: `position * 2.0` needs only a `@mul` of a
  `Position` and a `Float32`.
- **Why.** `docs/roadmap-done.md`, 16.3 and 16.4.
- **Tests.** `tests/standard`'s `Simd`, `bench/simd`, `tests/language`'s `literal_operands`.

## A view's elements in place

- **What.** `MemoryView`'s `next`, `next_back`, `first` and `last` hand back a
  `readonly T`. `loop if view.next() -> line: readonly String` copies nothing, and
  `-> line: String` is a copy of each, as before. A view also walks what cannot be
  copied.
- **Why.** `docs/roadmap-done.md`, 21.2. A loop over a million strings copied them all.
- **Tests.** `tests/standard`'s `Memory.memory_view`, `crates/lilac-cli/tests/stays.rs`.

## Overflow checks are a setting

- **What.** The integer operators, and the shifts and bit positions of `Bits32` and the
  like, panic by `@builtin.Build.overflow_checks` in place of the mode. It is on in
  Debug and off in Release as before, unless `build.overflow-checks` or
  `--overflow-checks=` says otherwise. The named operations (`wrapping_add`, ...) never
  change.
- **Why.** `docs/roadmap-done.md`, 21.3.
- **Tests.** `tests/run`'s `integer_overflow_*`.

## `release-unsafe`

- **What.** A panic that only a mistake in the program leads to, such as an index past
  a list's end, is a `@check_failed`. It panics as before in every mode but
  `release-unsafe`, which leaves the check out. `Testing.expect_check_failed` is
  `expect_panic` for those.
- **Also.** `List.sort` leaves runs alone that are in order already, and merges without
  a branch on which comes first: 20,000 numbers take 39% less time in random order, and
  about half when they were sorted.
- **Why.** `docs/roadmap-done.md`, 21.9.
- **Tests.** `tests/standard` in that mode, `tests/run`'s `release_unsafe`.

## Overflow panics in Release too

- **What.** `+`, `-`, `*`, negation and the shifts of `Bits32` and the like panic on
  overflow in every mode but `release-unsafe`. They wrapped in Release until 2026-12-27.
  `build.overflow-checks = false` brings that back, and `wrapping_add` and the others
  say it for one place.
- **Why.** `docs/roadmap-done.md`, 21.10: a program does the same in Debug and Release.
- **Tests.** `tests/run`'s `integer_overflow_*`.

## `Array[T, N]`

- **What.** `Standard.Collections.Array`: `N` elements in place, with no heap. `filled(value)`
  and `from(make)` make one, `get`, `read`, `first`, `last`, `view`, `sort`, `sort_by`, `contains`,
  `index_of`, `reverse` and `hash` are `List`'s, and `fill` sets every element. A constant index past
  the end is an error when compiling. `Simd` loads from its views.
- **Elements with hooks**, such as `Array[String, 3]`, are copied and dropped one by one.
- **Why.** `docs/generic-values-plan.md`: `@array` is storage, with nothing to use it by.
- **Tests.** `tests/standard`'s `Collections.array`.

## Values in braces

- **What.** `Array[Int, 3] { 1, 2, 3 }`, `List[String] { "Ada", "Grace" }`, `Set[Int] { 1, 2 }`
  and `Map[String, Int] { .of("Ada", 36), .of("Grace", 45) }`, by the hook `@from_values`,
  which any type may have.
- **Also.** `MapEntry`, a key and its value. The `KeyValue` a map's walk gives points into the
  map, so it can't be listed.
- **Why.** `docs/generic-values-plan.md`, step 4.
- **Tests.** `tests/standard`'s `Collections.listed`.

## `Standard.Math`: vectors

- **What.** `Vector2`, `Vector3` and `Vector4` of `Float32`, and the `Int` and `Uint` ones,
  which were Waffle's. New are `-v`, the constants (`Vector2.ZERO` for `Vector2.zero()`),
  `cross`, `distance`, `normalized`, `lerp`, `move_toward`, `rotated` and the rest of a
  vector's usual functions, `v.with_z(z)`, `v.xy()`, `v as Vector2Int`, and `hash`, so a
  `Vector2Int` can be a `Map`'s key.
- **Also.** `length`, `distance` and `normalized` work in 64 bits, so they are right for tiny
  and huge vectors too. `normalized` of `ZERO` is `ZERO`; it never gives a NaN.
- **Why.** `docs/math-types-plan.md`, step 1.
- **Tests.** `tests/standard`'s `Math`, `bench/math-types`.

## Numbers that move

- **What.** `move_toward`, `wrap`, `lerp_angle` and `approach` on `Float32` and `Float64`
  (`approach` on the `Float32` vectors too), `Easing` with six curves each way, and
  `Random`'s `in_circle`, `on_circle`, `in_sphere` and `on_sphere`.
- **Why.** `docs/math-types-plan.md`, step 2. `lerp` by a fixed share each frame, the usual
  way to follow something, goes faster at 144 frames a second than at 30. `approach` doesn't.
- **Tests.** `tests/standard`'s `Math.movement`.

## `Standard.Math`: matrices

- **What.** `Matrix2`, `Matrix3` and `Matrix4`, column by column, with `matrix * vector`,
  `parent * child`, `transposed`, `determinant` and `inverse`, which fails when there is none.
  `Matrix4` makes `translation`, `scale`, cameras and lenses. Which way a camera looks is in
  the name: `perspective_right_handed`, `perspective_left_handed`.
- **Also.** `Matrix4 * Matrix4` works on four numbers at once and takes 3 ns. Inverses are worked
  out in 64 bits. A function that makes a matrix is a constant; a product isn't.
- **Why.** `docs/math-types-plan.md`, step 3.
- **Tests.** `tests/standard`'s `Math.matrices`, `bench/math-types`.

## `Standard.Math`: rotations and transforms

- **What.** `Quaternion`, a turn in space, made from an axis and an angle, three angles, two
  directions or where to look, and `slerp` between two. `Transform2D` and `Transform3D`: a
  position and where the axes point, made from a position, a rotation and a scale.
- **Also.** A transform's `lerp` turns the short way and keeps its size. `to_parts` gives the
  rotation and scale back, and fails where a turned part of something stretched is skewed.
- **Why.** `docs/math-types-plan.md`, step 4.
- **Tests.** `tests/standard`'s `Math.turns`.

## `Standard.Math`: shapes

- **What.** `Rect`, `RectInt` and `Bounds3D` by two corners, `Circle`, `Sphere`, `Plane`, `Ray2D`
  and `Ray3D`, and `Frustum`, what a camera sees. `contains`, `overlaps`, `intersection`, and a
  ray's `hit_rect`, `hit_circle`, `hit_sphere`, `hit_bounds` and `hit_plane`, which give the
  distance or fail. `Random.in_rect`.
- **Also.** A `Rect` has its low sides and not its high ones, so a point on the line between two
  is in one of them. Waffle's world `Rect` had all four.
- **Why.** `docs/math-types-plan.md`, step 5.
- **Tests.** `tests/standard`'s `Math.shapes`.

## `Standard.Bytes` and `Standard.Json`

- **What.** `ByteWriter`, `ByteReader`, `ByteStream` and `ByteError`; `JsonWriter`, `JsonReader`, `JsonStream`, `JsonValue`,
  `JsonObject`, `JsonNumber` and `JsonError`.
- **Renamed** (`lilac fix` follows it). `Io.ByteReader`, a `Reader` over bytes in memory, is `Io.MemoryReader`, since a file often uses
  both namespaces.
- **Fixed.** A number with more than 780 digits before the point was read ten times too large.
- **Also.** `Float32` and `Float64` with at most three digits after the point are written, and ones of up to 7 and 15 digits are read,
  without large integers. The digits are the same.
- **Why.** `docs/roadmap-done.md`, 30.3: `save` and `load` for any type (30.4) and the profiler (33) stand on them.
- **Tests.** `tests/standard`'s `Bytes`, `Json` and `Floats.short`, `bench/saving`.

## A container has a `@format` only when what it holds has one

- **What.** The `@format` of `Optional`, `Result`, `Array`, `MemoryView` and `UnsafeSlice` is there
  only for elements that have one, so `@has_hook(@format, ...)` is right about them. It said yes for an
  `Optional[File]`, and writing one was then an error.
- **Also.** Writing an `Optional` or a `Result` no longer copies what it holds, so one of what only moves can be written. A `@format`
  that takes a plain `self` could change it, and still gets a copy.
- **Why.** `docs/roadmap-done.md`, 32.6: a `@note` is given values of every type, and asks first.
- **Tests.** `tests/standard`'s `Optional`, and `tests/language` with every file noted (`crates/lilac-cli/tests/notes.rs`).

## Which system calls don't count for a test

- **What.** `lilac.toml`'s `[test]` lists the functions of `Standard` that call the system but give a
  test the same answer every time: taking pages, writing, ending the program and locks. `lilac test`
  may skip a test that uses nothing else of the system.
- **Also.** `Testing.run` turns the standard streams' colors off for `lilac test`, so `FORCE_COLOR`
  no longer changes what a test prints.
- **Not in it.** Clocks, the environment, random bytes, processes,
  terminals' sizes, and starting threads: a test that uses one always runs.
- **Why.** Roadmap 23.1.
- **Tests.** `crates/lilac-cli/tests/skipped_tests.rs`.

## Files that a test reads

- **What.** Under `lilac test`, the functions for files and folders say what they look at, so a test that reads files is
  skipped while those are as they were. `Os.path_kind` is new: what is at a path, without its size and times.
- **Why.** Roadmap 23.4, `docs/files-tests-read-plan.md`.
- **Tests.** `crates/lilac-cli/tests/files_tests_read.rs`.

## `Standard.Saving`: any type saves itself

- **What.** `Json.save`, `save_indented`, `save_to`, `load`, `load_bytes`, `load_from`, and `Bytes.save`, `save_to`, `load`, `load_from`.
  They take a value of any type, with nothing written for it. In `Standard.Saving`: `Saver` and `Loader`, which a type with private fields
  gets in its methods `save` and `load`; `LoadError` and `LoadProblem`; `SaverTable` and `LoaderTable` for another format.
- **In the types.** Numbers, `Bool`, `Bits8` to `Bits64`, `Scalar`, `Character`, `String`, `Optional`, `Box`, `List`, `Array`, `Map` and `Set`
  have the methods `save` and `load`. Those of `Shared` and `Weak` are errors that say what to do.
- **Also.** `JsonReader.int64` and `uint64`, `JsonWriter.int64` and `uint64`.
- **Why.** `docs/saving-plan.md`, part 2.
- **Tests.** `tests/standard`'s `Saving`, `tests/run/FAILS_save_*`, `bench/saving`.

## `Box` compares what it holds

- **Fixed.** `Box` has an `==` that compares what is in it. Two boxes were equal only when they were the same one, and so was
  whatever had one in it. A test with made-up inputs (23.2) found that.
- **Tests.** `tests/standard`'s `Equality`.

## A space that carries a mark is no whitespace

- **Changed.** The first block of an arena has a little less room for the program: 16 to 24 bytes.
  `" \u{301}"`. They took both away before.
- **Tests.** `tests/standard`'s `Strings`.

## Turns are exact where two directions are nearly on one line

- **Fixed.** `Quaternion.between` was off by 0.0002 where they were 0.001 short of opposite, and by a whole degree at 0.00001. Now it is
  0.0000004 at most everywhere. `Quaternion.look_along` and `Matrix4`'s ways to look at something had the same with `up`. A test with
  made-up inputs (23.2) led to it.
- **Also.** `to_yaw_pitch_roll` says how far off it may be close to straight up and down.
- **Tests.** `tests/standard`'s `Math`.

## `Testing.for_any`: tests with made-up inputs

- **What.** `for_any`, `for_any_from`, `MadeUp` and `set_input_count` in `Standard.Testing`.
- **Inside.** `Os.unsafe_spawn_in_turn` starts a thread that has its turn while its starter waits.
- **Why.** Roadmap 23.2, `docs/made-up-inputs-plan.md`.
- **Tests.** `tests/standard`'s `MadeUp` and `Math`, `crates/lilac-cli/tests/made_up_inputs.rs`.

## `Standard.Archive`: bytes that outlive a change

- **What.** `Archive.save`, `save_to`, `load` and `load_from`, beside those of `Bytes` and `Json`. A type may have other fields when it is loaded.
- **Also.** `Loader.renamed(old, new)` for a field or variant with another name now, in every format but `Bytes`. `ByteReader.seek`.
- **Fixed.** `Bytes.save` panicked for an either with a `save` of its own.
- **Why.** `docs/saving-plan.md`, part 3.
- **Tests.** `tests/standard`'s `Saving/archive`, `bench/saving`.

## Floats are written and read without large integers

- **What.** `{x}`, `x.fixed(2)`, `x.scientific(4)` and `parse` give the same text and the same numbers as before, sooner. Nothing has a new name.
- **How.** `lib/Standard/float_decimal.lilac`, with a table of 840 bytes. `docs/math-plan.md`, phase 6, has what it was chosen from.
- **Tests.** `float_format_differential.rs` with `tools/math-reference/hard_floats.txt`, `tests/standard`'s `Floats`, `bench/floats`.

## A calculation that has no answer panics in Debug

- **What.** `0.0 / 0.0`, `infinity - infinity`, `Float.sqrt(-1.0)`, `Float.ln(-1.0)` and the other operations that make a NaN from numbers
  panic and say so. A NaN that goes in still comes out, and Release gives NaNs as before. `build.nan-checks` or `--nan-checks=` says otherwise.
- **Changed.** `ulp` and `fract` of an infinity are among them. `move_toward` from an infinity to the same one is that infinity; it was a NaN.
- **Not.** The vectors of `Standard.Simd`, whose lanes are worked out before a program picks among them.
- **Why.** Roadmap stage 34, `docs/nan-checks-plan.md`.
- **Tests.** `tests/standard`'s `Floats/nan_checks` and `Simd`, `tests/run/nan_checks_*` and `FAILS_nan_constant`.

## `lilac profile`

- **What.** A program that `lilac profile` builds records itself (`Runtime/profiled.lilac`). No other program has anything of it. A saved profile also says how long the
  program had a core, by the system's count (`ProgramFacts.worked`).
- **In `Standard.Os`.** `hold_interrupts` and `take_interrupt` keep Ctrl+C from ending a program. `process_work` and `counts_work_in_ticks` say how long it has worked.
- **In `Profile`.** `Comparison`, `Changes`, `FunctionChange`, `Change`, `Difference` and `NOT_YOURS`, and `FunctionTimes.of_folder`, `FunctionTime.is_yours`, `with_others` and
  `is_whole_file`. `Advice.about_allocations`, `about_waits` and `about_work` say what looks like a leak, which lock keeps the threads from working, and when there are too few cores, and `Changes.taken` how much memory was taken.
- **In `Standard.Profiling`.** `AllocationSite.in_use_by_age`: from which quarter of the time that is which is still there. `AllocationSite.first`: when the place allocated first, one field more for whoever writes all of them out.
- **In `Profile`, later.** `Advice.has_too_many_threads` and `waits_much_for_cores`: a program is told to start fewer threads only when it alone wants more than all cores. `NameProblem.InSystem` is for those of macOS' own libraries that are no files. Universal files are read: `Symbols.load_build` takes the program with a given identity, and `read_identities` and `read_program` are below it.
- **Later.** `lilac profile` says how long the program worked without the profiler's own threads, and compares that. Of a program that mostly sleeps they were a fifth to a third of the number. `WorkReport.worked_without_profiler` and `SavedProfile.worked_without_profiler`
  give it, and `WorkReport.profiler` has the threads that wait for the end and save the profile too, which were listed as the program's.
- **Mended.** `take_interrupt` never saw Ctrl+C on macOS unless the main thread asked. A program that was started to ignore Ctrl+C, as a script's jobs in the background are, now goes on ignoring it
  after `hold_interrupts`. `lilac profile` starts no program after Ctrl+C, and ends one that began too late to notice it.
- **Fixed.** A program with raw keys (`Terminal.RawMode`) that had started a thread before got an `E103` in `Standard`'s own code.
- **Why.** Roadmap 33.6, `docs/profiling-plan.md`.
- **Tests.** `crates/lilac-cli/tests/profile_command.rs`, `tests/profile`'s `Telling/comparing`, `tests/standard`'s `Os/process_work`, `globals.rs`.

## A profile while the program runs

- **What.** `Profiling.allow_live()` lets other programs of the same user watch this one, for as long as its `LiveAccess` lives, and `Profiling.OwnView` is the same for a panel of the program's own. A program that `lilac profile` built and somebody
  starts by hand can always be watched.
- **In `Profile`.** `LiveConnection` (`open` with a process's number, `read`, `processes`), `LiveProcess`, `LiveError` (`.NoAnswer` is for a program that connects and then says nothing), `LiveProfile` and `MemoryMoment`. `SavedProfile` reads what came over the pipe too.
- **In `Profile`, later.** `LiveProfile.is_behind`: the program still has records that it hasn't sent, such as those from before somebody connected. `lilac profile --live=<program>` reads those before it stops, for at most two
  seconds, and says when that wasn't enough. When it was stopped right after it had begun, some were missing and nobody was told.
- **In `Standard.Os`.** `serve_pipe`, `wait_for_reader`, `refuse_readers`, `has_reader_left`, `end_reader`, `stop_serving`, `open_served_pipe`, `open_served` and `next_served`: a pipe that another program of the same user finds by a process's number.
  `unsafe_spawn_helper` and `join_helper`: a thread that counts for nothing. `process_path`: which program a process runs.
- **Changed.** `List.add_view` makes room for twice as many when it has to grow, as `add_slice` does. Many small ones copied everything each time.
- **Why.** Roadmap 33.7, `docs/profiling-plan.md`.
- **Tests.** `tests/profile`'s `Living`, `tests/standard`'s `Os/served_pipe` and `Memory/memory_view`, `tests/run/deadlock_while_watchable`, `shared_library.rs`.

## Views are added in one piece

- **What.** `List.add_view` copies elements without a hook as bytes, as `add_slice` and a list's own copy did already. And a list of what needs no drop isn't walked for it any more when it is cleared, shortened or dropped.
  Bytes that were 4.5 ns each are 0.03 now, 10,000 at once (`bench/list-views`). `String`s have a hook, and take as long as before.
- **Fixed.** `MemoryView.unsafe_slice` of an array's view took the array for a list, and read from anywhere: most often the program crashed.
- **Tests.** `tests/standard`'s `Memory/copying_views`.
