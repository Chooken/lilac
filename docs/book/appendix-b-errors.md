# Appendix B: Reading compiler errors

Lilac's errors try to say what went wrong, where, and what to do about
it. This appendix shows how to read one, then lists the errors you're
most likely to meet, with what usually causes each.

## The parts of an error

```text
error[E063]: `first.name` is used after it was moved
  --> main.lilac:16:16
   |
15 |     second: Noisy = first
   |                     ----- moved here: `Noisy` cannot be copied
16 |     print_line(first.name)
   |                ^^^^^^^^^^ used here while empty
   |
   = note: `Noisy` has an `@on_drop` and no `@on_copy`, so a use by value moves it
   = help: to keep using `first.name`, pass a `ref` to it where it moved, or give `Noisy` an `@on_copy` so it copies
```

1. **The headline**: `error`, a **code** in brackets, and what's wrong.
2. **The place**: `file:line:column` of the main problem. Most editors
   jump there when you click it.
3. **The code**, with `^^^` under the main problem and `---` under other
   places that matter, each with a short label. Read the labels in order
   of the lines: here, "moved here" explains "used here while empty".
4. **Notes** (`= note:`) say why the rule applies here.
5. **Help** (`= help:`) suggests a fix. When the fix is exact (a
   misspelled name, a missing `ref`), the editor can apply it for you as a
   quick fix. `lilac fix` makes those it is sure of in the whole project
   at once: a missing `ref` or `using`, but not a misspelled name, which
   is a guess.

`lilac explain E063` prints a longer page about any code, with examples.

Lilac shows the first 10 errors and counts the rest. Fix them from the
top: a later error is sometimes caused by an earlier one, especially for
syntax errors (`E001`), where one missing `}` can confuse the rest of the
file.

A generic function that fails for one type argument reports `E042`, with
the problem inside the function and a list of the calls that asked for
that type: read from the bottom to find your own call.

## Errors you'll meet often

| Code | Says | Usually means | Chapter |
| --- | --- | --- | --- |
| `E001` | syntax error | a missing `}` or `)`, `:` where `=` belongs in a structure literal (or the other way round) | 3, 5 |
| `E010` | mismatched types | a value of one type where another is expected, such as an `Int` where a `String` is wanted | 3 |
| `E021` | unresolved name | a typo in a variable or function name, or a missing `using` | 1, 7 |
| `E023` | unknown type | a typo in a type name, or a missing `using` (`List` needs `using Standard.Collections`) | 7, 8 |
| `E022` | wrong arity or shape | too many or too few arguments, or a structure literal missing a field ("structure literal missing field `y`") | 3, 5 |
| `E026` | private member | using something inside another type's `private` block | 7 |
| `E042` | unsatisfied generic requirements | a generic used with a type that lacks something it needs, like `>` or `@format` | 10 |
| `E043` | missing conversion | `as` between types with no `@conversion`; the help lists methods like `to_int()` | 10 |
| `E044` | wrong number of generic arguments | `List` without `[T]`, or a generic call whose arguments don't say its type, like `show(5)` | 10 |
| `E057` | unhandled failure | calling a function that can fail without a guard or a capture | 9 |
| `E059` | a guard's `else` block must leave | the `else { }` of a guard has to `return`, `fail`, `break`, `continue` or panic | 9 |
| `E063` | use of an empty place | using a value after it moved | 4, 15 |
| `E065` | an out is not set | a path through the function that never gives an out a value | 3 |
| `E071` | a value cannot be formatted | a type with no `@format` in a `$"..."` hole | 10 |
| `E072` | a format or scoped value where it cannot live | a `Format` or a view stored in a field, list or global | 10, 15 |
| `E095` | a `match` value needs an `else` | an arm is missing, often for a variant you just added; the error lists them | 6 |
| `E077` | a function is a value only behind `ref` | passing `f` where `ref f` is meant | 13 |
| `E079` | cannot move a value that is still pointed at | moving a value before the last use of a reference to it | 4 |
| `E080` | a reference or scoped value outlives what it borrows | returning a `ref` to a local variable, or a view of one | 4, 15 |
| `E085` | a constant expression panics | dividing by a constant zero, or adding past a type's largest value | 3 |
| `E086` | not a place | `ref` of a call's result, or assigning to a constant | 4 |
| `E087` | a reference where there can be none | `List[ref T]`; put the `ref` in a structure, or use `Shared` | 10, 15 |
| `E090` | a literal pattern that can never match | a number in a `match` on an either, whose patterns are its variants | 6 |
| `E099` | a value changes under a reference into it | adding to a `List` while holding a `ref` to one of its items | 4 |
| `E100` | a type cannot cross threads | a `Shared[T]` with no lock around the `T`, in a thread's job | 16 |
| `E102` | a thread-local with something to drop | a `thread_local` `List` | 16 |
| `E101` | a running thread has this | using what a `ScopedThread`'s job borrows before `join` | 16 |
| `E104` | a file cannot be embedded | `@embed_file("logo.png")` with no such file beside the source | 14 |
| `E105` | nothing says what a closure is | `n: Int = function () => 1`, or a parameter whose type nothing says | 13 |
| `E106` | a closure cannot use a variable this way | a closure that is kept using `self` or a `ref` variable | 13 |
| `E103` | a global changes while a thread may be using it | `level = 3` after starting a thread that reads `level` | 16 |

## Errors from the build, not the code

| Code | Says | Usually means |
| --- | --- | --- |
| `E025` | module load error | a `using` names a folder that doesn't exist |
| `E032` | no `main` | the project has no `main: function () nothing` |
| `E075`, `E076` | a problem in `lilac.toml` | a typo in a section or key; the help suggests the right one |
| `E081` | a problem in `bindings.toml` | a typo in a `lilac-bindgen` setting; the help suggests the right one |
| `E038` | a global's initializer is not constant | a global set to something only known while running, like a `Box` |

"linking failed" with `undefined symbol` means an `extern` function was
declared but no file given to the linker defines it: check the
`--link-arg` (chapter 19).

## When the compiler crashes

If `lilac` itself crashes (a message starting `ICE`, an internal compiler
error, or `internal error`), that's a bug in Lilac, not in your program.
Please report it, with the smallest program that causes it.
