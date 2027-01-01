# 14. Building for real

So far we've built everything with plain `lilac build`. This chapter looks
at what that does, and at the settings you'll want when a program is ready
to share: faster builds of the finished program, smaller files, and
programs for other computers.

## Build modes

`lilac build` has four **modes**:

| Mode | Flag | For |
| --- | --- | --- |
| `debug` | (the default) | writing and testing the program |
| `release` | `--release` or `--mode=release` | the finished program, as fast as possible |
| `release-small` | `--mode=release-small` | the finished program, as small as possible |
| `release-unsafe` | `--mode=release-unsafe` | a finished program you're sure of, with its safety checks taken out |

A debug build compiles quickly (a large program is written on several
threads at once) and checks more while the program runs. A
release build takes longer to compile and makes a much faster program. To
see the difference in size, here's one small program built three ways:

```text
build/debug/modes.exe           272,896 bytes
build/release/modes.exe          45,568 bytes
build/release-small/modes.exe    39,936 bytes
```

To make a mode the project's default, set it in `lilac.toml`:

```toml
[build]
mode = "release"
```

A flag always wins over the file, for that one build.

## What debug mode checks

A few things behave differently between the modes.

### Overflow

Each number type has a range: an `Int8` holds -128 to 127. What happens
when arithmetic leaves the range?

```lilac,panics
using Standard
using Standard.Io

grow: function (value: Int8) Int8 => value + 100

main: function () nothing {
    small: Int8 = 100
    print_line($"wrapping_add: {small.wrapping_add(100)}")
    if small.checked_add(100) -> sum: Int8 {
        print_line($"checked_add: {sum}")
    } else {
        print_line("checked_add: overflow")
    }
    print_line($"saturating_add: {small.saturating_add(100)}")
    print_line($"+: {grow(small)}")
}
```

```text
wrapping_add: -56
checked_add: overflow
saturating_add: 127
panic: attempt to add with overflow
  at Standard.Int8.@add (Standard/int8.lilac:40:100)
  at grow (main.lilac:4:38)
  at main (main.lilac:15:22)
```

Plain `+` panics on overflow, in a release build too: a wrong number that nobody
notices does more harm than a program that stops where it went wrong. When you mean
something else, say so with a method:

- `wrapping_add` wraps around on purpose.
- `checked_add` fails on overflow, so you must handle it.
- `saturating_add` stops at the type's limit.
- `overflowing_add` gives the wrapped result and whether it overflowed.

Each has `subtract`, `multiply`, `negate` and `pow` versions too.

The checks cost a little. Most programs won't notice: a game measured with and
without them ran at the same speed. A busy loop over numbers may take up to a third
longer, and summing a long list took eight times as long, since the processor can add
several at once only when nothing has to be checked in between. In such a loop, use
`wrapping_add` where you know the sum fits.

To take the checks out of the whole program, build it with `--overflow-checks=off`, or
put `overflow-checks = false` under `[build]` in `lilac.toml`. The result then **wraps
around**: past 127 comes -128. That covers `+`, `-`, `*`, negation and the methods built
on them, and shifts past the end of a `Bits32` and the like.

### Calculations with no answer

`0.0 / 0.0` has no answer, and neither has the square root of -1. In release the
result is a **NaN**, "not a number", which is what your processor makes of it. A NaN is
trouble: every sum with one is a NaN too, and `<`, `>` and `==` with one are all `false`. So
what looks wrong in the end can be far from the mistake.

Debug stops where the NaN is made:

```lilac,panics
using Standard
using Standard.Io

average: function (total: Float, count: Float) mean: Float {
    mean = total / count
}

main: function () nothing {
    print_line($"three games: {average(12.0, 3.0)}")
    print_line($"no games: {average(0.0, 0.0)}")
}
```

```text
three games: 4
panic: 0.0 / 0.0 is not a number
  at Standard.Float64.@div (Standard/float64.lilac:107:110)
  at average (main.lilac:5:12)
  at main (main.lilac:10:29)
```

That goes for `+`, `-`, `*`, `/` and `%`, and for functions such as `Float.ln` and
`Float.asin`, of numbers they have no answer for. If such a number may come up, ask before you
calculate: `if count > 0.0`. With numbers that the compiler knows, as in
`Float.sqrt(-1.0)`, the program doesn't build at all.

