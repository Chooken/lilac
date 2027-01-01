# The Lilac Programming Language Specification

> Version: 0.7-draft (ownership and drop order, `@bit8` conditions, library mounting, `=>` as always-inline functions). Status: draft, normative for the Rust rewrite.
> Normative documents: `SPEC.md` (language), `IR_SPEC.md` (IR v2).
> `docs/history/RUST_REWRITE_PLAN.md` is non-normative (execution plan only).
> Keyword spelling is `structure` and `function` everywhere; all `@` hooks,
> intrinsics, and builtin types are snake_case (`@less_than`, `@i_less_than_8`,
> `@size_of`, `@compile_error`, `@bit_native`, `@byte_buffer`,
> `@extend_zero`). Legacy camelCase spellings from earlier drafts and legacy
> `tests/` files are renamed on port; the old Zig pass is not authoritative for
> spelling.

Lilac is an ultra-lean systems programming language designed around compiler minimalism. The core compiler implements only raw bit containers, control flow, functions, generics, and the foundational building blocks required to define custom types. High-level abstractions such as strings, dynamic arrays, high-level floating-point wrappers, optionals, and mutability guards are deliberately excluded from the compiler and implemented within the standard library.

## 1. Core Types & Memory Model

Lilac operates on raw memory containers rather than semantic primitives. The compiler attaches no inherent numeric meaning to types; interpretation is deferred entirely to the functions acting upon them.

### Primitive Bit Containers

* **`@bit8`**, **`@bit16`**, **`@bit32`**, **`@bit64`**: Fixed-width raw memory containers. Whether a container represents a two's complement integer or arbitrary data depends on the intrinsic function invoked (e.g., `@i_add_8`); the matching `@fbit` container is the float-bearing counterpart.

* **`@fbit16`**, **`@fbit32`**, **`@fbit64`**, **`@fbit128`**: Fixed-width raw containers holding an IEEE-754 value of the matching width (binary16/32/64/128), interpreted as such by the `@f_*` intrinsics. Like the integer containers they are plain memory; the `@fbit_to_bits_W`/`@bits_to_fbit_W` reinterpret casts exist only at 16/32/64 because the language has no `@bit128`.

* **`@bit_native`**: A container sized to the target architecture's native word length (equivalent to `usize`/`uintptr_t`).

* **`@byte_buffer`**: A builtin view over bytes: length plus pointer to the first
  byte. It is the type of string literal payloads (`"hi"`) and `data` consts — a
  shared currency for "known bytes". Meaning always comes from use (left-to-right):
  `String` construction reads text. A `@byte_buffer` borrows; it never owns.
* **`@format_args(W)`**: The value of an f-string (§2): two pointers, one
  to a static template (the literal pieces and, per hole, the `@format`
  hook that writes it into a `W`) and one to the holes' addresses on the
  stack. Nothing is formatted until a consumer walks it. `W` is any type;
  the compiler never looks inside it. A format borrows, so only locals and
  parameters hold one (`E072`).

### Special Keywords

* **`unknown`**: An opaque type of indeterminate size. It can only be instantiated behind a reference (`ref unknown`), serving as Lilac's mechanism for type-erased pointers (analogous to `void*`).

* **`ref function (params) outs`**: A function value: the address of a function's code (§4). Like `unknown`, a function type lives only behind a reference; a bare `function (…)` type is `E077`, except as a type alias's target (§6). `ref export function (params) outs` is a C function's address (§9). More than one out is parenthesized: `ref function (@bit32) (@bit32, @bit32)`.

* **`nothing`**: A parse-time keyword used exclusively in a function's return slot to indicate zero return variables (and in `else nothing`: a function that can fail with no failure outs, §4). It is not a type and occupies no memory.
* **`never`**: In place of a declaration's outs, says that a call of the function does not come back (§4). A name everywhere else, and not a type.

* **`self`**: A function-prototype-only type. It always desugars to `self: ref SelfType` — a reference to the enclosing structure type, never a by-value copy. `instance.Method()` desugars to `Object.Method(ref instance)`.

### Fixed-size arrays

