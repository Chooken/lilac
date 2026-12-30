# 19. Under the hood

This last chapter is about the layer under `Standard`: the raw machine
types, the compiler's built-in operations, fixed-size arrays, talking to
C, and code that changes with the target. Most programs never need any of
it. It's here for when you're curious how `Standard` works, want the last
bit of control, or need to call a library written in C.

The code in this chapter gives up some of the checks the rest of the book
relied on, and says so where it does.

## What an `Int` really is

`Int`, `Bool`, `Float64` and the rest aren't built into Lilac. They're
ordinary structures, written in Lilac, in `Standard`. Here's the start of
`Int` (from `lib/Standard/int.lilac`):

```lilac
Int: structure {
    private {
        data: @bit_native
    }

    @add: function (lhs: Int, rhs: Int) Int =>
        Int { data = if @builtin.Build.overflow_checks and @i_add_overflows_native(lhs.data, rhs.data) then @panic("attempt to add with overflow") else @i_add_native(lhs.data, rhs.data) }
    ...
}
```

An `Int` holds one field of type `@bit_native`, and `+` is an `@add` hook,
just like the hooks you wrote in chapter 10. Names that start with `@` are
the compiler's own:

- **Bit types**: `@bit8`, `@bit16`, `@bit32`, `@bit64` and
  `@bit_native` (the size of an address: 64 bits on a 64-bit computer) are
  just that many bits. They have no sign, no operators and no methods.
  `Int32` gives a `@bit32` its meaning as a signed number; `Uint32` gives
  the same bits the meaning of an unsigned one. The float bits are
  `@fbit16` to `@fbit128`.
- **Intrinsics** are the compiler's built-in operations on them:
  `@i_add_32` adds two `@bit32`s, `@i_less_than_u_64` compares two
  `@bit64`s as unsigned numbers, and so on. Each becomes one or a few
  machine instructions.
- **Literals** without a type are bits too. `0x7` (hexadecimal) is a
  `@bit` of whatever width it's used at. A number like `5` is checked
  against the type it's used as, and `Int`'s hooks take `@bit_native`
  operands so that `n + 1` works.

You can use the raw types directly:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    a: @bit32 = 0x7
    b: @bit32 = 0x5
    sum: @bit32 = @i_add_32(a, b)
    bigger: Bool = @i_greater_than_32(a, b)
    print_line($"{sum as Int32} {bigger}")
    print_line($"Int is {@size_of(Int) as Int} bytes, Bool is {@size_of(Bool) as Int}")
}
```

```text
12 true
Int is 8 bytes, Bool is 1
```

A `@bit32` can't be printed (printing is an `@format` hook, and raw types
have none), so we convert it with `as Int32` first. `@size_of(T)` is how
many bytes a `T` takes; it's a `@bit_native`.

Since `Int` is a structure around one field, it costs nothing over the raw
bits: the compiler sees straight through it. The point of the wrapper is
the meaning (signed, checked for overflow) and the methods.

`Standard` itself was written this way, and reading it is the best way to
learn this layer. Start with `lib/Standard/bool.lilac`: it's short.

## Bits and flags

A number has no bits to speak of: `Int` has no and, or or shifts. When you
want the bits themselves, such as a set of on and off flags, use `Bits8`,
`Bits16`, `Bits32` or `Bits64`. They hold that many bits and have bit
operations as methods, and no arithmetic:

```lilac
using Standard
using Standard.Io

READABLE: Bits8 => Bits8.bit(0)
WRITABLE: Bits8 => Bits8.bit(1)
EXECUTABLE: Bits8 => Bits8.bit(2)