A NaN that was there before passes through: `Float.NAN`, one that a file has, or one
that C code gives you. `x.is_nan()` finds it. `1.0 / 0.0` is infinity in every build.

`--nan-checks=on` puts the checks into a release build, and `--nan-checks=off` takes
them out of a debug one (`nan-checks` under `[build]` in `lilac.toml`). The vectors of
`Standard.Simd` have none: there it's common to work out all lanes and then keep some.

### Taking the checks out: `release-unsafe`

Release checks for mistakes as it runs: a number that overflows, an index past the end
of a list, a view of a list that shrank, a change to a `Shared` value somebody is looking
at, an arena reset too early, a division by zero. Each ends the program with a panic.

`release-unsafe` leaves all of those out. The compiler takes it that they never happen,
which makes some programs a good deal faster: building text took about half
the time, a search through a grid two thirds, and much code hardly changes. Measure
yours before you choose it.

If one of those mistakes does happen, **anything can follow**: a wrong number, a crash
much later in code that did nothing wrong, or a damaged save file. So build and test in
the other modes, and use this one only for a program you're sure of. Never use it where
the input comes from someone you don't trust.

A build in this mode ends with a reminder about the missing checks.
`-q` leaves out the reminder along with the other build messages.

What you write yourself stays: your `@panic`s, and every `else` that handles a failure.
In a library of your own, write `@check_failed(message)` in place of `@panic` for a
caller's mistake, and `release-unsafe` leaves that out too:

```lilac,ignore
level: function (self: readonly Game, number: Int) readonly Level {
    if number >= self.levels.get_count() {
        @check_failed($"there is no level {number}")
    }
    ...
}
```

Often one loop is all that matters. Then stay in `release` and use
`list.get_unsafe_slice()` in that loop alone.

### Stack traces

A debug build records the chain of calls, so a panic can print a full
stack trace. A release build doesn't (it costs a little time on every
call), and a panic only shows where it happened:

```text
panic: stop here
  at main (main.lilac:16:5)
  (stack trace disabled; build with --stack-traces=on)
```

`--stack-traces=on` turns them on for a release build, and
`--stack-traces=off` turns them off for a debug one. In `lilac.toml`, it's
`stack-traces = true` under `[build]`.

### Files inside the program

A program that needs an image or a shader usually reads it from a file. For a
small one you can put the file in the program itself, so there's nothing to
lose when you give the program to someone:

```lilac,ignore
LOGO: @byte_buffer => @embed_file("icons/logo.png")

main: function () nothing {
    bytes: UnsafeSlice[Byte] = LOGO
    print_line($"the logo is {bytes.get_count()} bytes")
}
```

The path starts from the folder of the `.lilac` file it's written in. The file
is read when you build, so build again after changing it.

### Debuggers

A debug build also writes **debug information**, so a debugger (Visual
Studio, WinDbg, lldb, gdb) can stop at a line of your code, step through
it, and show which function it's in. On Windows it's a `.pdb` file next
to the program; elsewhere it's inside the program. `--debug-info=on` adds
it to a release build, and `--debug-info=off` leaves it out of a debug
one; in `lilac.toml`, it's `debug-info = true` under `[build]`. The
debugger shows each function's parameters and variables too.

On Windows it shows values the way you'd write them: an `Int` is `9`, a
`String` is its text, a `List` or `Map` opens to what's in it, and an either
is its variant, such as `Some(4)`. Type names are spelled the C++ way there
(`Standard::Optional<Standard::Int>`), since that's what the debuggers read.
Your own structures show their fields. To show one some other way, write a
`.natvis` file (Microsoft's format for this) and name it in `lilac.toml`:

```toml
[link]
natvis = "types.natvis"
```

lldb shows values the same way, with type names as you write them, once it has
loaded the file a debug build writes beside the program's object file. In lldb,
or as an `initCommands` entry of VS Code's CodeLLDB:

```text
command script import build/debug/obj/lilac_<name>.py
```

To show a type of your own some other way there, write lldb's Python for it and
name the file as `lldb` in the same place.

Your own code can ask which mode it's built in:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    if @builtin.Build.mode == .Debug {
        print_line("debug build: extra checks on")
    }
}
```

The condition is known while compiling, so in a release build the whole
`if` is left out of the program.

### Where the time goes

When a program is too slow, measure before you change anything. `lilac profile` needs no change to the program: it builds it in
release mode, runs it, and says where the time went. Here is one that counts primes, and tries far too many divisors:

```lilac
using Standard
using Standard.Io

