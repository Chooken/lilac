# Values as generic arguments, and `Array`

The plan for roadmap 21.7. The reason for it (2026-12-28): arrays on the stack that are
as pleasant as a `List`, with `get`, `sort` and the rest, and `[]` that keeps one meaning,
what a type is made of.

```lilac
board: Array[Int, 9].filled(0)
squares: Array[Int, 5].from((i: Int) => i * i)
board.get(4) = 1
board.sort()

total: function [N: Int](scores: readonly Array[Int, N]) sum: Int { … }
Logger[NAME: String, IS_LOUD: Bool]: structure { … }
```

## The rules

- **A parameter says what it takes.** `T` takes a type, `N: Int` a value of that type.
  Nothing is guessed where it is used.
- **Any constant value goes there**: numbers, `true` and `false`, characters, text, and
  an either's variants (`Grid[Int, .Rows]`). It may be computed (`Array[Int, WIDTH * 2]`), by
  the rules an `@array`'s length has today (`E093` when it is not constant).
- **The parameter's type** is a bit type, a float, `@byte_buffer`, or a structure or either
  made of those, with no hooks and no reference. `String` has hooks, so `NAME: String`
  takes a text literal and keeps its bytes, and reading `NAME` in the body makes the `String`.
- **Equal values are one type.** `Array[Int, 5]` is `Array[Int, 2 + 3]`. Values compare bit for
  bit, never through an `@eql`, so `0.0` and `-0.0` make two types.
- **In the body `N` is a constant**: an `if` on it leaves the other arm out, and an
  `@array(T, N)` may have it as its length. It is no place, and nothing sets it. A text
  is made at each use, so an `if` on one runs.
- **Values may be worked out from `N`** in bodies and fields (`@array(T, ROWS * COLUMNS)`), but not
  in a signature, which is read once for every instance.
- **`N` is worked out from the arguments**, as `T` is: passing an `Array[Int, 5]` where
  `Array[Int, N]` is wanted says that `N` is 5. Only a bare `N` is worked out, not `N + 1`.
- **Errors show the value** as it would be written: `Array[Int, 5]`, `Logger["net", true]`.

## The hard spots

- **Reading it.** `Array[Int, SIZE]` looks like two types until `SIZE` is looked up, so the
  parser keeps a lone name as it does now and the checker decides by the parameter.
  Anything else that starts no type, or goes on after one (`WIDTH * 2`), is an expression.
- **Where it is kept.** The arguments of a type and of a function are lists of types
  everywhere. A value becomes a type of its own there (`TypeKind::Value`: its type and
  bytes), interned like any other, so most of the compiler needs no change. What must
  refuse it is a type written in the program.
- **`@array(T, N)` in a template** has no length yet. `TypeKind::Array` keeps a number, so a
  template's keeps the parameter instead, and `substitute` puts the number in. No template
  is laid out, so nothing after the checker sees one.
- **Symbols.** `lilac-ty/src/mangle.rs` writes a value as its type and its text, which
  `lilac demangle` shows.
- **`N: Int` and today's hidden parameters.** A closure's parameter is a hidden generic
  parameter, counted from the end. The kinds are kept beside the names, not in them.

## Steps

Each is a commit that passes the gates.

1. **Values as generic arguments** in types and functions, written out or worked out,
   with the editor's hover and colors. **Done** (2026-12-28).
2. **`Array[T, N: Int]` in `Standard`** for plain data: `filled`, `from`, `get`, `read`, `first`,
   `last`, `get_count`, `sort`, `sort_by`, `contains`, `index_of`, `reverse`, `fill`, `view`, `==`,
   `hash`, `@format`. The names are `List`'s, and the sort is one for both. It never starts
   zeroed, and `T` needs no default: a `File` or a `Handle` has none, and a forgotten element
   should not pass for a value. **Done** (2026-12-28).
3. **Elements with hooks**, such as `Array[String, 3]`: copying and dropping an array does so for
   each element. An `@array` of such a type cannot start zeroed (`E089`), so `Array` makes
   one with `@uninitialized()` and writes each element. **Done** (2026-12-28).
4. **Listing the values**, `Array[Int, 3] { 1, 2, 3 }`: by a rule any type can use, since the
   compiler names no library type: the type's `@from_values`, which `Array`, `List`, `Set` and
   `Map` have. A map's are `MapEntry`s (`.of("Ada", 36)`), since the `KeyValue` its walk gives
   points into a map. **Done** (2026-12-28).
5. **The book and the examples** use `Array`. `@array` stays for C bindings and inside
   `Standard`. Waffle and The Lost Grammar change when nobody else works on them. **Done**
   (2026-12-28) but for those two.
