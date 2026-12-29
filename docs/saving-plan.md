# Saving and loading values

> **Agreed** (2026-12-29), as steps 30.3 to 30.5 of the [roadmap](roadmap.md). Part 1 is built. Parts 1 and 3 change
> only `Standard`. Part 2 changes the language.

Waffle has a writer of bytes, a second way of saving the parts of an object, and a JSON reader. The Lost Grammar saves
its spell books by hand. The new compiler will have hundreds of types to save. By hand, a field that is added
later and forgotten is lost without a word.

## How it should feel

```lilac
Player: structure {
    name: String
    health: Int
    bag: List[Item]
}

bytes: List[Byte] = Bytes.save(player)
text: String = Json.save(player)

player: Player = Bytes.load[Player](bytes) else -> problem: LoadError {
    print_line($"The save can't be read: {problem}")
    return
}
```

- **A simple type needs nothing more.** Its fields are saved, and theirs, and so on. So are an either, `List`, `Map`, `Set`,
  `Array`, `Optional`, `Box`, texts and numbers.
- **Nothing is left out without a word.** What can't be saved is an error when the program is compiled, and names the field.
- **Loading never panics and never trusts what it reads.** Damaged data is a `LoadError` with the place: `bag[3].price`.
- **A type may do it its own way**, with two methods.

## Part 1: writing and reading by hand (30.3)

- `ByteWriter` and `ByteReader`, from Waffle's `Data/binary.lilac`: numbers of every size, lowest byte first, texts and runs of bytes.
- JSON: a writer, a reader that goes from piece to piece, and `JsonValue` for data whose shape isn't known. Waffle's
  `Data/document.lilac` is the start.
- **Limits.** A count is checked against the bytes that are left before any memory is taken, and values nest at most 256 deep.
- **Numbers in JSON.** A whole number is read back exactly, though JavaScript rounds past 2^53. JSON has no word for infinity or
  for what isn't a number, so those are the texts `"Infinity"`, `"-Infinity"` and `"NaN"`.

What `Standard.Json` takes is what RFC 8259 says, and all of that. Where the RFC leaves it open:

| Input | What happens |
|---|---|
| A name twice in an object | `JsonReader` hands out both. A `JsonValue` has the later value in the earlier one's place, as in JavaScript |
| Two names that differ only in how an accent is encoded | One name for a `JsonValue`, since `String`s are compared so. `JsonReader` hands out both |
| Half of a surrogate pair, as `\ud83d` alone | An error, since no text in Lilac can hold it |
| Bytes that aren't UTF-8 | An error. The mark `EF BB BF` at the very beginning is passed over |
| More than 256 objects and arrays in one another | An error. Writing so many is a panic |
| A whole number, where one is asked for | Exact, and an error when it doesn't fit. `5.0` and `5e0` are 5, and 5.5 is an error |
| A number past the largest float | An error where a float is asked for. A `JsonNumber` keeps it as it is written |
| A number too small for a float | The nearest one, which is 0 |

In bytes, a compact number has only one way to be written, a `Bool` is 0 or 1, and a text is UTF-8. Anything else is an error.

## Part 2: any type by itself (30.4)

### What the user of a library sees

**One pair of methods for both formats.** `Saver` and `Loader` are scoped handles over a format, as `Io.Writer` is over
a target. A type with these methods is saved by them:

```lilac
Account: structure {
    name: String

    private {
        balance: Int
    }

    save: function (self: readonly Account, to: ref Saver) nothing {
        @fields(self, to)
    }

    load: function (from: ref Loader) account: Account else LoadError {
        account = @build(Account, from) else fail
    }
}
```

That is also **how private fields are allowed**: inside the type they can be reached, so no new word is needed. The same two methods
are the place for a file that is opened again by its path, or for a save from an older version.

**What is refused, when compiling:**

| Field | Why | What to do |
|---|---|---|
| Private, in a type without the two methods | It would be missing | Write them |
| `unsafe ref`, `ref unknown`, a function | An address means nothing in another run | Save a name or a number for it |
| `Shared`, `Weak` | Two owners would come back as two values | Save it once, and who has it by number |
| A file, thread or lock | It belongs to this run | Write the two methods |