is_prime: function (number: Int) is_prime: Bool {
    is_prime = true

    divisor: Int = 2
    loop if divisor < number {
        if number % divisor == 0 {
            is_prime = false
            return
        }

        divisor += 1
    }
}

count_primes: function (limit: Int) count: Int {
    count = 0

    number: Int = 2
    loop if number < limit {
        if is_prime(number) {
            count += 1
        }

        number += 1
    }
}

main: function () nothing {
    print_line($"{count_primes(60000)} primes")
}
```

```text
6057 primes
```

```text,varies
primes ran for 231.24 ms. It worked for 228.64 ms, nearly all of that in one thread.

Where the time went in the code of primes, with the library functions it calls
                   itself   with all calls   in
  is_prime    100.0% ±2.0      100.0% ±2.0   main.lilac

The functions that took most by themselves, those of libraries too
                by itself      with calls   mostly for
  Int.@mod     68.0% ±7.0      68.0% ±7.0   is_prime
  is_prime     32.0% ±7.0     100.0% ±2.0   count_primes

Memory
                                       at most  at the end
  owned by the process                10.2 MiB    10.2 MiB
    held by the allocators           152.0 KiB   152.0 KiB
      used by the program            247 bytes   247 bytes
  382 page faults

Worth a look
  `Standard.Int.@mod` takes 68.0% of the work by itself, give or take 7.0: 151.02 ms, 100.0% of that for `is_prime`. Twice as quick, it would save 34.0%.

Kept in build/profile/primes.profile. After a change, `lilac profile --compare` says what it did.
```

The first table has your own functions. What a library did for one of them counts for it, since that is where you can change something. "With all calls" adds
what the other functions of yours did that it called. Behind each share stands how far it may be off: about a thousand times a second somebody
looks where each thread is, and that is a sample, not a count. A longer run makes it less.

So it is all in `is_prime`. No divisor above the root of a number has to be tried, so its loop can end there: `loop if divisor * divisor <= number`. Did
that help? `lilac profile --compare` builds the program as it is now, and runs it and the one that was profiled in turn, ten times each:

```text,varies
primes, by 10 runs of each version. What is said to be sure is wrong in 5 of 100 such comparisons.

                                before         now
  from beginning to end      244.43 ms     4.08 ms   less, by 98.2% (96.8% to 98.6%)
  work of all threads        227.91 ms     3.62 ms   less, by 98.4% (98.4% to 98.5%)
  memory at most              10.2 MiB    10.2 MiB   not sure: from -1.0% to +0.1% is possible

Which of your functions did it, with the library functions they call
                before         now   of all the work before
  is_prime   227.21 ms     1.12 ms   -99.2% ±0.5
```

Two runs of one program never take equally long, so it only says "less" or "more" when that is more than chance does. Otherwise it says "not
sure", and between what the change may be. Then try `--runs=30`, or close other programs.

A program can be slow because it takes much memory, or because its threads wait for one another. Then `lilac profile` says so, and otherwise nothing. Here is
one that keeps every answer it ever gave:

```text,varies
Who took memory, by one allocation in 512.0 KiB
                                    taken  still there   of
  make_answer (main.lilac:14)   208.0 MiB      0 bytes   Memory[Uint8]
  remember (main.lilac:20)       55.0 MiB     55.0 MiB   Memory[Uint8]

Worth a look
  This looks like a leak: 55.0 MiB of `Memory[Uint8]` that `remember` (main.lilac:20) took are still there, and some are from each quarter of the time. So the longer the program runs, the more there will be. If it needs all of that, nothing is wrong.
```

`Memory[Uint8]` is where a `String` has its text. What a function took and gave back cost time, and what is still there costs memory. And here six threads want one lock, and each does all its work while it has it:

```text,varies
What the threads waited for, all together
  3.13 s for a lock: Mutex[Int], 779 times, 86.45 ms at the longest
    held in count_hundred (main.lilac:46), by 6 threads: 2.09 s
    nobody is known to have had it: 996.30 ms
    waited in count_hundred (main.lilac:36), by 6 threads: 3.13 s
