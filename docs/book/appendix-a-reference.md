# Appendix A: Keywords, operators and hooks

A quick reference to the words and symbols of the language, with the
chapter that explains each.

## Keywords

| Keyword | Meaning | Chapter |
| --- | --- | --- |
| `function` | declares a function, or a function type | 3, 13 |
| `structure` | declares a structure | 5 |
| `scoped` | before `structure`: a structure that borrows, like a view | 15 |
| `tagless` | before `either`: a C union, every payload in the same bytes, never matched | 19 |
| `either` | declares an either: one of several variants | 6 |
| `alias` | another name for a type: `Name: alias Type` | 10 |
| `using` | makes a namespace's names visible; `using A as B` names it | 1, 7 |
| `private` | a block of declarations only the namespace (or type) reaches | 7 |
| `test` | `test "name" { ... }`, a test | 11 |
| `nothing` | a function with no outs, or no failure outs | 3, 9 |
| `never` | in place of a function's outs: a call of it does not come back | 9 |
| `self` | the value a method was called on | 5 |
| `ref` | a reference: `ref T` the type, `ref x` the value; a `ref` variable stands for what it points at, so `ref r` passes it on | 4 |
| `readonly` | before a parameter's type: a reference the function only reads, passed without `ref`; on an out or local, a reference bound with `ref` that is only read | 4 |
| `unknown` | `ref unknown`, a reference whose type is forgotten | 14, 19 |
| `if`, `else` | a branch | 3 |
| `then` | an `if` value: `if c then a else b` | 3 |
| `match` | picks an arm by an either's variant, or by a literal | 6 |
| `loop` | repeats; `loop if c` repeats while `c` holds | 3 |
| `break`, `continue` | leave a loop, or start its next round | 3 |
| `return` | leave the function; its outs are as last set | 3 |
| `fail` | leave a function that can fail, through its failure outs | 9 |
| `and`, `or`, `not` | combine conditions, left to right, stopping early | 3 |
| `as` | converts a value with a `@conversion` or `@cast` hook | 3, 10 |
| `extern` | a function written in C: `extern function` | 19 |
| `export` | a Lilac function C can call: `export function` | 19 |
| `assembly` | a function in the target's assembly: `assembly function` (a word only there) | 19 |

`true` and `false` aren't keywords: they're constants in `Standard`.

## Declarations at a glance

```lilac
Name: structure { field: Type ... }             // a structure
Name: scoped structure { ... }                  // a structure that borrows
Name: either { Plain  WithValue: Type ... }     // an either
Name: either(Uint32) { QUIT = 0x100  NEXT }     // an either with C's tag numbers
Name: tagless either { a: A  b: B }             // a C union: payloads as fields
Name: alias Type                                // another name for a type
Name[T]: alias Type                             // one for each T
name: function (a: A, b: ref B) out: C { ... }  // a function, outs named
name: function (a: readonly A) nothing { ... }  // a function that only reads `a`
name: function (a: A) C => expression           // a one-expression function
name: function (a: A) out: C else error: E      // a function that can fail
name[T]: function (value: T) T => value         // a generic function
Name[T]: structure { value: T }                 // a generic structure
Name[N: Int]: structure { ... }                 // one that takes a value: `Name[5]`
NAME: Type => value                             // a constant
name: Type = value                              // a global variable
name: thread_local Type = value                 // one for each thread
test "what it checks" { ... }                   // a test
```

A function written where a call wants one:

```lilac,ignore
sort_by((a, b) => a.age < b.age)                // one expression
each((item) { ... })                            // a block
each((item) out: C { ... })                     // a block that gives something back
twice({ ... })                                  // a block that takes nothing
```

Inside a function:

```lilac
x: Type = value                     // a local variable
x: Type => value                    // a local that never changes
x: Type { field = value }           // the same, for a structure literal
x = value                           // assignment
r: ref Type = ref x                 // a reference to x
r = value                           // writes through r
r = ref y                           // points r at y instead
x += 1                              // also -=, *=, /=, %=
x: Type = f() else { ... }          // a guard: handle a failure, then leave
x = f() else { ... }                // a guard that assigns
x = f() else fail                   // passes f's failure on as this function's
if f() -> v: T { ... } else { ... } // a capture: use the value if f works
x: Type = if f() -> v: T then v else other  // the same, as a value
loop if view.next() -> item: readonly T { }  // loop while something is found
```