* **`@array(T, N)`**: `N` values of `T` in a row, laid out like a C array
  (size `N` times the size of `T`, aligned to `T`). `N` is a constant
  expression ([Constant conditions](#constant-conditions-and-compile_error))
  of one integer, a literal or not (`@array(Int, WIDTH * HEIGHT)`), from 1
  to `0xffffffff` (`E060`); one that is not constant, or that needs the
  array's own type, is `E093`. In a generic it may hang on the generic
  arguments (`@array(T, N)`, `@array(Byte, @size_of(T))`; see §7). Two
  lengths of one value make one type. `T` is held by value: a `ref` element is `E087`
  (wrap it in a structure). Copying and dropping an array does so for each
  element, from the first on, and it moves as one value.
* `@array(T, N) { a, b, c }` lists the elements, exactly `N` of them (`E022`).
* An array value is written `@array(T, N) {}` and starts zeroed;
  `name: @array(T, N) {}` declares one. Where `T` has an RAII hook, itself or
  in a field, that is `E089`, since its hooks would run on elements nobody
  made: `Standard`'s `Array` gives each a value, by `@uninitialized` (§3). Elements are reached through
  `@array_at` and the length through `@array_len` (see §3); there is no
  bracket syntax.

```lilac
Buffer: structure {
    used: @bit_native
    bytes: @array(@bit8, 64)
}

buffer: Buffer { used = 0x0, bytes = @array(@bit8, 64) {} }
first: ref @bit8 = @array_at(ref buffer.bytes, 0x0)
first = 0x41
```

### Universal Zero-Initialization

Ordinary storage starts zeroed, including the padding of structures. A place
nothing has set yet is still *empty* (see below). Reading it is an error.

The exception is `@uninitialized()` (§3). It leaves the bytes unwritten.
Library code using it must initialize every part with `@write` before
reading, copying or dropping the whole value. An early exit that drops a
partly initialized value breaks this rule too. The compiler does not check
this obligation. Writing fields separately can leave padding unwritten.
Where `==` compares the representation byte for byte, padding counts too.
Use fully initialized storage with deterministic padding for such values.

### Ownership: copies, moves and drops

Every value has exactly one owner (a local, a by-value parameter, an out,
a field of one of those, or a statement temporary). A `ref` never owns
what it points at and never drops it. The compiler tracks every place it
owns as **full** (it holds a live value) or **empty**, along every path
through the function:

* **Copy or move, by type.** Reading a place into a new owner (`b: T = a`,
  a by-value argument or receiver, a field initializer, an assignment)
  copies it when its type copies, and moves it otherwise. A type with its
  own `@on_copy` copies through the hook; a type with its own `@on_drop`
  and no `@on_copy` moves; any other type copies field by field when every
  field (or payload) copies, and moves when one does not. Builtins, `ref`s,
  function references and arrays copy bitwise. A fresh value (a call result, a
  literal) moves into its owner.
* **`@move(a)`** moves any place, copyable or not, without its copy hook
  (hand an `Rc` over without a bump). `a` is empty after.
* **Empty places.** A place is empty after it moves, and an out is empty
  until it is set. Reading an empty place, or one that is empty on some
  path (moved in one branch, or in an earlier iteration of a loop), is
  `E063`, and the error points at the move. Setting a place again fills
  it.
* **What can move.** Only owned places move: a local, a by-value
  parameter, or a field of one, never through a `ref`, out of a global, or
  out of a field of a temporary (`E064`). A field moves out only of a type
  with no `@on_drop` of its own; the structure can then not be used whole,
  its other fields can, and those still full drop with it. Setting the
  field again makes the structure whole.
* **A value still pointed at moves only by `@move`.** While something that
  points into a local is used later on some path, a use that would move the
  local implicitly is `E079`. What points into it: a `ref` or `readonly`
  variable or capture (of it, a field of it, or handed back by a call given
  either), a scoped value, an f-string, and a **handle**: a value holding an
  address (an `unsafe ref` or `ref unknown`, by value, in a field or
  payload) in no part with an `@on_drop` or `@on_copy` of its own, such as an
  allocator. A drop that runs the holder's own `@on_drop` is a use.
  The borrow ends at the holder's last use, or when it is set to something
  else; only paths that made it count. `@move(a)` moves it anyway under
  a handle, which its programmer answers for; under anything else it is
  `E099` (§5). A type
  that copies is unaffected.
* **A call borrows for the call.** A place given by `ref` or `readonly`, or
  as a receiver, is borrowed while the call runs, and after it only by what
  the call hands back, if that may point into it. So one call may not take
  both `ref a` and `a` moved (`E079`). A reference stored in a global, and
  one a C function was given as `ref`, are taken to be kept for good.
* **A last use moves.** A by-value read of a whole local of a type that
  copies moves it instead when no path from there reads the local again
  (before setting it again) and no `ref` to it outlived its call: its `@on_copy`
  does not run, and it drops once, where it moved to. A read in a loop
  that can come round to another read copies. This is the same in every
  build, so code may not count on `@on_copy` running where no copy is
  needed; a plain-data type is unaffected (its copy and move are the same
  bytes).
* **Drops:** at the end of its block (or at the `return`, `fail`, `break`
  or `continue` leaving it) each local that is still full is dropped, in
  reverse declaration order; an empty one is skipped, and one that is full
  on some paths only is dropped when a hidden flag says so. Statement
  temporaries are dropped at the end of their statement. Dropping an
  structure runs its `@on_drop` first, then drops its fields in declaration
  order; dropping an either drops its live payload. A type therefore only
  manages what it allocated itself.
* **Assignment** (`place = value`) evaluates `value` first. A full place
  then runs `@on_override(ref place, ref value)` if defined and drops the
  old value; an empty place (an out's first assignment) is just filled.
  Then the new value moves in. Memory behind a `ref` is always full.
  A place is a variable, a global, a field, or a call returning a
  `ref T`: `list.get(i) = v` writes through the returned reference (the
  call runs after `value`, so it sees what `value` did). A call
  returning a value, or an opaque `ref` (`ref unknown`, a function
  reference), is no place (`E086`).
* **Outs** are set on every path that returns (`E065`): success outs at
  each `return` and the end of the body, failure outs at each `fail`. An
  out of the other side that is full there is dropped. Paths ending in
  `@panic`, `@check_failed`, `@trap` or `@compile_error` are exempt.
* **Ending a value without its `@on_drop`.** Inside a function declared
  in a type `T`, `@discard(x)` (`x` an owned `T`) ends `x`'s life without
  running `T`'s `@on_drop`: its fields become places of their own, so the
  function can move out what it needs, and the fields still full drop at
  the end of the scope as usual. Using `x` whole after is `E063`; anywhere
  else, or on some paths only, it is `E066`. So for every other caller
  `@on_drop` is a guarantee.

A value with no hooks anywhere inside it is copied and dropped bitwise, at no
cost.

## 2. Literals & Desugaring

String and char literals are compiler-known bytes; number literals are typed
values (below). There is no mirror structure to declare.

Number literals are typed values, not `@byte_buffer`s. An integer literal —
decimal (`5`), hex (`0x…`), or binary (`0b…`) — takes the smallest
`@bit8/16/32/64` that holds its unsigned magnitude. An expected bit type, or a
numeric structure's single exact-width `@conversion(from: @bitN)`, grows the
literal to that width (never shrinks); a value that does not fit, or one past 64
bits, is `E060`. So `x: @bit8 = 5` and `x: Int16 = 5` both typecheck (the latter
grows to `@bit16` for its conversion), while `x: @bit8 = 0x1FF` and
`x: Int8 = 300` are `E060`.

A float literal is a `.` or exponent form (`3.14`, `1e3`, `1.5e-4`, `2E10`). It
defaults to `@fbit64`; an expected `@fbit16/32/64/128` (or a numeric structure's
`@conversion(from: @fbitN)`) pins it. Its exact decimal value is rounded
once, to nearest with ties to even, to that type (IEEE 754 binary16, 32, 64
or 128), so `0.1` as an `@fbit128` has all 113 bits of `0.1`; a value too
small for the smallest subnormal is zero. A value that rounds past the type's
largest finite value is `E060`. A float literal in a bit or integer slot is
`E010` (no implicit float→int). Unary `-` is an operator, not part of the
literal, but `-` directly before a number literal folds into a negative
literal of the expected type (`x: @bit8 = -128` is `0x80`, `-1.5` is the
negated float), so it never calls an `@negate`. A numeric structure (one
with a `@conversion` from a bit or float type) takes a negative literal
only when it has an `@negate`, so `-1` into an unsigned integer type is
`E043`, never its maximum; reading digits from a runtime `@byte_buffer` is standard-library work,
not a compiler intrinsic.

Arithmetic between two literals of the same kind is folded at compile time: a
binary `+ - * / %` whose **both** operands are integer literals folds at 64-bit,
and whose both operands are float literals folds at the float type the
expression takes (by the rules above), as IEEE 754 computes it at run time:
each literal is rounded to that type, each result is the exact one rounded
once, and `%` is C's `fmod`. So `x: @fbit32 = 0.1 + 0.2` has the bits the
same `@fbit32` addition would give. The result is a
single literal typed by the rules above, so `2 * 3 + 4` is the literal `10` and
nothing is evaluated at run time; an integer result that does not fit the
consumed width is `E060`, and so is any non-finite float result (`1.0 / 0.0`); an
integer division or modulo by zero is `E085`. When an integer literal value meets a float literal
value, the integer is rounded once to the float type and the pair folds as
floats, since that loses the least: `5 + 2.5` is the float literal `7.5` (and
`E010` in a bit slot, like any float). These
are the only operators folded; comparisons and logical operators are never
folded, and any operand that is not a literal (an identifier, a string) leaves
the operation for ordinary type checking (its `@add`/`@sub`/… hook).

String literals (`"hi"`) have type `@byte_buffer` backed by a `data` const, with
no heap allocation: `data !cN: str = "hi"` plus `const !cN:#byte_buffer`, a
data-backed buffer value. `@byte_buffer_from` stays a builtin for user code,
but the literal path does not use it. `String` itself is purely a standard
library type — the compiler neither names it nor knows any layout for it.
`s: String = "hi"` works through the ordinary
`@conversion(from: @byte_buffer) to: String` search (left-to-right, exact-first
rules in §8); without that binding in scope it is a normal `E043` error.
UTF-8 validation lives in user-land. Each literal's bytes are followed by a zero byte outside its length, so
`Standard`'s `@conversion` to `CString` needs no `\x00`. Values backed by `data` consts are
borrowed, not owned, and the same ref-class lifetime caveat as any `ref` applies
if such a view is stored past its statement.

Char literals (`'A'`) have type `@bit32` holding a Unicode scalar value.
Single bytes are plain `@bit8` values; multi-byte characters are `String`
values of length greater than one.

### Lexical grammar (locked for the rewrite)

* Numbers: `0x…` hex, `0b…` binary, otherwise decimal int or float (`10.5`).
  `_` separators allowed between digits (`0xFF_FF`). No sign is part of the
  literal: unary `-` is always an operator (`@negate` / `@i_sub_W`-family folding).
* Escapes, in strings, f-strings and chars: `\n` (line feed), `\t` (tab),
  `\r` (carriage return), `\0` (zero), `\\`, `\"`, `\'`, `\xHH` (exactly two
  hex digits) and `\u{…}` (one to six hex digits: a Unicode scalar value). Anything
  else after `\` is a lex error, and so is a surrogate (`\u{D800}` to
  `\u{DFFF}`) or a value past `\u{10FFFF}`.
* Strings: `"…"`. A string is a byte sequence: `\xHH` is exactly one
  raw byte (`"\xFF"` has length 1), and other characters, `\u{…}` too,
  contribute their UTF-8 bytes.
* Chars: `'…'` holds exactly one scalar. Empty or multi-scalar char literals are
  lex errors; use a `String` for those.
* A string, char or f-string literal ends on its line: one its line ends
  inside is a lex error. (An f-string hole is code, and may span lines.)
* A UTF-8 byte-order mark (U+FEFF) at the start of a file is whitespace;
  anywhere else it is an unexpected character.
* Comments: `//` to the end of the line. A `///` comment that starts its
  line (only spaces and tabs before it) is a **doc comment**; `////` is a
  plain one. A run of doc comments on consecutive lines documents the
  declaration on the next line: an item, a member, a field or an either
  variant. Its text is each line after `///` and at most one space, read
  as Markdown, and the editor shows it with the declaration. A blank line
  or a plain comment ends a run; a run followed by anything else (a
  `using`, a `private` block, a statement, the end of the file) is a plain
  comment.

```lilac
/// A point on the screen, in pixels.
Point: structure {
    /// Pixels from the left edge.
    x: @bit32
}
```

### Bracket reservation

`[` and `]` are reserved for generics (`GenObj[T]`, `gen_function[@bit32](...)`).
There is no `a[i]` indexing, `a[i:j]` slicing, or `[1, 2, 3]` array literal
syntax. Element access uses methods, exactly like `+` desugars to `@add`:

```lilac
first: @bit8 = s.at(0x0)
view: String = s.slice(0x0, 0x2) // new {Size, Buffer} view, no copy
```

Fixed-size storage is the builtin `@array(T, N)` (§1), reached through
`@array_at`/`@array_len`, not `T[N]` syntax.

* **`@vector(T, N)`**: `N` numbers that the processor works on at once, in one
  register where it has one so large. `T` is `@bit8`, `@bit16`, `@bit32`,
  `@bit64`, `@fbit32` or `@fbit64`, and `N` is 2, 4, 8, 16, 32 or 64, with at
  most 64 bytes in all (`E107`).
* A vector is laid out like a C one (GCC's and Clang's `vector_size`): its size
  is the lanes', and its alignment that size, up to 16 on 64-bit Arm and on
  Apple's systems and 8 on 32-bit Arm.
* `@vector(T, N) {}` is zero in every lane. Every program with a vector runs on
  every processor; one with smaller registers takes more steps.
* A vector passes as one value, copies and compares with `==` (every bit of
  every lane) like any other. It cannot cross to C by value (`E028`), since C's
  rules for that change with the processor's features: pass a `ref`.

```lilac
prices: @vector(@fbit32, 4) = @vector_splat(2.5)
counts: @vector(@fbit32, 4) = @vector_load(address)
total: @fbit32 = @vector_reduce_add(@f_mul_32x4(prices, counts))
```

### Formatted strings

An f-string (`$"Hello {name}!"`) is data, not text: an `@format_args(W)`,
two pointers.

- **The template** (static, read-only, one per distinct f-string): the
  literal pieces and, for each hole, its formatter, the `@format` hook of
  the hole's type for `W` (§8), found at compile time.
- **The holes** (on the stack): one pointer per hole, to the value it
  borrows.

Nothing is formatted when the f-string is evaluated: its holes are
evaluated, once each and left to right, and their addresses stored. A
consumer formats it, as often as it likes (zero times when a log level
is off). Holes are full expressions (`{count.hex()}`), checked with no
expected type; `{{` escapes to `{` and `}}` to `}`. There is no spec
syntax: a hole's top-level `:` or `,` is `E001`, and a variation is a
value with its own `@format` (`{count.hex()}`, or a function over a
named format: `{pad_left(ref label, 0xA)}` after `label: Format =
$"{name}"`).

`W` is the type every formatter in the template writes into, and it comes
from where the f-string goes, the way a number literal's width does:

1. An expected `@format_args(W)` (or an alias of one) gives `W`.
2. Any other expected type takes the `W` of its one `@conversion` from an
   `@format_args(W)`, and the f-string converts through it (`text: String
   = $"..."`). With none it is `E043`; with two (from two writer types)
   it is `E073`.
3. With nothing expected (a statement, an operand) it is `E073`.

A hole of type `T` (or `ref T`) uses the `@format(ref T, ref W)` hook,
found by its exact signature like every hook; a type with none is `E071`
at the hole. The compiler formats nothing itself: a `@byte_buffer` or
nested-format hole works because a library defines that hook.

In an `@format_args(W)` slot, and only there (never in a type that merely
converts from a format), two more forms are formats: a string literal is
a format with no holes, and any other value is the one-hole format
`$"{value}"`. So `out.write("hi")`, `out.write(count)` and
`out.write($"{count} items")` all work. The slot rules apply where
conversions do (typed contexts and call arguments), never to an
operator's or a direct hook call's arguments.

Three intrinsics read a format (§3); a library walks it with them:

```lilac
Out: structure {
    write: function (self, text: @format_args(Out)) nothing {
        last: @bit_native = @format_args_holes(text)
        index: @bit_native = 0x0
        loop {
            write_bytes(@format_args_piece(text, index))
            if index == last { break }
            @format_args_hole(text, index, ref self)
            index = @i_add_native(index, 0x1)
        }
    }
}
```

A format borrows twice (its holes point at values, and its hole pointers
sit in the frame that built it), so it stays in that frame, with no
borrow checker (`E072`):

- Only locals and parameters hold one, never a field, either payload, array
  element, out, global or constant. A `ref` to one may be anywhere a
  `ref` may.
- It is never stored through a `ref` or with `@write`.
- Holes are borrowed, never moved or copied: `$"{s}"` leaves `s` full. A
  place hole must not be outlived by the format, as for any `ref`.
- A temporary hole (a call result, a literal) lives until the end of its
  statement, except in the initializer of a new local: each hole is then
  evaluated into a hidden local declared just before it, so its
  temporaries live, and drop, with the local's block. A format with a
  temporary hole assigned to an existing local is `E072`; declare a new
  local for it. In an arm of a value `if` or `match` see §6,
  "Temporaries of an arm".

The compiler names no library entity anywhere in this: `W`, its hooks and
every consumer are library code, so whether an f-string allocates is the
consumer's choice, never hidden sugar.

### Constant conditions and `@compile_error`

Two rules decide whether a `@compile_error(msg)` is an error:

1. **Reachability.** A `@compile_error` is `E031` exactly when the function
   containing it is reachable from the program's roots (`main` and every
   `export`) after generic instantiation. One in an uncalled function or an
   unused hook is silently dropped. The `E031` diagnostic notes one shortest
   call chain from a root, innermost first, in stack-trace form
   (`at Holder[@bit32].make (main.lilac:5:9)`); compiler glue frames are
   hidden, and a frame that only takes the next function's address is marked
   `[address taken]`. `E078` follows the same rule: a library
   checked alone, whose only roots are its `export`s, reports neither
   elsewhere. `E037` and `E085` are reported in every function, since
   no caller can make them right.

   `lilac check`, `lilac test` and the editor go further than `lilac build`:
   they take each function of the project that nothing names yet as called. So
   a `@compile_error` that such a function reaches in another one is reported
   before anything calls it, and the error says that nothing does. One in its own
   body is not: that is a message to its callers, and it has none. A function
   counts as named wherever code names it, also in an arm that is not compiled or
   in a generic function that nothing instantiates, since it may be meant for
   another system or type. A hook that runs where a value drops or is copied counts
   where it runs. Only this build is looked at, and nothing when neither a `lilac.toml`
   nor `--target=` says what it is for.
2. **Constant conditions.** An `if` (statement or value), an `and`/`or`
   operand, or a `match` whose condition or scrutinee is a *constant
   expression* has only its live arm compiled. The dead arm's calls never
   happen, so they make nothing reachable, and its `@compile_error`s never
   exist.

An expression is constant when it is one of:

| Form | Value |
| --- | --- |
| an integer literal | its bits at the expression's width |
| `@size_of(T)` | the size of `T` (per generic instance) |
| `@align_of(T)` | the alignment of `T` (per generic instance) |
| an inline constant (`name: T => expr`) | its initializer, which must be constant |
| a `@builtin` constant (`@builtin.Target.os`) | the target or build fact it states |
| a structure or variant literal | if every field / the payload is constant |
| `value.field` | the field of a constant structure |
| `a == b` | bit equality of two constant values of one type (integers, structures, either variants with their payloads), or its `@eql` hook's `=>` body |
| `a != b` | the negation of `a == b` |
| `not c` | `0x1` when a constant `c` is zero, else `0x0` |
| `if c then x else y` | the arm a constant `c` selects (the other is not evaluated) |
| `a and b`, `a or b` | short-circuit over a constant `a` (`b` only when it decides) |
| a value `match` | the arm a constant scrutinee selects (a variant pattern binds its capture), else the `else` value |
| a numeric intrinsic | `@i_*`, `@bit_*` and `@f_*` operations and comparisons, `@truncate`, `@extend_zero`, `@extend_sign` and the number conversions, over constant arguments |
| a call to a `=>` function | with constant arguments: its body, with the parameters bound |

and nothing else. In particular:

- **A local is never constant**, even one initialized from a constant and
  never assigned: `t: Bool = false; if t { … }` keeps both arms.
- **Every value involved must be hook-free**: a value of a type with an
  `@on_drop` or `@on_copy` (directly or through a field) is not constant,
  since skipping it would skip the hook.
- **A recursive `=>` call** (to a `=>` function already being expanded) is not
  constant, so evaluation always terminates. There is no step limit.
- Integer arithmetic wraps like the runtime operation; a division or
  remainder that panics (see [Integer division](#integer-division)) is not
  constant. Neither is a `@panic` or `@trap` it reaches. Float arithmetic is
  constant, rounded as at run time, unless its result is a NaN. (`Standard`'s
  operators say `E085` for most of those in Debug: `@builtin.Build.nan_checks`.)

A condition that is not constant can still have a known outcome: `not c`
when `c`'s is known, `a and b` when either side is known false or both
are known true, `a or b` when either side is known true or both are
known false. Such a condition runs as written (`x()` in `x() and NO` is
still called, once), then only the arm its outcome picks is compiled; an
`and`/`or` whose left side's outcome decides compiles no right side.

Not being constant is never an error: the condition is simply a runtime
branch. The one exception is a division that would panic, which is `E085`
wherever it is compiled ([Integer division](#integer-division)).
Optimizing constant arithmetic and calls elsewhere is the backend's job
(LLVM folds them at `-O1` and above) and never changes which programs
compile.

`true` and `false` in `Standard` are inline constants built from `=>`
functions over a hook-free `Bool`, so `if true { … } else { … }` compiles one
arm. The former camelCase alias `@compilerError` is no longer accepted.

### The `@builtin` namespace

The compiler supplies one namespace of facts about the target and the build.
It needs no `using`, and since `@` names are reserved it cannot collide with
user code. Its names are always written qualified:

```lilac
@builtin.Os: either { Windows, Linux, MacOs, Ios, None }
@builtin.Arch: either { X86, X86_64, Arm, Aarch64, Riscv32, Riscv64, Wasm32, Wasm64 }
@builtin.Mode: either { Debug, Release, ReleaseSmall, ReleaseUnsafe }

@builtin.Target.os: Os                    // None for bare and unknown targets; Ios for the Simulator too
@builtin.Target.arch: Arch
@builtin.Target.pointer_size: @bit_native // in bytes
@builtin.Target.page_size: @bit_native    // 16 KiB on Apple arm64 (macOS, iOS), 64 KiB on wasm, else 4 KiB
@builtin.Target.libc: @bit8               // 0x1 when the C library is linked (always on macOS and iOS: libSystem)

@builtin.Target.Features.avx2: @bit8      // 0x1 when every processor this build runs on has it; see below

@builtin.Build.mode: Mode
@builtin.Build.overflow_checks: @bit8     // whether arithmetic that overflows is to panic (`build.overflow-checks`; by default, in every mode but `release-unsafe`)
@builtin.Build.nan_checks: @bit8          // whether a calculation that makes a NaN from numbers is to panic (`build.nan-checks`; by default, in Debug alone)
@builtin.Build.runtime_checks: @bit8      // 0x0 in `release-unsafe`, which leaves out the checks for mistakes (`@check_failed`)
@builtin.Build.frame_pointers: @bit8      // whether every function keeps where its caller is (`build.frame-pointers`; off unless asked for)
@builtin.Build.is_profiled: @bit8         // 0x1 in a program that `lilac profile` builds, so that its runtime records it
@builtin.Build.fingerprint: @bit64        // a hash of the compiler's version, the target, the processor, libc, the mode, the overflow and NaN checks and every mounted library's sources
@builtin.Build.export_count: @bit_native  // how many `export`s the program and its libraries declare, in every arm
```

`fingerprint` tells apart two builds that could not share values: a
program and a shared library it loads compare theirs before they share a
runtime. The project's own sources are not in it, so the two match when
they mount the same libraries and are built alike.

`Features` says which instructions the program may use. A build runs on any
processor of its architecture unless `build.cpu` (`--cpu=`) names a newer one,
and then needs one that can do as much. On x86 there are `sse3`, `ssse3`,
`sse4_1`, `sse4_2`, `popcnt`, `lzcnt`, `bmi1`, `bmi2`, `avx`, `avx2`, `f16c`,
`avx512f`, `avx512bw`, `avx512cd`, `avx512dq` and `avx512vl`; on 64-bit Arm
`neon`, `fp16`, `dotprod`, `lse`, `crc`, `sve` and `sve2`; on both `fma` and `aes`.
Each is there on every target, `0x0` where it means nothing. 64-bit Arm always
has `neon` and `fma`.

Every `Target` and `Build` member is an inline constant, so a `match` or
`if` on one compiles only the live arm (see Constant conditions above). A
`@compile_error` in another platform's arm is never an error:

```lilac
write: function (fd: @bit32, text: @byte_buffer) nothing {
    match @builtin.Target.os {
        .Windows => write_windows(fd, text)
        .Linux => write_linux(fd, text)
    } else {
        @compile_error("write: unsupported OS")
    }
}
```

`libc` is set for `--libc` builds, on macOS (which links `libSystem`), and for
`check`/`emit-*`, which compile with a C entry. The namespace's source is
generated per compile, and diagnostics name its file `<builtin>`. A library
cannot be mounted under an `@` name.

## 3. Compiler Intrinsics

Intrinsics represent the sole mechanisms for raw arithmetic, float manipulation, and bit-level introspection.

An intrinsic names what processors do (arithmetic, atomics, copying memory) or
what only the compiler knows (sizes, layouts, tests, the stack trace). None names
an operating system or one processor: what only one of them has is an `extern` or
an [assembly function](#assembly-functions) in a library.

Numeric intrinsic names are width-suffixed: `_8`/`_16`/`_32`/`_64` select the `@bit`/`@fbit` container of that width and `_native` selects `@bit_native`. Below, `W` is any suffix valid for that family (integer widths 8/16/32/64/native; float widths 16/32/64/128) and `@bitW`/`@fbitW` the matching container.

| Intrinsic | Signature | Description |
| --- | --- | --- |
| **`@i_add_W`** | `(@bitW, @bitW): @bitW` | Integer addition using standard two's-complement logic. |
| **`@i_sub_W`** | `(@bitW, @bitW): @bitW` | Integer subtraction. |
| **`@i_mul_W`** | `(@bitW, @bitW): @bitW` | Integer multiplication. |
| **`@i_div_W`** | `(@bitW, @bitW): @bitW` | Signed integer division, truncating toward zero. Panics on a zero divisor or `MIN / -1` ([Integer division](#integer-division)). |
| **`@i_div_u_W`** | `(@bitW, @bitW): @bitW` | Unsigned integer division. Panics on a zero divisor. |
| **`@i_mod_W`** | `(@bitW, @bitW): @bitW` | Signed integer remainder, with the dividend's sign. Panics on a zero divisor or `MIN % -1`. |
| **`@i_mod_u_W`** | `(@bitW, @bitW): @bitW` | Unsigned integer remainder. Panics on a zero divisor. |
| **`@i_negate_W`** | `(@bitW): @bitW` | Integer two's-complement negation. |
| **`@i_less_than_W`** | `(@bitW, @bitW): @bit8` | Signed integer less-than (two's-complement). Returns `@bit8` (`0x0` false, otherwise true). |
| **`@i_greater_than_W`** | `(@bitW, @bitW): @bit8` | Signed integer greater-than. Returns `@bit8`. |
| **`@i_less_than_u_W`** | `(@bitW, @bitW): @bit8` | Unsigned integer less-than. Returns `@bit8`. |
| **`@i_greater_than_u_W`** | `(@bitW, @bitW): @bit8` | Unsigned integer greater-than. Returns `@bit8`. |
| **`@i_less_than_or_equal_W`** | `(@bitW, @bitW): @bit8` | Signed integer less-or-equal. Returns `@bit8`. |
| **`@i_greater_than_or_equal_W`** | `(@bitW, @bitW): @bit8` | Signed integer greater-or-equal. Returns `@bit8`. |
| **`@i_less_than_or_equal_u_W`** | `(@bitW, @bitW): @bit8` | Unsigned integer less-or-equal. Returns `@bit8`. |
| **`@i_greater_than_or_equal_u_W`** | `(@bitW, @bitW): @bit8` | Unsigned integer greater-or-equal. Returns `@bit8`. |
| **`@bit_and_W`**, **`@bit_or_W`**, **`@bit_xor_W`** | `(@bitW, @bitW): @bitW` | Bitwise and, or, exclusive or. |
| **`@bit_not_W`** | `(@bitW): @bitW` | Bitwise complement. |
| **`@bit_shift_left_W`** | `(@bitW, amount: @bitW): @bitW` | Shifts left by `amount` modulo the width (so a shift is never undefined). |
| **`@bit_shift_right_W`** | `(@bitW, amount: @bitW): @bitW` | Arithmetic shift right (copies the sign bit), by `amount` modulo the width. |
| **`@bit_shift_right_u_W`** | `(@bitW, amount: @bitW): @bitW` | Logical shift right (shifts in zeros), by `amount` modulo the width. |
| **`@bit_rotate_left_W`**, **`@bit_rotate_right_W`** | `(@bitW, amount: @bitW): @bitW` | Rotates by `amount` modulo the width. |
| **`@bit_count_ones_W`** | `(@bitW): @bitW` | The number of one bits. |
| **`@bit_leading_zeros_W`**, **`@bit_trailing_zeros_W`** | `(@bitW): @bitW` | The number of zero bits above the highest one bit, or below the lowest; the width for zero. |
| **`@bit_swap_bytes_W`** | `(@bitW): @bitW` | Reverses the byte order (`W` is not 8). |
| **`@bit_reverse_W`** | `(@bitW): @bitW` | Reverses the bit order. |
| **`@i_add_overflows_W`**, **`@i_sub_overflows_W`**, **`@i_mul_overflows_W`** | `(@bitW, @bitW): @bit8` | Whether the signed result does not fit (the wrapped `@i_add_W` and so on is then not the true one). The `_u_` forms (`@i_add_overflows_u_W`) are the unsigned test. |
| **`@i_add_saturating_W`**, **`@i_sub_saturating_W`** | `(@bitW, @bitW): @bitW` | Signed addition or subtraction clamped to the range; the `_u_` forms clamp to the unsigned range. |
| **`@i_multiply_high_W`**, **`@i_multiply_high_u_W`** | `(@bitW, @bitW): @bitW` | The upper `W` bits of the double-width signed or unsigned product. |
| **`@f_add_W`** | `(@fbitW, @fbitW): @fbitW` | Floating-point addition using IEEE-754 bit interpretation. |
| **`@f_sub_W`** | `(@fbitW, @fbitW): @fbitW` | Floating-point subtraction. |
| **`@f_mul_W`** | `(@fbitW, @fbitW): @fbitW` | Floating-point multiplication. |
| **`@f_div_W`** | `(@fbitW, @fbitW): @fbitW` | Floating-point division. |
| **`@f_mod_W`** | `(@fbitW, @fbitW): @fbitW` | Floating-point modulo. |
| **`@f_negate_W`** | `(@fbitW): @fbitW` | Float negation (IEEE-754 sign flip). |
| **`@f_sqrt_W`** | `(@fbitW): @fbitW` | Square root, rounded once (NaN below zero, `-0` for `-0`). |
| **`@f_multiply_add_W`** | `(a: @fbitW, b: @fbitW, c: @fbitW): @fbitW` | `a * b + c` rounded once. |
| **`@f_abs_W`** | `(@fbitW): @fbitW` | Clears the sign bit. |
| **`@f_copy_sign_W`** | `(magnitude: @fbitW, sign: @fbitW): @fbitW` | `magnitude` with the sign bit of `sign`. |
| **`@f_floor_W`**, **`@f_ceil_W`**, **`@f_trunc_W`** | `(@fbitW): @fbitW` | The integral value below, above, or toward zero. |
| **`@f_round_W`** | `(@fbitW): @fbitW` | The nearest integral value, ties away from zero. |
| **`@f_round_even_W`** | `(@fbitW): @fbitW` | The nearest integral value, ties to even. |
| **`@f_min_W`**, **`@f_max_W`** | `(@fbitW, @fbitW): @fbitW` | IEEE 754-2019 `minimum`/`maximum`: a NaN operand gives NaN, and `-0` is below `+0`. |
| **`@f_less_than_W`** | `(@fbitW, @fbitW): @bit8` | Float less-than (IEEE-754). Returns `@bit8`. |
| **`@f_greater_than_W`** | `(@fbitW, @fbitW): @bit8` | Float greater-than (IEEE-754). Returns `@bit8`. |
| **`@f_less_than_or_equal_W`** | `(@fbitW, @fbitW): @bit8` | Float less-or-equal (IEEE-754; false when either is NaN). Returns `@bit8`. |
| **`@f_greater_than_or_equal_W`** | `(@fbitW, @fbitW): @bit8` | Float greater-or-equal (IEEE-754). Returns `@bit8`. |
| **`@fbit_to_bits_W`** | `(@fbitW): @bitW` | Reinterprets a float's bits as the same-width integer (`W` ∈ 16/32/64 only: `@bit128` does not exist). |
| **`@bits_to_fbit_W`** | `(@bitW): @fbitW` | Reinterprets integer bits as the same-width float (`W` ∈ 16/32/64 only). |
| **`@size_of`** | `(T)` or `(value)` | The size in bytes of a type, or of a value's type, as a `@bit_native` constant (target C layout: fields in order, each aligned, padded to the largest alignment). Inside a generic body it is the size of the instantiated type. |
| **`@align_of`** | `(T)` or `(value)` | The alignment in bytes of a type, or of a value's type, as a `@bit_native` constant (the same target C layout as `@size_of`). |
| **`@uninitialized`** | `()` | A value of the expected type whose bytes hold anything, for a library that sets each part itself with `@write`. All of it must be set before it is read, copied or dropped, and nothing checks that. |
| **`@truncate`** | `(value)` | Narrows a bit container; target width comes from the expected type (left-to-right). |
| **`@extend_zero`** | `(value)` | Zero-extends a bit container; target width comes from the expected type (left-to-right). |
| **`@extend_sign`** | `(value)` | Sign-extends a bit container (copies its top bit into the new bits); target width as `@extend_zero`. |
| **`@int_to_float`**, **`@uint_to_float`** | `(@bitW)` | A signed or unsigned integer as the expected `@fbitV`, rounded to nearest even (to infinity past the largest float). |
| **`@float_to_int`**, **`@float_to_uint`** | `(@fbitW)` | A float as the expected signed or unsigned `@bitV`: truncated toward zero, saturating at the range (`-∞` gives `MIN`, `+∞` `MAX`), NaN is `0`. |
| **`@float_convert`** | `(@fbitW)` | A float as the expected `@fbitV` of another width: widened exactly, or narrowed with round to nearest even. |
| **`@load_u8`**
 | `(buffer, offset)` | Loads one byte from `ref @bit8` at `@bit_native` byte offset. Returns `@bit8`. |
| **`@store_u8`** | `(buffer, offset, value)` | Stores one `@bit8` value into `ref @bit8` at `@bit_native` byte offset. |
| **`@memcpy`** | `(destination: ref unknown, source: ref unknown, length: @bit_native)` | Copies `length` bytes from `source` to `destination`; the ranges must not overlap. Pass a `ref T` as `ref unknown` with `as`. |
| **`@memmove`** | `(destination: ref unknown, source: ref unknown, length: @bit_native)` | `@memcpy` for ranges that may overlap. |
| **`@memset`** | `(destination: ref unknown, byte: @bit8, length: @bit_native)` | Sets `length` bytes at `destination` to `byte`. |
| **`@ptr_add`** | `(ptr, offset)` | The `ref unknown` that is `offset` bytes (`@bit_native`) past `ptr` (`ref unknown`). |
| **`@ptr_to_address`** | `(ptr)` | The address of `ptr` (`ref unknown`) as a `@bit_native`. |
| **`@address_to_ptr`** | `(address)` | The `ref unknown` at `address` (`@bit_native`); `@address_to_ptr(0x0)` is null. |
| **`@thread_local_size`** | `()` | How many bytes a new thread needs for the program's `thread_local` globals, wherever they start: for a library that starts threads itself, as `Standard` does on Linux. `0x0` where the system gives each thread its own (Windows, macOS), and on a machine with no system, where a `thread_local` is one global. |
| **`@thread_local_setup`** | `(area: ref unknown, bytes: @bit_native)` | Lays those globals out, each with its first value, in the `bytes` zeroed bytes at `area`, and returns the thread pointer (`ref unknown`) to start the thread with. Null when they are too few, and where `@thread_local_size()` is `0x0`. |
| **`@starts_thread`** | `(entry: ref unknown)` | Says that a thread is about to run the function `entry` (`ref f as ref unknown`), for the check of globals (`E103`, §8). Runs nothing. |
| **`@trap()`** | `()` |
 Stops the program at once with the target's trap instruction (an abnormal end, not an exit code). Does not return. As a value it is of whatever type is expected (`if c then x else @trap()`). |
| **`@unlikely`** | `()` | Says that the arm it is in seldom runs, so a release build keeps that code, and what only it calls, out of the way of the rest. Changes no result. |
| **`@panic`** | `(message: M)` | Writes `panic: <message>` and the stack trace through `@compiler_print`, then exits with code 101. `M` is the type `@compiler_print` takes (`@byte_buffer` without one), with the slot rules of §2: when it is an `@format_args(W)`, a literal, an f-string or one value is a message. Does not return (see §8, "Platform hooks"). As a value it is of whatever type is expected (`if c then @panic("bad") else x`). |
| **`@check_failed`** | `(message: M)` | `@panic`, for a mistake of the caller's: an index past a list's end, say. In a `release-unsafe` build it is instead taken as never reached, its message is not made, and the compiler builds on that: a program that comes to one there may do anything. So are the checks of `@array_at`, a divisor, `@from_tag` and the like. A constant that reaches one is `E085` in every mode. |
| **`@atomic_load_W`** | `(ref @bitW): @bitW` | Atomic load. |
| **`@atomic_store_W`** | `(ref @bitW, @bitW)` | Atomic store. |
| **`@atomic_swap_W`** | `(ref @bitW, @bitW): @bitW` | Atomically replaces the value; returns the old one. |
| **`@atomic_compare_swap_W`** | `(ref @bitW, expected: @bitW, desired: @bitW): @bitW` | Atomically replaces the value with `desired` if it equals `expected`; returns the old value (it succeeded iff that equals `expected`). Strong: it never fails spuriously. |
| **`@atomic_add_W`**, **`_sub_`**, **`_and_`**, **`_or_`**, **`_xor_`**, **`_max_`**, **`_min_`**, **`_max_u_`**, **`_min_u_`** | `(ref @bitW, @bitW): @bitW` | Atomic read-modify-write (`max`/`min` signed, `max_u`/`min_u` unsigned); returns the old value. |
| **`@atomic_fence`** | `()` | A memory fence. |
| **`@array_at`** | `(ref @array(T, N), index: @bit_native): ref T` | A reference to element `index`. An index of `N` or more panics, saying the index and the length (`index 4 is out of bounds: the length is 4`; only `index out of bounds` where no `@format` writes a `@bit_native` into a panic's message); a constant index in bounds is not checked at run time, and a constant index out of bounds is `E037`, in every function, called or not (an arm a constant condition rules out is not checked). |
| **`@array_len`** | `(T)` or `(value)` | The length `N` of an array type, or of a value's array type, as a `@bit_native` constant. |
| **`@i_add_32x4`**, **`@f_mul_64x2`**, **`@bit_xor_8x16`**, ... | as the scalar one, of `@vector(T, N)`s | A numeric operation in every lane of vectors: the scalar's name with `WxN` for its width. Each lane gives exactly what the scalar operation gives. There are none for `native`, `16`-bit and `128`-bit floats, integer `div` and `mod`, the overflow tests and float `mod`. A comparison gives a mask: a vector of integers as wide as the lanes, with every bit of a lane set for yes and none for no. A shift takes an amount for each lane. |
| **`@i_equal_WxN`**, **`@f_equal_WxN`** | `(left, right): mask` | Whether the lanes are the same number: for floats, NaN equals nothing and `-0` is `0`. |
| **`@i_min_WxN`**, **`@i_max_WxN`**, `_u` forms | `(left, right)` | The lesser or greater integer in each lane, signed or unsigned. |
| **`@truncate`**, **`@extend_zero`**, **`@extend_sign`**, **`@int_to_float`**, **`@uint_to_float`**, **`@float_to_int`**, **`@float_to_uint`**, **`@float_convert`** of a vector | `(vector)` | The conversion in every lane, to the expected vector type, which has as many lanes. |
| **`@vector_splat`** | `(value)` | The expected vector type with `value` in every lane. |
| **`@vector_extract`** | `(vector, index: @bit_native): T` | One lane. The index is taken modulo the number of lanes, so it is always one of them. |
| **`@vector_insert`** | `(vector, index: @bit_native, value: T)` | The vector with that lane replaced. |
| **`@vector_shuffle`** | `(left, right, lane...)` | A vector with one lane for each `lane`, a constant: that lane of `left`, or counting on past its end, of `right`. |
| **`@vector_select`** | `(mask, left, right)` | Each lane of `left` where the mask's is not zero, else of `right`. |
| **`@vector_reinterpret`** | `(vector)` | The same bytes as the expected vector type, of the same size. |
| **`@vector_reduce_add`**, `_min`, `_max`, `_min_u`, `_max_u`, `_and`, `_or`, `_xor` | `(vector): T` | The lanes combined into one value: the first half with the second, until one is left. So a sum of floats is the same on every machine, and may differ from adding them one after another. Floats have `_add`, `_min` and `_max`. |
| **`@vector_load`** | `(address: ref unknown)` | Reads the expected vector type from any address, aligned or not. |
| **`@vector_store`** | `(address: ref unknown, vector)` | Writes a vector to any address. |
| **`@byte_buffer_ptr`** | `(buffer)` | Returns the `ref @bit8` pointer to the first byte of a `@byte_buffer`. |
| **`@byte_buffer_len`** | `(buffer)` | Returns a `@byte_buffer` length as `@bit_native`. |
| **`@byte_buffer_from`** | `(ptr, len)` | Builds a borrowing `@byte_buffer` view over `ref @bit8` plus `@bit_native` length. Same lifetime caveat as any `ref`. |
| **`@format_args_holes`** | `(args)` | The hole count of an `@format_args(W)` as `@bit_native`; there is one more piece. |
| **`@format_args_piece`** | `(args, index)` | The `index`-th literal piece (`0..=holes`) as a borrowing `@byte_buffer`. Out of bounds panics. |
| **`@format_args_hole`** | `(args, index, out)` | Writes hole `index` (`0..holes`) into `out: ref W` through its `@format` hook. Out of bounds panics. |
| **`@compile_error`** | `(message)` | Creates a compile-time error if the compiler hits it logging the message. |
| **`@move`** | `(place)` | Moves an owned place out, whatever its type, without its copy hook (§1). |
| **`@write`** | `(ref T, value: T)` | Moves `value` into the slot at the address, which must be empty: nothing there is dropped. Through a cast, `@write(address as ref unknown, value)`, the slot takes whatever `value` is, a scoped value too, and nothing checks how long it stays there. |
| **`@read`** | `(ref T): T` | Moves the `T` at the address out, bit for bit (no copy hook), leaving the slot empty. |
| **`@drop`** | `(ref T)` | Drops the `T` at the address, leaving the slot empty. |
| **`@needs_drop`** | `(T)` or `(value)` | Whether dropping a `T` does anything (its own `@on_drop`, or a field or payload that needs a drop), as a `@bit8` constant. |
| **`@discard`** | `(place)` | Ends an owned value's life without its `@on_drop`, inside a function of its type (§1, `E066`). An `@array` ends anywhere, with none of its elements dropped: for code that moved each out with `@read`. |
| **`@has_field`** | `(T, name, F)` | Whether `value.name` is a field of type `F` here, as a `@bit8` constant. |
| **`@has_method`** | `(T, name, function (R, P...) O)` | Whether `value.name(...)` is a method of exactly that function type, `R` its receiver (`ref T`, or `T` for `self: T`), as a `@bit8` constant. |
| **`@has_function`** | `(T, name, function (P...) O)` | Whether `T.name(...)` is a static function of exactly that function type, as a `@bit8` constant. |
| **`@has_constant`** | `(T, NAME, C)` | Whether `T.NAME` is a member constant of type `C`, as a `@bit8` constant. |
| **`@has_variant`** | `(T, Name, P)` or `(T, Name)` | Whether `.Name` is a variant of `T` with a payload of type `P` (no payload when `P` is left out), as a `@bit8` constant. |
| **`@has_hook`** | `(@name, function (P...) O)` | Whether the hook `@name` has an overload of exactly that function type (`@format`, `@conversion`, ...), or for an operator's, whether the operator works on operands of those types, as a `@bit8` constant. |
| **`@is_copyable`** | `(T)` or `(value)` | Whether a by-value use of a `T` copies (§1), as a `@bit8` constant. |
| **`@compares_bits`** | `(T)` or `(value)` | Whether `==` on two `T`s compares their bits: neither `T` nor a part of it has an `@eql`, as a `@bit8` constant. |
| **`@copies_bits`** | `(T)` or `(value)` | Whether copying a `T` only copies its bits: it is copyable, and neither it nor a part of it has an `@on_copy`, as a `@bit8` constant. |
| **`@is_same`** | `(T, U)` | Whether `T` and `U` are one type (aliases are their types; `ref` counts), as a `@bit8` constant. |
| **`@is_sendable`** | `(T)` or `(value)` | Whether a `T` may move to another thread ([Threads and sharing](#threads-and-sharing)), as a `@bit8` constant. |
| **`@is_shareable`** | `(T)` or `(value)` | Whether several threads may use a `readonly` reference to one `T` at once, as a `@bit8` constant. |
| **`@is_scoped`** | `(T)` or `(value)` | Whether `T` is a scoped structure or a format, as a `@bit8` constant. |
| **`@require_sendable`** | `(T)` or `(value)`, a statement | `E100` unless `@is_sendable(T)`, naming the part of `T` in the way. Runs nothing. |
| **`@require_shareable`** | `(T)` or `(value)`, a statement | `E100` unless `@is_shareable(T)`, likewise. |
| **`@mem_eql`** | `(left: T, right: T): @bit8` | Bit equality of two values of one type: what `==` does for a type with no `@eql` hook in it, whatever hooks it has (so an `@eql` body can use it). Neither side is moved or copied; different types are `E010`. |
| **`@test_count`** | `(): @bit_native` | How many tests the program runs (its own `test` blocks, not a mounted library's; [Tests](#tests)), as a constant. |
| **`@test_name`** | `(index: @bit_native): @byte_buffer` | The name of test `index`, counting from 0 in declaration order. Past the last traps. |
| **`@test_function`** | `(index: @bit_native): ref function () nothing` | Test `index`'s body as a function value. Past the last traps. |
| **`@layout_count`** | `(T)` or `(value)` | How many leaves `T`'s layout has, as a `@bit_native` constant. The walk goes into structures (private fields too) and arrays (one leaf per element) and stops at the builtin scalars; an `either`, a tagless `either`, a `ref` or another builtin is one leaf. |
| **`@layout_path`** | `(T, index: @bit_native): @byte_buffer` | Leaf `index`'s field path from the start of `T`, fields joined by `.` and elements as `[i]` (`"axis.y.data"`, `"colors[2]"`; empty for a leaf that is `T` itself). Past the last traps. |
| **`@layout_offset`** | `(T, index: @bit_native): @bit_native` | Leaf `index`'s offset in bytes from the start of `T`, in its C layout. Past the last traps. |
| **`@layout_size`** | `(T, index: @bit_native): @bit_native` | Leaf `index`'s size in bytes. Past the last traps. |
| **`@layout_scalar`** | `(T, index: @bit_native): @byte_buffer` | Leaf `index`'s type as written (`"@fbit32"`, `"ref Node"`). Past the last traps. |
| **`@fields`** | `(value, visitor)`, a statement | For each field of the structure `value` the call can see, in order, calls the hook `@field(visitor, name: @byte_buffer, ref field)`: the overload whose parameters are exactly the visitor's type, `@byte_buffer` and the field's type (a `ref` field passes the reference it holds). Each operand is a place or a `ref` of one; a call it reads through runs once. A type of field with no overload goes to the visitor's own `@field[T]`, if its body has one ([Any type at all](#any-type-at-all)). Of an `either`, it calls the visitor's `@variant`, then `@field` for what is in it. A field that neither takes, a value of another kind, and `@fields` as a value are `E098`. |
| **`@build`** | `(T, source): T else E` | A new `T`, made of what `source` gives for each field ([Any type at all](#any-type-at-all)). A call that can fail. |
| **`@sees_all_fields`** | `(T)` or `(value)` | Whether `@fields` walks all of a `T` from here, as a `@bit8` constant: `T` is a structure with no private field that this code can't reach, or an `either`. Behind it where it is false, `@fields` and `@build` ask for nothing. |
| **`@variant_count`** | `(T)` or `(value)` | How many variants the `either` `T` has, as a `@bit_native` constant; 0 for any other type. |
| **`@variant_name`** | `(T, index: @bit_native): @byte_buffer` | The name of variant `index` of the `either` `T`, counting from 0. Past the last traps. |
| **`@type_doc`** | `(T): @byte_buffer` | What the `///` comment over `T` says, as Markdown, a constant ([Comments as text](#comments-as-text)). |
| **`@field_doc`** | `(T, index: @bit_native): @byte_buffer` | The same of a field of the structure `T`: of the one that `@fields` walks as `index`th from here, counting from 0. Past the last traps. |
| **`@variant_doc`** | `(T, index: @bit_native): @byte_buffer` | The same of variant `index` of the `either` `T`. Past the last traps. |
| **`@embed_file`** | `(path): @byte_buffer` | The bytes of the file at `path`, a constant. `path` is a string literal, relative to the folder of the source file it is written in; a file that cannot be read is `E104` where the call is checked. The bytes of one with 16 or more start at an address that is a multiple of 16, so it may hold a table of numbers. |
| **`@type_name`** | `(T): @byte_buffer` | `T` as written, with its namespace and generic arguments (`"Standard.Collections.List[Standard.Int]"`), a constant. |

Atomics are sequentially consistent unless the name carries an ordering
before the width: `@atomic_<op>_<order>_W` and `@atomic_fence_<order>`, with
`relaxed`, `acquire`, `release` or `acq_rel`. A load cannot be `release` or
`acq_rel`, a store cannot be `acquire` or `acq_rel`, and a fence cannot be
`relaxed`; such a name is not an intrinsic (`E021`). Operands must be exactly
`@bitW`, the address is a `ref @bitW` (`ref place`), and every access is
aligned to its width. A compare-swap's failure ordering is the strongest one
valid for its ordering (`acquire` for `acq_rel`, `relaxed` for `release`).

Every numeric intrinsic is defined on every input: no shift, rotation,
count or conversion is undefined, and only integer division panics
(below). On `@fbit128` the float operations and the conversions to or
from it are `E078` where they are reachable: no target has them.

The constant evaluator folds a numeric intrinsic on constant operands
to exactly the bits the run-time operation gives, at the operation's own width
(so a `=>` function over them is a constant on constant arguments, and
`SQRT_2: @fbit64 = @f_sqrt_64(2.0)` is a constant global). A NaN
result is never folded, since targets make different NaNs; the call is
then an ordinary run-time operation (and a global initialized by one is
`E038`).

### Integer division

Integer arithmetic wraps in two's complement, with one exception: division
and remainder have no wrapped answer, so they panic instead, in every build
mode and on every target:

- `@i_div_W`, `@i_div_u_W`, `@i_mod_W` and `@i_mod_u_W` with a zero divisor
  panic with `division by zero`;
- `@i_div_W` and `@i_mod_W` of the minimum signed value (`0x80…0`) by `-1`
  (all ones) panic with `division overflow` (the quotient does not fit, and
  the remainder, though mathematically `0`, is computed by the same
  division).

Otherwise signed division truncates toward zero and the signed remainder
takes the dividend's sign (`-7 / 2` is `-3`, `-7 % 2` is `-1`). The panic is
an ordinary `@panic` whose site is the intrinsic call, so it prints the
message and stack trace and exits with `101`. `Standard`'s `/` and `%` on its
integer types call these intrinsics, so they panic the same way. The check
costs nothing when the divisor is a constant that rules it out (any nonzero
constant for an unsigned division, any but `0` and `-1` for a signed one): it
is not emitted.

A division that panics whatever runs before it is a compile-time error,
`E085`, wherever it is compiled (in every function, called or not, but never
in an arm a constant condition rules out):

- a constant zero divisor, whatever the dividend;
- a constant minimum signed value divided by a constant `-1`;
- a call to a `=>` function whose body reaches one of these with the call's
  constant arguments (`value / 0x0 as Int32` through `Standard`'s `@div`);
- a global's initializer that divides that way.

Literal arithmetic (`1 / 0`, §2) is folded before any type is known and is
the same `E085`.

A call to a `=>` function whose constant arguments reach a `@panic` with a
literal message (or a hole-free f-string) is `E085` the same way, with that
message. This is how `Standard`'s integer overflow checks report a constant
overflow: `Int8.MAX + 1` is `attempt to add with overflow`
(without `@builtin.Build.overflow_checks` the check is not compiled and the sum
wraps). Its floats do the same for what IEEE 754 calls an invalid operation,
which makes a NaN from numbers: `Float.INFINITY - Float.INFINITY` is `infinity -
infinity is not a number` under `@builtin.Build.nan_checks`, and a NaN without.
The intrinsics (`@f_sub_W`, ...) are IEEE's in every build.

The raw memory builtins (`@write`, `@read`, `@drop`) are for buffer and
allocator authors: they move values in and out of memory the compiler does
not track (behind a `ref`), so whether a slot is full is up to the caller.
Assignment through a `ref` (`p = value`) is for a full slot (it drops the
old value); `@write` is for an empty one. They need a `ref` to a known type
(`E010` for `ref unknown`: there is no type to move or drop). `@needs_drop`
is a constant, so `if @needs_drop(T)` lowers only the live arm.

The reflection tests (`@has_field`, `@has_method`, `@has_function`,
`@has_constant`, `@has_variant`, `@has_hook`, `@is_copyable`, `@compares_bits`, `@copies_bits`, `@is_same`,
`@is_sendable`, `@is_shareable`, `@is_scoped`) let a generic body ask what
its type arguments have. Each is a `@bit8` constant per instance, true
only on an exact match of what a use would find there: the member is
named by its identifier (`E022` otherwise), looked up through a `ref`
as member access is, visible from the test (a private member out of
reach is not there), and of exactly the stated type. A method's or
function's type is a function type written without `ref`, failure outs
included (`function (ref Iterator[T]) T else nothing`; `E010` for any
other type); a generic member never matches. A hook is named by its
`@`-name (not an intrinsic's, `E022`) and its type is stated whole,
`function (ref T, ref W) nothing` for `@format`; an overload that can
fail never matches. An operator's hook (`@add` to `@greater_equal`, `@eql`,
`@negate`) is found as the operator finds it: `function (T, T) Bool` is
true of a `<` that takes its operands by value and of one that takes them
as `readonly T`s. A stated `readonly T` says the operand may only be read, which
a hook that takes a plain `ref T` cannot promise. Anything else is a false
test, which is silent: a missing member, one of another type, or a type
with no members (a builtin, an array, a function reference). A found
member's name is a use of it (hover, references, rename). A method's
type states its receiver first, `ref T` or `T` for `self: T`; one
that takes anything else first is no method's, so its test is false.

Where a member test holds and is not known true (it is false here, or
a template's answer waits on its parameters), the member is
**assumed**: a use of it checks against the stated type, so both arms
of an `if` on a test are checked in every instance and the arm the
test rules out must be valid as if the member existed. A test holds in
code that runs only when it is true: the `then` of `if t`, the `else`
of `if not t`, the right side of `t and …` and the `then` after it, and
the right side and `else` of `not t or …`. There `value.name` is a
place of type `F`, written, read and borrowed like a field behind a
`ref`; `value.name(…)` and `T.name(…)` take their arguments and give
their outs as the stated function type says (one that can fail must be
handled where it is called, like any call that can fail); `T.NAME` is
a value of type `C`; and `.Name` (or `T.Name`) builds a `T` and
matches as a `match` arm's tag, its payload a `P` (none when the test
states none), even on a `T` that has no variants; and an operator,
`-`, a call `@name(…)`, an f-string hole, a format slot and a
conversion that take exactly the stated parameters and give its outs
bind a stand-in hook of the stated type. A held test changes
nothing: the real member is
the one found. Moves and drops in a ruled-out arm count as a run-time
`if`'s do (`E063` after it). Only the arm the test picks is compiled,
so nothing assumed is ever run. Own names (a bare `NAME` in the type's
own body) and a member's address (`ref T.name`) are never assumed.
What an `if` proves also holds after it, to the end of the block, when one
side of it never gets there: after `if not t { return }`, or one that ends in
`@compile_error`, `@panic`, `break` or `continue`, `t` holds.
A comparison of `@variant_count(T)` with `==` or `!=` assumes nothing, but rules out as well: behind
`@variant_count(T) != 0x0`, which is true of an `either`, nothing is instantiated for a structure.
A `=>` function that takes no arguments and gives a condition (a `@bit8`, or the
type `@condition` names) proves at a call what its body proves,
through others like it: with `can_sort[T]: function () Bool =>
@is_copyable(T) and can_compare[T]()`, code behind `can_sort[T]()` relies on both
tests.
What a ruled-out arm calls is checked against its signature only: the function
is not instantiated for the types the test rules out, so what its body needs of
them is no error. A type the arm names is still laid out, hooks
and all, so it must be one the program could have.
Where an `@is_copyable(T)` test holds and is not known true, `T`
copies: a by-value use there copies instead of moving, so the arm it
rules out may use a move-only `T` twice. Where an `@is_sendable(T)` or
`@is_shareable(T)` test holds, a requirement of `T` does too.

`@size_of` and `@align_of` are computed during lowering and are always
constants. The `@layout_*` intrinsics answer per instance, like the
reflection tests: with a constant index each is a constant, and the
leaf-listing ones (all but `@layout_count`) take a type of at most 65,536
leaves (`E083`). Pointer math goes through `ref unknown`: cast a typed reference
to it (`ref value as ref unknown`), move it with `@ptr_add`, and cast it back
(`as ref T`), which auto-dereferences like any reference.
The compiler has no operating-system intrinsics. OS access is library code:
`extern`s and `assembly function`s chosen by `@builtin.Target` (`Standard.Os` uses
`kernel32` on Windows, system calls on Linux, and the C library on macOS,
where Apple supports no other), so programs do not depend on a separate C
library. What the compiler itself needs from the platform, it asks for
through the platform hooks (§8).
`@compile_error` is a **compile-time marker**, not a runtime builtin call: it
is never compiled in the dead arm of a constant condition, it is removed with
its function when that function is unreachable, and otherwise it is reported
as `E031` (see Constant conditions and `@compile_error`); a survivor reaching
IR verification is an internal error. Builtin calls that
do reach IR are checked against the builtin signature table; `@load_u8` takes
two in-args (`ref #bit8`, `#bit_native`) and yields `#bit8`, while `@store_u8`
takes three in-args (`ref #bit8`, `#bit_native`, `#bit8`) and yields nothing.

## 4. Functions & Control Flow

### Function Signatures & Multi-Return

To return values from a function, named return variables **must** be specified in the signature. The `return` keyword takes no arguments; it simply returns the current state of the named return variables. Each starts empty and must be set on every path that returns (§1, `E065`).

```lilac
multi_func: function () result_1: @bit8, result_2: @bit16 {
    result_1 = 0x1
    result_2 = 0x2
    return
}

val1: @bit8, val2: @bit16 = multi_func()
```

The outs may also be parenthesized, as a function type writes them
(§4, "Function values"): `multi_func: function () (result_1: @bit8, result_2:
@bit16) { … }` is the same declaration, and so is `else (code: @bit32)` for
failure outs.

A caller need not bind every result. The bindings take the results left to
right, and the results past them are dropped at the end of the statement
(`@on_drop` runs, so nothing leaks). A call used as a value is its first
result, and a call statement drops all of them:

```lilac
val1: @bit8 = multi_func()   // result_2 is dropped
multi_func()                 // both are dropped
```

Binding more values than the call returns, or using a call that returns
`nothing` as a value, is `E022`.

### Functions that can fail

A function that can fail declares its failure outs after `else`, following
its success outs (`else nothing` when a failure carries no value):

```lilac
get: function (self) value: T else nothing
map: function (size: @bit_native) memory: ref unknown, length: @bit_native else error: Error
```

`return` (or reaching the end of the body) succeeds; `fail` fails. Like
`return`, `fail` takes no arguments: set the failure outs first. `fail` in
a function that cannot fail is `E058`.

```lilac
halve: function (n: @bit32) half: @bit32 else odd: @bit32 {
    if @i_less_than_u_32(@i_mod_u_32(n, 0x2), 0x1) {
        half = @i_div_u_32(n, 0x2)
        return
    }
    odd = n
    fail
}
```

A call that can fail must be handled where it happens, in one of three
forms; anywhere else it is `E057` (there is no automatic propagation: to
pass a failure on, handle it and `fail`, or write `else fail`). Each binds outs **by position**,
under any names; binding fewer than there are drops the rest, and more is
`E062`:

```lilac
// Guard: the success outs land in the current scope. The `else` block
// (with optional `-> captures` of the failure outs) must leave: it ends in
// `return`, `fail`, `break`, `continue`, `@panic`, `@trap` or a call of a
// function that never returns (E059).
half: @bit32 = halve(n) else -> odd: @bit32 {
    return
}
half = halve(n) else { return }         // an assignment takes the first out
halve(n) else { return }                // the statement form binds nothing
half: @bit32 = halve(n) else fail       // fails with the call's failure outs

// If: success outs in the `then` block, failure outs in the `else` block.
if halve(n) -> half: @bit32 {
    ...
} else -> odd: @bit32 {
    ...
}
half = if halve(n) -> half: @bit32 then half else 0x0
half = if halve(n) -> half: @bit32 then half else -> odd: @bit32 => odd

// Loop: repeat until the call fails.
loop if lines.next() -> line: Text {
    ...
}
```

A guard's whole `else` may be `fail`: the function then fails with the
call's failure outs, which must be of the types of its own, in order
(`E062`).

An assigning guard assigns after the call, so a place is left as it was when
the call fails. In an `if` value each side's captures are in scope in that
side only and drop once its value is taken, so a scoped value cannot borrow
one (`E080`, for a `match` value's captures too).

Captures on a condition that cannot fail, and a guard on a call that
cannot fail, are `E062`. The declaration shorthand may fail too:
`arena: Arena.new(size) else -> why: Os.Error { return }`.

A function that can fail cannot be a function value, and no function
value can have a failing type, `ref function (…) T else E` (`E057`).
Such a type, `function (…) T else E`, is only named: by an alias's
target, and by a reflection test stating a member's type. An `extern`,
an `export` (`E028`) and a hook (`E022`) cannot fail.

### Function values

A function value is a reference to a function's code, `ref function
(params) outs`. `ref f` takes the address of the function `f`, also by path
(`ref A.B.f`) or as a type's member (`ref Type.make`). A method's receiver
becomes its first parameter: `ref Box.get` is a `ref function (ref Box)
@bit32` for `get: function (self) value: @bit32`, and `ref Box.take` takes a
`Box` for `self: Box`. There are no bound methods (`ref box.get` is `E086`).
A function named without `ref` is `E077`.

```lilac
double: function (value: @bit32) result: @bit32 => @i_mul_32(value, 0x2)

apply: function (f: ref function (@bit32) @bit32, value: @bit32) result: @bit32 {
    result = f(value)
}

main: function () nothing {
    four: @bit32 = apply(ref double, 0x2)
}
```

A declaration whose out is `never` does not come back from a call:

```lilac
exit: function (code: Int32) never { … }

port: Int = Int.parse(text) else { Process.exit(1) }
```

Every path through its body must end in `@panic`, `@trap`, another such
call or a `loop` nothing leaves: one that reaches its end or a `return` is
`E094`, and an `extern` is believed. A call ends the path it is on, as
`@panic` does: nothing after it runs, no drop either, and as a value it has
whatever type is expected. It has no failure outs (`E001`), and its
function type, as a value, has the out `nothing`.

A function type's outs are `nothing`, one slot, or a parenthesized list
(`ref function (n: @bit32) (quotient: @bit32, remainder: @bit32)`), as in
Go, so a function type inside a slot list ends at its out: `apply` above
takes `f`, then `value`. `()` is `nothing` (`E001`). A declaration may parenthesize its outs
the same way, or leave them bare (§4, "Function Signatures").

Hooks and intrinsics are not values (`E021`), nor are a function that can
fail (`E057`) or a variadic `extern` (`E028`). A local shadows a function:
`ref f` of a local `f` is the local's address, so `ref` of a function
reference is a double reference (`E087`).

**Generic instances.** A generic function's value is one instance, named
with its arguments as at a call: `ref id[@bit32]`, `ref Box[@bit32].make`,
`ref Plain.pick[@bit8]` (a generic static of a plain type) and `ref
Box[@bit8].convert[@bit32]` (a generic method of a generic type: the
type's arguments, then its own). The arguments are never inferred: `ref
id` is `E044`, as is a wrong count or arguments on what takes none. An
instance whose body fails is `E042` at the `ref`, as at a call. Inside a
generic body `ref id[T]` is the instance at each instance's `T`. Without
`ref`, `id[@bit32]` is `E077`.

**Calls through a value.** Any expression of a function reference type is
callable: a local or parameter (`f(x)`), a field (`machine.step(x)`), a
global or constant (`HANDLER(x)`), a call's result (`pick(0x1)(x)`) or any
other expression (`(if fast then quick else slow)(x)`). A call through a
value never passes `self`: members of a type share one namespace, so
`value.f(x)` calls the method `f` when `f` is a method and the field `f`
when it is a field, decided per instance in a generic body.

The callee is evaluated first, then the arguments left to right, so a field
callee is read before an argument can move or reassign its structure.

### Closures

A parameter whose type is a function type with no `ref` takes **any
function**:

```lilac
apply: function (value: Int, change: scoped function (Int) Int) Int => change(value)

apply(4, double)                          // a plain function, by its name
apply(4, (value) => value + step) // a closure
apply(4, Adder { by = 3 })                // a structure with a `@call` hook
```

- The function is generic without saying so: it is compiled for each function
  it is given, so a call through the parameter is a direct one. It has no one
  address (`ref apply` is `E044`), and only what is no hook, `extern` or `export`
  may take one (`E077`).
- `scoped function (…) …` takes one that may **borrow**: it is only called, or
  passed on to another such parameter, while the caller waits. A plain
  `function (…) …` may be **kept**, so what is given owns what it uses; one that
  borrows is `E072` there.
- What is given fits when it takes and gives what the type says, else `E010`. A
  `readonly T` parameter fits a stated `ref T`, as for a function value.
- A local may have such a type too. It holds the one function it was given.
- `@call: function (self, …) …` makes a structure callable: `value(x)`. It is the
  structure's only one and takes `self` by reference (`E022`).

**A closure** is a function written as a value: `function (a, b) => a + b`, or
with a block. As an argument of a call it may leave out the word `function`:
`(a, b) => a + b`, `(n) result: Int { … }`, and `{ … }` for a block that takes
nothing. Anywhere else the word stays (`E001`), since `(ready) { … }` there is a
condition and its block. Parameter types may be left out where the place says them, and so
may the outs with `=>`; what nothing says is `E105`. A block sets its outs by
name, so it writes them. `return` leaves the closure. A closure cannot fail
(`E057`).

In a function's body `name: function (…) … { … }`, or with `=>`, is a closure
with a name, one that borrows.

**The variables around it** are used by their names. Nothing lists them. A
closure is a structure with a field for each variable it uses:

- One that borrows is a scoped structure of references, `readonly` for each
  variable it only reads. It sees and makes changes, and every rule for scoped
  structures and their fields holds for it: what it borrows may not move, drop
  or be replaced before its last use (`E080`, `E099`), and threads may share it
  only if it changes nothing (`E100`).
- One that is kept has a copy of each, made where the closure is written: the
  last use of a value moves it, and so does any use of one that cannot be
  copied (`E063` after). Changing one changes the closure's copy, which stays
  from call to call. A `ref`, a `self` or a scoped value cannot be kept
  (`E106`).
- Neither may point a variable of the function around it elsewhere (`E106`).

A closure allocates nothing. Its type has no name, so it is held by locals,
parameters and what is generic, never by a declared field or out.

### Control Flow

A condition (`if`, value `if`, `and`/`or` operands) is a `@bit8` tested for
non-zero (`0x0` is false; any other value is true). A condition of any other
type must have exactly one `@conversion` to `@bit8` (so a library `Bool`
works); otherwise it is `E010`. Wider containers are never tested implicitly:
compare explicitly (`@i_less_than_32(i, n)`, `x == 0x0`).

As a value, what `not`, `and`, `or`, `!=` and a built-in `==` make is of the
type the program's `@condition` names:

```lilac
@condition: alias Bool
```

It is a structure whose one field is a `@bit8`, with no RAII hook (`E022`),
which then holds 1 or 0, and no conversion runs. `Standard` names its
`Bool`, so `$"{not x}"` prints `true` or `false`. A program has one
(`E034`). Where a `@bit8` is wanted the value is the `@bit8` itself, as it
is everywhere in a program with no `@condition`.

If expressions take a value to conditionally call code:

```lilac
if condition {

}
```

You can also attach else blocks to ifs:

```lilac
if condition {
    
} else {

}
```

`else` takes any statement, so `else if`, `else break` and `else return`
need no braces:

```lilac
if a {
} else if b {
} else return
```

An `if` used as a value is written `if c then x else y` (`then` is a keyword;
the `else` branch is required):

```lilac
status: @bit8 = if 0x0 then 0x0 else 0x1
```

A call that can fail is a condition too: the `if` takes its `then` block
when the call succeeds, and binds its outs with `-> captures` (see
*Functions that can fail* above). Any other call is its first out, tested
as above.

`loop` repeats any single statement until a `break`:

```lilac
loop {
    // This will loop infinitely.
}
```

A conditional loop is just `loop` over an `if`. When the loop's
statement is an `if` chain with no final `else`, the chain ends with an
`else break`: the loop runs while one of its conditions holds (or, for
a call that can fail, while it succeeds), and ends once none does.

```lilac
val: @bit8 = 0x0
loop if @i_less_than_8(val, 0x1) {
    // do work
}

loop if a {
    // while `a`
} else if b {
    // while `b` but not `a`
}
```

An explicit `else` is kept as written (`else break` is still allowed),
so `loop if c { … } else { … }` runs until something in it breaks. To
repeat an `if` with no `else` and no implicit `break`, write
`loop { if c { … } }`.
The intrinsic form needs no operator binding. Once `@less_than` is defined for
the operand types (see §8), the idiomatic form `loop if val < 0x1` works identically.

`continue` skips the rest of the innermost loop's body and starts the next
iteration, so a `loop if` re-tests its condition:

```lilac
i: @bit32 = 0x0
loop if @i_less_than_32(i, 0xa) {
    i = @i_add_32(i, 0x1)
    if @i_less_than_u_32(@i_mod_u_32(i, 0x2), 0x1) {
        continue // skip even numbers
    }
    // odd numbers only
}
```

`break` and `continue` outside a `loop` are `E022`.

### Pattern Matching

The **`match`** statement inspects either tags and byte patterns. Match statements are **not required to be exhaustive**. If no valid branch matches, execution silently falls through (equivalent to an implicit empty `else {}` branch).

```lilac
match enum_val {
    .Some -> value: @bit16 {
        return
    }
    .None => return
}
```

A pattern may name the either (`Optional.Some`, `Optional[T].Some`); it must
be the either being matched, and lowers exactly like `.Some`.

You can attach else to the end of a match to catch invalid matches:

```lilac
match enum_val {
    .None => return
} else {
    return
}
```

A capture follows the field rule of §1: a payload that copies is copied,
and one that does not moves out of the matched value, which is then used
up (it does not drop again). That needs an owned value (a local, a
by-value parameter, a field of one, or a temporary such as
`match make() { … }`) whose either has no `@on_drop` of its own; matching
through a `ref` cannot move a payload out (`E064`). A `match` that names
every variant has no fall-through path, so an out set in every arm is set.

A **reference capture** `-> name: ref P` on a payload of type `P` is the
address of the payload inside the matched value: nothing is copied or
moved, so it works through a `ref`, on an either with its own `@on_drop`, and
on a payload that does not copy. Writes through it change the matched
value in place (`name.field = x`; `name = value` drops the old payload and
stores the new one, as an assignment to any `ref` does), and
`name = ref other` rebinds `name`, leaving the value alone. On a payload
that is already a reference (a variant declared `Some: ref X`) `ref P` is
`P` itself (there is no `ref ref`), so the capture is the stored
reference, copied as before. The matched value must be in memory: a
temporary (`match make() { .Some -> v: ref P … }`) is `E086`, since it is
gone when the arm ends; in a generic body it is `E042` where an instance
is made. A capture names the payload's own type
(`ref` of another is `E010`). Like every `ref`, it is not valid after its
value changes variant (`optional = .None`) or ends.

```lilac
match optional {
    .Some -> value: ref Counter {
        value.count = @i_add_32(value.count, 0x1)
    }
}
```

`Optional.get_ref` gives the same reference from a function
(`if slot.get_ref() -> value: ref T { … }`).

Arm patterns are tags (`.Some` or `Enum.Some`); a payload binds with
`-> name: Type`, and a single statement arm shortens to `=>`. A match on a
bit container (`@bitN`) takes literal patterns instead: integers (`0x1`,
`42`, `-1`) and characters (`'a'`, its Unicode scalar value), each compared with
the scrutinee's bits. A literal that needs more bits than the scrutinee
holds is `E060`, and a float or string literal is not a pattern of one (`E090`).
A value of any other type but an either's variants, a `@byte_buffer` or a
reference takes any literal it can be compared with by `==` (number, negative
number, character or string), and the arm is taken when `value == literal` is
true: the same `@eql`, found the same way, with the same errors. The value is
read once, and the arms are tried in order.

A `match` is also a value: each arm is `=> value`, and `} else value` gives
the rest's. It needs no `else` when its arms name every variant of an
either; otherwise leaving it out is `E095`, which lists the variants with
no arm, and a value matched with literals always needs one. An either whose
tag is no variant's (zeroed memory, or a C enumeration's) traps in a `match`
value with no `else`. An `else` belongs to the nearest `match` or `if`
before it, so a `match` value with none inside an `if` value's `then` goes
in parentheses. Because an arm
starts with `.`, a `.` at the start of a line never continues the previous
line's expression as a member access. The name after a `.` (a member's, a
path segment's, a tag's) is on the `.`'s line: a `.` ending a line is an
error, not an access of the next line's first name.

```lilac
match number {
    .Some -> some: @bit32 {
    }
    .None => return
}
```

## 5. Variables, References & Immutability

### Variable Declaration

Variables are declared using `name: Type = value` syntax. Two shorthands
avoid writing the type twice: `name: Type { fields }` means
`name: Type = Type { fields }`, and `name: Type.function(args)` means
`name: Type = Type.function(args)`. Both work for generic types
(`b: Box[@bit32] { value = 0x1 }`, `b: Box[@bit32].new(0x1)`).

In the second, `function` is a static function of `Type` (declared in its
body, without `self`) that returns exactly one `Type`; anything else is
`E056`. The segment before `(` is always the function and the rest is the
type, so `name: A.Pair.make[@bit8](x)` calls `make[@bit8]` on `A.Pair`, and
a namespace there is an error.

**Where a type is expected, `.function(args)` calls that type's own function**, by
the same rule: `Player { items = .new() }`, `points.add(.at(1, 2))`,
`best = .Some(.zero())`, `place = .parse(text) else fail`. The type is expected in
the places a bare `.Variant` takes it from. A name in a type's body is declared
once, so `.name` is never both a variant and a function.

A type is not callable: there is no
`Type(args)` and no `@init` hook. A constructor is an ordinary static
function with a name that says what it does (`create`, `with_capacity`);
plain functions do not overload, so each constructor gets its own name.

```lilac
counter: @bit32 = 0x0
user: Object {}
custom_user: Object.new(0x1, "Lilac") // `Object = Object.new(0x1, "Lilac")`
```

Redeclaring a name in the same block is `E020`; a nested block may shadow
an outer local (or a global) until it ends.

A local declared with `=>` in place of `=` is **fixed**: set once, where it
is declared (`limit: Int => 4`, `a: A, b: B => f()`, `n: Int => f() else {
… }`). Its value, its fields included, is readonly: it is read, copied and
given to a `readonly` parameter, but assigning it, or lending it where it
could be changed (a `ref` parameter, a bare `self`), is `E082`. It moves
like any other local. What a `ref` it holds points at is not its value, so
that may still change, though a fixed `ref` is never rebound. The value is
computed when the declaration runs, so it need not be constant.

### Global variables

A top-level `name: Type = value` declares a **global**: one mutable,
statically allocated value for the whole program, read and assigned like a
local (`count = @i_add_32(count, 0x1)`, `origin.x = 0x9`, `ref count`).
`name: Type` with no initializer is a zeroed global. A top-level
`name: Type => value` is an inline constant instead (§7), with no storage.
Globals are top-level only; a type's body declares constants (see Structures).

The initializer is evaluated at compile time and must be a constant
expression (the forms in §2's constant-condition table, plus structure
literals and either variants of constants, also of types with hooks, since
building a value runs none: `slot: Optional[Buffer] = .None`); anything
else is `E038`. No code
runs before `@entry`, so a global needing a computed value is declared
zeroed and assigned at run time. A global is never dropped: its `@on_drop`
hook, if any, does not run at exit.

A **`thread_local`** global is one per thread: `name: thread_local Type =
constant` (or with no initializer, zeroed). Each thread's own starts from the
constant, whatever other threads have written, and ends with the thread.
Nothing runs then, so its type may have nothing to drop (`E102`). Its
address differs per thread, so an initializer cannot hold it (`E038`), and a
function cannot store a reference into one where a parameter points (`self`
too): a job is handed back when its thread has ended (`E080`). `thread_local`
is an ordinary name anywhere but before a type there; anything but a global
declared with it is `E001`. A target with no operating system has one thread,
and one of each. Another thread may use one it is lent by `ref`, as with any
global (§8, "Threads and sharing").

```lilac
depth: thread_local Int = 0
```

```lilac
count: @bit32 = 0x2A
origin: Point = Point { x = 0x3, y = 0x4 }
scratch: @array(@bit8, 64)   // zeroed
```

An initializer may also hold **addresses**: a function's (`ref f`, a
function value) and another global's (`ref other`), in a field or an either
payload, also cast to another `ref` type (`ref count as ref unknown`), or given to a
`=>` function that puts it there (`Lazy[Int].new(ref make)`).
That makes static tables of functions (vtables) globals. An address is
known only once the program is linked, so nothing in an initializer
computes with one: comparing it, branching on it or reading it as a
number (`@ptr_to_address`) is `E038`.

```lilac
Table: structure {
    add: ref function (context: ref unknown, amount: @bit32) nothing
    total: ref function (context: ref unknown) total: @bit32
}

COUNTER_TABLE: Table = Table { add = ref counter_add, total = ref counter_total }
counter_sink: Sink = Sink { context = ref counter as ref unknown, table = ref COUNTER_TABLE }
```

### Parameters and `self`

A by-value parameter (`x: T`) takes ownership: the caller's value moves
in (or is copied, for a type that copies) and the callee drops it unless
it moves it on. A `ref T` parameter borrows: the caller keeps ownership,
and nothing behind the reference moves out (`E064`). Both are passed by
address; only ownership differs.

The bare `self` receiver is `self: ref T`: the method may read and change
it. One that only reads it writes `self: readonly T`. A method that
consumes its receiver writes `self: T` (`get: function (self:
Optional[T]) value: T else nothing`), so `found.get()` moves `found` at
the call site. `@on_drop`, `@on_copy` and the other hooks keep the bare
`self`.

### Readonly parameters

A `readonly T` parameter (`length_of: function (text: readonly String)
Int`) is a reference the function only reads. It is passed by address
like a `ref T` (the same slot in the IR and the C ABI, and `O` in place
of `R` in a symbol), but the caller writes no `ref`: a place (a local, a
field, a `ref` call's referent) is borrowed where it is, and any other
value (a literal, a call's result, an operator's) is converted to `T`
if needed and kept in a statement temporary, so `String.words("a b")`
and `area(rectangle)` copy nothing. A `ref T` or `readonly T` value
passes as it is. A method opts in with `self: readonly T`; the bare
`self` is a `ref`, which may change it.

Nothing is readonly unless it is written so. `readonly T` may be
declared wherever a reference is: a parameter, an out, a local, a
capture (`.Some -> value: readonly T`), a function type's slot (`ref
function (readonly T) Bool`) and a scoped structure's field. On any
other slot (an ordinary structure's field, a payload, a global), or on
`ref unknown` or a function reference, it is `E082`; `readonly ref T`,
`readonly readonly T` and `readonly function (…)` are parse errors
(`E001`).

Only a parameter borrows what it is given unasked. Every other readonly
slot is set with `ref`, as a `ref` one is (see References below):
`held: readonly Loud = ref loud`, `item: readonly T = ref
items.read(i)`. A plain value there is `E010`, with a fix that writes
the `ref`. Like a `ref` variable, a readonly one stands for what it
points at: `view = ref other` rebinds it, and `view = value` would write
through it, which is `E082`.

It is deep: what a readonly reference reaches, through fields, through
`ref` fields and through `@array_at` of an array inside it, is readonly
too, and so is `ref` of such a place. A call never makes its results
readonly: what it hands back is what its outs declare, so a function
that reads its argument and hands back a reference into it declares a
`readonly` out. `Standard`'s accessors come in pairs on this rule: `get`
takes the bare `self` and hands back a `ref T` to change in place, and
`read` takes `self: readonly …` and hands back a `readonly T`.

Changing a readonly value is `E082`: assigning it or anything inside it;
giving it to anything declared `ref` (a `ref`
parameter, a `ref` out, local, capture or scoped field, the receiver of a
bare-`self` method, the operand of a hook whose parameter is a `ref`, a
cast to its own `ref` type); and `@write`, `@read`, `@drop` or a
non-load atomic through it.
Hooks opt in: `@eql: function (a: readonly T, b: readonly T) Bool`,
`@format: function (self: readonly T, out: ref W) nothing`. A cast
through `ref unknown` forgets readonly: that cast is the explicit way
out, and the compiler does not check it. A view (`MemoryView[T]`, `String`'s
views) holds readonly references and only reads.

A function value whose parameter is `readonly T` fits a stated `ref T`
slot (a `ref function (ref T) Bool` parameter, a reflection test's
stated type), since it takes whatever a `ref` takes, and one whose out
is a `ref T` fits a stated `readonly T` out. The reverse does not hold.

### What a `ref` parameter may do

A `ref T` parameter is lent for the call: the function reads and changes
what it points at, passes it on to other functions, and may hand back a
reference into it. It cannot keep it, since nowhere it could be kept takes a
plain `ref` ("Where a reference may live", below). So the caller's variable
is free again after the call (§1):

```lilac
Mapping: structure {
    sum: Int

    write: function (self, word: Int) nothing {
        self.sum += word
    }

    @on_drop: function (self) nothing {
    }
}

unmap: function (mapping: Mapping) nothing {
}

main: function () nothing {
    mapping: Mapping = Mapping { sum = 0 }
    mapping.write(1)
    unmap(mapping)   // moves: `write` handed nothing back
}
```

Code that does keep the address, in an `unsafe ref` field, promises that
what it points at outlives it. When it hands back a value with that field,
the caller's variable is still borrowed until the value's last use.

`lent T` is the old name for `ref T` in a parameter, and means the same.

### References & Auto-Dereferencing

References are denoted by the **`ref`** keyword. In Lilac, `ref` acts as a type modifier flag rather than a wrapper container. Because a type cannot be flagged as a reference twice, double references (e.g., `ref ref @bit32`) are syntactically invalid unless wrapped inside a structure.

```lilac
variable: @bit32 = 0x0
reference: ref @bit32 = ref variable
```

**A `ref` variable stands for what it points at**, in every use. A
"variable" here is any named place of a `ref T` type: a local, a
parameter, an out, a capture, a field, a global, and a call that hands
back a `ref T` (`items.get(0)`). The reference itself is reached only by
writing `ref`:

* Reads: `reference + 0x1`, `twice(reference)`, `$"{reference}"` and
  `reference.method()` use the `@bit32` it points at. `reference + 0x1`
  invokes `@add` on the underlying value; there is no pointer
  arithmetic (a raw address is a `@bit_native`, through
  `@ptr_to_address`).
* Assignment: `reference = 0x5` writes through it, and `reference = ref
  other` rebinds it. So `items.get(0) = items.get(1)` copies an item,
  and `slot = ref items.get(1)` points `slot` at one.
* Arguments: a `ref T` parameter is given `ref place`, and `ref
  reference` is the reference `reference` holds (never a double
  reference), so `bump(ref reference)` passes it on. `bump(reference)`
  is `E010` "expected `ref @bit32`, found `@bit32`", with a fix that
  writes the `ref`, exactly as for a plain `@bit32` variable: a call
  site always shows which arguments it lends. A `readonly T` parameter
  is the exception: it borrows a place unasked (above).
* Declarations, structure literal fields and outs of a `ref` type are
  set with `ref`: `slot: ref Int = ref items.get(0)`, `Visitor { log =
  ref log }`, `out = ref place`. A value there is `E010` "a `ref`
  variable is set with `ref`" (with the fix when it is a place, since
  there is nowhere yet to write the value).

```lilac
swap: function (a: ref Int, b: ref Int) nothing {
    kept: Int = a
    a = b
    b = kept
}

main: function () nothing {
    items: List[Int] = List[Int].new()
    items.add(1)
    items.add(2)
    swap(ref items.get(0), ref items.get(1))
}
```

Opaque references never dereference: a `ref unknown` and a function
reference (below) are the reference, passed and assigned bare.

**Function references are never dereferenced.** A `ref function (…)`
points at code, so, like `ref unknown`, it does not auto-dereference:

* Assigning one rebinds the place; there is no function to write through.
* `==` and `!=` compare addresses, and both sides need the same function
  type (`E010`). Two references are equal exactly when they name the same
  function: the compiler never merges two functions' code, even identical
  bodies, so each function has its own address.
* It has no fields (`E021`), and `@read`, `@write` and `@drop` of one are
  `E010`. It copies bitwise and has no drop.

It casts with `as` to and from `ref unknown` (both `ref function` and `ref
export function`), and any other cast between two function types is
`E010`, also from a Lilac function to a C one. A cast through `ref unknown`
is sound only when every slot keeps its representation: a `ref X` slot and
a `ref unknown` slot always do, so a `ref function (self: ref Arena, size:
@bit_native) …` may be called as a `ref function (context: ref unknown,
size: @bit_native) …`. Changing a slot's width, or the calling convention
(Lilac and C), is undefined behavior.

### What a reference points into

The compiler follows every `ref` and `readonly` to the variables of its
function that it may point into, by path and as a union over branches: `ref
x.y` points into `x`; a reference variable, or a by-reference capture,
where what it was set from does; and a call's result into the call's
arguments:

- **a method's result** into its receiver, when that is a reference or a
  scoped value;
- **any other function's result**, and that of a method whose reference out
  is of a type parameter of its own (`pick[T]: function (self, list:
  readonly List[T]) item: readonly T`), into any of its reference and scoped
  arguments.

A method is held to the first: an out set to what may point into another
parameter is `E080`. What a parameter points at is the caller's. A
cast through `ref unknown`, and what an `unsafe ref` field of an ordinary
structure points at, are not followed. A global outlives every reference to
it, so only what follows applies to one.

A reference that points into a variable never outlives it (`E080`): it is
not set into an out, not stored through another reference, and a reference
variable is not set to what is declared in a block inside its own.

### A reference keeps its place

While a reference is used later on some path, nothing moves or replaces what
it points into, except through it (`E099`). A reference points **at** a place
(a variable, or a field of one by value) or **inside** what the place owns:
memory behind an address in it, or an either's payload. For a place `P`:

- **Replacing** `P` (an assignment, or `@write`) breaks a reference inside
  it to a `U`, when the type replaced may own a `U`: in a payload, behind an
  `unsafe ref`, or as a type argument, at any depth. A reference at `P`, or at
  a field of it, stays valid and sees the new value.
- **Changing an address** in `P` replaces the innermost value around it with
  an `@on_drop` of its own: its owner.
- **Taking the value** out of `P` (`@read`, `@drop`) breaks references at and
  inside it, unless the same function writes `P` again.
- **`@move(P)`** breaks every reference at or inside it.

A call does to its arguments what its body does to its parameters, worked out
from the body of each instance, through every call it makes, and hands back a
reference into what the body does. A function with no body here (C) or called
through a function value may replace whatever it is given by `ref`, and
nothing given as `readonly` is replaced. A call may also change globals, and
hand back or store a reference into one, which its body says as well; one
through a function value does what any function of that type whose address the
program takes may do. The arguments of a call are in use
until it returns, so one may not point into what the call replaces through
another. This also holds across calls. When a function lends a reference
into one parameter while changing another, the caller may not supply
arguments that make the change break the reference. Captures and globals
count too, and so do two references held by one scoped value: a closure
over a list and an element of it may not clear the list and then use the
element. Array indices are not distinguished, so a callback given an
owning element cannot replace one through the array during the call.

A change made through a reference breaks neither it nor those it was made
from (`child = ref node.children.get(0)`: growing `child` leaves `node`).
What a call stores in a scoped value it is given is known the same way, and
is `E080` when that outlives it.

`@read`, `@write` and `@drop` break nothing in the function that writes them,
only in its callers. Handles (§1) and a `ref unknown` are not checked, nor is a
generic function that nothing instantiates, nor what a function value whose
type was cast away does to a global.

### Values with several owners

Whether two handles reach one value is known only while the program runs. A
type whose methods hand out references to a value that others own too
(`Shared`) therefore has the three **access hooks**, all or none (`E022`),
each a hook of its own taking only `self` and returning nothing:

```lilac
Shared[T]: structure {
    @on_borrow: function (self) nothing { … }      // a reference is in use
    @on_borrow_end: function (self) nothing { … }  // and no longer is
    @on_change: function (self) nothing { … }      // a change that could break one
}
```

An **access** is a call of one of the type's methods that hands back one
reference and cannot fail. The compiler calls the hooks where the rule above
cannot decide:

- `@on_borrow` after an access, when a change through *another* access, or by
  a function called meanwhile, could break a reference made from it, were both
  of one value. `@on_borrow_end` comes after the last use of everything made
  from it, on every path.
- `@on_change` before a change that goes through an access and could break a
  reference inside the value. References of the same function that this change
  cannot break, or that are not used after it, are not counted while it asks.

An access that nothing could break calls nothing. A hook gets a copy of the
handle's bits, which may outlive the handle, so `@on_borrow` keeps in place
whatever `@on_borrow_end` reads. A plain write (`node.value().count = 3`)
breaks no reference, so these hooks are no protection between threads. When a
function hands back a reference from an access, the access ends with the
function. The type's own methods call no hooks.

### Where a reference may live; `unsafe ref`

A `ref T` (and a `readonly T`) is a local, a parameter, an
out, or a field of a scoped structure. An ordinary structure's field, an
either's payload and a global holding one is `E072`: it could outlive
what it points at. A `ref` array element is `E087`, and so is a `ref`
generic argument.

**`unsafe ref T`** is the pointer the compiler does not check, for code
that manages memory itself (`Box`, `List`, `Shared`, allocators, C
bindings). It may be written anywhere a `ref` type goes, and in the
places above, but never as a generic argument or an array element (wrap
it in a structure). It is the same type as `ref T`: it reads
through, is set with `ref` and passes to a `ref T` slot unchanged, so
`unsafe` is written only where it is declared. `unsafe` is a contextual
word, only before `ref` on the same line, and `unsafe ref unknown` and
`unsafe ref function (…)` are parse errors (`E001`): those are never
checked anyway.

```lilac
Box[T]: structure {
    private {
        data: unsafe ref T
    }
}
```

## 6. Composite Types & Namespaces

### Structures

An **`structure`** defines both a custom data layout and a namespace. Functions declared inside a structure are public members of that namespace by default.

```lilac
Object: structure {
    Member: @bit32

    // Static function (no instance parameter)
    // Can be called like Object.StaticFunction()
    StaticFunction: function () nothing {}
    
    // Instance function using 'self' syntactic sugar (self: ref Object)
    // Instance functions have to have can still be called with 
    // Object.InstanceFunction(ref instance).
    // They can also be called via instance.InstanceFunction()
    // This desugars to Object.InstanceFunction(ref instance) anyways.
    InstanceFunction: function (self) nothing {}
}
```

A type's body may also declare **constants**, `NAME: Type => value`,
named through the type: `Int.MAX`, `Box.LIMIT`. A constant is inlined at
each use like a top-level one (§7) and folds in constant conditions and
global initializers. It belongs to the type, not to a value (`n.MAX` is an
error), and to the type as a whole: a generic type's constant is one value
for every instance (`Gen.SIZE` is `Gen[@bit8].SIZE`), so its type and
initializer cannot name the type's parameters (`E023`, `E021`). A type
parameter's constant, `T.LIMIT` in a generic body, is looked up on each
instance's type. A constant in a `private { }` block is named only from
the type's namespace and those inside it (`E026`). A type's body declares no
globals: `NAME: Type = value` there is `E001`.

A **`scoped structure`** is a view: a structure that borrows what it
points at, such as a `ref` to a container and a range of it. Like a
format, it stays in the frames that can see what it borrows (`E072`):

- Locals, parameters (by value or `ref`), outs and the fields of another
  `scoped structure` hold one; a field of an ordinary structure, an either
  payload, an array element, a global or a constant never does, nor does
  a generic instance that would put one there. A `ref` to one may be
  anywhere a `ref` may.
- It is never stored through a `ref` or with `@write`. A field of a scoped
  value may be assigned through `self`: the target is scoped too.
- `scoped` marks a declaration only before `structure`; it is an ordinary
  name everywhere else.

A scoped value also never outlives what it borrows (`E080`), as no
reference does (§5, "What a reference points into"). It borrows
the function's own variables it may point at: `ref x` borrows `x`, a `ref`
variable borrows what it points into, and a call returning a scoped value
borrows what the arguments it may point into borrow (`list.view()` borrows
`list`). A scoped value that borrows
a variable cannot be set into an out or stored through a `ref` (`self`
included), a scoped variable cannot take a value borrowing a variable
that drops before it (declared in an inner block, or later in the same
one), and it cannot be used after a variable it borrows moved by
`@move`. Its own `@on_drop`, or a scoped field's, may read what it borrows,
so running one is a use too. A call that takes a `ref` to a scoped variable may store its
other arguments in it, so the variable borrows what they borrow.

A new local that takes a scoped value keeps the temporaries the value
borrows, as one that takes a format does: in `view: MemoryView[Int] =
make_list().view()` the list lives, and drops, with `view`'s block. A
guard, a capture `if` and a declaration of several locals do the same. A
scoped value that borrows a temporary and is assigned to an existing local
or an out is `E072`.

**Temporaries of an arm.** What an arm of a value `if` or `match` makes on the
way drops when the arm ends, before the arm's captures. When the arm's value may
point into some of it, that part lasts as long as the value does: until the
statement around the `if` or `match` ends, or with the block of the new local
that takes the value. It drops only if its arm ran.

```lilac
print_line(if name == "" then "nobody" else name.uppercased())   // the new text drops after the call
line: Format = if name == "" then "nobody" else name.uppercased()   // and here with `line`'s block
```

One that borrows a capture of its arm can't last longer than that, so a value that
points into it is `E080`. The condition of a value `if` that captures has no room for a
choice of its own (`if (if a then make() else other).find() -> x then …`): when that
borrows a temporary it is `E072`.

A reference into a temporary follows the same rule: `first: ref Int = ref
make_list().get(0)` keeps the list as long as `first`, and setting an
existing variable or an out to one is `E072`. A compound assignment keeps
the temporary until it has stored the result, so `counts.lock().value() += 1`
holds the lock for the whole addition.

```lilac
ListView: scoped structure {
    private {
        list: ref List[Int]
        front: Int
    }
}

first_view: function (list: ref List[Int]) view: ListView {
    view = ListView { list = ref list, front = 0 }    // borrows the caller's list
}
```

```lilac
Int: structure {
    private {
        data: @bit_native
    }

    MAX: Int => Int { data = @bit_shift_right_u_native(@bit_not_native(0x0), 0x1) }
}

fits: function (n: Int, element: Int) Bool => n <= Int.MAX / element
```

**Inside a type's bodies** (its methods, hooks and constants' initializers)
its constants and static functions are in scope by their bare names:
`LIMIT` is `Box.LIMIT` and `make()` is `Box.make()` there, and `ref make`
is its address. A bare name is looked up in this order, and the first
match wins: locals and parameters, the generic parameters, the type's
constants and static functions, `using … as` aliases, then the file's
items and the namespaces within reach. So a local shadows a constant, and
a constant shadows a top-level item of its name (which a namespace path
still reaches). In a generic type a bare static function is the current
instance's: `grow(n)` in `List[T]` is `List[T].grow(n)`. A generic type's
constant has no instance, so its initializer cannot call the type's
static functions (`E021`). Fields and methods are not bare names: they go
through `self` (`self.value`, `self.push(x)`), and an `E021` that names
one says so. Variants stay `.Variant`.

```lilac
Box: structure {
    LIMIT: @bit32 => 0x7
    value: @bit32

    make: function () box: Box {
        box = Box { value = LIMIT }
    }
    full: function () box: Box => make()
}
```

A field of a function reference type is **callable**: `machine.step(x)`
calls through the field, with no `self` (§4). A type's members share one
namespace, so a field and a method of one name cannot both exist, and
`value.step(x)` is a method call or a field call by what `step` is. An
structure of function references is an interface's table by hand:

```lilac
Sink: structure {
    context: ref unknown
    write: ref function (context: ref unknown, amount: @bit32) nothing
}

send: function (sink: ref Sink, amount: @bit32) nothing {
    sink.write(sink.context, amount)
}
```

Types are declared only at the top level of a file: an `structure` or `either`
declared inside another type's body is `E036`. Group related types with a
folder namespace instead.

**A structure's layout is its C layout.** An `structure` is laid out exactly as
the C struct with the same fields in the same order on the target:
`sizeof`, `_Alignof` and every `offsetof` are the target C compiler's. Each
field sits at the next multiple of its alignment and the size is padded to
a multiple of the largest alignment; fields are never reordered. Field
types map to C as `@bit8`…`@bit64` → `uint8_t`…`uint64_t`, `@bit_native`
→ `uintptr_t`, `@fbit16`/`@fbit32`/`@fbit64` → `_Float16`/`float`/`double`,
`@fbit128` → the target's 128-bit float (`__float128`, or a binary128 `long
double`), `ref T` → `T *`, and `@array(T, N)` → `T[N]`. So a `ref Object`
crosses an `extern` as a `struct Object *` with no conversion, and a C
header translates field by field. A structure with no fields has size 0 and
alignment 1, as GCC and Clang lay out an empty struct. Alignment follows
the target's C ABI, not the size: on 32-bit x86 off Windows, for one,
`@bit64` and `@fbit64` align to 4, so `{ a: @bit8, b: @bit64 }` is 12
bytes there and 16 on x86-64. No type may be larger than the target's
`isize::MAX` bytes (2^31 − 1 or 2^63 − 1): a larger one is `E067`. Eithers
have a C layout too: a tagged union (see Eithers).

### Namespaces & Visibility

Namespaces mirror folders; no declaration introduces one. Every `*.lilac` file
directly in a folder belongs to that folder's namespace, and the files in one
folder **merge**: they see each other's declarations with no import (a same-named
declaration across them is `E020`). Subfolders are separate namespaces, named by
their dotted path from the root (`<root>/A/B` is `A.B`). A project is
loaded and checked whole, like a mounted library (below): every folder under
the root whose name is an identifier is a namespace whether or not anything
`using`s it, so `using` only decides visibility. Skipped are the build folder (`build`, or
the manifest's `build.dir`), a folder holding its own `lilac.toml`
(another project) and a folder named like a mounted library. A root with no `*.lilac` file of its own
(a folder of projects) loads only what `using`s reach.

**`using`.** `using A.B` resolves root-relative to `<root>/A/B` and makes that
namespace's public (non-`private`) names visible, unqualified, **in the file that
contains the directive only**. `using *.A.B` resolves relative to the importing
file's own namespace (`*` is that namespace), so a library can name its own
subfolders without knowing where it is mounted. Sibling files do not inherit each other's
`using`s even though they share each other's declarations. Imports are
non-transitive (`B` `using C` does not expose `C` to a file in `A`) and never
pull in a parent folder's imports. A `using` inside a `private { … }` block is
still honored. Importing an ancestor namespace is allowed but unnecessary (see
reach below).

```lilac
using Standard
```

**`using … as`.** `using A.B as Name` (or `using *.A.B as Name`) loads `A.B`
like any `using` but imports none of its names: it binds the namespace to
`Name` in the file that contains the directive, so `Name.pow()` is
`A.B.pow()` and `x: Name.Type` is `x: A.B.Type`. The alias may shadow a
namespace and a name reached from an ancestor or imported by another
`using`, but not a declaration: an alias named like an item of the file's
own namespace (any of its files), or like another alias in the file, is
`E054`. A local or parameter shadows an alias in its block.

```lilac
using Standard.Io as Io
```

**Ancestor/descendant reach.** The folder tree orders namespaces into ancestor
chains and descendant sets; only namespaces in the compilation unit participate
and the root is always in it. Loading a namespace also loads its ancestors
(`using Standard.C` loads `Standard` too), so ancestor reach never depends on
another import. A namespace automatically sees every item of its
ancestor namespaces — public items by *ancestor reach* and private items by
*descendant reach* (a `private` item is visible to its defining namespace and its
descendants). The root is an ancestor of all the project's own, so root declarations are usable
everywhere in it with no import. A mounted library doesn't see them, so a program may have a
`List` or a `Map` of its own (`@root` names the program where a library has to). `using` is only needed for **non-ancestor**
namespaces, and it imports only their public items.

**`private`.** `private { … }` may wrap items at file top level and at
`structure`-member position; nested blocks flatten. At top level it marks items
*namespace-private*: they are excluded from the namespace's `using` export, so an
importer sees an unresolved name (`E021`, not a privacy error), while the
defining namespace and its descendants still see them. Inside an `structure` it
marks members *structure-private*, which reach like namespace-private items: the
structure's own namespace and its descendants use them (so two types in one folder
build and read each other's private fields), and from anywhere else the member
is found but inaccessible, which is `E026`. A private declaration still occupies its name (a
private/public clash is `E020`), and `private` does not gate hook resolution:
hooks are unit-global and scope-independent, so a `private` member hook is still
found for operators and `@conversion`.

**Collisions.** A same-named declaration in one namespace is `E020`, first
binding wins. A local (or ancestor-reached) name shadows an imported one. If two
`using`d namespaces export the same name, referencing it is `E029`; an
unreferenced collision is not an error. A `using … as` alias named like a
declaration of the file's own namespace, or like another alias, is `E054`.


**Paths.** A dotted path names an item through its namespace, in type
positions (`x: A.B.Type`, `A.Box[@bit8]`, with generic arguments on the
last segment) and in expressions (`A.B.foo()`, `A.B.Type { … }`,
`A.B.Type.method()`, `A.Enum.Variant`, `match` patterns `A.Enum.Tag`). The
first segment is looked up innermost first:

1. a local or parameter (the chain is then a field access);
2. a generic parameter or builtin type;
3. a `using … as` alias of the file;
4. a name the file sees (its namespace, its ancestors, its `using`s;
   `E029` when ambiguous);
5. a namespace: a child of the file's namespace, else of its nearest
   ancestor that has one. The root is every namespace's ancestor, so a
   top-level namespace (`Standard.Io`) can be named anywhere unless a closer
   one of that name shadows it, and a library names its own subfolders
   relative to itself (`Os.write` inside `Standard` is `Standard.Os.write`).

Each later segment steps into the namespace the previous one named: its
item, else its child namespace. A path ends at an item; a `.member` after
a type is the usual static member access. A path reaches a
namespace's `private` items only from that namespace or a descendant, as
`using` does (others see an unresolved name). A path needs no `using`, so it
also tells two colliding imports apart (`A.shared()` where `shared()` is
`E029`), but it names only loaded namespaces: a mounted library always is,
while a folder of the project's own tree still needs a `using` somewhere in
the program. `@builtin.Target.os` is such a path: `@builtin` is a top-level
namespace.

**Qualification.** Namespaces are compile-time scopes only. For code generation
every top-level item takes a symbol prefixed by its namespace path (`A.B.foo`,
`A.Object.Method`, `A.GenBox[m].get`): generic arguments and hook
signatures are written in a compact encoding of their types
(`GenBox[m]` is `GenBox[@bit32]`; `IR_SPEC.md`, "Symbol names"), which
`lilac demangle` reads back. A root-namespace free
function is prefixed `.root` (`.root.foo`), which no user name or C symbol
can spell, so it never takes a symbol an `extern` links against (`main` is
`.root.main`). Root types and their methods take no prefix
(`Object.Method`): they already contain a `.`.
User-defined type names and generic instances are qualified the same way, so
same-named types in different namespaces stay distinct, while builtin types are
never qualified. Two exceptions carry no prefix: hooks are unit-global (one
signature-keyed overload table for the whole compilation unit, whether declared
at top level or inside a structure) and `extern` symbols keep their unmangled
declared name (§9). So a root `free` and `Standard.C`'s `extern` `free`
coexist: one is `.root.free`, the other `free`.

A namespace is loaded from a directory argument on the command line: a directory
selects project mode (that folder is the root namespace). A file argument keeps
single-file mode, so the file's parent folder is **not** treated as a project
root and contributes no sibling files.

**Libraries.** `--lib=Name=dir` (repeatable; the editor setting is
`lilac.libraries`) mounts `dir` as the top-level namespace `Name`:
`using Name` loads `dir`, and `using Name.A` loads `dir/A`. A library is an
ordinary folder tree; its own files reach its subfolders with `using *.A` (or
`using Name.A`), so it works wherever it is mounted. Every mounted library is
loaded and checked whole: every folder under `dir` whose name is an
identifier is a namespace whether or not anything `using`s it, so an error
in unused library code is still reported, and `using` only decides which
names a file sees. Dead-code elimination keeps unused library code out of
the output, so mounting a library a program does not use changes nothing it
emits. A missing library folder is `E025`.

### Conditional items

At the top level (and inside a top-level `private { }`), an `if` chain or a
`match` can hold items instead of statements. Only the arm its condition
selects exists: its items are declared in place of the conditional, as if
written there, and the other arms are never compiled.

`lilac check`, `lilac test` and the editor still check the other arms, so a
mistake in one shows on every system: each is checked as part of a build
that picks it (another operating system, another mode, the C library on or
off), and an error in it says which ("when built
for `x86_64-unknown-linux-gnu`"). An arm no such build picks is checked with its
condition turned over. The arms of a mounted library are left to the
library, and `lilac build` checks only the arm it compiles.

```lilac
if @builtin.Target.pointer_size == 0x8 {
    Word: structure { value: @bit64 }
} else {
    Word: structure { value: @bit32 }
}

match @builtin.Target.os {
    .Windows {
        using Standard.Os.Windows as Platform
    }
    .Linux => using Standard.Os.Linux as Platform
} else {
    using Standard.Os.MacOs as Platform
}
```

A `match` arm is `{ items }` or `=> item`; a `match` with no matching arm
and no `else` declares nothing. The condition (or scrutinee) must be a
constant expression (see Constant conditions), else `E039`. It is checked in
its file's scope and may name items other conditionals declare: those are
decided first, and an arm can hold further conditionals. A `using` inside an
arm takes effect only in the selected arm, but every arm's `using`s are
loaded, so each must name a folder that exists.

### Eithers

Eithers are the single tagged-data type: a closed set of named variants,
each optionally carrying a payload. In memory an either is a tagged union:
an explicit discriminator tag, then one area every payload shares. The
`=>` operator maps constructor branches to their resulting structure state.

```lilac
Enum: either { One, Two }
```

```lilac
OptionalBit32: either {
    Some: @bit32
    None
}
```

Values construct as `Enum.Variant` / `Enum.Variant(payload)`, with the
arguments of a generic either spelled on the either (`Optional[@bit32].Some(0x1)`),
or as a bare `.Variant` / `.Variant(payload)` when the expected type names the
either (`.function(args)` calls a function of the expected type, §5). `match` arms test tags with `.Tag` patterns and bind payloads via
`-> name: Type`. A bare tag's name is on its `.`'s line (a `.` ending a
line is an error).

The tag is the smallest `@bitN` that holds the variant count (`@bit8` up to
256 variants), and the tag of a variant is its index in declaration order.
**An either's layout is its C layout**, that of the C struct

```c
struct { uintN_t tag; union { P0 p0; P1 p1; /* … */ } payload; }
```

where `uintN_t` is the tag's container and the union has one member per
variant with a payload, in declaration order, each mapped to C as an
structure's fields are (see Structures). Variants without a payload add no
member, and an either with no payloads at all is just its tag. So the tag is
at offset 0, every payload starts at the tag's size rounded up to the
strictest payload alignment, and the size is that offset plus the largest
payload, padded to the either's alignment (the larger of the tag's and the
payloads'). For example `{ A: @array(@bit8, 0x100), B: @array(@bit8,
0x100), C: @array(@bit8, 0x100) }` is 257 bytes, aligned 1, and
`Result[@bit32, @bit8]` is 8 bytes, aligned 4. There are no niche layouts:
an either of a `ref` payload and no other keeps its tag (16 bytes on a
64-bit target). An either
crosses an `extern` behind a `ref` as a pointer to that C struct.

Like every value, an either starts zeroed, which is its **first** variant
(with a zero payload). A variant is always built whole in a zeroed structure,
and every write of an either (an assignment, an out, `@write`, a global's
initializer, a copy) writes the whole value: the bytes of the payload area
past the live payload, and the padding, are zero. `==` compares an either's
every byte, inactive payload bytes included, so two values of the same
variant with equal payloads are equal whatever the place held before. A
type
that contains itself by value, directly or through other fields and
payloads, is `E053`; store the recursive part behind a `ref`.

An either body may also declare members exactly like a structure: methods
(`name: function (self) ... { }` or `=> expr`), constants (`NAME: Type =>
value`, named `Enum.NAME`), hooks (`@name: ...`) and `private { }` blocks. A `name: function (...) ...` with a body is a method; a
`name: Type` without one is a payload variant. (The old `union` keyword was removed:
it spelled the same type. Legacy `union { ... }` declarations fail to
parse; rename them to `either`. Likewise `object` and `enum` were renamed
`structure` and `either`; an old declaration is `E001` with the new keyword
as its fix.)

### Type aliases

`Name: alias Type` gives a type a second name:

```lilac
Byte: alias @bit8
Bytes: alias List[@bit8]
Callback: alias function (Event) nothing
```

* **An alias is its type**, not a wrapper: `Bytes` and `List[@bit8]` are
  one type, so values pass between them with no conversion, and they
  have the same hooks, layout and symbols. A hook declared over one
  spelling is the hook of the other; two that differ only in spelling
  are a duplicate (`E020`).
* An alias may be written wherever a type can: a parameter, out, local,
  field, payload, generic argument, `as`, `ref Bytes`. An alias of an
  structure or either also names its statics and builds its literals
  (`Spot.origin()`, `Spot { x = 0x1 }`); an alias of a generic instance
  has its arguments already, so `Bytes { ... }` infers nothing.
* It is an item like a structure: declared at the top level of a file only
  (inside a type body it is `E036`), namespaced and visible like any item
  (`private { }`, `using`), and its name clashes like one (`E020`). It is
  not a value (`E021`).
* It may be **generic**: `Name[T, N: Int]: alias …` names a type for each
  list of arguments, and each use gives all of them (`Grid[Int, 8]`,
  `Both[Int].of(1, 2)`, `Both[Int] { … }`), as `E044` says of any other
  count. What it names is found out once, for all arguments: a parameter
  may stand there, but nothing worked out from one (`N * 2` is `E093`).
  Messages show the type that a generic alias stands for, never its name.
  `@condition` takes no parameters (`E001`).
* It names a type, never a reference: `Name: alias ref T` is `E001`;
  write `ref Name` where it is used. `unknown` lives only behind a `ref`,
  so `alias unknown` is `E023`. A function type also lives only behind
  a `ref`, but its alias is the one place it is written bare: `Callback:
  alias function (Event) nothing` is used as `ref Callback`, and a bare
  `Callback` is `E077` (§1). The target may fail (`Next: alias function
  (ref Items) Item else nothing`), but then nothing can be of the type:
  `ref Next` is `E057`.
* An alias that needs itself to be known, directly or through other
  aliases (`Pair: alias Both[Pair]`), is `E074`, reported once at the use
  that closes the loop.
* **Diagnostics** show a type written with arguments (an instance, an
  array or a function type) by its alias when exactly one alias names it:
  `no conversion from Bytes to @bit32`. A plain name (`@bit8`, `Point`)
  is always shown as itself, so `Byte` never renames `@bit8` elsewhere. A
  library's `private` alias names no type for the program using it.

## 7. Generics & Inline Declarations

### Generics

Generics provide compile-time templating for any declaration. The generic
parameter `T` is a placeholder whose requirements are proven only when the
declaration is instantiated, which is what allows duck-typing inside a
generic body.

A generic function nothing instantiates is still checked, with `T` left
abstract: an error about a type that contains a parameter (`T`,
`GenObj[T]`, a member looked up on `T`, a value converted to or from `T`) is
dropped, since some argument might satisfy it; every other error (an
unresolved name, a mismatch between concrete types, an unknown member of
`GenObj[T]`, a literal index past an array's length, `E037`) is reported as
usual. An `@array_at` under a condition that reads no local is not checked
there, since such a condition may be constant once `T` is known. A generic
that is instantiated is checked only through its instances.

A generic type spells its arguments (`GenObject[@bit32]`), and so does a
generic function's value. A **call** of a generic function or method may
leave the function's own out (`largest(numbers)` for
`largest[Int](numbers)`): each parameter's declared type is then matched
with its argument's, left to right, and a generic parameter is the type
found in its place. Nothing is converted to make them match, and the
expected result says nothing. An argument that takes its type from where it
is used (a literal, a `.Tag`, an f-string, an `if` or `match` value of
only those) is checked last, against what the others said. A generic
parameter that no argument gives a type is `E044`, and an argument that
gives one another type than an earlier one did is `E010`; the arguments are
then checked as if the brackets had been written. They are written all or
not at all, and a static function's type keeps its own
(`Pair[Int].make(x)`). A type argument is never a reference, of any kind
(`List[ref X]` and `Optional[ref unknown]` are `E087`), so `T` is always a
by-value type and a `ref T` always one reference. To keep a reference in a
generic, wrap it in a structure with a `ref` field, or own the value
through `Shared`. Applying a generic with the wrong number of arguments —
too few, too many, or any argument on a non-generic declaration — is `E044`
(a call with none infers them);
the bogus application is never built. In expression position `Name[args]`
may be followed by `(` (a generic call), `.` (a static member,
`GenObject[@bit32].make()`), or `{` (a structure literal,
`GenObject[@bit32] { value = 0x0 }`), or end a function's instance under
`ref` (`ref gen_function[@bit32]`, `ref GenObject[@bit32].convert[@bit8]`,
"Function values"). A structure literal may omit the
arguments when the expected type supplies them:
`x: GenObject[@bit32] = GenObject { value = 0x0 }`.

**Values without names.** `Type { a, b, c }` lists at least one value, separated by commas,
for a type with an `@from_values`, a static function of the type that no call names:

```lilac
@from_values: function (values: @array(T, N)) array: Array[T, N] => Array[T, N] { items = values }
@from_values[N: Int]: function (values: @array(T, N)) list: List[T] { ... }
```

The first takes as many values as its array's type says; the second takes any number, which
is its one generic parameter. Each value is checked where a `T` is expected and moves into the
array, and the literal is the call of the function on it. Another shape of `@from_values`, a wrong
number of values, or a type with none is `E022`. `Type {}` is always a structure literal.

**Values.** A generic parameter with a type takes a value of that type, not
a type: `Row[T, N: Int]` is given `Row[Int, 5]`. Any constant expression
([Constant conditions](#constant-conditions-and-compile_error)) goes there,
`Row[Int, WIDTH * 2]` or `Grid[.Rows, true]`, converted as for a
constant of that type. One that is not constant is `E093`, and a type where
a value goes, or a value where a type goes, is `E010`.

* The parameter's type is the same for every instance, so it names no
  generic parameter (`E023`). It is plain data: no reference (`E087`), no
  scoped type (`E072`), and no RAII hook (`E089`). The one exception is a type
  with a `@conversion` from `@byte_buffer`, such as `String`: it takes a text
  literal (or a constant of one), whose bytes are what is kept.
* Equal values make one type (`Row[Int, 5]` is `Row[Int, 2 + 3]`). They
  compare by their bits, never through an `@eql`, so `0.0` and `-0.0` make two.
* In a body, `N` is a constant of its type: a condition on it is constant,
  and an array may have it as its length. A text is made with its
  `@conversion` at each use, which is no constant. Nothing can assign to
  `N`.
* A value may be worked out from a parameter (`Row[T, N + 1]`,
  `@array(T, ROWS * COLUMNS)`) in a body and in a type's fields. A
  signature, which is read once for every instance, may only name one
  (`E093`).
* A call works `N` out as it does `T`, where a type's argument is `N` alone.
  The length of an `@array` does not say it.
* Both arms of an `if` on `N` are checked in every instance, so a
  function that calls itself with `N - 1` never ends (`E051`): use a loop.

```lilac
GenObj[T]: structure {
    value: T
}

GenFunc[T]: function (value: T) nothing {
    // Validated at instantiation time
    value.call_something() 
}
```

Each concrete `(declaration, type arguments)` pair monomorphizes once to
concrete items, and verified IR is concrete-only (no generic declarations and
no surviving type parameter). A generic structure method's `self` is the applied
instance `ref GenObj[T…]`, so `self.value` resolves to the substituted field
type. Duck-typed requirements are proven at instantiation in both receiver
forms: **value-based** `value.method()` (a method with `self`, where
`value: T`) and **static** `T.method()` (an associated function with no
`self`), each resolved against the concrete argument type.

A generic definition may appear at most 64 times in a chain of instances
that request one another (`E051`), and a compile builds at most 50,000
generic instances (`E068`). A type's size has no limit: `P[T, T]` applied
to itself 20 times is a tree of a million leaves, and it compiles in time,
and to symbols, linear in the number of distinct types it names.

A hook declared inside a generic body (for example a structure's `@on_drop`)
monomorphizes with its parent and registers once per concrete instantiation,
so `GenBox[T]` can define `@on_drop` for each `GenBox[@bit32]`-style instance.
Its signature registers with the instance, so lookups find it, but its
body is checked for an instance only when something uses it with those
arguments (an operator, a conversion, a direct `@hook(...)` call): a
`Pair[T]` whose `@add` adds two `T`s is fine as `Pair[@bit8]` until two
`Pair[@bit8]`s are added, and then the failure is `E042` at that `+`.
`@on_drop`, `@on_copy` and `@on_override` are checked with the instance,
since every drop or copy of the type uses them. A hook no instance uses is
checked like an unused generic, with `T` left abstract.
A top-level hook may not be generic: a blanket `@add[T](T, T)` stays `E052`. The one
exception is `@note` ([Notes](#notes)).

### Any type at all

A library can take a value of any type apart, and make one, with functions in the bodies of its own types.
Like `@from_values` they are no hooks: the compiler finds them in that one body, no call names them, and
they may be generic and may fail.

```lilac
Visitor: scoped structure {
    @field[T]: function (self, name: @byte_buffer, value: readonly T) nothing { … }
    @variant: function (self, name: @byte_buffer, index: @bit_native) nothing { … }
}

Source: scoped structure {
    @read_field[T]: function (self, name: @byte_buffer) value: T else error: E { … }
    @read_variant[T]: function (self) index: @bit_native else error: E { … }
}
```

- **`@fields(value, visitor)`** calls `@field[T]` for each field whose type has no `@field` hook of its own for that
  visitor. A field that is a reference has no `T`, so it is `E098`. When `value` is an `either`, `@variant` is
  called first with the name and the place of the variant it holds, then `@field` with the same name for what is in it.
- **`@build(T, source)`** is a new `T`, as if its literal were written out where the call stands. For a structure, each
  field in order is what `@read_field[F](source, "name")` gives, with `F` the field's type. For an `either`, `@read_variant[T]`
  says which variant, by its place, and `@read_field` with the variant's name gives what is in it. When one fails, the call fails with its
  error, and what was made before that is dropped. So nobody sees half a value, and none is ever made of zeros.
- `@build` needs to reach every field of `T`, and none may be a reference (`E098`). It is a call that can fail, so the failure has
  to be handled (`E057`). A place that `@read_variant` gives and `T` doesn't have traps.
- Another shape of one of these functions is `E022`.

A `@compile_error` that a program reaches through such a call names the field it is about, in `E031`: "this is about the
field `Player.weapon`, a `File`".

### Comments as text

`@type_doc(T)`, `@field_doc(T, index)` and `@variant_doc(T, index)` give a program what its own `///` comments say, so that a
library can show it: the help of a program, or a label in an editor for its data.

- The text is that of the comment without the `///` and one space after it, its lines joined by `\n` whatever ends them in
  the file. It is empty for a declaration with no such comment, and for a type that has none to have, such as a builtin one. An alias has the comment of its type.
- Each is a constant. Only what a program asks for is in it, but with an `index` that isn't constant that is every text of the type.
- A field is counted as `@fields` walks from the same place, so a private field that the code can't reach has no number.
- In a generic they are known for each instance, as `@variant_name` is.

### Inline Declarations

Inlined functions may omit the return name but are restricted to a single output type. The `=>` operator directly binds the expression output.

A `=> expr` body is exactly `{ out = expr }` on an ordinary function marked
always-inline: arguments are evaluated once, recursion is allowed (the
recursive call is simply not inlined), and a call with constant arguments is
a constant expression (see Constant conditions and `@compile_error`).

```lilac
inlined_const: @bit64 => 0x0
inlined_func: function (val: @bit8) @bit8 => @i_add_8(val, 0x1)
```

## 8. Operators, Conversions & RAII Hooks

Lilac uses designated `@` prefixed function names to bind global behaviors to types. Multiple bindings can be defined across a program provided their type signatures `(from, to)` or `(lhs, rhs)` remain unique.

Hook bindings must be concrete. No conversion, operator, or RAII hook may declare
generic parameters or mention an unsubstituted generic parameter in its signature —
a blanket `@add[T](T, T)` is rejected with `E052`. Compatibility checking is then
always an exact registry lookup over concrete signatures, never
instantiation-time proving. (`@note`, [Notes](#notes), may be generic: a program has one,
and nothing looks it up by a type.) The one other allowance is hooks declared inside a generic
body: they monomorphize with the parent and register once per concrete
instantiation, so `GenBox[T]` can still define `@on_drop` for each
`GenBox[@bit32]`-style instance. Hooks written explicitly against concrete
instantiations are ordinary concrete bindings.

### Operators & Strict Equality

Binary and unary operators desugar directly into function calls. For example, `a + b` desugars to `@add(a, b)`, and the compound assignment `a += b` to `a = @add(a, b)`.

Operators never fall back to intrinsics implicitly: `a < b` requires a matching
`@less_than(lhs, rhs)` binding for the operand types, even when `@i_less_than_8`
would apply. The standard library provides these bindings once per bit width;
without them only the explicit intrinsic form works:

```lilac
@add: function (lhs: @bit8, rhs: @bit8) @bit8 => @i_add_8(lhs, rhs)
@less_than: function (lhs: @bit32, rhs: @bit32) result: @bit8 {
    result = @i_less_than_32(lhs, rhs)
}
```

A literal operand takes the other operand's type, as any literal does (§2).
When no overload takes it so, and exactly one takes the other operand with a
type the literal can be, it takes that type: `position * 2.0` with a `@mul` of a
`Position` and a `Float32`.

**Equality (`==`) is `@eql(lhs, rhs)`, and goes part by part without one.** Like the other operators, `lhs == rhs` calls the `@eql` overload of exactly the operand types (two parameters and one out, else `E022`), but unlike them a miss is not `E043`: two values of one type are compared by what is in them, and values of different types are `E010`. A type with no `@eql` anywhere in it is compared bit for bit (`@mem_eql`). When a part of it has one, at any depth, each part is compared by its own `==`, as a copy copies part by part: a structure's fields in declaration order, an either's variant and then the payload it holds, an array's elements, stopping at the first that differs. So a structure holding a `String` compares the text, not where the text is kept. A `ref` field compares addresses, and a `tagless either`, which does not know what it holds, its bits. The parts are read in place, so a part whose `@eql` takes its operands by value must be copyable (`E064`). `@compares_bits(T)` says which of the two a type does. Ordinary construction zeros padding and the space past an either’s live payload. Code using `@uninitialized` must account for those bytes too (§1). An `@eql` body that means bit equality writes `@mem_eql(lhs, rhs)`, since `lhs == rhs` there calls itself. Bit-equality reads both sides in place; an `@eql` takes each by value or by `ref`, like any operator hook (below). `!=` is its negation, `not (lhs == rhs)`: an `@eql` out that is not a `@bit8` needs a `@conversion` to `@bit8`, as a condition does. On the raw `@fbitW` containers `==` compares the bit patterns directly: `0.0 == -0.0` is `0x0` (their sign bits differ) and two `NaN`s with identical bits are `0x1`. `Standard`'s float types have an `@eql` that is IEEE 754 equality: there `0.0 == -0.0` is true and a `NaN` equals nothing, itself included (`@mem_eql` compares their bits, `approximately_equals` takes a tolerance and `total_compare` is `totalOrder`, for sorting).

**An operator hook takes each operand by value or by `ref`.** Each parameter of an operator's hook (every one in the table below that is not built in) says how it takes its operand: `lhs: T` reads it (a copy, or a move on a last use, §1), and `lhs: ref T` borrows it, as a method borrows its receiver, so `a == b` on a type whose copies run a hook (a `List`) copies nothing when its `@eql` takes `ref`s. A temporary operand is borrowed in place, and an operand that is already a `ref` is passed on. The borrow ends with the call (§1). Overloads are told apart by their operand types alone: two of one name whose parameters differ only in `ref` (or whose outs differ) are `E020`. A `=>` hook that takes a `ref` does not fold as a constant (a constant has no address), so `Standard`'s numeric hooks take their operands by value. Only the operator borrows: a direct `@add(a, b)` call is an ordinary call, whose `ref` parameter takes a `ref` argument (`@add(ref a, ref b)`); `-x` is `@negate(x)`, the operator, either way.

List of operators:
| op | function |
| --- | --- |
| **`lhs + rhs`** | `@add(lhs, rhs) output` |
| **`lhs - rhs`** | `@sub(lhs, rhs) output` |
| **`lhs * rhs`** | `@mul(lhs, rhs) output` |
| **`lhs / rhs`** | `@div(lhs, rhs) output` |
| **`lhs % rhs`** | `@mod(lhs, rhs) output` |
| **`lhs < rhs`** | `@less_than(lhs, rhs) output` |
| **`lhs > rhs`** | `@greater_than(lhs, rhs) output` |
| **`lhs <= rhs`** | `@less_than_or_equal(lhs, rhs) output` |
| **`lhs >= rhs`** | `@greater_than_or_equal(lhs, rhs) output` |
| **`-value`** | `@negate(value) output` |
| **`lhs == rhs`** | `@eql(lhs, rhs) output`, else bit-equality, a condition |
| **`lhs != rhs`** | built in: `not (lhs == rhs)` |
| **`not value`** | built in, a condition: 1 when `value` is 0, else 0 |
| **`x op= rhs`** | `x = x op rhs` for `+=`, `-=`, `*=`, `/=`, `%=` |

Short-circuit `and` / `or` are builtin control flow, not overloadable hooks:
they evaluate left to right over bit containers and never resolve an operator
binding. `not` is built in the same way: its operand is a condition (a
`@bit8`, or a value with a `@conversion` to `@bit8`), and it binds like the
prefix `-`, tighter than every binary operator and `as` and looser than a
member access or call, so `not a == b` is `(not a) == b`; write `a != b` or
`not (a == b)` to negate a comparison.

A compound assignment `x op= rhs` is a statement, like `=`. It is
`x = x op rhs`: the operator's hook found by exact signature, then an
ordinary assignment. The target is a place (a variable, global or field),
so naming it twice has no side effects; a place through a call
(`list.get(i) += 1`) runs the call once, before `rhs`, and reads and
writes through the `ref` it returned. There are no separate in-place
hooks, since none are needed: an operator that takes its left side by value
is given the value in the place itself, and what it returns goes there.

So `self.text += line` copies nothing, wherever the place is: a variable, a
field, a global, an element, or what a `ref` points at. The same goes for
`x = x + y` written out. It never changes the result. Where the operator
could see the place some other way while it works, it is given a copy
instead, as any by-value parameter is:

- the right side is the same value, or a part of it (`s += s`, checked as it
  runs);
- the right side may lie in memory the left side owns, or own the left side,
  going by their types (a tree and one of its branches);
- the left side may lead back to a value of its own type (a node with a
  `Shared` link to another);
- working out the right side may change the place;
- the operator reads a global that may hold the place;
- the type has an `@on_override`, which is given the old value and the new.

#### Operator hooks

Operator, `@conversion`, and RAII (`@on_copy`/`@on_drop`) hooks are globally
indexed by `(name, signature)`: each declaration is a distinct overload keyed by
its parameter/return shape, so mixed-width bit algebra and custom-type operators
coexist in one table. The index is unit-global and scope-independent — a
top-level hook and an structure-member hook share the same table — and the same
name with the same qualified signature anywhere in the unit is `E020`.
`@add(Matrix, Matrix) -> @bit32` simply binds the `Matrix` overload; there is no
operator-shape lint.

### Type Conversions

Conversions are unidirectional `from -> to` bindings, applied left-to-right:
the expected type (lval) is the anchor and the provided value (rhs) converts
toward it. A conversion is attempted only after an exact match fails.

```lilac
@conversion: function (from: CustomType) to: @bit8
```

The parameter is by value, or `readonly` for a conversion that only reads its
source: `@conversion: function (from: readonly String) to: CString`. A by-value
overload is preferred. The source is borrowed as for a `readonly` parameter (a
place in place, any other value as a statement temporary), so a result that
points into it is good only while the source lives and does not change.

Resolution order (normative):

1. **Exact match first.** `b: @bit8 = a` with `a: @bit8` copies directly, even if
   a `@conversion(from: @bit32) to: @bit8` exists. `a + b` with `@add(a, b)`
   defined calls it directly. Conversions never steal an exact match.
2. **Single directed conversion in typed contexts.** `b: @bit8 = a` with
   `a: @bit32` tries exactly one `@conversion(from: @bit32) to: @bit8` step.
   Ordinary call arguments behave the same way (parameter type is the anchor).
   No transitive chains in v1 (`u32 -> u16 -> u8` does not chain); chain requests
   are future work with a cycle guard.
3. **Operators and direct hook calls match exactly.** `a + b` requires an exact
   `@add(typeof(a), typeof(b))` overload (each parameter by value or by `ref`);
   no operand conversion is attempted, so a miss is `E043` naming the exact
   pair. A direct `@hook(a)` call likewise
   requires an exact overload: a non-`ref` argument whose type is not the
   parameter type is `E010`. Numeric literals (a negative one too, as in
   `x * -0.5`) and tags (`.None`, `.Some(x)`, and `.new()`)
   still take the parameter/operand type (literal typing, not conversion), so
   `os == .Windows` types the tag from `os`. Typed contexts
   (let/assign/return) and ordinary function-call arguments
   still convert as in step 2.

`==` never converts: its `@eql` binds exactly, and without one it is direct bit-equality.

### Explicit casts with `as`

`expr as T` is a postfix cast: one step by a `@conversion`, or by a `@cast`,
which nothing else runs. It is usable in any expression position (including an operator operand, where
the implicit path does not apply). `as` is a **reserved keyword** and cannot be
an identifier. It is left-associative, binds tighter than binary operators and
looser than `.`/call/index: `a.b as T` is `(a.b) as T`, `f(x) as T` is
`(f(x)) as T`, `a + b as T` is `a + (b as T)`, and `x as A as B` is
`(x as A) as B` (two independent single-step casts).

`as T` supplies `T` as the operand's expected type, so the same one-step,
exact-match rule as the implicit path applies:

- a **literal** operand pins/grows to `T` with no conversion (`0x1 as @bit16`
  is `@bit16`; `5 as Int8` grows then converts; `3.14 as @fbit32` pins);
- a **typed** operand already exactly `T` is an identity no-op;
- otherwise exactly one hook from the operand's type to `T` is resolved
  (never a chain): a `@conversion`, else a `@cast`; a miss is `E043`.

**`@cast` is a conversion that has to be written.** It is declared like a
`@conversion` (one parameter, by value or `readonly`, and one by-value out,
else `E022`), and only `as` looks for it: no assignment, argument, operator,
condition or `match` does, and there the `E043` offers the `as`. It is for a
change that may lose something, and like a `@conversion` it cannot fail. One
pair of types has a `@conversion` or a `@cast`, not both (`E020`). `@has_hook`
finds either.

In `Standard`, `as` goes between any two number types. One that holds every
value of the other is a `@conversion`; the rest are `@cast`s:

- an integer to an integer keeps the low bits (300 as `Uint8` is 44, -1 as
  `Uint8` is 255);
- a float to an integer truncates toward zero and saturates at the range, and
  NaN is 0;
- an integer to a float, and a float to a narrower one, round to nearest even,
  with infinity past the largest.

A literal is never cast: `300 as Uint8` is `E060`. A number that could be
*invalid* as the other type, and not only inexact, has no cast (a number to a
`Scalar`, or to an either).

The single builtin exception is the **`ref unknown` ↔ any `ref T`** cast, in
both directions: it is a no-op pointer retype with no `@conversion`.
`as ref unknown` is the only way to make a type-erased pointer from a concrete
`ref`, and `as ref T` is the way to recover one; a `ref function (…)` casts
the same way (§5). Any other `ref` mismatch —
including `ref T as T` — is `E010`, consistent with the implicit path.

```lilac
@conversion: function (from: @bit32) to: @bit16 {
    to = @truncate(from)
}

main: function (v: @bit32) nothing {
    a: @bit16 = v as @bit16                          // one @conversion
    b: @bit16 = 0x1 as @bit16                        // literal pins, no conversion
    c: @bit16 = a as @bit16                          // identity (already @bit16)
    p: ref @bit32 = ref v
    q: ref @bit32 = (ref p as ref unknown) as ref @bit32 // no-op pointer round-trip
}
```

`as` and the implicit path share one conversion mechanism; neither chains, both are exact-match, and a change to conversion rules applies
to both.

### The `@format` hook

`@format(value: ref T, out: ref W) nothing` says how a `T` is written into a
writer `W` (§2, "Formatted strings"). Both parameters are `ref`s and it has
no outs; any other shape is `E022`. The value may be `readonly T`
(`self: readonly T` in a type's body), which formats readonly values too
(§5, "Readonly parameters"); a hook whose value is a plain `ref` given a
readonly one is `E082`. It is indexed by its exact signature
like every hook, so one type may have a hook per writer, and a writer is
any type: the compiler never looks inside `W`. A top-level hook may name a
type the library does not own (`@format(value: ref @bit32, out: ref
String)`). A generic type's hook is checked for an instance when an
f-string first uses it, so `@format` of a `Box(T)` that fails for some `T`
is `E042` only where it is used with that `T`.

### Resource Management (RAII)

Memory lifecycle events trigger specific compiler hooks if defined for a type.

| Hook | Signature | Invocation Trigger & Behavior Rules | Desugar |
| --- | --- | --- | --- |
| **`@on_override`** | `(ref prev, ref new) nothing` | Called **before** a full place's value is overwritten (not when an empty place, such as an out, is first set). **Rule:** The value in `prev` is dropped immediately afterwards, so you must **not** override or free anything in `prev` during `@on_override`. | `variable = new` -> `@on_override(ref variable, ref new) drop(variable) variable = new` |
| **`@on_borrow`**, **`@on_borrow_end`**, **`@on_change`** | `(ref self) nothing` | The access hooks of a type that shares its value between owners (§5, "Values with several owners"). |
| **`@on_copy`** | `(ref Type) new_copy` | Called when a place is read into a new owner (see §1); `@move` skips it. A type with an `@on_drop` and no `@on_copy` moves instead of copying. You are manually responsible for creating and returning the new copied value (`new_copy`). **Rule:** Extreme care must be taken not to recursively trigger the copy mechanism while constructing `new_copy`. | `copied: Type = variable` -> `copied: Type = @on_copy(ref variable)` |
| **`@on_drop`** | `(ref Type) nothing` | Called when a full owner of a value goes away (§1), before the value's fields are dropped; a moved-out place is empty and drops nothing. Its own `@on_drop` makes a type move rather than copy, and keeps fields from moving out of it. Used for resource deallocation and cleanup of what this type allocated. | `variable: Type = value` -> `variable: Type = value defer drop(variable)` |

**Hooks with a condition.** An `if` in the body of a generic structure or
either holds hooks that the type has only for the arguments its condition holds
of:

```lilac
List[T]: structure {
    // ...
    if @is_copyable(T) {
        @on_copy: function (self) copy: List[T] { /* ... */ }
    }
}
```

`List` has an `@on_drop`, so a `List[File]`, which has no `@on_copy`, moves. The
condition is one of reflection tests, or of `=>` functions that name them, joined by
`and`, `or` and `not`, over the type's generic parameters (`E039` for one that asks
about none of them). Only hooks go in it (`E022`), but not `@sendable` and
`@shareable`, whose bodies are conditions already, and it has no `else` (`E001`).
The bodies are always checked, the condition taken as true. A condition may ask
about a type that holds the one it belongs to: `Tree { children: List[Tree] }`
copies, since nothing in it says no, and with a `File` beside the list neither the
tree nor the list does. A hook with no `if` is there for every argument, and an
error for those its body does not work with (`E042`).

There is no construction hook: a constructor is a static function, and
`name: Type.function(args)` declares a variable with one (§5).

Example of defining a constructor and RAII rules

```lilac
Buffer: structure {
    ptr: ref @bit8

    // A constructor: `buffer: Buffer.new(size)`
    new: function (size: @bit32) buffer: Buffer {
        // allocation logic
    }

    // Called before override; do not free 'prev' here as @on_drop handles it!
    @on_override: function (prev: ref Buffer, new: ref Buffer) nothing {
        // transfer logic or immutability enforcement
    }

    // Responsible for generating the copy without causing infinite copy recursion
    @on_copy: function (self) new_copy: Buffer {
        // safe copy logic
        return
    }
}
```

### Threads and sharing

Two properties say what a type may do across threads. Each is decided
when it is asked for, and nothing is checked until something asks:
`@require_sendable(T)` and `@require_shareable(T)`, which a library that
starts threads puts where a value crosses.

- **Sendable**: a value of the type may move to another thread.
- **Shareable**: several threads may use a `readonly` reference to one
  value at once.

| Type | Sendable | Shareable |
| :--- | :--- | :--- |
| a bit container, a float | yes | yes |
| a function reference | yes | yes |
| a structure, an either, an array | when every field, payload or element is | when every one is |
| `ref X` in a scoped structure | when `X` is | when `X` is |
| `readonly X` in a scoped structure | when `X` is shareable | when `X` is |
| `unsafe ref X`, `ref unknown` | no | no |
| `@byte_buffer`, a format | no | no |

Plain data is shareable because nothing changes it through a `readonly`.
A type that reaches itself is decided by its other parts.

What the compiler does not check, it does not trust, so a type holding
an `unsafe ref` says what it is itself, with a member hook, and its
author answers for it:

```lilac
Box[T]: structure {
    private {
        data: unsafe ref T
    }

    /// It owns its value, so it is as safe across threads as the value is.
    @sendable: function () yes: @bit8 => @is_sendable(T)
    @shareable: function () yes: @bit8 => @is_shareable(T)
}
```

`@sendable` and `@shareable` replace the table's answer for their type,
in either direction. They are read when the type is asked about, never
called: no parameters, one `@bit8` out, and a `=>` body made of `@bit8`
literals, reflection tests, `not`, `and` and `or` (`E022` otherwise), at
most once each per type (`E020`). One that asks about ever larger types
of its own is `E051`. When a hook says no, the error quotes
the first paragraph of its `///`, so write there what to do instead.

A requirement that fails is `E100`, naming the part in the way and what
to do about it. In a generic function it is a requirement of the type
argument, `E042` at the use that chose it.

Any code can name a **global**, so nothing crosses when two threads use one.
A global that a thread's code uses may not change once a thread may be
running (`E103`). The program is read in order from `@entry` (a library from
`@connect` and its own exports):

- A thread's code is the function given to `@starts_thread(entry)` and all it
  calls, with what a panic there runs. `Standard.Os` says it for every
  thread it starts.
- A thread may be running after the first call that may start one, to the end
  of the program, a `join` or not. A loop that holds such a call is after it
  as a whole. What changes before that is setup, and needs no lock.
- A change is an assignment, `@write` and its like, or a call that changes
  what it was given by `ref`, as its body says. One through a `readonly`, as
  the methods of a lock or an atomic make, is none, and neither is an
  `@atomic_*` operation. A `thread_local` is each thread's own.
- A global whose type's `@shareable` says no may not be used by a thread and
  by other code after a start at all.
- `ref name as ref unknown` is not followed: code that arranges its own turns
  changes the global through that.

Each `test` is read as a program of its own, as `lilac test` runs it. C code
is not seen. An `export` that C calls on a thread of its own is a thread's code
only where something says so with `@starts_thread`; no other is checked.

A scoped value that goes on using what it borrows while the function runs
on, as a handle to a running thread does, is of an **`exclusive scoped
structure`**. A scoped structure that holds an exclusive value is exclusive
too. (`exclusive` is a word only there; before a bare `structure` it is
`E001`, since an ordinary structure borrows nothing.)

```lilac
/// A running thread whose job may borrow.
///
/// Join the thread first: `join` waits for it and gives back what its job borrows.
ScopedThread[T]: exclusive scoped structure {
    …
}
```

The error quotes the last paragraph of the type's `///`, so say there how
to give the borrowed value back.

From when an exclusive value is made until it moves or drops, what it
borrows is its own (`E101`):

- a place it borrows by `ref` is not used at all;
- a place it borrows by `readonly` is only read: not assigned, not moved,
  and not given to a `ref` or bare `self` parameter.

The rule follows places, so two exclusive values may borrow two fields of
one structure. A place reached another way counts as well: through an
earlier `ref` to it, a view of it, or a `ref` parameter. What a call hands
back borrows what its arguments do. Within one call, an exclusive argument
has what it borrows from the other arguments too. A value that may have
moved on some path is still there on the others. A borrowed global is not
followed.

An exclusive value reached through a reference, as in a function that
takes a `ref` to a group of threads and starts one more, lives on after the
call. So it may only be given what outlives the function: a variable of the
function's own is `E080`, and what a `ref` parameter points at is `E101` to
use for the rest of the function (the caller then sees it borrowed). One
part of a structure cannot be given another part of the same one (`E080`).

**A panic ends the program**, whichever thread it is in. A runtime library may
end only the thread, since the panic handler leaves that to `@exit`: no drops
run, the thread's stack goes with what is in it, and its `thread_local`s,
trace and panic depth are gone too. What the thread held it still holds, so the
library has to answer for that. `Standard` does so for a
`Threads.ContainedThread`, which has to be asked for:

- `join` gives the job back, or a `PanicReport` with the message, the thread's
  name and the trace. The job is lost with a panic. Nothing is printed, and exit
  hooks don't run.
- A lock of `Standard.Sync` that it held is **broken**: taking it panics, naming
  the thread, and who waits for it, or at a `Condvar` with it, wakes to do the
  same. What only read is whole, so a reader's hold on an `RwLock` is given
  back, and so are a place in a `Semaphore` and standard output.
- The threads it started belong to it. A panic in one is its own. The others are
  asked to stop, and end at the next lock, allocation, sleep or wait. It waits for
  all of them, since they may use its stack.
- Its memory stays taken, unless it was started with memory of its own, which is
  `unsafe`: a value that got out then points at nothing.

### Platform hooks

Six top-level hooks connect a program to its platform. The compiler calls
them, or exports them for another program to; a runtime library (normally
`Standard`, through `Standard.Runtime`) defines them:

| Hook | Signature | Called |
| --- | --- | --- |
| **`@entry`** | `function (count: @bit_native, arguments: ref unknown, environment: ref unknown) nothing` | By the process entry stub, with the process's argument count and argument and environment vectors (C's `argc`, `argv` and `envp`; zero and null on native Windows, whose command line comes from `GetCommandLineW`). It runs the program. |
| **`@exit`** | `function (code: @bit32) never` (or `nothing`) | After `@entry` returns (code 0), and by the panic handler (code 101). It must not return: it ends the process, or after a panic only the thread, where the runtime library offers that. |
| **`@compiler_print`** | `function (text: M) nothing`, where `M` is `@byte_buffer` or an `@format_args(W)` | By the panic handler, for the message and each stack-trace line, each as an `M`. `@panic` takes an `M` too. |
| **`@test_entry`** | `function (count: @bit_native, arguments: ref unknown, environment: ref unknown) nothing` | In place of `@entry` when the program is built to run its tests (`lilac test`, [Tests](#tests)). It runs them. |
| **`@panic_head`** | `function () nothing` | Optional. The panic handler calls it in place of writing `panic: `, so a runtime can say which thread panicked. `Standard`'s writes `panic in thread "worker 3": ` for a thread with a name. |
| **`@connect`** | `function (host: ref unknown) connected: @bit8` | Optional. A shared library exports it as the C function `lilac_connect`, for the program loading it to hand over whatever its runtime shares; it answers whether it took it (nonzero). |
| **`@disconnect`** | `function () nothing` | Optional. A shared library exports it as `lilac_disconnect`, for the program to call before unloading it. |

- **The entry stub** (`.lilac.start`, called from the C `main` under
  `--libc` and from the native entry otherwise) makes no OS call: it calls
  `@entry` with the arguments, then `@exit(0x0)`,
  then traps. The panic handler writes through `@compiler_print`, calls
  `@exit(0x65)`, then traps. So an `@exit` that returns stops at a trap
  rather than running on.
- **A panic message is what `@compiler_print` takes.** The runtime library
  decides, and the compiler names no formatter: `Standard`'s takes a
  `Format`, so `@panic("x")`, `@panic($"index {i} past {n}")` and
  `@panic(name)` all work (the slot rules of §2, "Formatted strings"); a
  runtime whose hook takes a `@byte_buffer` takes byte buffers. With no
  `@compiler_print` in the compile, a message is a `@byte_buffer`. The
  handler's own text (`panic: `, the trace lines, and the messages the
  compiler generates, such as `division by zero`) is written as the same
  type.
- **A panic while a panic message is written** (a `@format` hook that
  panics) does not recurse: the second panic on the thread writes `panic
  while writing a panic message` through `@compiler_print` and exits with
  101, and a third (the hook itself panics) traps at once.
- **`@entry` names the program through `@root`.** `@root` is the
  program's root namespace, so `Standard`'s `@entry` calls
  `@root.main()`. Another runtime library may enter the program under any
  name; the compiler gives none a meaning. A function `@entry` calls
  through `@root` is a root of the program, and must be a plain function
  (not generic, not failing) the call fits, else `E022` at its
  declaration.
- **Each hook is defined at most once** in the program (`E034`, whatever
  the signatures), at the top level, with exactly its signature (`E022`). Hooks are unit-global and carry
  no namespace prefix; they are emitted as `.lilac.entry`, `.lilac.test_entry`, `.lilac.exit`,
  `.lilac.compiler_print`, `.lilac.connect` and `.lilac.disconnect`, and
  user code may call them (`@exit(0x1)`).
- **An executable** (`lilac build`) needs `@entry`, `@exit` and
  `@compiler_print`, and a test executable (`lilac test`) `@test_entry`
  in place of `@entry`: a missing one is
  `E033`, and an `@entry` that names a missing `@root` item is `E032`. The stub
  roots reachability.
- **A shared library** (`build.emit = "library"`) needs `@exit` and
  `@compiler_print`, since it can panic, and no `@entry` (below). It
  exports `@connect` and `@disconnect` when they are defined; the compiler
  gives what they hand over no meaning.
- **Anything else** (`check`, `emit-*`, and static libraries later) needs
  none. An `@entry` that names a missing `@root` item is left out
  silently, and with no `@entry` the compile is a library: every function
  it defines is kept. A missing `@exit` or `@compiler_print` is declared as
  an external symbol under its fixed name, so the panics of code linked into
  another program resolve against that program's hooks.

### Notes

A build can have some files say what they do as they run, for an editor that shows it beside the
code. `build.notes` in `lilac.toml` names them, or `--notes=` for one run, each from the
project's root on (a library's from its name on). In those, and nowhere else, the
compiler calls the program's `@note`:

```lilac
// A function or a statement begins, here.
@note: function (file: @byte_buffer, line: @bit_native, column: @bit_native) nothing { /* ... */ }

// The statement here made this, or the function was given it.
@note[T]: function (
    file: @byte_buffer,
    line: @bit_native,
    column: @bit_native,
    made: readonly T
) nothing { /* ... */ }
```

- **The program defines both**, or a library it mounts does: `Standard` has none, since a
  program has only one of each (`E034`). With files to note, a missing one is `E033`. Another shape
  is `E022`. What it does with what it is told is up to it.
- **`@note[T]` is the only top-level hook that may be generic.** Every other hook is found by the types
  it takes, where a generic one could fit anything. There is one `@note`, so there is nothing to find.
  It gets the value itself and not its text, so it can tell what it is, with the reflection tests.
- **What begins:** each function and closure with a block, at its name or its first word, and each
  statement, before it does anything. So the last one that was said to begin is where a program stopped.
  A `=>` function has no statements.
- **What a function was given:** right after it began, each parameter with a name, at that name, `self` among
  them. A reference says what it points at. (So a `ref` parameter to a place that was never
  written, which only `@uninitialized()` makes, is read too early in a noted file.)
- **What was made:** each new variable, at its name, and the place that an assignment (`=`, `+=`, or
  one with an `else`) set, at the start of the statement. A reference is only another
  name, so making or pointing one says nothing; assigning through it does. Nothing is said for `@uninitialized()`, or for a place reached
  through a call (`list.get(0) = 1`), which would have to be called again.
- **What can't be said**, made or given: a scoped value, which cannot be a generic argument, a
  function, and what a `ref unknown` points at.
- **It changes nothing the program does.** `made` is lent where it lies: nothing is copied or moved,
  and what drops does so when it did. The rest is what `@note` does itself: a `@format` that prints, or
  panics, does so when `@note` writes the value.
- **`@note` is a call like any other** for what it changes: a reference into a global that it changes is
  `E099`, and one that threads share is `E103`.
- **It never notes itself.** While a thread runs `@note`, nothing is noted on that thread, whatever it calls.
  A `@note`'s own statements are never noted.
- **Without files to note there is no call**, and the program is byte for byte what it is with no `@note`.

### A machine with no OS

`lilac build --target=x86_64-unknown-none` (or `aarch64-unknown-none`)
links a static ELF with the sysroot's `lld`. The program is entered at
`.lilac.native_entry`, which takes nothing (`@entry` gets zero and nulls)
and runs on whatever stack the code that jumped there set up. A linker
script (`link.script`, `--link-script=`) says where it loads, and
`link.entry` (`--link-entry=`) enters at another symbol, such as the
library's own boot code. `build.code-model` (`--code-model=`: `small`,
`kernel`, `medium`, `large`) says where code and data may sit, and
`build.emit = "object"` (`--emit=object`) stops at the object file, for
any target, for a build that links elsewhere. On x86-64 no function uses
the red zone, the 128 bytes below the stack pointer, which an interrupt
would overwrite.

What the compiler leaves to the library that runs there:

- **Its three hooks**: `@entry`, `@exit` (which must not return: on a bare
  machine it halts or loops) and `@compiler_print` (a serial port, a
  screen, or nothing).
- **The floating-point unit.** Code uses SSE on x86-64 and the FP/SIMD
  registers on AArch64 as it does anywhere, so the boot code turns them
  on before the first function runs, and an interrupt handler saves and
  restores them.
- **One thread.** The stack-trace head and the panic depth are single
  globals, one per program, so a library that starts threads or other
  cores builds with stack traces off (`build.stack-traces = false`) and
  keeps panics to one core at a time.

### Shared libraries

`build.emit = "library"` (`--emit=library`) builds the project as a
shared library another program loads at run time: `name.dll` on Windows,
`libname.so` on Linux, `libname.dylib` on macOS (`-o` names it
elsewhere). The same project builds as a program too, so a game can ship
as one and be developed as the other.

- **Its roots are the project's own `export`s**: it has no entry stub, no
  `@entry` runs and no `main` is needed, and it keeps only what an export
  reaches. A project with no `export` of its own is `E097`.
- **Only those exports can be seen from outside.** Every other name is
  hidden (local on Linux), a mounted library's `export` too, so a library's
  copy of `Standard` never binds to the loading program's.
- **Windows** writes the import library (`name.lib`) beside the DLL, so a
  program can also link to it. **macOS** names it `@rpath/libname.dylib`.
- **A Linux library goes through the C library**, whatever `link.libc`
  says: only the C library's loader loads one, so the program loading it
  is built with `libc` on too, and the library's calls into the C library
  bind to that program's. Its thread-local slots use the general model.
  Elsewhere a library links natively (`libc` on is refused).
- **iOS and a machine with no OS** have no shared libraries.
- **The library has its own copy of every library it mounts**, `Standard`
  included, with its own globals: its default allocator is unset until it
  is given one, since no `@entry` runs.
- **With `Standard`, it uses the program's runtime.** A program loads
  it with `Standard.Runtime.load(path)`, which gives a move-only `Library`
  (`find(name)` looks up an export; dropping it or `unload()` unloads).
  Loading calls the library's `@connect` with the program's runtime
  (`Standard`'s default allocator, standard output and exit hooks, and its
  `@builtin.Build.fingerprint`), and `Standard`'s `@connect` refuses a
  different fingerprint (`LoadError.BuiltDifferently`). From then on both
  allocate from one allocator, print through one lock and one buffer, and
  share one list of exit hooks, so a panic in the library runs the
  program's and writes out its output. Unloading calls `@disconnect`,
  which takes back the library's exit hooks, writes out standard output,
  and panics while a thread the library started is not joined
  (`Os.thread_count`). Nothing in the library's code has to ask for this.
  It is `Standard`'s design, not the language's: another runtime defines
  its own hooks, or none.

### Tests

A `test` item is a named block of code that `lilac test` runs:

```lilac
using Standard.Testing

test "adding two numbers" {
    x: Int32 = 1
    expect_equal[Int32](x + 2, 3)
}
```

- **A test is a top-level item** of its namespace: `test`, a string
  literal naming it, then a block. Its body is checked like a function's
  with no parameters and no outs, and nothing can name it (it is not a
  value or a member of its namespace). The name is not empty, not blank
  and holds no control character (`E001`); two tests of one namespace may
  not share a name (`E020`). A test inside a type's body is `E001`.
- **A test passes when its body returns** and fails when it panics. A
  panic is an abort, so a test runner runs each test in its own process.
- **`lilac build` leaves tests out**, and `lilac test` builds the program
  with `@test_entry` in place of `@entry` (§8, "Platform hooks"), with no
  `main` required. The runtime library's `@test_entry` runs them through
  `@test_count`, `@test_name` and `@test_function` (§3), which count only
  the program's own tests in declaration order, not those of mounted
  libraries. `Standard.Runtime`'s calls `Standard.Testing.run`, which
  runs the test the environment variable `LILAC_TEST` gives by index, or
  every test when it is unset.
- **What `lilac test` agrees with a runtime** is only this: it runs the
  test executable once per test with `LILAC_TEST` set to the test's index
  in decimal (an environment variable, since native Windows passes no
  arguments), and the test passes when the process exits 0. A test that
  writes `lilac-test expects panic`, a NUL, the message and a NUL to
  standard error (as `Standard.Testing.expect_panic` does) passes only by
  exiting 101 with `panic: <message>` (or `panic in thread "name": <message>`) after them; anything else fails. Any runtime library may run
  tests so (`tests/libs/TinyRuntime` does, with nothing of `Standard`).
- **A test that tries many inputs** may say so, so that `lilac test` can name the one
  that failed and look for a smaller one. The runtime writes, to standard error,
  `lilac-test tries input`, a NUL, the input and a NUL before each, and the same with no
  input after the last. What an input is, only the runtime knows. When one takes 20 seconds,
  the test is stopped, and has failed. After a failure `lilac test` runs the test again with `LILAC_TEST_INPUTS`
  set: `search=` and the input after exit code 101, where the runtime writes `lilac-test smaller
  input`, a NUL, a smaller one that fails too and a NUL each time it finds one, and then `show=` and the last
  of them, whose output is the report. `seed=` and `count=` stand before those when they
  were asked for (`--seed`, `--inputs`). `Standard.Testing.for_any` is such a test.
- **`lilac test` skips a test that passed** when all it reaches is as it was:
  the functions, global variables, constants and layouts, and what runs around
  every test. A test that reaches an `extern` or an `assembly function` always
  runs, since what is behind those can change unseen. The `lilac.toml` of a
  library or a project may say otherwise of its own functions, under `[test]`:
  `repeatable` lists those that give a test the same answer every time,
  whatever they call or say what they look at (below), and `varying` functions and
  global variables that don't, though they call nothing. `[test.variables]` has the environment variables
  that functions read: `TZ = ["Clock.local_hour"]` makes that function `repeatable`, but a test that reaches it runs again
  when `TZ` has another value, or none. Where a function is in its file doesn't
  count, but for a test that uses `@trace_site`.

- **A test may say what it looks at outside**, so that it is skipped while that is as it
  was too. The runtime writes, to standard error, `lilac-test looks at`, a NUL, a word, a space, the path and a NUL:
  before it reads a file `contents`, before it lists a folder `names`, before it moves something `tree`, before it asks
  whether anything is there `kind`, or its size and times too `about`, and for the folder it works in
  `here` and an empty path. Before it reads an environment variable it writes `variable` and the name. After it wrote, made, removed or renamed something it writes `makes` and the path: from then
  on what is there, and in it, is the test's own. `lilac test` notes what all of that was before the test began, by contents, and
  a word it doesn't know makes the test always run, as does a part of a mark. Each mark is one write, since a test may have several threads. `Standard`'s functions for files and folders and `Process.environment_variable` do this, and
  `Standard.Testing.tell_look` is the way for a library whose files C or the system opens. What a
  program reads that the test starts, or C code that nobody spoke for, can't be known, so such a test always runs.
- **What a program is linked with counts for every test**, by contents: the files of `link.args`, the shared libraries beside the program,
  and those it would find elsewhere (`PATH`, `LD_LIBRARY_PATH`, `DYLD_LIBRARY_PATH`). What comes with the system doesn't.

## 9. Foreign functions and async

### extern (imports)

`extern` qualifies a declaration: a signature with no body, resolved to a
foreign symbol at link time.

```lilac
malloc: extern function (size: @bit_native) ptr: ref @bit8
```

Rules: an `extern` uses the platform C ABI. Each parameter maps to its C type:
a bit integer (`@bit8`/`@bit16`/`@bit32`/`@bit64`/`@bit_native`) or float
(`@fbitN`) by value, any `ref T` to an opaque pointer, and a structure with a
single field of one of those types (a transparent wrapper such as a library
`CInt` or `FILE`) as that field. Any other structure or either passes by
value as its C struct does (below). A single return slot becomes the C
return value; no return slot is `void`. More than one out, an array by
value (C has none; pass a `ref`, or wrap it in a structure), an empty structure
(C has no empty struct) or an aggregate on 32-bit Arm macOS is `E028`,
validated before codegen so it reports as an ordinary diagnostic. With
`--libc` the C library enters the program through a C `main` the compiler
writes, so there an `extern` of the C symbol `main` is also `E028`. Calls typecheck only against the declared signature (a wrong
declaration is user error and is diagnosed nowhere — declare carefully);
what to link is said in `lilac.toml`, never in code. No overloads, no
calling-convention annotations in v1.

**System libraries.** In a native link a system library's functions need
no file: `[imports]` in the `lilac.toml` of the folder that declares
them (a mounted library's, or the project's) names, for each system
library, the namespaces whose `extern`s it gives, relative to that
folder (`"."` is the folder's own namespace):

```toml
[imports]
"kernel32.dll" = ["Os.Windows"]
"/usr/lib/libSystem.B.dylib" = ["Os", "Os.MacOs"]
```

A key is a Windows DLL's file name or an Apple dylib's install name; a
build for Windows reads the DLLs and one for macOS the dylibs, so one
namespace may be in one of each. Only `extern`s declared directly in a
listed namespace count. The build writes a stub for each system library
listing exactly the live `extern`s it gives (an import library, or a
`.tbd`). A library's `lilac.toml` that says more than `[imports]` and
`[ios] frameworks` is a project's, and mounting it reads none of it.

**Aggregates cross as their C layout.** C sees exactly the C layout of the
Lilac type: an `structure` is the C struct of its fields in order, and an
`either` is `struct { uintN_t tag; union { … } payload; }` (see Structures and
Eithers), on every target, with the same `sizeof`, `_Alignof` and
`offsetof`s. So a `ref Object` or `ref Enum` is a `struct … *` to C with no
conversion, and a C header translates field by field. By value, a structure
or either goes exactly as the target's C compiler passes that struct (in
registers, split across them, in memory or behind a hidden pointer), in
every direction: `extern` calls, `export`s and C function values. (`==` on
structures and eithers compares every byte, padding included, and one C built
may hold garbage in its padding or past its live payload: compare such
values field by field.)

**Small integers.** C passes an 8- or 16-bit integer in a wider register.
Lilac fills the rest with zeros, whatever it calls, so an unsigned one or a
`bool` always arrives whole. A bit integer has no sign, so declare a
parameter that is `signed char` or `short` in C as `CInt`, and convert at
the call: `set_axis(value as CInt)` fills it with the value's sign, which is
what C reads. An `export`'s result follows the same rule. Nothing needs it
for a result C gives back, nor inside a structure.

**Link names.** The symbol an `extern` links is its declared name, unmangled
(no namespace prefix), unless a string after `extern` names it:

```lilac
os_write: extern "write" function (fd: @bit32, data: ref @bit8, len: @bit_native) written: @bit_native
```

The Lilac name (`os_write`) is an ordinary, namespaced item; only the linker
sees `write`. Externs that link the same symbol, in any namespaces, are one
declaration when their C signatures match (parameter and return types, and
`...`), and `E028` when they differ. C sees only a pointer, so `ref T`s
match whatever their pointee (`ref @bit8` and `ref Text` declare the same
`puts`).

**Variadic externs.** A trailing `...` lets an `extern` take C varargs:

```lilac
format_into: extern "snprintf" function (out: ref @bit8, size: @bit_native, format: ref @bit8, ...) written: @bit32
```

`...` is allowed only as the last parameter of an `extern`; Lilac functions
are never variadic. Arguments past the fixed parameters have no parameter type
to check against, so each must carry its own:

- an untyped literal is `E028` (write `0x1b6 as @bit32`);
- only `@bit32`, `@bit64`, `@bit_native`, `@fbit64` and `ref T` may be
  passed. C promotes narrower integers and `float`, and Lilac integers carry
  no sign to promote with, so `@bit8`, `@bit16` and `@fbit32` are `E028`
  (widen them with `as`).

A variadic `extern` cannot be used as a function value (`E028`): function
types have no `...`. `ref` of a non-variadic one is a C function
(see `export`). The backend declares it with a C variadic prototype,
so each target's varargs convention applies (on Apple arm64, varargs go on the
stack, which a fixed prototype gets wrong).

### export (C-callable definitions)

`export` is the other direction: a function with a body that C calls, by
an unmangled symbol, with the platform C ABI. Like `extern`, a string after
it names the symbol; otherwise it is the declared name.

```lilac
compare: export function (a: ref @bit32, b: ref @bit32) order: @bit32 {
    order = 0x0
}

lilac_scale: export "scale" function (x: @bit32) y: @bit32 => @i_mul_32(x, 0x2)
```

Rules (`E055` unless noted):

- An `export` is a top-level function: not a method, a hook or generic.
- No other `export` or `extern` names its symbol, and with `--libc` it is
  not `main`, the C library's entry (an
  `export` defines the symbol; a second definition or a declaration of it
  would clash).
- Its parameters and result follow the `extern` rules: C types, at most one
  result (`E028`).
- Every `export` is kept: it is a reachability root beside `main`, in the
  project and in mounted libraries alike, so an unused one still emits.

Lilac calls an `export` by name like any function (the Lilac ABI, no C
conversion). Its address, `ref compare`, is a C function: its type is
`ref export function (params) outs`, and its value is the C symbol's
address.

**C function values.** `ref export function (params) outs` is the type of a
C function's address. It is a C type, so it passes to and from `extern`s
(`qsort`'s comparator, a thread start routine), and calling a value of it
uses the C ABI. Its slots follow the `extern` rules (`E028`). `ref` of an
`export` or a non-variadic `extern` has this type. It converts to and from
`ref unknown` with `as`; a Lilac `ref function` never converts to it, since
the two ABIs differ (`E010`).

```lilac
qsort: extern function (base: ref unknown, count: @bit_native, size: @bit_native, compare: ref export function (a: ref @bit32, b: ref @bit32) order: @bit32) nothing

sort: function (values: ref unknown, count: @bit_native) nothing {
    qsort(values, count, 0x4, ref compare)
}
```

### assembly functions

An operating system needs instructions the language has no words for.
`assembly function` is an `extern` whose definition is lines of the
target's assembly, one string literal each (`assembly` is a word only
before `function`):

```lilac
if @builtin.Target.arch == .X86_64 {
    port_write: assembly function (port: @bit16, value: @bit8) nothing {
        "movw %di, %dx"
        "movb %sil, %al"
        "outb %al, %dx"
        "ret"
    }
}
```

- It is called like an `extern`: the platform C ABI (its arguments arrive
  where C passes them, small ones zero-filled), an unmangled symbol (its
  name), and the `extern` rules for its slots (`E028`).
- It is a top-level function, not generic (`E055`), and it defines its
  symbol as an `export` does: no other `export` or `extern` may name it.
- The compiler checks the signature and nothing inside. The lines are
  written as they are, after a global label of the symbol (with the
  platform's prefix, `_` on Apple and 32-bit Windows), so they must
  return themselves. `lilac build` assembles them first, and a line the
  assembler rejects is `E096` at its string; `check` does not assemble.
- Code for one target goes in a top-level `if` or `match` on
  `@builtin.Target`, since each architecture reads its own syntax.
- One that a mounted library declares and the program doesn't reach is left out of a built program,
  as an `extern` is. What other assembly names stays, and so does all of it
  in an object file, or with `link.script` or `link.entry`, which may name it. C code that calls one
  finds it only when the program uses it too: `export` is for that.

### Async lives in the standard library

Async needs no compiler support beyond what exists: futures are structures driven
by `loop` + `match`, polling fits multi-return (`ready, value = task.poll()`),
executors accept any type with a structural `poll` via duck-typed generics, and
`@on_drop` covers task cancellation. Suspending a live call stack — the one
thing Lilac cannot express in itself — is sourced through `extern` (platform
context-switch helpers or a tiny C shim via the build script), never through a
compiler intrinsic. `await` syntax is explicitly deferred: if ever added, it
desugars to existing constructs.

## Lilac to IR (informative; `IR_SPEC.md` is normative)

Lowering follows the IR v2 rules in `IR_SPEC.md`: typed SSA registers (`&n: #type`),
explicit `$label:` blocks each ending in one terminator, `alloca : zeroed`,
verified `call` arity, and named `field`. Examples
below use canonical v2 text.

Binary literal:
```lilac-ir
&1: #bit32 = const 0x1:#bit32
```
String literal (`"hi"` with no heap allocation): a `data` const plus a
data-backed buffer value (`const !cN:#byte_buffer`), never `@byte_buffer_from`:
```lilac-ir
data { !c7: str = "hi" }
&1: #byte_buffer = const !c7
```
`String` construction from there is ordinary user-land conversion (`@conversion`
search).
F-string (`msg: @format_args(Out) = $"a{part}b"`): a static template naming
each hole's `@format` hook, and a `format` instruction that fills the
`#format_args` from the holes' addresses:
```lilac-ir
!fmt0: format "a" {@@format(ReR3OutE)} "b"
...
&3: ref #byte_buffer = addr %part
format !fmt0 (&3) -> %tmp.2
copy %tmp.2 -> %msg
```
Function call with multi-return (`val1, val2 = multi_func()`):
```lilac-ir
$entry:
  call @multi_func (out %val1, out %val2)
  return
```
Assignment and member access use `copy` / `field .name` as defined in `IR_SPEC.md`.
`branch.if` on a constant-expression condition and `compile.error` in the
dead arm of one never reach IR (see Constant conditions and `@compile_error`
above).