```

"Held in" is where to look: do less there before the guard drops. Nobody is known where the lock was free already and the thread that wanted it had yet to wake up, which takes long on a busy computer. That a
thread sleeps, or waits for something to do, is as it should be, so it isn't told.

- Arguments for the program come after `--`: `lilac profile -- input.txt`.
- For a game, or a server that never ends: `--seconds=10` ends it after ten seconds, and `--after=5` begins to look after the first five. Ctrl+C
  ends it too, and you still see what there was.
- To see it while the program runs: `lilac profile --live`. A table in the terminal says twice a second what the program does just now, and since it began. What the program prints is shown when it has ended.
- The profile stays in `build/profile`.
- All of this makes most programs less than a hundredth slower. One that does nothing but allocate can take some 3% longer, and two threads that only pass small things back and forth through a channel 20%. Look at how the
  parts compare then, not at how long it all took.

A program that reads keys or draws in the terminal needs that for itself. Start what `lilac profile` built in one terminal, `build/release/game-profile`, and write `lilac profile --live=game` in another.
The same goes for a program that has run for hours, if it lets others watch it: one that `lilac profile` built always does, and any other that keeps `_live: Profiling.LiveAccess = Profiling.allow_live()` in `main`. Only
programs of your own user can watch, on this computer, and nothing is recorded while nobody does.

`lilac profile --build-only` builds that program and runs nothing. It prints where the program is, as its only line on standard output, so a script or another program can start it. A program started so keeps a
profile when the environment variable `LILAC_PROFILE` names a folder that isn't there yet, inside one that is. It makes that folder, and leaves `program.profile` in it when it ends.

You can name parts of your own, too, and `lilac profile` shows them. A part begins where you write it and ends with its block. Without
`lilac profile` a program can record itself:

```lilac
using Standard
using Standard.Io
using Standard.Profiling as Profiling
using Standard.Threads

load_level: function () nothing {
    _part: Profiling.Part = Profiling.measure("Loading the level")
    sleep(20)
}

update: function () nothing {
    _part: Profiling.Part = Profiling.measure("Updating")
    sleep(2)
}

main: function () nothing {
    recording: Profiling.Recording = Profiling.start()
    load_level()
    frame: Int = 0

    loop if frame < 5 {
        Profiling.begin_frame()
        update()
        frame += 1
    }

    print_line($"{recording.report()}")
}
```

```text,varies
35.10 ms recorded, 4 frames: 2.71 ms in the middle, 2.90 ms the slowest of 100, 2.90 ms the slowest

part                   times    middle   slowest of 100   slowest       own time
Loading the level          1  20.48 ms         20.48 ms  20.48 ms       20.48 ms   58.3%
Updating                   5   2.71 ms          2.90 ms   2.90 ms       13.41 ms   38.2%

Recording cost about 162 ns, and holds 0.2 MiB.
```

"Own time" leaves out what the parts inside a part took. Look at the slowest as well as the middle: a game that
stops for a moment every second has a fine middle.

You can leave the parts in your program. When nobody records, one costs less than a nanosecond. To see everything in order, write
`recording.save_trace("trace.json")` and open the file at https://ui.perfetto.dev. Measure a release build: a debug build is slow in
other places.

The program can take samples as well, with `Profiling.start_with` and the option `samples_per_second`. `recording.save("it.profile")` keeps
everything, and the library `Profile` reads that file in a program of yours:

```lilac,ignore
profile: SavedProfile = SavedProfile.load("it.profile") else -> error: ProfileError {
    @panic($"{error}")
}

print_line($"{FunctionTimes.of(profile)}")
```

A program that asks more than once, such as a window, keeps the names in a `FunctionNames`. That can say who called a function too, for all of the recording or a part of it.

For the names of the functions it needs the very program that ran, built in debug mode or with `--debug-info=on`. On Linux and macOS add
`--frame-pointers=on`, or a sample doesn't say who called the function. That makes a program about 2% slower. `lilac profile` does both by itself.

`recording.work()` says how long each thread really had a core, by the system's own count, and how many page faults there were. When threads that should be
busy worked far less than the program ran, they waited, or there were more of them than cores.

Sometimes a function does little and is slow all the same: the processor waits for memory, or guesses wrong at an `if`. A Lilac program can't see that by itself. Your
system's own tools can, and they read Lilac's programs: `perf stat` on Linux, *CPU Counters* in Instruments on a Mac, and AMD uProf or Intel VTune on Windows.

### Where the memory goes

`Profiling.look_at_memory()` says how much memory your program has right now, and whose it is:

```lilac
using Standard
using Standard.Collections
using Standard.Heap as Heap
using Standard.Io
using Standard.Profiling as Profiling