## Operators

| Operator | Meaning | Hook |
| --- | --- | --- |
| `a + b` | add | `@add` |
| `a - b` | subtract | `@sub` |
| `a * b` | multiply | `@mul` |
| `a / b` | divide | `@div` |
| `a % b` | remainder | `@mod` |
| `-a` | negate | `@negate` |
| `a < b` | less than | `@less_than` |
| `a > b` | greater than | `@greater_than` |
| `a <= b` | less than or equal | `@less_than_or_equal` |
| `a >= b` | greater than or equal | `@greater_than_or_equal` |
| `a == b` | equal | `@eql`, else compares the contents |
| `a != b` | not equal | `not (a == b)` |
| `a and b`, `a or b`, `not a` | conditions | none |
| `a as T` | convert | `@conversion`, else `@cast` |
| `x += e` (and `-=`, `*=`, `/=`, `%=`) | `x = x + e` | the operator's |
| `a.b` | a field, method, variant or namespace member | |
| `.Name` | an either's variant, when the type is known | |
| `f(x)`, `f[T](x)` | a call; a generic's types are worked out when left out | |
| `T[A]`, `T[5]` | a generic with its arguments, types or values | |
| `$"... {x} ..."` | a format string, each hole with `@format` | |

An operator finds its hook by the exact types on both sides: `Int + Int`
and `Int + Int8` are different hooks. There are no bit operators (`&`,
`|`, `<<`), and the integer types have no bit operations: a number isn't
a row of bits. `Bits8`, `Bits16`, `Bits32` and `Bits64` are, with
methods instead of operators (chapter 19):

| Method | Meaning |
| --- | --- |
| `a.union(b)`, `a.intersection(b)` | or, and |
| `a.difference(b)`, `a.toggle(b)`, `a.invert()` | and not, xor, not |
| `a.contains(b)`, `a.intersects(b)` | every bit of `b` set, any bit of `b` set |
| `Bits8.bit(i)`, `a.get(i)`, `a.set(i)`, `a.clear(i)` | single bits |
| `a.shift_left(n)`, `a.shift_right(n)` | shifts (zeros in) |
| `a.rotate_left(n)`, `a.rotate_right(n)` | rotations |
| `a.count_ones()`, `a.leading_zeros()`, `a.trailing_zeros()`, ... | counts, as `Int` |
| `n.to_bits()`, `a.to_uint8()`, `a.to_int8()` | to and from numbers |

### What `as` does to a number