main: function () nothing {
    mode: Bits8 = READABLE.union(WRITABLE)
    print_line($"{mode} {mode.contains(WRITABLE)} {mode.contains(EXECUTABLE)}")
    mode = mode.difference(WRITABLE).set(2)
    print_line($"{mode} has {mode.count_ones()} bits set")
    print_line($"{(0b1001 as Bits8).shift_left(4)} {(200 as Uint8).to_bits()}")
}
```

```text
0b00000011 true false
0b00000101 has 2 bits set
0b10010000 0b11001000
```

Every method takes the bits by value and is a `=>`, so masks like
`READABLE` are constants. A literal is its bits (`0b1001`), `to_bits()`
turns a number into its bits, and `to_uint8()` or `to_int8()` turns them
back. A bits value prints as every bit after `0b`; `hex()` and `binary()`
print it without the leading zeros.

## What an `Array` is made of

`Array[Int, 9]` (chapter 8) is a structure around `@array(Int, 9)`, the
compiler's own row of nine `Int`s. You need the raw one for C structures
that hold an array, and to see what `Standard` does:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    cells: @array(Int, 9) {}
    @array_at(ref cells, 4) = 1
    last: Int = @array_at(ref cells, 8)
    print_line($"{@array_at(ref cells, 4)} {last}, of {@array_len(cells) as Int}")
}
```

```text
1 0, of 9
```

- `@array(Int, 9) {}` is nine zeros, and `@array(Int, 2) { 1, 2 }` lists them.
- `@array_at(ref array, index)` is a reference to one item, with its index
  checked, and `@array_len(array)` is the length.
- It is laid out like C's `T name[N]`, with nothing on the heap.
- `@array(String, 4) {}` is an error: it would be four strings of nothing
  but zeros, which nobody made. `Array` gives each item a value instead.

## Memory as bytes: `ref unknown`

You met `ref unknown` in chapter 16: a reference whose type has been
forgotten. Functions that work on plain bytes, whatever they hold, take
one, along with a size in bytes. `Standard.Os.fill_random` is one: it fills
memory with random bytes from the operating system. (For a die, use
`Random.int(1, 6)`; this shows what is under it.)

```lilac
using Standard
using Standard.Io
using Standard.Os as Os

roll_die: function () roll: Int {
    seed: Uint64 = 0
    Os.fill_random(ref seed as ref unknown, @size_of(Uint64))
    face: Int = (seed % 6 + 1).to_int() else {
        @panic("a die roll fits in an Int")
    }
    roll = face
}

main: function () nothing {
    print_line($"you rolled {roll_die()} and {roll_die()}")
}
```

```text,varies
you rolled 4 and 3
```

`ref seed as ref unknown` forgets `seed`'s type, and `@size_of(Uint64)`
says how many bytes to fill. Nothing checks that the size matches what
the reference points at: pass 16 here and `fill_random` writes past the
end of `seed`, over whatever is next to it. That's why `Standard` keeps
code like this inside small functions with ordinary types on the outside,
like `roll_die`, and why you should too.

Other byte-level intrinsics work the same way: `@memcpy`, `@memset` and
`@memcmp` copy, fill and compare bytes; `@read`, `@write` and `@drop` move
values in and out of memory by hand. `Standard.Collections.List` is
written with them, and is worth reading once you're comfortable.

Run `lilac report unsafe` to find places to review, such as the cast
through `ref unknown` above. Add `--verbose` to see the places in libraries
too. At each one, check who owns the memory, how long it lives and how many
bytes the operation may touch. The report cannot prove those answers.

## Calling C

A huge amount of useful code is written in C, and Lilac can call it
directly. Here's a C file, `maths.c`:

```c
#include <stdint.h>

int64_t lilac_score(int64_t points);

int64_t triple(int64_t value) {
    return value * 3;
}

int64_t total_score(int64_t a, int64_t b) {
    return lilac_score(a) + lilac_score(b);
}
```

`triple` is plain C. `total_score` calls back into a function,
`lilac_score`, that we'll write in Lilac.

```lilac,ignore
using Standard
using Standard.Io

triple: extern function (value: Int64) result: Int64
total_score: extern function (a: Int64, b: Int64) result: Int64

lilac_score: export function (points: Int64) score: Int64 {
    score = points * 100
}

main: function () nothing {
    print_line($"C says 14 tripled is {triple(14)}")
    print_line($"and the total score is {total_score(1, 2)}")
}
```