main: function () nothing {
    level: Heap.ArenaAllocator = Heap.ArenaAllocator.new().named("level")
    heights: List[Float] = List[Float].new_using(level.allocator())

    x: Int = 0
    loop if x < 10000 {
        heights.add(x as Float)
        x += 1
    }

    print_line($"{Profiling.look_at_memory()}")
}
```

It begins like this:

```text,varies
Memory                                     now     at most
  in RAM                               4.3 MiB     4.3 MiB
  reserved by the process             4.12 GiB
  owned by the process                 2.7 MiB     2.7 MiB
  held by allocators                 528.0 KiB   528.0 KiB
  used by the program                128.0 KiB   128.0 KiB
```

Read it from the bottom up. Your program *uses* what its lists, texts and boxes have. Allocators *hold* more
than that, so that the next list doesn't have to ask the system. The process *owns* more again: threads have stacks, and libraries
take memory for themselves. That is the number the task manager shows. After it, the report says who has each part
and why allocators hold more than is used. Your arena is in it as `level`.

To find out what your program takes memory *for*, look while you record. `recording.memory()` also lists each type, with how much of it was
taken since the recording began and how much came back. If a type only ever grows, something keeps it.

### Who allocates, and who waits

That says whose the memory is, but not which code took it. A recording can note that too, and also what your threads waited for:

```lilac
using Standard
using Standard.Collections
using Standard.Io
using Standard.Profiling as Profiling
using Standard.Sync as Sync
using Standard.Threads

Guest: structure {
    name: String
    age: Int
}

guests: Sync.Mutex[List[Guest]] = Sync.Mutex[List[Guest]].new(List[Guest].new())

Door: structure {
    number: Int

    run: function (self) nothing {
        index: Int = 0
        loop if index < 20 {
            list: Sync.MutexGuard[List[Guest]] = guests.lock()
            list.value().add(Guest { name = $"guest {index}", age = 30 })

            // Everybody else waits for this too.
            sleep(1)
            index += 1
        }
    }
}

main: function () nothing {
    options: Profiling.RecordingOptions = Profiling.RecordingOptions.DEFAULT
    options.bytes_per_allocation_sample = 1
    options.watches_waits = true
    recording: Profiling.Recording = Profiling.start_with(options)

    {
        doors: ThreadGroup[Door] = ThreadGroup[Door].new()
        index: Int = 0
        loop if index < 4 {
            doors.start(Door { number = index })
            index += 1
        }

        doors.join()
    }

    print_line($"{recording.allocations()}")
    print_line($"{recording.waits()}")
}
```

```text,varies
12 allocations noted
type                       now       more     taken  given back     lived     empty
Memory[Guest]          5.0 KiB          1         6           5  84.22 ms   1.9 KiB
no type said               0 B          0         4           4 398.99 ms       0 B
Memory[@bit_native]        0 B          0         1           1 505.23 ms       0 B
Memory[Door]               0 B          0         1           1 344.39 ms       0 B

