# C interop: bindings from headers, unions, fixed tags, better docs

> Status: done (steps 1 to 5); planned 2026-11-08. The aim is that a C library the size of
> SDL3 can be used from Lilac through generated bindings, with no glue
> written by hand. The bindings are thin: C's names, C's shapes and
> `Standard.C`'s types. A Lilac-flavoured layer on top is the library
> developer's job afterwards. The test case is SDL3, generated into an
> `SDL` library whose `SDL.C` namespace is the bindings.

## Decided

- **Bits first.** `Bits8`–`Bits64` are done (friction plan item 36).
  So C flag typedefs can become `BitsN` and combine with `union`.
- **C unions are `tagless either`.** `tagless` is a contextual word
  before `either`, the way `scoped` is before `structure`. A value has no
  tag, so it can't be matched.
- **Fixed tag types:** `Name: either(@bit32) { … }`, or any type that
  lays out as one integer (`either(CInt)`).
- **Explicit tag numbers use `=`:** `QUIT = 0x100`, `Data: Packet = 2`.
  `=>` is out, because in an either body `Name: T => v` already declares
  a member constant.

## Step 1: tag types and tag numbers (M, done)

```lilac
SDL_EventType: either(Uint32) {
    FIRST = 0x0
    QUIT = 0x100
    KEY_DOWN = 0x300
    KEY_UP
}
```