- `extern function` declares a function written elsewhere: just its
  signature, no body. The types must match the C ones: `Int64` for
  `int64_t`, `Int32` for `int`, `ref T` for a pointer.
- `export function` is a Lilac function that C can call, by its plain
  name.

Compile the C file with any C compiler, then hand the result to the
linker with `--link-arg`:

```text
$ clang -c maths.c -o maths.obj
$ lilac run -q --link-arg=maths.obj
C says 14 tripled is 42
and the total score is 300
```

(On Linux and macOS the file is `maths.o`.) For a project, put it in
`lilac.toml` instead: `args = ["maths.obj"]` under `[link]`. A library
already built (a `.lib`, `.a` or `.so`) is linked the same way.

A few things to know:

- **C can't check your declarations.** If the `extern` says `Int64` and
  the C function takes an `int`, the program compiles and goes wrong.
  Copy signatures carefully.
- Structures and eithers can be passed to C by value: a Lilac structure
  has exactly the layout of the C struct with the same fields in the same
  order. Functions with more than one out, and arrays by value, can't be
  (C has no such thing), and Lilac tells you so (`E028`).
- Memory a C library allocates must be freed by that library's own free
  function, not by Lilac.
- Some C libraries expect the C standard library around them. Build with
  `--libc` for those (chapter 14).

`Standard.Os` is built on exactly this: on Windows and macOS its lowest
layer is `extern` declarations of the operating system's own functions.
The system library each comes from is named once, in the `lilac.toml`
of the folder that declares them:

```toml
[imports]
"kernel32.dll" = ["Os.Windows"]
"/usr/lib/libSystem.B.dylib" = ["Os.MacOs"]
```

Each line names a Windows DLL, or a macOS library by where it is
installed, and the namespaces (relative to that folder) whose `extern`s
come from it. A build writes the small "import" files the linker needs
for exactly the functions the program uses, so a library of yours can
call any system function the same way: declare it, and list its
namespace.

`lilac test` skips a test that passed when nothing it reaches has changed
(chapter 11), but it can't see into C or the system, so a test that calls
either always runs. A function of yours may give a test the same answer every
time even so. If it does, say so in the same file:

```toml
[test]
repeatable = ["Compression.unpack"]
```

When the answer depends on a file that C opens, say which, before the call:

```lilac,ignore
load_picture: function (path: String) picture: ref unknown {
    Testing.tell_look(.Contents, path)
    picture = picture_open(path)
}
```

Then name `load_picture` in the list, not `picture_open`. Now the test is skipped until
that file changes. `.Kind` is for asking whether something is there, `.Names` for
listing a folder, and `.Makes` for after you made, changed or removed something.

When the answer depends on an environment variable that C reads, name the variable:

```toml
[test.variables]
TZ = ["Clock.local_hour"]
```

Such a function needs no other entry, and the test runs again when `TZ` has another value.

`Standard` says all this of its own functions, and `SDL` of those that load and
save files and pictures.

## Code that depends on the target

Chapter 14 showed `@builtin.Build.mode` in an `if`. The `@builtin`
namespaces describe the build:

- `@builtin.Target.os`: `.Windows`, `.Linux`, `.MacOs`, `.Ios`, or
  `.None` (no operating system).
- `@builtin.Target.arch`: `.X86_64`, `.Aarch64`, `.X86`, `.Arm`, ...
- `@builtin.Target.pointer_size`, `page_size` and `libc`.
- `@builtin.Target.Features.avx2` and the like: which instructions the program
  may use. That depends on `cpu` in `lilac.toml`'s `[build]`: `"baseline"` runs
  everywhere, and a newer processor, such as `"x86-64-v3"`, is quicker but the
  program needs one.
- `@builtin.Build.mode`: `.Debug`, `.Release`, `.ReleaseSmall`.
- `@builtin.Build.fingerprint`: a number that changes with the compiler,
  the target, the mode and the libraries' sources (chapter 14's shared
  libraries compare it).