waited for                   together     times   longest  threads
a lock: Mutex[List[Guest]]  866.59 ms         6 400.03 ms        4
a thread's end              505.05 ms         4 263.76 ms        1
sleep                       502.64 ms        80  17.18 ms        4
```

"More" is how many more there are now than when the recording began. A leak grows there. "Empty" is memory at the end that was never written: a list with
much of it asked for more than it needed.

The four doors waited 867 ms together for one lock, in a program that ran for half a second. Whoever adds a guest sleeps while it has the list, and all the others
wait for that. Without the `sleep` inside, or with the lock let go before it, they wouldn't.

A `bytes_per_allocation_sample` of 1 notes every allocation, which finds the smallest leak and makes a program slow. `0x80000` notes one in 512 KiB: the sums still come out about
right, and the program hardly gets slower. Both reports are in the file that `recording.save` writes, and the library `Profile` knows the functions: `AllocationPlaces.of(profile)`
says who took the memory, and `WaitPlaces.of(profile)` who had the lock.

### Quicker builds

A debug build keeps what it made. The next one writes again only the parts of the
program your change reached, and when nothing changed at all, it's done at once.
There's nothing to turn on, and the program is the same as one built from nothing.

While you're working, let the compiler stay open:

```text,varies
lilac build --watch
```

It builds your program, then waits. Each time you save a file it builds again, sooner
than a new `lilac build` would, since it remembers the files that didn't change. A
mistake is shown and it keeps waiting, so fix it and save. Press Ctrl+C to stop.

On Windows, a program that's running can't be replaced, so close it before you save.

An editor or another tool can keep the compiler open too, with
`--watch=until-input-ends`. The tool gives it a pipe as its standard input and writes
nothing to it. When the tool ends, even by a crash, the system closes the pipe and the
compiler stops. After each build it prints one line on standard output, `build finished`
or `build failed`; mistakes go to standard error, as always.

Building also checks everything in your libraries, even the parts your program never uses,
so a mistake in one is found before you need it. While you're changing
things and running them over and over, you can leave those parts out:

```text,varies
lilac build --check-unused=off
```

or put `check-unused = false` under `[build]` in `lilac.toml`. The program comes
out the same, only sooner. Your own code is always checked, used or not.

`lilac check`, `lilac test` and the editor check everything whatever the setting
says, so run one of them before you share a library you've changed.

## A program that says what it does

An editor can show beside your code what each line did, if the program tells it. Name the files
to watch, and the compiler calls your `@note` each time a function or a statement in them begins, and
once more with each thing that the function was given or the statement made:

```lilac,ignore
@note: function (file: @byte_buffer, line: @bit_native, column: @bit_native) nothing {
    print_line($"line {line}")
}

@note[T]: function (
    file: @byte_buffer,
    line: @bit_native,
    column: @bit_native,
    made: readonly T
) nothing {
    if @has_hook(@format, function (readonly T, ref Formatter) nothing) {
        print_line($"line {line} made {made}")
    }
}
```

```text,varies
lilac build --notes=game.lilac
```

or put `notes = ["game.lilac"]` under `[build]` in `lilac.toml`. You write both `@note`s yourself, since only you know
where it should go: `Standard` has none. A long loop calls them very often, so keep little, and write
text only when somebody looks.

Your program does exactly what it does without them. When no file is named, they're no code at all.

## Where builds go

Everything a build makes goes in the project's `build` folder:

```text
build/
  debug/
    modes.exe
    obj/modes.obj
  release/
    modes.exe
    obj/modes.obj
```

Each mode has its own folder, so switching modes doesn't throw away the
other build. `obj/` keeps the compiled code before linking (useful when
tracking down linker trouble; otherwise ignore it).

- `-o path` writes the program somewhere else.
- `--build-dir=dir` (or `dir` under `[build]` in `lilac.toml`) moves the
  whole build folder.

On Windows the program ends in `.exe`; on Linux and macOS it has no
ending.

## Building for other computers

A program is made for one kind of computer: a processor and an operating
system. Lilac calls that pair a **target**, written as a *target
triple*:

| Target | Computer |
| --- | --- |
| `x86_64-pc-windows-msvc` | Windows on Intel or AMD |
| `aarch64-pc-windows-msvc` | Windows on Arm |
| `x86_64-unknown-linux-gnu` | Linux on Intel or AMD |
| `aarch64-unknown-linux-gnu` | Linux on Arm, such as a Raspberry Pi |
| `x86_64-apple-darwin` | an Intel Mac |
| `aarch64-apple-darwin` | an Apple silicon Mac |

By default, `lilac build` builds for the computer it runs on (`host`).
`--target` picks another:

```text
$ lilac build --target=aarch64-unknown-linux-gnu
$ lilac build --target=aarch64-apple-darwin
```

These need nothing else installed: Lilac brings its own linker and
everything it needs to build for each of these targets from any of them.
A cross build goes in a folder named after its target:

```text
build/
  aarch64-unknown-linux-gnu/
    debug/
      modes
```

Copy the program to the other computer and run it there.

Your code can check the target the same way it checks the mode, with
`@builtin.Target.os` and `@builtin.Target.arch`. Chapter 19 shows how to
include code only for some targets.

### Computers with no operating system

`x86_64-unknown-none` and `aarch64-unknown-none` are computers with no
operating system at all: a kernel, a boot loader, a board. `Standard`
needs an operating system, so a program for one brings its own small
library with the three hooks (`@entry`, `@exit`, `@compiler_print`).
Lilac links it into a plain ELF file, and a few settings say how:

```toml
[build]
target = "aarch64-unknown-none"
# Stop at the object file: "object" (--emit=object).
# emit = "object"
# Where code and data may sit (--code-model=).
code-model = "large"