- **Parser:** `parse_enum_body` (`items.rs:699`) reads an optional
  `= expr` after the variant's optional payload. `either` takes an
  optional `(Type)` before its body. Both live on the AST (`EnumVariant::tag`,
  the either's `tag_type`).
- **Typeck** (`types.rs:670`, `tag_type`):
  - The tag type must lay out as one integer scalar (`tag_scalar`).
    Anything else is `E010`.
  - Each `= expr` is a constant expression that must fit the tag type
    (`E060`).
  - A variant with no `=` takes the previous variant's number plus one
    (0 for the first), as in C.
  - Two variants with the same number are `E020`.
  - With no `(Type)`, the width is chosen from the largest number, as it
    is from the variant count today.
- **HIR, layout and lowering:**
  - `Layout::Enum` carries each variant's number.
  - `variant_value` writes the number, and `match` lowering switches on
    it, not the variant index.
  - The global encoding (`globals.rs:183`) and the constant evaluator
    use it too.
  - `tagged_layout` is unchanged: the tag is still a C integer.
- **Intrinsics:**
  - `@tag(x)` reads the number as the tag type.
  - `@variant_from_tag(T, n)` returns an `Optional[T]`, or `.None` for
    a number no variant has. It's only for payload-less eithers.
  - With these, a value from C is checked before anything matches on
    it. An exhaustive `match` on an unchecked value is undefined.
- **Editor:** the hover renders the numbers (`render.rs`).
- **As built**, where it differs from the above:
  - A number is a literal, not any constant expression: an integer or
    character literal, or a negated integer (`E060` otherwise). A
    negative number needs a declared tag type.
  - A number fits the width as signed or unsigned, so `either(@bit8)`
    takes `-1` and `255` alike (stored as the same bits, and then `E020`).
  - The tag type is a bit type or a structure of one field, nested, with
    no RAII hook (`Uint32`, `Int8`). A `@bit_native` tag is stored in the
    fixed-width container of the target, and lowering bitcasts.
  - `@variant_from_tag` is two intrinsics: `@is_tag(T, n)` tests a number
    and `@from_tag(T, n)` builds the variant, panicking with "no variant
    has this tag number". An `Optional` result would make the compiler
    name a `Standard` type. `Standard` can wrap the pair as a function.
  - The constant evaluator keeps variant indices. Only lowering and the
    global encoding write numbers (`Layout::tag_number`).
  - `@from_tag` tests one range per run of consecutive numbers, so a C
    enum counting up from 0 costs one compare.
- **Tests:** `tests/language` (numbers, implicit increments, `@tag`,
  `from_tag`, globals); `FAILS_` run tests for each error; and
  `enum_c_layout.rs` extended to fixed tag types.

## Step 2: `tagless either` (M, done)

```lilac
SDL_Event: tagless either {
    type: Uint32
    key: SDL_KeyboardEvent
    motion: SDL_MouseMotionEvent
    padding: @array(Uint8, 128)
}
```

- **Parser:** `tagless` before `either`, like `scoped`
  (`ItemKind::Object::scoped`). An `either(T)` header or a `= n` on a
  tagless either is `E001`.
- **Meaning:**
  - **Layout:** the C union of the payloads: `tagged_layout`'s payload
    area with no tag, as a new `union_layout` in `lilac-layout`.
  - **Building:** `SDL_Event.key(k)` builds a value with the other bytes
    zeroed, through the same zeroed temporary as `variant_value`.
  - **Reading:** `event.key` names that payload as a place. It can be
    read, assigned (`event.key = k`), assigned in part
    (`event.key.x = 5`), and borrowed (`ref event.key`). Reading another
    payload than the one written reinterprets the bytes. On an ordinary
    either, `event.key` stays an error.
  - **Errors:**
    - `match`, a capture or a `.key` pattern on it: `E010`, "has no tag
      to match on".
    - A payload-less variant: `E010`.
    - A payload with hooks (`@on_drop`, `@on_copy`): `E010`, checked
      after hooks bind like arrays (`check_array_hooks`). That's why it
      copies, drops and compares (`==` by bytes) with no glue.
- **C ABI:** `Lower::shape_of` gives a union `Shape`, which `abi.rs`
  already classifies. `c_abi.rs` gains union cases in its corpus, and
  `c_conformance.rs` gains union layouts.
- **Tests:** `tests/language` (build, read, write, partial write, nested
  in a structure, by value through C in `tests/run/c_abi_objects`), plus
  the `FAILS_` errors.
- **As built**, where it differs from the above or adds to it:
  - `Layout::Union { variants }` is its own HIR layout (no tag slot), and
    `LirLayoutKind::Union` its LIR one, printed `union`. `fields_of`
    lists the payloads, so field access, borrows, the ownership pass's
    per-field state and `@has_field` work unchanged; `variants_of` lists
    them as payload variants, so `T.name(v)`, `.name(v)` and
    `@has_variant` do too.
  - The match error is at the scrutinee (`check_scrutinee`), so it covers
    every arm. `@tag`/`@is_tag`/`@from_tag` say the either is tagless,
    and a structure literal of one is `E010` too.
  - The hook check walks each concrete union once hooks bind
    (`Checker::unions`, beside `check_array_hooks`), so a generic
    `Cell[T]: tagless either` fails only for a hooked `T`.
  - Globals encode a union's payload at offset 0 over zeros; `==` is the
    `memcmp` every aggregate takes.
  - Tests: `tests/language/src/tagless_either`, `tests/run/FAILS_tagless_*`,
    `Pun` in `tests/run/c_abi_objects` (an integer and floats in one
    eightbyte, both ways), union cases in `c_abi.rs` (alone and in
    structures, every target) and `c_conformance.rs`.

## Step 3: doc comments (M, done)

`///` text already reaches the hover as Markdown, so fences and tables
render. What's missing:

- **Links between declarations.** `[List.add]` and ``[`List.add`]``
  are resolved from the doc's file by the resolver's lookup (paths,
  aliases, members), then rendered as a link to the definition. The LSP
  turns it into a file URI with a line. A link that resolves to nothing
  is a faded editor hint (`hints.rs`), never a compiler warning.
  Markdown's own `[text](url)` links are left as they are.
- **Default fence language.** A fence with no language tag is `lilac`.
  The hover writes the tag in, so the editor highlights it.
- **Checked examples, later.** Fenced `lilac` blocks in `Standard` docs
  are built by the same harness as the book listings (friction plan
  step 0), with the same `fails` / `ignore` tags.
- **Docs for the generator:** the conventions for a parameter table and
  for `Returns`, `Since` and `See also` sections, written down in
  `docs/doc-comments.md` so generated and hand-written docs agree.
- A `lilac doc` HTML site is its own later plan.

As built: `crates/lilac-lsp/src/docs.rs` finds the links
(`docs::links`) and rewrites the doc (`docs::markdown`) for the hover,
completion and signature help; `Resolved::doc_link` resolves a path; an
unresolved link is a faded hint. Indented code blocks are shown as
`lilac` fences too, since `Standard`'s examples are written that way.
The conventions are `docs/doc-comments.md`. Checked examples and
`lilac doc` are still later.

## Step 4: `lilac-bindgen` (L, done)

A separate binary, `lilac-bindgen`, since bindings are generated once and
checked in. It reads headers through libclang, using the safe `clang`
crate. That crate, and `clang-sys` under it, is confined to
`lilac-bindgen`, the way `inkwell` is confined to its crate, so the
compiler crates stay std-only. libclang gives:
- the declarations, with the target's `#if`s decided;
- record layouts, to check every structure;
- macro values, via a probe file;
- parsed Doxygen comments.

**Configuration** is a `bindings.toml`, read with `lilac-manifest`'s TOML
reader:
- headers and include paths;
- the name prefixes to keep (`SDL_`);
- the targets to generate for;
- which typedefs are flags (default: the names ending in `Flags`);
- renames and skips.

**Mapping:**

| C | Lilac |
| --- | --- |
| `int`, `long`, `char`, `bool`, `float`, `double` | `CInt`, `CLong`, `CChar`, `CBool`, `CFloat`, `CDouble` |
| `Uint32`-style typedefs, `size_t` | aliases of `Uint32`, `Uint` |
| `T *`, `void *` | `ref T`, `ref unknown` |
| an incomplete struct | an empty structure (`SDL_Window: structure {}`) |
| a struct | a structure, fields in order |
| a union | a `tagless either` |
| `T x[N]` in a struct | `@array(T, N)` |
| a function pointer | `ref export function (…) …` |
| a function | an `extern`, variadic when it has `...` |
| a C enum | an alias of its integer type plus constants (C allows any value, and libraries add values in later releases) |
| a flags typedef and its `#define`s | an alias of `BitsN` and `BitsN` constants |
| an object-like `#define` | a constant of its evaluated type |
| an anonymous nested struct or union | a type named `Parent_field` |

**Other rules:**
- **Names stay C's**, so no `extern "name"` is needed. A Lilac keyword
  (`function`, `ref`, `match`, …) gets a `_` suffix, and the doc says
  the C name.
- **Not translated, but listed in a generated `SKIPPED.md`:**
  function-like macros, `static inline` functions, bitfields (the
  structure holding one becomes opaque bytes of the right size), and
  `long double`.
- **Targets:** the generator runs once per target in the configuration.
  An item that is the same everywhere is written once; one that differs
  or exists only somewhere goes under a top-level
  `if @builtin.Target.os == …`.
- **Docs:** Doxygen becomes Markdown.
  - `\param` → a parameter table
  - `\returns` → a "Returns" section
  - `\sa X` → `[X]` links (step 3)
  - `\code` → a `c` fence
  - `\since` and `\threadsafety` → short labelled lines
- **Layout check:** the generator also writes `layout_test.c` (a
  `_Static_assert` per structure size, alignment and offset) and a
  Lilac `test` per structure (`@size_of`, `@align_of`).
- **Output** is one file per header (`video.lilac`, `events.lilac`, …),
  deterministic, with the generated-file header line.
- **Tests:** `crates/lilac-bindgen/tests` runs it on small fixture
  headers and compares the output with checked-in expected files.
  They're skipped without libclang, like `c_conformance.rs` without
  Clang.

As built (`crates/lilac-bindgen`):
- `lilac-bindgen [<bindings.toml or folder>] [--check]` writes the
  bindings, `SKIPPED.md` and the layout tests. Files it wrote before and
  no longer writes are removed; it knows its own files by their first
  line. `--check` writes nothing and fails when a file is missing,
  differs or is stale.
- `config.rs` is the schema of `bindings.toml`: `[bindings]` (`headers`,
  `include`, `prefixes`, `targets`, `clang-args`, `flags`, `skip`),
  `[output]` (`dir`, `namespace`, `tests`), and `[constants]` and
  `[rename]`, each keyed by a name. A key it does not know, or a wrong
  value, is `E081`.
- Headers are read with `-nostdinc` over the stub C headers in
  `stubs.rs` (written from Clang's predefined macros), so the installed C
  library, or the lack of one, never changes the output.
- Macros are read through a probe file: a second parse appends `static
  __auto_type lilac_probe_N = NAME;` for each object-like macro, and
  libclang evaluates each one. A value C writes in hex stays hex. The
  macros after a flags typedef take its type while they share its group
  prefix (`SDL_WINDOW_`).
- What the table above does not cover:
  - **A function typedef, or a function-pointer typedef,** is `F: alias
    export function (…) …`, and a use of it is `ref F`.
  - **A pointer typedef has no alias,** since Lilac has none of a `ref`:
    each use is the pointer written out, and `SKIPPED.md` says what to
    write.
  - **A pointer held by an array, or behind another pointer,** is
    `Standard.C`'s `CPointer[T]` or `CVoidPointer`. C's `T **` is `ref
    CPointer[T]`.
  - **A string macro** is `CString.literal("…\x00")`.
  - **A global variable** is skipped, since Lilac has no `extern`
    variables.
  - **A flexible array member** is left out, and the doc says so.
  - **A C11 anonymous union or struct** is a field named `anonymous`
    of a type named `Parent_anonymous`.
- `Standard.C` gained the rest of C's scalars (`CSchar` to `CUlongLong`,
  `CWchar`), and `CLong` is 32 bits on 32-bit targets too.
- Tests: `crates/lilac-bindgen/tests/fixtures/basic` is a header that
  covers each rule, with its output checked in.
  `crates/lilac-bindgen/tests/bindgen.rs` checks the output is current
  and that `layout_test.c` compiles on every target.
  `crates/lilac-cli/tests/bindgen.rs` checks the bindings on every target
  and runs the layout tests on the host. After changing the generator,
  rerun it on the fixture and review the difference.

## Step 5: SDL3 (M, done)

- `libraries/SDL/C/`: the generated bindings for SDL3's public headers
  (3.4), with `bindings.toml` beside them. The headers are vendored
  under `libraries/SDL/include/` (zlib licence), so regenerating
  needs nothing outside the repository.
- `examples/sdl3` uses `SDL.C` instead of its hand-written externs, and
  `SDL_Event` is the generated `tagless either`.
- The generated layout tests run in CI on Windows, Linux and macOS,
  through `tests/run` or a test project mounting `SDL`.
- Whatever SDL needed that the generator couldn't do goes back into
  steps 1–4, and anything left over goes into `SKIPPED.md`.

As built:

- The headers are SDL 3.4.20's, less `SDL_test*.h`; `SDL_oldnames.h`
  and `SDL_intrin.h` are skipped in `bindings.toml`. The output is 54
  files under `SDL.C`; `SKIPPED.md` lists the function-like macros,
  the macros that are not constants, the inline functions and the
  `va_list` ones.
- SDL needed more stub headers (`sal.h`'s annotations, `process.h`,
  `endian.h`, `_BitScanReverse` in `intrin.h`) and nothing new in steps
  1–3. `write_stub_headers` writes the stubs to a folder, and the C
  layout test now compiles over them with `-nostdinc`, so it needs no
  target's system headers. An inline function is skipped with one
  reason whether or not it is `static`, so its entries merge across
  targets.
- The layout tests live in `libraries/SDL/tests`, a project with its
  own `lilac.toml` mounting `SDL`. The loader now skips a folder with
  its own `lilac.toml` inside a mounted library too, not only below
  the root, so loading `SDL` does not load its tests.
  `crates/lilac-cli/tests/bindgen.rs` checks it on the six native
  targets and runs its tests on the host, and
  `crates/lilac-bindgen/tests/bindgen.rs` checks every `libraries/*`
  with a `bindings.toml` is current.
- `Standard.C.CString` gained `is_null`, `count` and `@format`, so an
  `SDL_GetError()` goes straight into an f-string.
- The example takes everything from `SDL.C`: `SDL_Vertex`, `SDL_FRect`,
  the `SDL_WindowFlags` bits and the `SDL_Event` union, read through
  its `quit` and `key` payloads.
- Since then: SDL's add-ons (SDL_image 3.4, SDL_mixer 3.2, SDL_ttf 3.2,
  SDL_net 3.2) are vendored inside `libraries/SDL` as `SDL.Image.C`,
  `SDL.Mixer.C`, `SDL.Ttf.C` and `SDL.Net.C`, generated with a new
  `[bindings] uses = [".."]` so their SDL types are `SDL.C`'s. Slang's
  `slang.h` is C++ around a C API, so `[bindings] language = "c++"`
  reads it as C++, binds only `extern "C"` functions and binds C++
  classes as opaque structures; `libraries/Slang` is the result and
  `examples/slang` compiles a shader to SPIR-V and walks its
  reflection through it.

## Order

Steps 1 and 2 are independent of each other. Step 3 is independent of
both. Step 4 needs steps 1–3 for its output to be as described, but its
extraction half can start at once. Step 5 needs all of them.

## Open questions

- Do `@tag`, `@is_tag` and `@from_tag` get method spellings on every
  either with a tag type (`x.tag()`, `T.from_tag(n)`)? For now they stay
  intrinsics, since a method on every either would be the compiler
  blessing a name.