**A type that changed.** JSON and bytes differ here:

- **JSON goes by names.** A field that isn't known is passed over. A missing one takes its value from the type's `DEFAULT`,
  if it has such a constant, as Waffle's parts do. Otherwise it is a `LoadError`.
- **Bytes are small and strict.** The first time a type is met, its name and those of its fields and their types are written once. When they
  don't match, that is a `LoadError` and never wrong values.

### What the compiler needs

No name of `Standard` is in it. Each piece is a hook that any library can use.

1. **A visitor for every type.** Today `@field` has to be written for each type of field, and a generic hook is `E052`. A visitor may have
   one in its body for all the others:

   ```lilac
   @field[T]: function (self, name: @byte_buffer, value: readonly T) nothing { … }
   ```

   It belongs to one visitor and isn't in the table of hooks, just like `@from_values`. An exact `@field` still comes
   first. A field that is a reference has no `T`, so it stays `E098`.
2. **`@fields` on an either** calls the visitor's `@variant(self, name, index)` for the variant it holds, then `@field` for what is in it.
3. **`@build(T, source)`** is a new `T`, as if its literal were written out. Each field is what the source's
   `@read_field[F](self, name) value: F else E` gives, in order. When one fails, those before it are dropped and the whole fails.
   So nothing half made is ever seen. For an either, the source's `@read_variant[T](self) index: Int else E` picks which. These two are functions
   in the source's body as well, since a hook in the table can't fail.
4. **`@variant_count(T)` and `@variant_name(T, index)`**, so that a source can find a variant by its name.
5. **`@sees_all_fields(T)`**: whether the code that asks reaches every field. `@fields` passes over private ones, and without this
   the library couldn't refuse them.

`List[T]` and the others have the two methods, for whatever `T` can do.

## Part 3: bytes that survive a change (30.5)

A third format over the same `Saver` and `Loader`, for saves of a game and anything else that outlives the program that wrote
it. It is what Protocol Buffers are for, without their numbers: there, each field has a number that is written by hand and
never used twice. Here the names do that. Each is written once for a file, so it costs little.

| The type changed | What happens |
|---|---|
| A new field | It has its value from `DEFAULT`, else a `LoadError`, as in JSON |
| A field is gone | It is passed over: each value says how long it is |
| The order changed | Nothing |
| A number got wider, such as `Int32` to `Int` | It is read, when it fits |
| A field has another type | A `LoadError` with the place |
| A new variant, read by an old program | A `LoadError` with its name |
| A field or a type has a new name | A field is a new one, and the old is gone. The type's `load` can ask for the old name |

`Bytes` stays strict beside it. It is smaller and quicker, and right for what is only made again, such as the compiler's kept answers.

**To decide when it is built:** its name, and how `load` asks for an old name.

## What others do, and what we took from it

Looked up before 30.4 was built. *Read* is the page or the code itself; *summary* is only what a search says of it.

