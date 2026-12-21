# 14. Building for real

So far we've built everything with plain `lilac build`. This chapter looks
at what that does, and at the settings you'll want when a program is ready
to share: faster builds of the finished program, smaller files, and
programs for other computers.

## Build modes

`lilac build` has three **modes**:

| Mode | Flag | For |
| --- | --- | --- |
| `debug` | (the default) | writing and testing the program |
| `release` | `--release` or `--mode=release` | the finished program, as fast as possible |
| `release-small` | `--mode=release-small` | the finished program, as small as possible |

A debug build compiles quickly and checks more while the program runs. A
release build takes longer to compile and makes a much faster program. To
see the difference in size, here's one small program built all three
ways:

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

Two things behave differently between the modes.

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

In a debug build:

```text
wrapping_add: -56
checked_add: overflow
saturating_add: 127
panic: attempt to add with overflow
  at Standard.Int8.@add (Standard/int8.lilac:40:99)
  at grow (main.lilac:4:38)
  at main (main.lilac:15:22)
```

In a release build:

```text
wrapping_add: -56
checked_add: overflow
saturating_add: 127
+: -56
```

Plain `+` panics on overflow in debug mode, so you find the bug while
testing. In release mode the check is gone, for speed, and the result
**wraps around**: past 127 comes -128. A program shouldn't depend on
that. When you mean something specific, say so with a method; these work
the same in every mode:

- `wrapping_add` wraps around on purpose.
- `checked_add` fails on overflow, so you must handle it.
- `saturating_add` stops at the type's limit.
- `overflowing_add` gives the wrapped result and whether it overflowed.

Each has `subtract`, `multiply`, `negate` and `pow` versions too.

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
`@builtin.Target.os` and `@builtin.Target.arch`. Chapter 18 shows how to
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
`libanswer.dylib`). The program loads it with the system's own functions
(`LoadLibraryA` on Windows, `dlopen` elsewhere) and finds `answer` by
name. On Linux both of them use the C library: that is how Linux loads
libraries.

The library carries its own copy of `Standard`, and since nothing runs
its `@entry`, it has no allocator of its own yet. It shouldn't need one:
it can use the program's. The program hands over its runtime, and the
library connects to it before doing anything else:

```lilac,ignore
using Standard.Runtime as Runtime

connect: export function (host: ref Runtime.Host) connected: Bool {
    connected = true
    Runtime.connect(host) else {
        connected = false
        return
    }
}

disconnect: export function () nothing {
    Runtime.disconnect()
}
```

The program calls `connect(ref host)` with `host: Runtime.Host =
Runtime.host()` right after loading the library, and `disconnect()` just
before unloading it. In between, the two allocate from one allocator,
print through one buffer, and share their exit hooks, so when the library
panics, the program's terminal is put back and its output comes out.

`connect` refuses a library built differently from the program: by
another compiler, in another mode, or from other sources of the libraries
they both mount. They couldn't share values safely. `disconnect` panics
if a thread the library started hasn't been joined, because that thread's
code is about to disappear.

## The C library

Lilac programs don't need the C library: `Standard` talks to the
operating system directly. That keeps programs small and makes cross
building easy.

Some C libraries need the C library around them, though. For those,
`--libc` (or `libc = true` under `[link]`) links your program through a C
compiler (`cc` or `clang`, or the one `--linker=` names) along with the C
library. Chapter 18 covers using C code.

## Summary

- `debug` (default), `release` (`--release`), `release-small`.
- Debug mode panics on overflow and keeps stack traces; release mode
  doesn't. Use `wrapping_`, `checked_`, `saturating_` and
  `overflowing_` methods to say what overflow should do.
- Builds go in `build/<mode>/`, and `build/<target>/<mode>/` for other
  targets.
- `emit = "library"` builds a shared library that shows only its
  `export`s. `Runtime.connect` lets it use the program's allocator,
  output and exit hooks.
- `--target=<triple>` builds for another computer, with nothing else to
  install, even one with no operating system (`*-unknown-none`).
