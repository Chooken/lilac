# Saving and loading values

> **Agreed** (2026-12-29), as steps 30.3 to 30.5 of the [roadmap](roadmap.md). All three parts are built. Parts 1 and 3 change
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

`Standard.Archive` is a third format over the same `Saver` and `Loader`, for saves of a game and anything else that outlives the program
that wrote it:

```lilac
bytes: List[Byte] = Archive.save(player)
player: Player = Archive.load[Player](bytes.view()) else -> problem: LoadError { ... }
```

**There is nothing to remember and nothing to write in a type.** An archive answers a change just as JSON does:

| The type changed | What happens |
|---|---|
| A new field | It has its value from `DEFAULT`, an `Optional` is `.None`, else a `LoadError` |
| A field is gone | It is passed over |
| The order changed, of fields or of variants | Nothing |
| A number got wider or narrower, or became a float | It is read when it fits |
| A field became an `Optional`, or is none any more | It is read. `.None` where a value has to be is a `LoadError` |
| A `List` became an `Array` or a `Set` | It is read |
| A field has another type otherwise | A `LoadError` with the place |
| A new variant, read by an old program | A `LoadError` with its name |
| A type has a new name | Nothing: names of types aren't in it |
| A field or a variant has a new name | It is a new one, unless the type's `load` says what it was |

The last one is the only one that needs a line, in the two methods that a type may have anyway. It works for JSON too:

```lilac
load: function (from: ref Loader) player: Player else LoadError {
    from.renamed("hitpoints", "health")
    player = @build(Player, from) else fail
}
```

### How the bytes are laid out

**The shapes of all types stand once in front, and after them only values**, as in Avro's files. A shape is what a value is made of: a whole
number of four bytes, a list of such, fields with their names. So a value costs what it does in `Bytes`, and a reader still knows how to
pass over what it doesn't want.

- The shapes are learned from what `save` does, so an empty list has a shape without items, and only the variants that are there are named.
- Every value takes a byte at least. What reads or passes over an archive so takes time for its bytes, and never for what they claim.
- A value is passed over at most 256 deep, as one is read.
- The first byte is the number of the layout, 1, for the day when there is another.

- A list whose items are of several kinds, which only a `save` written by hand can make, says for each item which it is. That is noticed at
  the first item of another kind, and then everything is written once more.

### How it was built

The best of nine runs, on a computer that was in use, for the 200,000 records of `bench/saving`:

| | Saved | Loaded | Loaded as another type | Size |
|---|---|---|---|---|
| `Bytes` | 25 ms | 52 ms | an error | 9,607,189 |
| `Archive` | 32 ms | 59 ms | 88 ms | 9,607,088 |
| `Json` | 294 ms | 362 ms | | 25,870,704 |

The other type has its fields in another order, one gone, one new, and two of other types. A small value, a player with two things in the bag, is 81 bytes,
where `Bytes` has 201 and JSON 100: the names of types aren't in an archive.

**So `Bytes.save` has little left that an archive doesn't do.** It is a fifth quicker, and it refuses a type that changed, which a cache may want.

### What the others do about a change

Looked up before 30.5 was built. *Read* is the page itself; *summary* is only what a search says of it.

| Who | How a field is found again | What it asks for | What we took |
|---|---|---|---|
| [Protocol Buffers](https://protobuf.dev/programming-guides/encoding/) (read) | A number before each value, with how long it is | A number for each field, never used twice | Passing over what isn't known |
| [Cap'n Proto](https://capnproto.org/language.html), [FlatBuffers](https://flatbuffers.dev/evolution/) (read) | A place that is fixed by the number, or by the order | Numbers, or new fields at the end only. A field is never taken out, and a default never changes | Nothing. Reading without unpacking is what they are for |
| [Bond](https://microsoft.github.io/bond/manual/bond_cpp.html) (read; given up in March 2025) | Two layouts: a number before each value, or the shape once beside the data. Its makers say the second is for what is stored | Numbers | The second |
| [Avro](https://avro.apache.org/docs/1.12.0/specification/) (read) | By name. The writer's shape is in front of the file, and is compared with the reader's | Defaults in the type, and aliases for old names | All of that |
| [Fory](https://raw.githubusercontent.com/apache/fory/main/docs/specification/xlang_serialization_spec.md) (read), the newest of them | By name, or by number. A shape is written when its type is first met, and by its number after that | Nothing | A field of another type is an error, never one that is missing |
| [arrow-avro](https://arrow.apache.org/blog/2025/10/23/introducing-arrow-avro/), 2025 (read) | Avro's way, with what is to be done worked out once for each pair of shapes: about ten times as quick as working it out for each value | Nothing | What a field's name was found to be is kept with the shape |
| [hyperpb](https://mcyoung.xyz/2025/07/16/hyperpb/), 2025 (read) | Protocol Buffers with a guess which field is next, and a table when it is wrong | Numbers | The same guess, for names |
| [Typical](https://github.com/stepchowfun/typical) (read) | Numbers | Each field says whether only the writer has to have it, for programs of two versions that talk to each other | Nothing. A save is read by a newer program, seldom by an older one |
| [Unity](https://docs.unity.com/en-us/engine/current/script-reference/unityengine/serialization/formerlyserializedasattribute), [Unreal](https://dev.epicgames.com/documentation/en-us/unreal-engine/core-redirects-in-unreal-engine), [Serde](https://serde.rs/field-attrs.html) (read) | By name | The old name: beside the field, or in a file for the project (Unreal) | The old name, but in `load` |

**What goes wrong with them:**

- Passing over what isn't known without a limit for how deep it goes was a [hole in Protocol Buffers](https://nvd.nist.gov/vuln/detail/CVE-2024-7254)
  (summary). There is a limit here.
- A name that was changed loses its values without a word in Unity and Unreal. Here it is a `LoadError`, unless the field has a default.
- An older program that loads a newer save and saves it again loses what it didn't know. Protocol Buffers and Bond can keep that. It would
  need a place for it in every type, so it isn't kept here.
- No study from the last three years was found of how types that are saved change. [One of 2011](https://arxiv.org/abs/1103.0711) (summary) is on
  classes of Java and Eiffel.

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

The bytes are 9.6 MB by itself and 14.7 MB by hand, since `save` writes an `Int` in as few bytes as it needs. JSON was held up by its floats then (30.6 made them quicker).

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