| From | To | Result |
| --- | --- | --- |
| any | a type that holds every value of its own | the same number (`as` isn't needed) |
| an integer | a narrower one | the low bits: 300 as `Uint8` is 44, 200 as `Int8` is -56 |
| a negative integer | an unsigned one | the bits, or the low ones: -1 is the type's `MAX` |
| an unsigned integer past the signed type's `MAX` | a signed one as wide | the bits: 255 as `Int8` is -1 |
| an integer | a float | the nearest one, and of two as near the even one: 16777217 as `Float32` is 16777216 |
| 65520 or more | `Float16` | infinity (-65520 or less: minus infinity) |
| a float | an integer | the fraction dropped: 3.9 is 3, -3.9 is -3 |
| a float past an integer's end | that integer | its `MAX`, or its `MIN` (0 for an unsigned one) |
| infinity, minus infinity | an integer | its `MAX`, its `MIN` |
| NaN | an integer | 0 |
| `-0.0` | an integer | 0 |
| a float | a narrower one | the nearest one, and infinity past its largest; `-0.0` and NaN stay so |

`as` runs the same code as the methods `to_uint8_wrapping()`,
`to_int_truncated()` and `to_float32_rounded()`. The plain ones, `to_uint8()`,
fail when the number doesn't fit. A literal that doesn't fit is an error.

## Literals

| Literal | Example |
| --- | --- |
| integer | `42`, `1_000_000`, `0xFF` (hexadecimal), `0b1010` (binary) |
| float | `3.14`, `1.5e10` |
| string | `"hello"`, with the escapes below |
| format string | `$"x is {x}"`; `{{` and `}}` for literal braces |
| scalar | `'a'`, a single Unicode scalar |

An escape stands for a character that is hard to type. They work in
strings, format strings and scalars:

| Escape | Means |
| --- | --- |
| `\n`, `\t`, `\r`, `\0` | new line, tab, carriage return, zero |
| `\\`, `\"`, `\'` | a backslash, a double quote, a single quote |
| `\u{1F600}` | the character with that Unicode number, in hexadecimal |
| `\xFF` | one byte, as two hexadecimal digits |

## Hooks

A hook is a function with an `@` name that the language calls for you.
Define it inside a structure or either (or at the top level for a pair of
types you don't own).

| Hook | Called when | Chapter |
| --- | --- | --- |
| `@format: function (self: readonly T, out: ref Formatter) nothing` | the value is in a format string's hole | 10 |
| `@conversion: function (from: A) B` | `a as B` | 10 |
| `@eql: function (a: readonly T, b: readonly T) Bool` | `a == b` | 10 |
| `@add`, `@sub`, ... | the operators above | 10 |
| `@on_drop: function (self) nothing` | the value goes away | 15 |
| `@on_copy: function (self) copy: T` | the value is copied | 15 |
| `@on_override: function (old: ref T, new: ref T) nothing` | a value is assigned over an old one | 15 |

And the platform hooks, which `Standard.Runtime` defines so you don't have
to: `@entry` (the program starts), `@exit` (it ends), `@compiler_print`
(a panic message is written) and `@test_entry` (a test build starts).
`@condition: alias Bool` names the type `not`, `and`, `or`, `!=` and `==` give.

## Intrinsics you may meet

| Intrinsic | Meaning | Chapter |
| --- | --- | --- |
| `@panic(message)` | stop the program with a message | 9 |
| `@check_failed(message)` | the same, for a caller's mistake; `release-unsafe` leaves it out | 14 |
| `@size_of(T)`, `@align_of(T)` | a type's size and alignment in bytes | 19 |
| `@array(T, N)`, `@array_at`, `@array_len` | what an `Array[T, N]` is made of | 19 |
| `@move(x)` | move `x` out on purpose | 4 |
| `@builtin.Target.os`, `.arch`, `@builtin.Build.mode` | the build | 14, 19 |
| `@has_method(T, name, type)` and friends | ask about a type | 19 |
| `@tag(x)`, `@is_tag(T, n)`, `@from_tag(T, n)` | an either's tag number: read it, test one, build from one | 19 |

## Commands

| Command | Does |
| --- | --- |
| `lilac init [folder]` | starts a new project |
| `lilac run` | builds the project and runs it (`lilac run -- arguments`) |
| `lilac build` | builds the project (`--release`, `--target=...`) |
| `lilac profile` | builds the project, runs it and says where its time goes (`--live` while it runs, `--live=NAME` for one that runs already, `--compare` after a change, `--runs=N`, `--seconds=N`, `--after=N`, `--build-only` to run nothing) |
| `lilac test` | builds and runs the tests (`--filter=TEXT`, `--all`; `--seed=N` and `--inputs=N` for made-up inputs) |
| `lilac check` | checks the project without building |
| `lilac fix` | makes the fixes the compiler is sure of, such as a missing `ref` or `using`, or a name a library changed (`--check` only shows them) |
| `lilac fmt` | lays out the project's code in the one style there is (`--check` only names what would change) |
| `lilac calls draw List.add` | shows every way `draw` reaches `List.add` |
| `lilac report copies` | lists copies that may cost something (also `matches`, `unsafe`) |
| `lilac explain E063` | explains an error code |
| `lilac help` | lists everything |