They're constants, so an `if` or `match` on them keeps only the arm that
applies. That works at the top level too, around whole declarations:

```lilac
using Standard
using Standard.Io

if @builtin.Target.os == .Windows {
    system_name: function () String => "Windows"
} else {
    system_name: function () String => "something else"
}

main: function () nothing {
    print_line($"built for {system_name()}")
    match @builtin.Target.arch {
        .X86_64 => print_line("on a 64-bit Intel or AMD processor")
        .Aarch64 => print_line("on a 64-bit Arm processor")
    }
}
```

```text,varies
built for Windows
on a 64-bit Intel or AMD processor
```

Only one `system_name` exists in any build, so there's no clash. Build
with `--target=aarch64-unknown-linux-gnu` and the program says something
else. `Standard` uses this all through `Standard.Os` to pick each
operating system's code, and in `Standard.C` to give `CLong` its size.

Lilac still checks the arms that aren't built (they must make sense too),
so a typo in the `.Aarch64` arm above shows up on an Intel computer. The
top-level arms are checked by `lilac check`, `lilac test` and your editor,
each as a build that would use it, and the error says which:
"when built for `x86_64-unknown-linux-gnu`". Only the arms are checked that
way. If `main` itself calls something that exists only on Windows, you find
out with `lilac check --target=x86_64-unknown-linux-gnu`.


## Assembly

Once in a while a program needs one instruction that no intrinsic gives,
like reading a processor's cycle counter. An `assembly function` is
written in the target's own assembly, one string per line:

```lilac,ignore
if @builtin.Target.arch == .X86_64 and @builtin.Target.os == .Windows {
    add_one: assembly function (value: @bit32) result: @bit32 {
        "leal 1(%rcx), %eax"
        "ret"
    }
} else if @builtin.Target.arch == .X86_64 {
    add_one: assembly function (value: @bit32) result: @bit32 {
        "leal 1(%rdi), %eax"
        "ret"
    }
} else if @builtin.Target.arch == .Aarch64 {
    add_one: assembly function (value: @bit32) result: @bit32 {
        "add w0, w0, #1"
        "ret"
    }
}
```

It's called like an `extern`, with the C calling convention, so the
argument arrives where C puts it: in `ecx` on 64-bit Windows, `edi` on
Linux and macOS, `w0` on Arm. That's why each target gets its own copy.
Lilac checks the signature and nothing inside; `lilac build` hands the
lines to the assembler and shows you any it rejects (`E096`). Keep these
functions few and small: everything else stays in Lilac.

## Asking about types: reflection

A generic function sometimes wants to do one thing for types that have
some method and another for types that don't. The **reflection** tests
ask while compiling:

```lilac
using Standard
using Standard.Io

Dog: structure {
    name: String
    speak: function (self: readonly Dog) String => "woof"
}

Rock: structure {
    weight: Int
}

describe[T]: function (thing: readonly T) String =>
    if @has_method(T, speak, function (readonly T) String) then thing.speak() else "..."

main: function () nothing {
    dog: Dog { name = "Rex" }
    rock: Rock { weight = 3 }
    print_line($"the dog says {describe(dog)}")
    print_line($"the rock says {describe(rock)}")
}
```

```text
the dog says woof
the rock says ...
```

`@has_method(T, speak, function (readonly T) String)` is true when `T`
has a method `speak` of that type: one that only reads its receiver
(`self: readonly T`) and gives back a `String`.
Inside the `then`, Lilac lets you call `thing.speak()`, trusting the
stated type; for `Rock` that arm is left out of the program.

The same trust reaches past an `if` that leaves: after `if not @has_method(…) {
return }`, the rest of the block may call `thing.speak()`. And a test can have a
name: a `=>` function that takes nothing, such as
`can_speak[T]: function () Bool => @has_method(…)`, works anywhere the test does.