| Who | What they do | What we took |
|---|---|---|
| [Serde](https://serde.rs/deserialize-struct.html), Rust (read) | Every field goes into an `Option` first, then the structure is made. A name twice and one that is missing are errors. A unit in between any type and any format | The same order: fields first, the value last. A name twice is an error in `load` |
| [Zig's `std.json`](https://raw.githubusercontent.com/ziglang/zig/master/lib/std/json/static.zig) (read) | Walks the fields when compiling. Fills an `undefined` structure, and notes which fields it saw. Defaults from the type. An either is an object with one name | An either as an object with one name, and defaults from the type. Not the half filled structure |
| [Swift's plan for a new `Codable`](https://forums.swift.org/t/the-future-of-serialization-deserialization-apis/78585) (read) | Away from asking for fields in any order through a dictionary, and from types that are only known while running | Fields are taken in the order they stand in. Only when that isn't ours is there an index |
| [Reflection in C++26](https://arxiv.org/abs/2611.30250) (read) | 200 structures walked by the compiler take 0.6 s, where libraries that do it with templates take about 4 | The compiler writes the walk out, not templates |
| [simdjson with C++26](https://simdjson.github.io/simdjson_talks/cppcon2025/cppcon_2025_slides.pdf) (summary) | Code made for each type at the speed of hand-written code | The aim, for `Json` |
| [facet](https://fasterthanli.me/articles/introducing-facet-reflection-for-rust), Rust (summary) | One table for each type instead of code. Builds faster and runs 3 to 6 times slower | Not taken. It is the way out if 200 types cost too much to build |
| [Serde's `cautious`](https://docs.rs/crate/serde/1.0.195/source/src/de/size_hint.rs) (summary) | Room for 1 MiB at most from a count that nobody checked | The same, with 4 KiB, since lists are in lists |

Nothing speaks against the plan. What Swift warns of, one abstraction over every format, is there: `Saver` calls a format through a table, as
`Io.Writer` does. That costs a jump for each value.

## How it was built (30.4)

- **The compiler's part** is as above. `@read_variant` gives a `@bit_native`, not an `Int`, since the compiler knows no type of a library.
- **The error names the field** by itself: the compiler remembers which of the calls it wrote is for which field, and an error reached
  through one says so. No library has to do anything for it.
- **A library that is mounted no longer reaches the private fields of a type in the project's root namespace.** By the rule
  as it was written, everything is under the root, so `Standard` did, and saved them. They are refused now, like all others.
- **`LoadError` is small** and has the rest behind it, made only when something fails. With all of it in place, a number took twice as long to load.
- **Types in one another** go about 60 deep, or 30 with a `List` at each step, before the compiler's limit for generics stops it (`E051`).
  That is a chain of 60 different types, not a value that is 60 deep.

The best of a few dozen runs, taking turns, on a computer that was in use:

| 200,000 records, Release | By hand | By itself |
|---|---|---|
| Bytes, written | 15 ms | 21 ms |
| Bytes, read | 19 ms | 37 ms |
| JSON, written | 244 ms | 235 ms |
| JSON, read | 275 ms | 275 ms |

The bytes are 9.6 MB by itself and 14.7 MB by hand, since `save` writes an `Int` in as few bytes as it needs. JSON is held up by its floats (30.6).

**200 made-up structures and 40 eithers, with a list of each**, in one program:

| | Nothing saved | JSON by hand | JSON by itself | JSON and bytes by itself |
|---|---|---|---|---|
| Lines of code | 2,570 | 22,080 | 2,590 | 2,590 |
| Debug, from nothing | 3 to 8 s, 2.1 MB | | 6 s, 10.4 MB | 7 s, 10.6 MB |
| Release, from nothing | 7 to 10 s, 0.3 MB | 52 s, 2.8 MB | 50 s, 3.4 MB | 50 s, 3.5 MB |

So a saved type costs about 0.2 s and 13 KB in Release, and no less when it is written by hand. A second format is nearly free, since it is a table and not
more code. `@build` was slow at first for structures with many fields: with a way out for each field, all the
fields before it were dropped there again. There is one way out now, and the code grows with the fields and not with their square.

## What was considered

- **A word on the type**, such as `saved structure`. It is one more thing on every definition, and says little that the call doesn't.
- **Copying memory as it is.** Quick, but wrong for anything with an address in it, and different on each system.
- **Making a `T` from zeros and filling it in.** It breaks the rule that no value is made of zeros.
- **Numbers for fields**, as Protocol Buffers have. A new name for a field is free then, but every definition is full of numbers.

## How we know it is right

- Every type in the tests is saved, loaded and compared, by both formats, in Debug and Release.
- 100,000 damaged saves, cut short or with changed bytes: none panics, hangs or takes more memory than a small multiple of its size.
- One test for each row of what is refused, with the words of its error.
- Waffle's object parts and The Lost Grammar's spell books saved with it, on copies, with old saves still read by the code there is.
- Measured: time and size against Waffle's hand-written code, and what 200 saved types add to a build. Automatic saving may take at most twice as long
  as by hand.

## Decided

1. **Private fields are refused** until the type has the two methods.
2. **Bytes are strict** when a type changed, and a format that isn't comes later (part 3).
3. **The words** are `save` and `load`, `Saver` and `Loader`, and `@build`.