[link]
# Where the program goes in memory (--link-script=).
script = "machine.ld"
```

`examples/bare` is a complete one: it boots on QEMU's `virt` machine,
prints a line and turns the machine off. Its README lists what such a
library has to do.

## Shared libraries

A program can load code while it runs, from a *shared library*: a `.dll`
on Windows, a `.so` on Linux, a `.dylib` on macOS. To build your project
as one, say so in `lilac.toml`, or pass `--emit=library` for one build:

```toml
[build]
emit = "library"
```

The program that loads it can only see the functions you mark `export`;
everything else stays inside. A project with no `export` is an error.

```lilac,ignore
answer: export function (x: @bit32) value: @bit32 {
    value = @i_add_32(x, 0x2a)
}
```

`lilac build` writes `build/debug/answer.dll` (or `libanswer.so`, or
`libanswer.dylib`). A program loads it with `Standard.Runtime.load` and
finds `answer` by name. On Linux both of them use the C library (`libc`
on): that is how Linux loads libraries.

```lilac,ignore
using Standard.Runtime as Runtime

Answer: alias export function (x: @bit32) value: @bit32

main: function () nothing {
    library: Runtime.Library = Runtime.load("answer.dll") else -> error: Runtime.LoadError {
        print_line($"cannot load it: {error}")
        return
    }
    found: ref unknown = library.find("answer") else {
        print_line("it has no `answer`")
        return
    }
    answer: ref Answer = found as ref Answer
    print_line($"{answer(0x1) as Uint32}")
}
```

The library carries its own copy of `Standard`, but nothing runs its
`@entry`, so it has no allocator of its own. It doesn't need one: while
it is loaded, it allocates from the program's allocator,
prints through the program's buffer, and adds its exit hooks to the
program's, so when it panics, the program's terminal is put back and its
output comes out. The library's code does nothing to ask for this.
Dropping `library` (or calling `library.unload()`) gives all of that back
and unloads it.

`find` hands back a bare address, and the `as` that turns it into a
function is unchecked: write the export's type exactly. The function is
gone once the library is unloaded, so don't keep it past that.

`load` refuses a library built differently from the program: by another
compiler, in another mode, or from other sources of the libraries they
both mount. They couldn't share values safely. Unloading panics if a
thread the library started hasn't been joined, because that thread's code
is about to disappear.

`examples/reload` puts it together: a host keeps a small terminal game's
state while you change the game's code, loading each new build as it
appears. Its README lists what a library may leave behind when it is
unloaded, and what it may not.

## The C library

Lilac programs don't need the C library: `Standard` talks to the
operating system directly. That keeps programs small and makes cross
building easy.

Some C libraries need the C library around them, though. For those,
`--libc` (or `libc = true` under `[link]`) links your program through a C
compiler (`cc` or `clang`, or the one `--linker=` names) along with the C
library. Chapter 19 covers using C code.

## Summary

- `debug` (default), `release` (`--release`), `release-small`, and
  `release-unsafe`, which takes the safety checks out.
- Every mode but `release-unsafe` panics on overflow; `--overflow-checks=off` stops
  that. Debug mode keeps stack traces, and `--stack-traces` changes that. Use `wrapping_`, `checked_`, `saturating_` and
  `overflowing_` methods to say what overflow should do.
- Debug panics when a calculation has no answer, such as `0.0 / 0.0`. In release that is a NaN.
- `lilac profile` says where a program's time goes, and `lilac profile --compare`
  whether your change made it quicker.
- `lilac build --watch` builds again each time you save.
- A build redoes only what your change reached. For a quicker one still,
  `--check-unused=off` skips checking the parts of libraries you don't use.
- Builds go in `build/<mode>/`, and `build/<target>/<mode>/` for other
  targets.
- `emit = "library"` builds a shared library that shows only its
  `export`s. `Runtime.load` loads one, and it uses the program's
  allocator, output and exit hooks.
- `--target=<triple>` builds for another computer, with nothing else to
  install, even one with no operating system (`*-unknown-none`).