The others are `@has_field`, `@has_function`, `@has_constant`,
`@has_variant`, `@has_hook`, `@is_copyable(T)`,
`@compares_bits(T)`, `@copies_bits(T)`, `@is_same(T, U)`, `@is_scoped(T)`, and
`@is_sendable(T)` and `@is_shareable(T)`, which say whether a value may
go to another thread or be read by several at once.
Use them sparingly: a generic function that does something different for
every type is harder to understand than two functions.

### Walking a structure's fields

Saving a game, showing a value in an editor or comparing two settings all
mean going through a structure's fields one by one. `@fields(value,
visitor)` does that: for each field, in order, it calls the hook
`@field(visitor, name, ref field)`. You write one `@field` for each type
of field your visitor handles, and Lilac picks the one whose types match,
the way it picks an `@format` for each hole of an f-string:

```lilac
using Standard
using Standard.Io

Point: structure {
    x: Int
    y: Int
}

Player: structure {
    name: String
    lives: Int
    home: Point
}

Printer: structure {
    written: Int
}

@field: function (printer: ref Printer, name: @byte_buffer, value: readonly Int) nothing {
    printer.written += 1
    print_line($"{name}: {value}")
}

@field: function (printer: ref Printer, name: @byte_buffer, value: readonly String) nothing {
    printer.written += 1
    print_line($"{name}: \"{value}\"")
}

@field: function (printer: ref Printer, name: @byte_buffer, value: readonly Point) nothing {
    print_line($"{name}, a {@type_name(Point)}:")
    @fields(value, printer)
}

main: function () nothing {
    player: Player = Player { name = String.new("Ada"), lives = 3, home = Point { x = 4, y = 7 } }
    printer: Printer = Printer { written = 0 }
    @fields(player, printer)
    print_line($"{printer.written} values")
}
```

```text
name: "Ada"
lives: 3
home, a Point:
x: 4
y: 7
4 values
```

A few things to notice:

- `name` is the field's name as a `@byte_buffer`, and `@type_name(T)`
  gives a type's name the same way, with its namespace
  (`"Standard.Collections.List[Standard.Int]"`).
- A field that is itself a structure is one more overload, which can walk
  it in turn. An `either` gets an overload too, with a `match` inside.
- A field the visitor has no `@field` for is an error naming it (E098),
  so nothing is skipped by accident.
- `@fields` only sees what the code calling it could: a `private` field
  is walked only where the type's own namespace reaches.
- It works in a generic function too: `save[T]` can walk any `T`, and
  fails only for the types whose fields its visitor can't take.

## Where to go from here

You've now seen all of Lilac, from `print_line` down to the bits. Some
places to go next:

- **Read `lib/Standard`.** Every type you've used is ordinary Lilac code
  there, documented with `///` comments. `Collections/list.lilac`,
  `string.lilac` and `Io/` are good places to start.
- **`lilac explain <code>`** prints the full page for any error code,
  like `lilac explain E063`.
- **The examples** in `examples/`: a key reader and a canvas demo for the
  terminal, and SDL3 programs that open a window, which use everything in
  this chapter.
- **The design documents** in `docs/` explain why Lilac is the way it is,
  and what's planned.

Happy hacking!

## Summary

- `Int`, `Bool` and friends are structures in `Standard` around raw bit
  types; the `@` intrinsics are the compiler's operations on them.
- `@array(T, N)` is the raw row of items inside an `Array[T, N]`; its indexes
  are checked.
- `ref unknown` and byte sizes are how code works with raw memory, with no
  checks; keep it in small functions.
- `extern function` declares C code, `export function` offers Lilac code
  to C, and `--link-arg` links the compiled C in. `[imports]` names the
  system library a namespace's `extern`s come from.
- `assembly function` writes a function in the target's assembly, for the
  rare instruction nothing else reaches.
- `@builtin.Target` and `@builtin.Build` choose code per target and mode,
  even whole declarations.
- `@has_method` and the other reflection tests ask about a type while
  compiling.
