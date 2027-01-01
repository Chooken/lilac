# Lilac roadmap: finished stages

> The record of what is finished: stages 0 to 10, between 2026-12-16 and
> 2026-12-22, then 12 to 16 and 20, by 2026-12-25. **What is left to do is
> in [the roadmap](roadmap.md)**, which also has what remains of 11, 16 and
> 17. Code comments and other documents name steps by these numbers (9.14),
> so they don't change. New stages start at 22.
>
> It took the place of `architecture-review-plan.md`,
> `book-friction-plan.md` (with `book-friction-implementation.md`) and
> `mobile-plan.md`, which are in git's history. The appendix says where
> each of their items went. Steps marked [review] came from an outside
> review of the language at commit `7296993`, on 2026-12-20.

The goals behind them:

- **A beginner's first programs need no apologies.** The book
  (`docs/book/`) explains nothing away.
- **The language is separate from the standard library.** Someone can
  write another one: smaller, for one architecture, or for an operating
  system of their own.
- **A phone game can be written in Lilac**, with notifications and
  purchases, and Android can be added later without changing games.
- **The compiler works each fact out once**, in one place, in the
  earliest pass that can.

## The order

| Stage | What | Needs | Size |
|---|---|---|---|
| 0 | A safety net: land the tree, CI, the book as a test | nothing | M |
| 1 | Fix what is wrong today: C calls, `Map`, views of temporaries, slow debug builds, iOS on a Mac, guards that outlive their value, equality | 0 | M |
| 2 | Library and first-chapter friction | 0 | L |
| 3 | Phone services | moved: stage 17 of the roadmap | |
| 4 | Compiler groundwork | 0 | XL |
| 5 | Language features | 4 | L |
| 6 | A second standard library can be written | 0, and 1.1 for 6.4 | XL |
| 7 | Code that changes while it runs | 6.1 | L |
| 8 | For Waffle's editor: debug information, walking fields | nothing | M |
| 9 | Memory safety and threads | nothing | XL |
| 10 | Small steps, fitted in between stage 9's | nothing | S each |
| 11 | CI passes on every system (11.1 is in the roadmap) | nothing | M |
| 12 | The compiler favours no operating system | 11 | L |
| 13 | Loose ends | nothing | mostly S |
| 14 | Gaps in `Standard` | nothing | L |
| 15 | Speed: every program, then math | nothing | XL |
| 16 | Vector instructions (16.5 is in the roadmap) | 15.3 | XL |
| 17 | iPhone: only 17.3 is done | nothing | L |
| 20 | Closures, done after 14 | nothing | XL |

Sizes (S, M, L, XL) compare steps with each other.

## Where things stand

Done since the three plans were written:

- Bits types, `ref` variables that always read through, and readonly
  parameters (friction 36, 38 and 23). 23's rename came in 2.1.
- `lilac run` (friction 26), built with the iOS work.
- The iOS target, `[ios]`, bundling, signing and `SDL.run_app`
  (`docs/ios-plan.md`). It has never run on a Mac.
- `GetCommandLineW` is bound and in the `kernel32` stub, which was the
  awkward part of command-line arguments (friction 6).

Stages 0 to 10 are done but for three things, which moved to the roadmap: CI
has yet to pass (0.3, now 11.1), iOS has yet to run on a Mac (1.5, now
17.1), and the phone services (stage 3, now 17).

## What merging changed

Where the plans overlapped or disagreed, this one picks:

| Topic | Before | Now |
|---|---|---|
| Checking top-level arms that aren't built | Friction 5.1 re-ran the compiler from `conditional.rs`. Architecture phase 5 deletes that file | Only the second: guards (4.6), then the check on top (4.7) |
| Walking a map or a range | Friction planned `MapView` and `RangeView`. The tree has a new `Iterator[T]` | `Iterator[T]` for both, made scoped (1.2, 2.5) |
| Conditions as `Bool` | Early, taught to each of the places that fold constants | After there is one evaluator (4.5), so it is taught once (5.2) |
| Functions that never return | On its own | After the three "does this end the path" tests become one (4.3) |
| Inferring generic arguments | On its own | After a type parameter knows its owner (4.3). Today the caller's `T` and the callee's `T` are one type |
| New error messages | Added to `E010` | After `E010` and `E060` are split (4.4), where a step would add to them |
| What keeps a library's function alive | "A function named `main`" | `@root` (6.1), written so a shared library's `export`s can be roots too (7.1). Android and Waffle's reloadable game module both need that |
| The frameworks a phone library needs | Every game lists them | The same at first. Once libraries have manifests (6.5), `Mobile` lists its own |
| Testing on a Mac | By hand | CI's macOS machine has Xcode, so linking, bundling, the Simulator and `ObjC` are tested there (0.3) |

## Decisions

Made on 2026-12-16:

- **`Iterator[T]` is scoped, and its entries hold `ref`s** (1.2). An
  iterator that copies each key and value is slow for `String` keys, and
  changing `pair.value` would change a copy. An unscoped one can outlive
  its map.
- **An arm that isn't built is checked as part of a build that picks
  it** (4.7). An arm for Linux is checked as the Linux program, so it
  sees what it would see there.

Made on 2026-12-20:

- **`==` on a structure compares field by field** when a field has its own
  `@eql` (1.7).
- **Float `==` is IEEE equality** (1.8).
- **`match` takes any literal the value has an `@eql` for**: numbers,
  characters, text and floats (5.1). It came forward, after 1.8.

Made earlier:

- **Friction:** `for` loops, dangling-`ref` checks, default types for
  literals and `return` with a value are declined. Items the review had
  no comment on count as approved.
- **Debug inlining** first, then one audited `unsafe` module (1.4, 4.3).
- **"Live" has one meaning** (4.5): an error about a constant operand
  always reports. An error about reaching a function needs a root.
- **`main` leaves the compiler** (6.1). `@entry` stays the entry point,
  and `main` is only what `Standard` calls.
- **A second backend** stays possible and isn't planned.
- **The math reference tables are checked in** (0.2).
- **`E010` and `E060` are split** by what the user has to do (4.4).
- **A custom operating system must be possible** (stage 6).
- **The store is StoreKit's Objective-C API.** It is deprecated since iOS
  18 but works, needs no Swift in the build, and can be replaced later
  without changing a game.
- **The first phone cut** is notifications and purchases.
- **C calls: sizes in the compiler, signs in the bindings** (1.1).

The ground rules are in [the roadmap](roadmap.md).

---

## Stage 0: A safety net

### 0.1 Land the working tree (S)

**Done** (2026-12-16).

Commit what is there, in pieces, since every later step is its own
commit: the iOS work, the guide and engine documents, and the map work
(after 1.2).

### 0.2 The gates pass on a fresh clone (S)

**Done** (2026-12-16).

`crates/lilac-cli/tests/math.rs` reads `tools/math-reference/data/` with
`include_str!`, and `.gitignore` lists that folder. So tests and clippy
don't compile on a clone until someone runs `gen_tests.py`.

- Check the tables in (102 files, 1 MB) and drop the ignore line.
- Add a test that regenerates one small table and compares it, skipped
  without Python.
- Delete the empty, tracked `SPEC.md.new`.
- Rename `m0.rs` to `m6.rs` and `m4_regressions.rs` by area.

### 0.3 CI (M)

**Written** (2026-12-16), in `.github/workflows/ci.yml`. It has run since, and
has never passed: the roadmap's 11.1.

One GitHub workflow runs the three gates on Windows, Linux and macOS.

- LLVM 18.1.8 is installed as `AGENTS.md` describes. On Windows that
  includes making the `libxml2s.lib` stub, which the official release
  lacks.
- Clang, libclang and `lld` are present, and the job fails when a test
  prints `skipping:`, so a missing tool is never a silent pass.
- The macOS job also builds SDL for the Simulator (cached), builds
  `examples/ios` against the real SDK, and starts it in the Simulator.

### 0.4 The book is a test (S) [friction step 0]

**Done** (2026-12-16).

`crates/lilac-cli/tests/book.rs` builds and runs every ` ```lilac `
block in `docs/book/*.md` that declares `main:`, with `Standard` mounted
and empty input.

- Fence tags say what to expect: `lilac` builds and exits 0,
  `lilac,fails` doesn't compile, `lilac,panics` exits 101, and
  `lilac,ignore` is skipped (C examples, projects of several files).
- A ` ```text ` block straight after it, whose first line isn't a `$`
  command, is the expected output.
- A program that reads input carries a `<!-- stdin: … -->` comment.

---

## Stage 1: Fix what is wrong today

### 1.1 Small values in C calls (M) [mobile phase 0]

**Done** (2026-12-16).

C passes 8- and 16-bit arguments in 32-bit registers, and on most targets
the callee trusts the caller to have filled the upper bits. Lilac fills
nothing, so a `bool` or `Uint8` can reach SDL with junk in it. It works
today only because those bits happen to be zero. Objective-C passes
`BOOL` everywhere, so stage 3 can't start without this.

- Clang widens on x86-64 Linux and macOS, 32-bit x86 and Arm, RISC-V,
  Apple arm64 and WebAssembly. x86-64 Windows widens only `bool`. AArch64
  Linux and Windows widen nothing. No target widens inside a structure.
- **The compiler zero-fills** every 8- and 16-bit scalar it hands to C,
  on every target: a call's arguments and an `export`'s result, where
  the slot is a bare `@bitN` or a structure wrapping exactly one
  (`abi_slot`). `CSignature` adds `zeroext` there. RISC-V 64 also needs
  every 32-bit integer sign-extended.
- **It assumes nothing about what it receives**: an `export`'s
  parameters or a call's result.
- **Bindings carry the sign.** `lilac-bindgen` declares a signed 8- or
  16-bit parameter as `CInt`, and the caller converts with `as`, which
  sign-fills. Five functions in all of `libraries/` change:
  `SDL_SetJoystickVirtualAxis`, `SDL_SetJoystickVirtualBall`,
  `SDL_WriteS8`, `SDL_WriteS16LE` and `SDL_WriteS16BE`. Hand-written
  `extern`s follow the same rule, stated in `AGENTS.md`.
- One exception: Apple arm64 packs stack arguments by size, so past the
  eighth integer argument the binding keeps the small type, and
  `SKIPPED.md` says why. None of the five comes near it.
- **Test:** `c_abi.rs` stops filtering out `zeroext` and `signext`, and
  checks that Lilac widens every argument clang does. The `.ll`
  snapshots with small C arguments are re-blessed.

### 1.2 `Map`: finish the iterator and the hashing (M) [friction 7]

**Done** (2026-12-16). Two things came out differently. There is no
`keys()` or `values()`, since `iterator()` gives both. `Set.iterator()`
copies each item, because `Iterator[K]` can't hold references. The missing
`hash` is `E031`, traced to the user's call.

Two bugs in the code as it stands in the tree, both reproduced:

- **Walking a map corrupts it.** `key_value_iterator_next` has
  `bucket = self.data.get(new_index)`. A `ref` variable writes through,
  so this copies the next bucket over an empty one, and a second walk
  finds entries twice. It should be `bucket = ref self.data.get(…)`.
- **A key with its own `@eql` and no `hash` is lost.** It hashes by its
  bytes, so two equal keys with different bytes land apart and `get`
  doesn't find the entry. Make it a `@compile_error` ("`K` has `@eql`
  but no `hash`"), which the user sees as `E042` at their `Map[…]`. Test
  for the hook with `@has_hook` in both forms, operands by value and by
  `ref`, since it matches exact signatures.

Then finish it:

- `Iterator[T]` becomes `scoped`, and `KeyValue[K, V]` holds `key: ref K`
  and `value: ref V`. Document that adding to a map during
  a walk may skip or repeat entries, and may leave a held entry pointing
  at freed memory.
- `keys()` and `values()` on `Map`, and `iterator()` on `Set`.
- `MAX_OCCUPENCY` and `get_occupency` are spelled "occupancy", and the
  assert says "Maps can only reserve".
- `E042` prints the instance (`Map[Int, Empty]`), not its argument list
  (`instance_failure`).
- Tests: `Int`, `Scalar` and plain structures as keys; two walks giving
  the same entries; writing through `pair.value`; run tests for the two
  errors. Book ch. 8 drops its "limits" section.

### 1.3 A view of a temporary (S–M) [new]

**Done** (2026-12-16). The error is `E072`, as it already was for formats,
not `E080`.

Found while checking this plan. `view: MemoryView[Int] = make_list().view()`
compiles, but the list is a temporary, dropped at the end of the
statement, so the view reads freed memory. A list view panics in Debug
with a message about something else. A map's iterator finds nothing.

`E080` already stops a view outliving a local, and a new local that holds
a format already keeps the format's temporaries alive (`extend_holes`).
Do the same here: a new local of a scoped type keeps the temporaries it
borrows until its block ends. Assigned to an existing local, it is
`E080`. Then `Range.of(0, 10).iterator()` (2.5) is safe by rule, not by
luck.

### 1.4 Debug builds inline what the IR says is inline (S) [architecture 1.1]

**Done** (2026-12-16). Inlining alone changed nothing: without
optimizations LLVM called `memset` for every zeroed temporary, even one
byte, and that hid everything else. Debug builds now zero small places
with stores as well. Together, loops run 6 times faster and `bench/math`
11 times. Executables grow from about 300 to 530 KB. It also showed that
`arm-pc-windows-msvc` never built, which is fixed.

At `O0` the backend runs no passes, so `alwaysinline` does nothing. Every
field address, every `@ptr_add` and every `=>` function is a real call in
a debug build, on top of overflow checks and stack traces.

- `LlvmBackend::optimize_settings` gives `O0` a pipeline of the
  always-inline pass alone. `emit-llvm` runs the same one.
- **Test:** an `O0` module has no call of `.lilac.offset`,
  `.lilac.ptr_add` or a `=>` function. Run tests give the same output in
  Debug. The `.ll` snapshots are re-blessed once. Measure a debug build
  of `bench/math`.

### 1.5 iOS on a Mac (S–M) [mobile phase 0]

**`[ios] info` is done** (2026-12-16). The rest needs a Mac, a phone and
the App Store, so it is the
roadmap's 17.1.

- Run `examples/ios` in the Simulator and on a phone, and fix what that
  finds.
- Add `[ios] info`: extra `Info.plist` keys (text, booleans, lists of
  text), for usage strings and `UIBackgroundModes`. A key the build
  writes itself is `E076`.
- Check the question App Review may ask about: `__ulock_wait2` is a
  private `libSystem` symbol. Its public replacement needs iOS 17.4.

### 1.6 A drop counts as a use (S) [review 3.4]

**Done** (2026-12-20).

A guard can run its `@on_drop` on a value that is already gone. This
compiles, and the guard reads a freed list:

```lilac
guard: Guard = Guard { list = ref list }    // scoped, with an @on_drop
take(@move(list))
```

`E080` checks a stale scoped local where it is read, not where it drops.
Reproduced at the end of a block, at an early `return`, at a `break` and
when the guard is assigned again. Nothing in `Standard` has such a hook
yet, but Waffle's editor documents will.

- In the ownership pass, a drop of a scoped local whose type runs an
  `@on_drop` reads it, so a stale one is `E080`. The error is at the move,
  with the place it drops as the second label. A scoped value with no hook
  to run, such as a `MemoryView`, is as free as today.
- **Tests:** each exit: the end of the block, `return`, `fail`, `break`,
  `continue`, a reassignment, and a move on only one path. One that must
  still compile: the guard's block ends before the move.

### 1.7 Equality goes through the fields (M) [review 3.1, and new]

**Done** (2026-12-20). `Map`'s hashing moved to `Hash.hash_of`, beside
`Hash.mix` for a `hash` of several parts. A `hash` taking `self: Key` now
works instead of being called missing.

Two wrong answers, both reproduced:

- **A structure that holds a `String` isn't equal to its twin.** With no
  `@eql`, `==` compares bytes, so it compares where the text is kept.
  `Key { name }` works in a test with a short name, which is stored inline,
  and fails with one past 22 bytes. `Optional[String]` does the same, two
  `List`s with the same items are never equal, and `List.contains` and a
  `Map` key follow.
- **`Map` misses an equal key whose `@eql` mixes its operands.** It looks
  for the hook by exact signature, and `(Key, readonly Key)` is none of the
  four it tries, so it hashes the bytes. This is what is left of 1.2.

**`==` compares the way a copy copies.** A type with no `@eql`
and no field that has one compares its bytes, as now, so its code doesn't
change. One that does have such a field compares field by field, each with
its own `==`. An either compares its tag, then the live payload. Like the
copy and drop glue, this names no library type. The alternative is an error
asking for an `@eql`, which is less work but makes every structure with a
name in it need one.

- A reflection test says whether `==` on `T` compares bytes. `Map` hashes
  by bytes only when it does, replacing its list of signatures, and
  otherwise needs a `hash`. `@mem_eql` still always compares bytes.
- `List` gets an `@eql` over its items, and a `hash`. `Map` and `Set` get an
  `@eql`. `Shared` and `Box` keep comparing which object they hold.
- The message for a `hash` of the wrong shape says what it found. Today a
  `hash` that takes `self: Key` is called missing.
- **Tests:** long and short text, in a field, an `Optional`, a `List` and a
  `Map` key; text that is equal in two Unicode forms; an `@eql` by value, by
  `ref`, by `readonly` and mixed. `SPEC.md`'s equality paragraph changes.

### 1.8 Float `==` is IEEE equality (S) [review 4]

**Done** (2026-12-20).

`x == 0.0` is false when `x` is `-0.0`, which a game gets from `-speed` at
rest. `x <= 0.0` and `x >= 0.0` are both true. The book doesn't mention it.

- `Standard`'s floats get an `@eql` that is today's `equals`, in both mixed
  forms too, and constants fold the same way. `@mem_eql` compares bits.
  `equals` goes.
- A `NaN` is then not equal to itself, so `List.index_of` can't find one.
- With 1.7, a float key in a `Map` needs a `hash`: `0.0` and `-0.0` hash
  alike. `NaN` as a key panics in Debug, since it could never be found.
- The book's numbers chapter gets a short "comparing floats" note.

Do it straight after 1.7, since every `==` that changes is checked once.

---

## Stage 2: Library and first-chapter friction

Each step stands alone. Numbers in brackets are friction items.

### 2.1 Cleanups (S) [9, 10, 13, 23, 27]

**Done** (2026-12-16).

- `Optional`'s and `Result`'s `unwrap_or…` methods become `get_or…`, to
  match `get` (`get_or_panic`, `get_or`, `get_or_default`).
  `Result.error` becomes `get_error`, and `Result` gets `is_error`.
- `List.pop` fails like `get` (`value: T else nothing`) instead of giving
  an `Optional`. Waffle calls it twice.
- `String.repeating` becomes `String.repeat`.
- `Debug.assert(condition, message)` loses its `expected` argument.
- "struct literal" in messages becomes "structure literal". Look for
  other leftover `struct`, `enum` and `object` wording.
- `examples/terminal/canvas` writes `-self.dx`, not `0 - self.dx`.

### 2.2 `==` takes a literal (S) [1]

**Done** (2026-12-16).

`n % 2 == 0` on an `Int` is an error today. `scripts/numeric_types.pl`
emits `@eql` for `(T, @bitN)` and `(@bitN, T)` beside the mixed
arithmetic hooks, for every integer and float type. `!=` follows. Remove
`== 0 as Int` from `lib`, `tests`, the book and Waffle.

### 2.3 The project template has `using`s (S) [16]

**Done** (2026-12-16).

`templates/project/lilac.toml` sets `usings = ["Standard",
"Standard.Io", "Standard.Collections"]`. Book ch. 1 shows a `main.lilac`
with none, and ch. 7 explains the line.

### 2.4 Small additions (M) [3, 5, 17, 24, 29, 30]

**Done** (2026-12-16). `fail` is a keyword, so the test helper is
`Testing.fail_with`.

- **Parsing text:** `Int.parse(line)` takes a `Format`, through
  `gathered.lilac`. The byte form stays as `parse_bytes`.
- **Exit code:** `Process.exit(code: Int32)`, so `Process.exit(1)` works.
- **`Box`:** `value() ref T`, `read()` and `set`.
- **`Character`:** a conversion from `Scalar`, so `'z'` fits a
  `Character` slot.
- **`List`:** `clear`, `reverse`, `first`, `last`, `contains`,
  `index_of`, `sort` (a stable merge sort over `<`) and `sort_by`.
- **Tests:** `Testing.fail(message)`.

### 2.5 Walking lists and ranges (S) [8]

**Done** (2026-12-16).

- `Range.iterator()` gives an `Iterator[Int]`, so a counting loop is
  `numbers: Iterator[Int] = Range.of(0, 10).iterator()` and then
  `loop if numbers.next() -> i: Int`. It needs 1.3.
- `MemoryView` moves to `Standard`'s root, so walking a list doesn't need
  `using Standard.Memory`. `List.view` stays the checked, readonly way to
  walk a list.

### 2.6 String escapes (S) [35]

**Done** (2026-12-20).

`\t`, `\r`, `\0`, `\'` and `\u{…}` (one to six hex digits) in strings and
character literals (`Lexer::escape`). A surrogate, or a value past
U+10FFFF, is `E000`.

### 2.7 Two better syntax errors (S) [14, 37]

**Done** (2026-12-20).

- `Point { x: 1 }` is a cascade of errors today. `parse_struct_lit`
  reports "a field's value is written `x = 1`" with a fix, then reads the
  value as if `=` were there.
- The help for `return x` shows the two ways to hand back a value: a
  named out, and a `=>` body.

### 2.8 A missing `using` is named (S) [15]

**Done** (2026-12-20).

Before a did-you-mean, look the name up in every loaded namespace:
"`List` is in `Standard.Collections`", with a fix that adds the `using`
after the file's last one. It works in the editor too.

### 2.9 `Random` (M) [4]

**Done** (2026-12-20). It is in its own namespace, `Standard.Random`, since
a program may well have a `Random` of its own (Waffle does). `Random.int`
includes both ends, like a die.

A wyrand generator seeded from `Os.fill_random`: `new`, `seeded(seed)`,
`int_in(range)` (unbiased), `float`, `bool`, `shuffle`, `pick`, and
`Random.int(from, to)` over a program-wide one. `seeded` gives fixed
sequences, which Waffle's match-3 board needs for its tests.

### 2.10 Command-line arguments (M) [6]

**Done** (2026-12-20). The list leaves out the program's name, which
`Process.program_name()` gives. The run directive is `// arg:`, one
argument a line.

`Process.arguments() -> List[String]`. Windows splits `GetCommandLineW`
by `CommandLineToArgvW`'s rules, in Lilac, as a pure function tested as a
table. Elsewhere it reads `Os.argument_vector`. Run tests get an
`// args:` directive. Book ch. 12's tool takes its arguments.

### 2.11 Case mapping (M) [28]

**Done** (2026-12-20). `case_folded` composes the text first when it isn't
NFC, so strings that are `==` fold to strings that are `==`.

`gen_tables.py` adds simple mappings, `SpecialCasing.txt` and
`CaseFolding.txt`. `Scalar.to_lowercase`/`to_uppercase` are simple, and
`String.lowercased`/`uppercased`/`case_folded` are full. `unicode.rs`
checks every scalar.

### 2.12 `List.new()` in a global (M) [32]

**Done** (2026-12-20). The `Optional[Allocator]` is in the header of
`Memory`'s block, so a list is no larger: every `Memory` that has
allocated nothing shares one constant block. `Set` and `String.EMPTY` are
constant too.

`List`, `String`'s heap form and `Map` hold an `Optional[Allocator]`,
where `.None` means the default allocator, looked up at the first
allocation. `new` becomes `=>`, so `Sync.Mutex[List[T]].new(List[T].new())`
is constant. `Mobile`'s event queue (3.2) is one of these.

### 2.13 Tests that expect a panic, and `lilac run` in the book (S) [26, 30]

**Done** (2026-12-20). `lilac build` stays in the book where it is about the
build itself (chapter 14).

- `Testing.expect_panic(message)` writes a marker to standard error, and
  `lilac test` passes a test that wrote it and panicked with that
  message. It already runs each test in its own process.
- The book's 18 uses of `lilac build` become `lilac run` where the
  program is then run.

### 2.14 An index of the plans (S) [review 2]

**Done** (2026-12-20).

`docs/` has over twenty plans, and several say "proposed" for work that has
shipped (`c-interop-plan.md`, `manifest-plan.md`). `docs/README.md` lists
each with its status, what is still open, and whether this file has taken
it over. The status lines at the top of the plans are corrected.

---

## Stage 3: Phone services

Not started. It is the roadmap's stage 17.

---

## Stage 4: Compiler groundwork

No step changes what a correct program does, except where 4.5 and 4.7
say.

### 4.1 Load and parse each file once (M) [architecture 2]

**Done** (2026-12-20). `--timings` now counts parsing under `load`; what
is left of the old `parse` line is `conditions`.

The loader parses every file to find its `using`s and throws the tree
away. Then every file is parsed again, and the whole project is cloned to
add `@builtin`.

- `FileUnit` keeps the parsed tree and its held diagnostics, and loses
  `src` (readers use the `SourceMap`).
- `with_builtin` adds its three namespaces to the project it is given.
- `Namespace` records its `origin` (project, library or builtin), which
  replaces `FileUnit::global_usings` and the name tests in
  `select_tests`.
- **Done when** a test counts one lexer run per file.

### 4.2 HIR nodes have ids (M) [architecture 3]

**Done** (2026-12-20), but the implicit-move table went instead of taking
ids: an emptied place now says itself how it was moved.

Last-use analysis, the implicit-move table and `copyable_tests` are keyed
by span, and desugarings already make nodes that share one. Stage 5 adds
more desugarings, so this comes first.

- `HirExpr` gets an `id`, given by one numbering walk over the finished
  body, before `liveness::last_uses`.
- `last_uses` and `Pass::implicit` use ids. A folded reflection test
  keeps its tested type on the node, replacing `copyable_tests`.
- `template_errors` and the editor's hints stay keyed by span, with a
  comment saying why.
- **Test:** a compound assignment on a type with `@on_copy` still gets
  its last-use move.

### 4.3 Small pieces later steps stand on (M) [architecture 1.2, 8, 9.5, 9.6]

**Done** (2026-12-20). The list of hand-written routines is in
`IR_SPEC.md`, "What a backend writes itself".

- **One "ends the path" rule** on `HirExpr`, in place of the three tests
  for `@panic`, `@trap` and `@compile_error` (one compares the name's
  text). 5.3 adds to it.
- **A type parameter knows its owner.** `TypeKind::Param` is interned by
  `(index, name)`, so every generic's first `T` is the same type. Add the
  owning `DefId`. 5.8 relies on it. Also drop one of `TypeRef::plain` and
  `writable`, which have the same body.
- **A safe pointer-offset wrapper:** one module with
  `#![allow(unsafe_code)]` holding one function. The workspace lint
  becomes `deny`, every other crate states `forbid`, and a test checks
  that. `.lilac.offset` and `.lilac.ptr_add` go, and the `.ll` snapshots
  are re-blessed.
- **The backend's hand-written IR:** list each routine with the test that
  pins it, and write the missing tests. That list is what a second
  backend would owe. No new float or memory routine is written as LLVM
  text: it goes in `lilac_ir::runtime` as LIR, and `AGENTS.md` says so.
- **The `Backend` trait** loses `build_exe_and_run`, and takes a `Target`
  instead of parsing the triple again.

### 4.4 Split `E010` and `E060` (S–M) [architecture 9.7]

About 50 sites report `E010` for unrelated mistakes, so `lilac explain
E010` explains none of them. `E060` covers both literal ranges and
constant panics. Split each by what the user has to do, with a page for
each new code. The next free code is `E085`.

**Done** (2026-12-20). `E010` is now one type where another was expected,
and `E060` a value its type cannot hold. The rest are `E085` (a constant
expression panics), `E086` (not a place), `E087` (a reference where there
can be none), `E088` (a tagless either has no tag), `E089` (hooks where
only plain data goes), `E090` (a literal pattern that can never match),
`E091` (an either's tag) and `E092` (the wrong kind of type). A few sites
went to codes that already said it: `E022`, `E064` and `E077`. The next
free code was `E093`.

### 4.5 One constant evaluator (L) [architecture 4]

The evaluator belongs to lowering, so `literals.rs`, `indices.rs`,
reflection and the driver each fold constants their own way.
`@array(T, N)` takes only a literal, and "does this program check" needs
lowering to answer.

1. **Extract it** to a crate, `lilac-const`, over the HIR. What it needs
   from its caller is a small trait: a type's layout, a function's body,
   a constant's value, an either's tag numbers. `Lower` implements it
   first, and nothing changes.
2. **Typeck implements the trait**, and the literal folder calls the same
   kernels.
3. **Report in typeck:** `E037`, `E038` and `E085` are found after each
   body is checked. Each constant condition's answer is recorded on the
   HIR, and lowering reads it. `indices.rs` goes. The driver still adds
   the caller traces after lowering.
4. **One meaning of "live":** `E037` and `E085` always report. `E031`,
   `E035` and `E078` need a root, so a library checked alone reports
   none. Write it in `SPEC.md`.
5. **Constant array lengths:** `@array(T, SIZE)`, with a cycle reported
   like `E074`.

**Done** (2026-12-20). The evaluator is `lilac-const`, and typeck runs it:
lowering reads the answers off the HIR and evaluates nothing. So constant
mistakes now show beside a program's other errors. Array lengths are
any constant expression, `E093` when they are not. The literal folder keeps
its own integers, which have no width until they are used, and shares the
panic messages. A library checked alone used to report `E031` for functions
nothing calls; it no longer does. The next free code is `E094`.

**Done when** `lilac-lower` holds no evaluator, and a test evaluates one
list of expressions as a global, as a constant condition and at run time,
with the same values and errors each way [review 6].

### 4.6 Top-level conditionals are decided once (L) [architecture 5]

`conditional.rs` resolves the whole program again in every round, with a
new type table, checker and `Lower`.

- The resolver defines the items of every arm, each with a guard
  (undecided, live or dead). Lookup sees an item only when its guard is
  live. Two arms may declare one name.
- Typeck decides the guards before it collects hooks, using 4.5's
  evaluator. A selector that fails waits for another to be decided, as
  now, then reports, or is `E039`.
- `conditional.rs`, `check_selectors` and `evaluate_selectors` go. The
  editor's sites inside conditions become ordinary ones.
- **Done when** a compile calls `lilac_resolve::resolve` once.

**Done** (2026-12-20). Checking `tests/standard` spends about 70 ms deciding
conditions, down from 360 ms or more, since a round checks only what the
conditions use. Go to definition and hover now work inside a condition.

### 4.7 Arms that aren't built are checked (M) [friction 34]

A typo in a Windows-only top-level arm is found today only on Windows.

- For each dead arm, find a build that picks it: this architecture with
  each other OS, then the modes, then `libc` on and off. Arms that share
  a build share one check, so the cost is one extra type check per build,
  not per arm. Nearly every arm today tests only the OS.
- That check decides the guards again for that build and type checks with
  its `Target`, since layouts differ. Nothing is lowered.
- An arm no build picks (a program's own constant) is checked with this
  build and that one guard turned over.
- Errors already reported are dropped. The others say "when built for
  `x86_64-unknown-linux-gnu`".
- It runs in `lilac check`, `lilac test` and the editor, never in
  `build`. Measure it on `Standard` first.

**Done** (2026-12-20). Only errors inside the arms are reported, since the
rest of a program may be for one system, and a mounted library's arms are
left to the library. Only what the arms declare and use is checked: about
0.2 s a build in an unoptimized compiler. `Standard`'s own arms check for
Linux, macOS and iOS (`tests/standard` with `--target=`).

### 4.8 When the code is open anyway (S each) [architecture 9.1–9.4]

- Split `lilac-toml` out of `lilac-manifest`, so bindgen stops building
  the whole frontend, and move `Settings::apply` to the driver.
- Split `Session` into its configuration and its results, and make stage
  names an enum.
- Move `Def`'s kind-specific fields into `DefKind`.
- Group `Checker`'s fifty or so fields by what owns them.

**Done** (2026-12-20). `OptimizeMode` moved to `lilac-target` with the first,
so the manifest no longer needs the driver. `Session::configure` is what
`Settings::apply` was, and `Checker`'s groups are in `state.rs`.

---

## Stage 5: Language features

In this order. Each is one commit, with a `tests/language` program, run
tests for its errors, and its book chapters.

### 5.1 Any literal in `match` (M) [2]

**Done** (2026-12-20).

```lilac
match command {
    "quit" => running = false
    "help" => show_help()
} else {
    print_line($"unknown command: {command}")
}
```

A literal pattern matches a value of any type with an `@eql` for that
literal: `3` and `-1` on an `Int`, `'a'` on a `Scalar` or `Character`,
`"quit"` on a `String`, `0.5` on a `Float32`, and a type of your own. It is
the hook `value == literal` calls, found the same way, so a literal that
doesn't fit the type gives the same error.

- It is `HirPattern::Eql`, and lowers to an `if` chain in arm order. A raw
  `@bitN` value keeps its switch. The value is read once.
- It is never exhaustive, so a `match` value needs an `else`.
- Comes forward: done straight after 1.8, since 1.7 and 1.8 settle what
  `==` means. It waited for one constant evaluator (4.5), so until then a
  `match` on a constant has to fold in today's one too.

### 5.2 Conditions are `Bool` (M) [22]

`$"{not x}"` prints `1` today, and `$"{x}"` prints `true`.
`Standard` declares `@condition: alias Bool`, found and checked like a
platform hook: one definition, over one `@bit8`. Then `not`, `and`, `or`
and `!=` give that type. Without it they stay `@bit8`, so programs with
no library lower exactly as now.

**Done** (2026-12-20), for a built-in `==` too. No conversion runs: the
value is a `Bool` literal over the test, and a test of it is the bits
again. A `Bool` made so is always 1 or 0 (`raw and 0x4` was 4).

### 5.3 Functions that never return (M) [31]

`exit: function (code: Int32) never`. A call is a value of any expected
type, and ends the path through 4.3's rule. A body that can reach its end
is an error. `Os.exit`, `Process.exit`, `Testing.fail` and the `@exit`
hook use it, and `return` after `exit` disappears from the book.

**Done** (2026-12-20). `Testing.fail_with` is the testing one, `E094` the
error, and the platforms' own `exit`s have it too.

### 5.4 Guards on assignments, captures in `if` values (M) [20]

`x = f() else { … }` with the same must-leave rule as a declaration, and
`n: Int = if Int.parse(text) -> v: Int then v else 0`.

**Done** (2026-12-20). The failure outs are captured with `else -> e: E =>
value`. A `match` value's arm could hand on a view of its own capture,
which is `E080` now.

### 5.5 `else fail` (S) [19]

A guard's whole `else`, when the call's failure outs have the same types
as the function's. Otherwise it is `E062`, showing both lists.

**Done** (2026-12-20).

### 5.6 A `match` value that names every variant (S) [21]

It needs no `else`. When variants are missing, the error lists them. For
a statement `match`, the editor offers "add the missing arms", with no
warning.

**Done** (2026-12-20): `E095`.

### 5.7 Fixed locals (S) [12]

`limit: Int => 4` inside a body. Assigning to it, or lending it where it
could be written, is an error. Lending it to a `readonly` parameter is
fine.

**Done** (2026-12-20), as `E082`. Moving one out is allowed, and so is
writing through a `ref` it holds.

### 5.8 Generic arguments are inferred (L) [11]

`largest(ref numbers)` in place of `largest[Int](ref numbers)`.

- Only when the brackets are left out, so explicit calls are untouched.
- Each parameter's declared type is matched with its argument's, left to
  right, with no conversions (`lilac_ty::unify`). Literals take their
  type after the other arguments have fixed it.
- A parameter nothing fixes is `E044`, naming it and showing the call
  written out. Two answers that disagree are an error at the second
  argument.
- Function values and a generic type's static functions keep their
  brackets.

**Done** (2026-12-20): `E044`, and `E010` for two answers.

Last, because the book's generic chapters are rewritten once for it.
Then reread the book from chapter 1.

---

## Stage 6: A second standard library can be written

### 6.1 `@entry` reaches the program through `@root` (M) [architecture 6]

**Done** (2026-12-21). Under `--libc` the C symbol `main` stays taken,
since the C library enters through it: an `export` or `extern` of it is
`E055`/`E028` there only. With no root a compile is a library and keeps
every function it defines.

Inside `@entry`, any unknown name is taken for the program's. So a
wrongly shaped `main` is reported inside `Standard`, and a typo in a
runtime library says nothing under `lilac check`.

- `@root.name` names an item of the program's root namespace. `Standard`
  writes `@root.main()`, and every other name resolves normally.
- A missing one is `E032` in an executable. Elsewhere the hook is left
  out of lowering by a named state, not an unreported error.
- A shape that doesn't fit is reported at the program's declaration:
  "`main` must be `function () nothing`", with the runtime's call as the
  second label.
- `main` leaves the compiler: it is mangled like any root function, and
  the two reservations and the backend's rename go.
- A compile's roots are a list: the entry stub, or what `@entry` names
  through `@root`. Leave room for a third kind, a shared library's
  `export`s (7.1).
- The language server asks the same question instead of looking for
  `main` (`declares_main`).
- Snapshots change where they name `main`'s symbol.

### 6.2 LIR states facts instead of spelling them (S–M) [architecture 7.1, 7.2]

**Done** (2026-12-21). Neither the ABI, the origin nor the roots are
printed, so the LIR text is unchanged.

- `LirCallee::Builtin` holds an enum of leaves, not a `String`.
- `LirFunc` has an `abi` and an `origin`, in place of tests for a
  `.lilac.` prefix. `LirModule` holds its roots from 6.1.

### 6.3 Keep it true (S) [architecture 10.1, 10.2]

**Done** (2026-12-21). The fixture is `tests/libs/TinyRuntime`, which
the run test `custom_runtime` already used; `tests/tiny` is its `lilac
test` project.

- A fixture library that shares nothing with `Standard`: its own hooks,
  an entry not called `main`, its own `@test_entry`. One run test and one
  `lilac test` use it on every host. `LILAC_TEST` is documented as the
  one agreement between `lilac test` and a runtime.
- `raw_operator_help` finds a type by its shape instead of suggesting
  "`Standard`'s `Int32`". `E033` says "a runtime library, such as
  `Standard`".

### 6.4 Assembly functions (M) [architecture 10.5]

**Done** (2026-12-21). inkwell has no safe way to catch an assembler
error (its handler setter is private, and `link_in_module` leaves a
handler installed that writes through a dead stack slot), so `lilac
build` assembles the lines first in a child process, where LLVM reports
an error and exits; the build maps its line back to the string (`E096`).

An operating system needs instructions the language has no words for.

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

It is `extern` with a body: the C ABI, an unmangled symbol, top-level and
not generic. Small arguments arrive zero-filled (1.1). The compiler
checks the signature and nothing inside. First, try getting an assembler
error back through inkwell as a diagnostic at its line's string.

### 6.5 Libraries say what they link (L) [architecture 10.3]

`toolchain/` lists by hand exactly the functions `Standard.Os` declares,
so another library calling one more `kernel32` function doesn't link.

- A mounted library may have a `lilac.toml` with `[imports]`, mapping a
  system library to the namespaces whose `extern`s it provides:
  `"kernel32.dll" = ["Os.Windows"]`.
- At link time the compiler writes the stubs itself from the `extern`s
  still in use: an import library per DLL, a `.tbd` per dylib.
- `Standard`'s Windows `extern`s are regrouped, one namespace per DLL.
  `toolchain/`, `LinkInfo::system_libs` and `tests/toolchain.rs` go.
- The same manifest may carry `[ios] frameworks`, so `Mobile` and `SDL`
  name their own and a game lists none.
- **Try first:** that `lld-link` takes an import library written without
  LLVM's writer. If it doesn't, the library ships `.def` and `.tbd` text,
  and packaging builds the stub.

**Done** (2026-12-21). `lld-link` takes an import library of short
import objects written by hand (`lilac-cli/src/stubs.rs`, a few hundred
bytes per DLL), so no LLVM writer or shipped text is needed. Namespaces
are relative to the manifest's folder, and `"."` names the folder's own
namespace (TinyRuntime declares its `extern`s at its root). The kind
of a key is its extension, so a namespace may be in a DLL and a dylib,
each target reading its own. A mounted library's `lilac.toml` that says
more than a library does is a project's and is not read, and the editor passes over a library's when it looks for a file's
project. The `Os` namespace imports from `libSystem` too, for the
POSIX thread functions macOS shares with a Linux C library.
`tests/run/library_imports` links a library calling functions Standard
does not declare.

### 6.6 Build for a machine with no OS (M) [architecture 10.4, 10.6]

- `lilac build --target=x86_64-unknown-none` links a static ELF with the
  sysroot's `lld`. The entry is `.lilac.native_entry`, taking nothing and
  assuming a stack.
- New settings, with flags and template lines: `link.script`,
  `link.entry` and `build.code-model`. `--emit=object` stops at the
  object file. 7.1 adds a shared library to the same setting.
- x86-64 with no OS has no red zone, since an interrupt would overwrite
  it.
- Written down as the library's duties: turning SSE on and saving it in
  interrupts. Stack traces are one per program there, so a library that
  starts threads or cores turns them off.

**Done** (2026-12-21). x86-64 and AArch64 link; RISC-V waits for a
choice of float ABI (its baseline has no float unit, and the soft-float
routines are not linked), so it stops at `--emit=object` for now. The
flags are `--code-model=`, `--emit=`, `--link-script=` and
`--link-entry=`. A linker script is refused on a target that is not
ELF. `lilac test` always links an executable. The duties are in SPEC,
"A machine with no OS".

### 6.7 Proof: `examples/bare` (S–M) [architecture 10.7]

A program with its own three hooks and no library that boots in QEMU's
`virt` machine (aarch64 or riscv64) and writes a line to the serial port.
Its README says what a library for a new system has to provide.

**Done** (2026-12-21). It boots aarch64: the library `Machine` is the
boot code (`boot`, an `assembly function` named by `link.entry`: the
stack from the linker script, the FP unit, then `.lilac.native_entry`),
the three hooks, the PL011 at 0x09000000 written from assembly so no
store is dropped, and PSCI `SYSTEM_OFF` as `@exit`, which ends QEMU.
`tests/build.rs` links it and checks the ELF, and CI boots it in QEMU
on Linux. Booted by hand in QEMU 11.2 on Windows, Debug and Release:
both print the line and power off.

---

## Stage 7: Code that changes while it runs

Waffle keeps its window open while a game's code changes. The program that
stays up (the host) loads the game as a shared library. When the code
changes, it builds the library again and swaps it, and the game's state
lives on. `../Waffle/docs/roadmap.md`, phase 6, has Waffle's half: watching
the files, carrying the state over, and what the engine may keep. This stage
is Lilac's half. It knows nothing of Waffle or of games, so a plugin for any
program works the same way.

**It was tried by hand on 2026-12-21**, with the compiler as it was at
`36c0f1f`. The object files of two versions of a small library were linked
into `.dll`s with the sysroot's `lld`. A Lilac program loaded the first,
unloaded it and loaded the second, over one list of strings. What that
showed:

| Question | Answer |
|---|---|
| Does swapping work on Windows? | Yes, in Debug and Release, with nothing changed in the compiler |
| Does state made by the old code survive? | Yes, when the library allocates through the host's allocator, with one exception: an empty `List` (7.2) |
| What does a panic in the library do? | It prints its message and the library's part of the trace, then ends the program with 101. The host's exit hooks don't run (7.3) |
| Linux? | It doesn't link. The linker reads the `@` in a name like `Standard.Int.@add` as a version, and the thread slots use a model that only a program may (7.1) |
| macOS? | It links, with only the chosen names visible. Nobody has loaded it yet |

### 7.1 `lilac build` writes a shared library (L) [Waffle 1]

- `build.emit = "program" | "library" | "object"`, and `--emit=` for one
  run. The same project can be built both ways: Waffle ships a game as a
  program and develops it as a library. The file is `name.dll`, `libname.so`
  or `libname.dylib`.
- Its roots are its `export`s, through 6.1's list. It has no entry stub, it
  needs no `@entry` and no `main`, and `@exit` and `@compiler_print` stay
  required, since it can panic. A project with no `export` is an error that
  says so.
- **Only the project's own `export`s can be seen from outside.** Everything
  else is hidden, which also gets rid of the `@` problem. A mounted
  library's `export`, such as `Standard.Os`'s `lilac_thread_start`, stays
  inside. Otherwise Linux may bind the library's threads to the host's copy
  of it.
- **Linux** goes through the C library, in the host and in the library,
  because loading one needs the C library's loader. `Standard.Os` starts its
  threads with `pthread_create` there already. The thread slots
  (`.lilac.trace_head`, `.lilac.panic_depth`) need the general model instead
  of local-exec. Programs keep the one they have.
- **Windows** needs no entry for a library. It also writes the import
  library, so that another program can link to it.
- **macOS** hides all but the exports, and `lld` signs arm64 libraries as it
  signs programs.
- `LinkInfo` gets the names and the flags. Programs and their snapshots stay
  byte-identical.
- **Test**, on all three systems: a program loads a library, calls it,
  unloads it and loads a changed one.

**Done** (2026-12-21). `build.emit` takes `"program"` (once
`"executable"`), `"library"` and `"object"`. The roots are the project's
own exports (`E097` with none), and `library::hide` in the backend leaves
only them visible. Hiding alone does not fix Linux: `lld` reads the `@`
in a hidden name as a version too, so on ELF every other definition is
made local instead. A Linux library always takes the C library's side of
`Standard` (`libc` on, whatever the setting says) but still links with
`lld`, leaving its C calls to the loading program; that needs no Linux C
library on the building machine, so every system's library links from
any machine. The import library on Windows is lld's own `name.lib`.
`tests/shared_library.rs` swaps two libraries in Debug and Release; it
passes on Windows here, and Linux and macOS run it in CI only. A library
cannot allocate yet: its `Standard`'s default allocator is unset, since no
`@entry` runs (7.3).

### 7.2 An empty list points at nothing (S) [new]

A `Memory` that has allocated nothing points at `empty_block`, a global in
the code that made it. When that code is a library and is unloaded, the
pointer dangles. In the trial, the new version added to an empty `List` the
old one had made. That worked when the new library landed at the same
address, and crashed when it didn't.

- An empty `Memory` says so by itself (a private `Link`, as
  `GeneralAllocator` uses) and points at no global. `List.new`, `Map.new`
  and `Set.new` stay constant.
- Measure `List.get`, `add` and the views before and after. None of them may
  get slower.
- Then look for others: no value in `Standard` that a program may keep can
  hold an address in the code that made it, unless its doc says so. An
  `Allocator`, a `Writer` and a `Reader` do, since they carry a table of
  functions.
- **Test**: 7.1's, with the old library's addresses kept occupied, so that
  the new one has to land elsewhere. Without that, the bug passes by luck.

**Done** (2026-12-21). `Memory`'s block is a tagless either of an
address and a reference, address 0 when nothing is allocated, rather than
a `Link`: a tag would have made `Memory` 8 bytes bigger, and `List` and
`String` with it. The elements sit at the block plus the header's size,
so an empty `Memory` gets a dangling, aligned address and `get` needs no
branch: one load where it took two. `bench/list` (Release, the best of
five, ns per operation): `add` 4.93 → 4.84, `get` 2.21 → 2.19, `read`
2.21 → 2.18, view 2.38 → 2.35. The others: `Terminal.Control` kept a
literal as its final byte and now keeps the byte; the function tables
(`Allocator`, `Writer`, `Reader`, `Formatter`) and literals (`Gathered`,
`CString.literal`) say so in their docs. The test reserves the old
library's whole image (the PE header's size, the ELF program headers,
the Mach-O segments) after unloading it; with the old `Memory` it ends in
an access violation every time.

### 7.3 A library uses the program's runtime (M) [Waffle 2]

A library has its own copy of `Standard`, with its own default allocator,
standard output and exit hooks. Setting `Heap.default_allocator` by hand
works, and the rest needs a way in.

- The host hands over a structure of function references, made by
  `Standard.Runtime`: its default allocator, writing to standard output and
  error, adding an exit hook, and exiting. The library connects to it before
  anything else. Then:
  - both print through one lock and one buffer, so lines from two threads
    don't mix;
  - a panic in the library runs the host's exit hooks and writes out its
    output, so a terminal or a window is given back.
- **Disconnecting**, before it is unloaded, takes back the library's exit
  hooks and writes out what is buffered. It panics if a thread the library
  started is still running, because that thread's code is about to go.
- **The two have to match.** Connecting compares a fingerprint and refuses
  with a message, instead of crashing later. It covers the compiler, the
  target, the mode, and the sources of the libraries both mount. The
  compiler knows those, so it is a constant in `@builtin.Build`.
- All of this is `Standard`'s own design. The compiler names none of it, and
  another standard library can do it differently.
- The trace of a panic stops where the host called the library. Going on
  past that means joining the two shadow stacks. Do it only if it is missed.

**Done** (2026-12-21). Nothing has to remember to connect.
`Standard.Runtime.load(path)` gives a move-only `Library` (`find`,
`unload`, and dropping it unloads). The library's half is two optional
platform hooks, `@connect` and `@disconnect`, which `Standard.Runtime`
defines and a library build exports as `lilac_connect` and
`lilac_disconnect`; loading calls the first, unloading the second. So the
compiler names none of it, and a library built with another runtime
defines its own hooks or none (a library with no `lilac_connect` just
loads). What `load` hands over is private: the fingerprint, the default
allocator and `Io.SharedStreams` (print, the standard output writer,
flush, and adding, removing and running exit hooks). There is no exit
function: once the hooks and the output are the program's, the library's
own exit does the same thing. "Still running" means spawned and not yet
joined (`Os.thread_count`), since only `join` knows a thread has left its
code. The fingerprint is FNV-1a over the compiler's version, the target,
libc, the mode and the sources of every library the build mounts, so the
program and the library must mount the same ones; one per library can
come if Waffle needs it. `find` returns a bare address, and the cast to
the export's function type is the one unchecked step. Standard input and
the process arguments are still the library's own (its
`Process.arguments()` is empty off Windows). The tests: a library prints
into the program's buffer, allocates from its allocator, and has its exit
hook taken back when it is unloaded, before its addresses are reserved
(left in place, the hook faults at exit); a panic in it runs the
program's hook and writes out its buffered text; a Release library is
refused by a Debug program, and a missing file fails to load; and
unloading with an unjoined thread panics.

### 7.4 A rebuild is quick (M) [Waffle 5]

Every reload builds the whole library, with everything it uses. With a
release compiler, on Windows:

| Built whole | Debug | Release |
|---|---|---|
| A small program (`Standard` only) | 0.5 s | 0.7 s |
| The Lost Grammar, with no pictures yet | 3.1 to 3.7 s | 5.5 to 6.7 s |
| Waffle's demo, before linking | 4.2 s | 7.2 s |

**The goal** is 3 seconds from saving to seeing the change, on a game the
size of the demo. There is no cache between builds: that decision stands
until this stage has shown it isn't enough. In the order to try:

- **Checking our own output** (S). The demo's Debug build spends 0.4 s
  checking the LIR. Another 0.7 s goes to LLVM's check and the inlining pass
  after it, which `--timings` counts as one, so time them apart first. The
  checks find the compiler's mistakes and not the user's. They could run in
  the compiler's own tests and debug builds, and behind a flag elsewhere.
- **Writing machine code on several threads** (M). It is 1.8 s of the
  demo's 4.2 s and runs on one. Split the module by function into a few
  parts, and link them.
- **Building less** (L). Only if those two don't reach the goal.

**Done** (2026-12-21). The demo's Debug build went from 4.7 s to 1.8 s
(release compiler, Windows, 8 cores). Timed apart, the LIR check took
0.35 s and LLVM's check 0.08 s, but the inlining pass, not LLVM's check,
was the other 0.75 s. Both checks now run only in a compiler built with
debug assertions (every test) or with `--verify-ir`: 4.3 s. Then a Debug
module of more than 40,000 LIR instructions is written in up to 8 parts on
as many threads, each with copies of the `=>` functions it calls so they
still inline; part 0 keeps the globals, the thread-local slots and the
entry. The demo goes in 8 parts: lowering 0.43 → 0.14 s, inlining
0.75 → 0.21 s, writing 2.1 → 0.4 s, and the program is 3% bigger, from
literals each part keeps. Waffle's tests (6 parts) pass, and every run
test is built in 3 parts (on Linux and macOS first in CI). Release keeps one module, where splitting would
stop inlining across parts, and so does a shared library on ELF, whose
functions are local. Building less was not needed: what is left is
loading, checking and lowering, about 1.0 s, on one thread.

### 7.5 Proof: `examples/reload` (S)

A host and a small game in a terminal, with no Waffle. You change a line in
the game, and the running program shows it, with its state kept. CI runs it
on all three systems with two versions built ahead.

Its README says what a library may leave behind when it is unloaded and what
it may not: function references, tables of functions, text that points at a
literal (`@byte_buffer`), and running threads.

**Done** (2026-12-21). `examples/reload`: `game`, a ball and a line of
text on a `Terminal.Canvas`, built as a library whose `State` the host
allocates through the shared runtime, and `host`, which compares the
library's bytes every second and loads a numbered copy of it (Windows
keeps a loaded DLL's file from being written, and the game's build writes
it again; a half-written one is refused and loaded once whole). Tried by
hand on Windows: the greeting changed in the running host and the ball
went on. Ctrl+C is a key there, so quitting unloads the game and removes
its copy. `host --check a b` runs three frames of each version over one
state with no terminal; `shared_library.rs` builds the game and the game
with its greeting changed and runs it (Linux and macOS first in CI). Its
README lists what a library may leave behind and what it may not.

---

## Stage 8: For Waffle's editor

Waffle's roadmap has the reasons. Live reloading needs none of these.
Decided on 2026-12-21: these came first after stage 7, in this order.

### 8.1 Debug lines (M) [Waffle 3]

A debugger steps through Lilac code: every function of the program gets
its name as written and every instruction its line, CodeView on Windows
(a PDB beside the program), DWARF elsewhere. On in Debug builds, like
stack traces; `build.debug-info` and `--debug-info=on|off` say otherwise.

**Done** (2026-12-21). The driver keeps `lilac_ir::debug::DebugSources`
(each file's path and lines, each function's source name) when
`Config::debug_info` is on, and the backend's `debug.rs` gives each
function of the program a `DISubprogram` and each instruction its span's
line and column; one from another file sits in a block of that file, and
the compiler's own code is line 0. Windows links with `/debug` (`-g`
through a C driver). The demo's Debug build went from 1.94 s to 2.27 s,
and its PDB is 5.8 MB. `tests/build.rs` reads it back with
`llvm-pdbutil`, or `llvm-dwarfdump` elsewhere (Linux and macOS first in
CI). lldb on the development machine needs a Python it lacks, so no
debugger has stepped through one yet.

### 8.2 Debug locals and types (M) [Waffle 3]

A debugger shows each local and parameter with its value: structures as
their fields, eithers as their tag and payload, `ref`s as pointers,
`String` and `List` as Standard's fields (no pretty printers yet).

**Done** (2026-12-21). Lowering lists each function's named variables
(`Lowered::variables`: its parameters with their positions, its outs, its
locals; hidden ones have no name) and each layout's type as written
(`Lowered::type_names`, `Types::display`), and the backend declares each
after the entry block's allocations with its type: a scalar as LIR spells
it, a `ref` as a pointer, a layout from `LirModule::layouts` (an either as
its tag and a union of its payloads, a tagless either as a union, an array
as one), and a structure reached again through a `ref` as a forward
declaration. A parameter or out sits behind its incoming pointer
(`DW_OP_deref`; CodeView makes it a reference). The demo's PDB grew to
7.8 MB and writing to 0.9 s from 0.5 s, about 2.95 s in all. What it
left is in stage 10 (10.1 to 10.3).

### 8.3 Walking a structure's fields (M) [Waffle 4]

Decided on 2026-12-21: an overloaded hook, like `@format`.
`@fields(ref value, ref visitor)` calls `@field(visitor, name, ref field)`
once per field, picking the overload by the field's exact type, so a
visitor writes one overload per kind of leaf it handles (`Float32`,
`Int`, `Vector2`, ...), and a field with none is a compile error naming
it. With it comes `@type_name(T)`. `docs/reflection-plan.md` lists
`@fields(T)` as not planned, so this needs a short design first: private
fields, eithers, arrays, `ref` fields, and what an editor needs beyond
the name (range, step, hidden), which can stay the visitor's.

**Done** (2026-12-21). The design is `docs/fields-plan.md`: structures
only, the fields the call can see, a `ref` field passed as the reference,
no fallback (a field with no overload is `E098`). Typeck expands
`@fields` into one hook call per field, so lowering and the ownership
pass see ordinary calls, and the value is borrowed only per call. Tests:
`tests/language/src/walk_fields` (nesting, a `ref` field, a generic
walker, a private field out of reach, `@type_name`), `FAILS_fields` and
`FAILS_fields_generic`, and the book's listing in chapter 18. Waffle's
hand-written `describe` methods can become `@field` overloads.

### Not now

- **Going on after a panic in a library** [Waffle 6]. Decided on
  2026-12-21: a panic stays an abort. Waffle relaunches itself into the
  same session after a panic in Play, as its plan's first answer says.
- **Interfaces** [Waffle 7], such as the reflection plan's
  `@satisfies`, in place of tables of functions written by hand. Nothing
  waits for them.

---

## Stage 9: Memory safety and threads

Two plans in one order, because each changes the other:

- **`docs/memory-safety-plan.md`**: a program that never writes `unsafe`
  cannot reach freed memory. Agreed on 2026-12-22 (9.1).
- **`docs/threads-plan.md`**, phases 2 to 6: thread safety in the type
  system, `Standard.Threads`, and what comes after. Waffle loads its
  assets on worker threads (its phase 5).

The memory-safety plan's first phases come before threads. Its phase 1
means no ordinary structure holds a `ref`, so neither does a thread's
job, and the thread-safety rule (9.5) has much less to check. Built the
other way round, that rule would be designed around references that are
about to be forbidden, and every line that stores a `ref` in the
meantime is one more to move. The two plans' last phases, globals
across threads, are one design (9.15).

All of it is built and tested on Windows, and Linux and macOS run it in
CI. Waffle needs 9.6 to 9.8 by its phase 5 and will use `Pool` (9.11).
Its phases 1 to 4 need nothing more from Lilac.

### 9.1 Settle the memory-safety plan (S) [decision]

**Done** (2026-12-22). Every answer was the recommended one: `unsafe ref
T`, set from a reference with nothing more written; access hooks for
`Shared`; summaries inferred from bodies; views keep their check; and
the plan replaces "references are sharp" and "`@move` is a promise".
The plan's "Decisions" section has them, and its status says agreed.

The plan is proposed. Every step after 9.2 builds on the answers to its
open questions:

1. How a stored pointer is spelled: `unsafe ref T` (recommended), a
   builtin `@pointer(T)`, or `ref unknown` behind a library type. And
   whether turning a reference into one is written out.
2. How `Shared` checks its accesses: access hooks (recommended), guards,
   or one static region per type.
3. Whether call summaries are inferred or declared.
4. Whether views keep their per-access check (recommended: keep it).
5. Whether it replaces "references are sharp" (2026-11-02) and the moves
   plan's "`@move` is a promise".

The answers go into the plan, which then says it is agreed.

### 9.2 Allocators and arenas (M) [memory safety 0]

Decided on 2026-12-21 (the plan's "Allocators and arenas"). It needs
none of the plan's rules, so it doesn't wait for 9.1.

**Done** (2026-12-22). As planned, with these choices:

- `ArenaAllocator` has no `ALLOCATOR_TABLE`: `Allocator.from` would
  point at the handle, which moves. `allocator()` gives the handle over
  its pages, as `GeneralAllocator.allocator()` already read.
- Debug's allocation sites come from a new intrinsic, `@trace_site(depth)`
  (a line of the stack trace, or empty), since `Standard` had no way to
  read the trace. A Debug arena keeps a header before each allocation:
  links into its live list and eight trace lines. The panic lists the
  first three allocations, then "`reset` was called:" and the panic's own
  trace.
- Both arenas share the private `ArenaBlocks`. The byte-exact arena test
  now runs over `LocalArena`, which has no Debug headers; the count's
  tests are `Heap.arena_counts`.
- `Memory.free` frees early and empties the memory. `List` and `Map` let
  their `Memory` field free itself.
- `bench/arena`: an allocation and its free through an `Allocator` took
  7.8 ns before and 11.0 ns now; `GeneralAllocator` takes 17.2 ns.
- Waffle and `examples/reload` call the `unsafe_` names.

- **`ArenaAllocator` takes a `RawMutex`** around each call, as
  `GeneralAllocator` does. Its lock, count and block lists live on pages
  it maps, and an `ArenaAllocator` is a handle to them, so moving one
  moves nothing an `Allocator` points at.
- **It counts its live allocations**: one more for each allocation,
  under the lock; one less for each free, atomically; none for a
  reallocation or a zero-size one. `reset`, and dropping the arena,
  panic while the count isn't 0. Debug names where each live one was
  made, from the stack trace it keeps anyway, and Release says how
  many. `unsafe_reset` skips the check.
- **`Memory[T]` is move-only and frees its block on drop.** It drops no
  elements: `List`'s drop drops the ones it holds.
- **`Allocator`'s typed calls say what they are**: `unsafe_create`,
  `unsafe_destroy`, `unsafe_allocate`, `unsafe_reallocate` and
  `unsafe_deallocate`. `AllocatorTable` says that whatever is made into
  an `Allocator` must be safe to call from any thread.
- **`LocalArena`**, the unlocked arena, has no `ALLOCATOR_TABLE`, so it
  never becomes an `Allocator`.
- **Measure** the arena with its lock and count, against itself before
  and against `GeneralAllocator`. It has to stay the faster of the two.
- The book's arena section (chapter 15) shows `reset`, and the shape
  that works with it: a frame's work in a function of its own.
- **Tests**: `tests/standard/src/Heap` (the count, `reset`, a moved
  arena, a free from another thread), and run tests for the panic in
  Debug and Release.

### 9.3 `unsafe ref`, and no `ref` in ordinary structures (L) [memory safety 1]

Rule 1. It breaks code that stores a `ref`, so the sooner the better.

**Done** (2026-12-22), with these choices:

- `unsafe ref T` is a permission written at the declaration, not a new
  type: it resolves to the same type as `ref T`, so it reads, passes and
  compares as one, and symbols and diagnostics say `ref`. A flag on the
  type was tried first and broke every place that compares field and
  payload types. Rule 2 (9.9) can read the declaration when it needs to
  know a reference came from an `unsafe ref`.
- Reflection's type operands are expressions, which cannot spell
  `unsafe`; `@has_field(T, data, ref X)` finds an `unsafe ref X` field.
- An array element stays `E087` for every reference, `unsafe` or not:
  an array type keeps only its element's type, so a reference element
  would be laid out as the value. (The first commit allowed `unsafe ref`
  there by mistake.)
- `Standard`: the owners, the static tables and the C data hold `unsafe
  ref`. Of the plan's borrowing helpers, `MutexGuard`,
  `ReentrantMutexGuard`, `ByteListWriter`, `StringWriter` and `Padded`
  (and two private ones in `Terminal`) are scoped structures; `KeyValue`
  holds `unsafe ref`s, since a scoped type cannot be `Iterator`'s
  argument. The `Formatter`'s sink was already a `ref unknown`.
- The SDL and Slang wrappers' handles, the tests, Waffle (its
  `frame.lilac`, `tools.lilac`, `engine.lilac`, `Audio`, `World` and the
  open-world demo) and the guide's engine copy hold `unsafe ref`.

- The stored pointer, spelled as 9.1 decides, through the parser,
  `TypeRef`, symbols and the editor.
- `Standard`'s stored references move to it (the plan's table). So do
  the hand-written wrappers in `libraries/`, the tests, Waffle and the
  guide's engine, in the same sitting.
- `lilac-bindgen` writes it for pointer fields. SDL and its add-ons,
  Slang and the fixture are generated again.
- Then a `ref` field, payload, array element or global is `E072`, with
  fixes.

### 9.4 The threads plan, refreshed (S) [review 3.2, 3.3]

Before its phases 2 and 3 are built:

- **Its error numbers are taken**, and it says Lilac has no readonly
  references, which it has had since.
- **A job may not hold a `ref`.** The plan lets a job hold a `ref` to an
  `AtomicInt`, since an atomic is safe to share. It isn't safe to
  outlive: a function can return the `Thread`, or `detach` it, and the
  atomic is gone. An ordinary thread takes values and `Shared` handles
  only. After 9.3 that is rule 1 anyway.
- **Scoped threads come forward** from "later", into phase 3. Their
  jobs are scoped structures, which may hold a `ref`, because the scope
  joins them before it ends, on every way out. The plan held them back
  for readonly references.
- **What the starting thread may do while a scoped job runs.** Rule 3
  allows writing a plain value under a live reference, which between
  two threads is a race. One answer is that starting a scoped job
  counts as a call that may change everything the job refers to.
- **Allocators are 9.2's.** The plan already says every allocator is
  safe on any thread.

**Done** (2026-12-22). `docs/threads-plan.md` is refreshed:

- Thread safety's error is `E100`; phase 6 takes the next free number
  when it is designed.
- Shareable now means what Rust's `Sync` does: several threads may hold
  a `readonly` of one value. Plain data is shareable, and only an
  `unsafe ref` (or a cast) makes a type unshareable unless it says
  otherwise. A `ref X` field (a scoped job's) is sendable when `X` is,
  a `readonly X` one when `X` is shareable, an `unsafe ref` never.
- An ordinary job holds values and `Shared` handles, and `Thread[T]`
  refuses a scoped job (`@is_scoped`).
- `ScopedThread[T]` is a scoped structure whose drop joins. A scoped
  value is never leaked, so it ends its thread on every way out.
- While it runs, what its job borrows by `ref` is the job's and what it
  borrows by `readonly` is read only, on the starting thread too: the
  ownership pass already knows a scoped local's sources, and the handle
  asks for the rule with a member hook, `@exclusive`. Starting a job
  also counts as a call that may change what it borrows, once rule 3
  (9.10) exists.
- The sync types' changing methods take `self: readonly`, so a scoped
  job can lock a `Mutex` it borrows by `readonly`.
- `Shared[T]` is sendable only over a type that synchronizes itself
  until 9.11 makes overlapping changes
  through two handles panic, atomically; then it widens to any
  shareable `T`.

### 9.5 Thread safety in the type system (L) [threads phase 2]

Sendable and shareable, decided per type like `is_copyable`, with
member hooks (`@sendable`, `@shareable`) for the exceptions, so
`Standard` isn't special. The reflection tests `@is_sendable` and
`@is_shareable`, and `E100`, which names the field in the way, with a
fix by kind. `Standard`'s types say what they are, and the sync types'
changing methods take `self: readonly` (the refreshed plan's phase 2).

**Done** (2026-12-22). `docs/threads-plan.md`'s phase 2 says what was
built. What changed from the refreshed plan:

- `Shared[T]` asks `T` for a constant, `IS_SYNCHRONIZED`, not for its
  own `@shareable` hook: `List` needs that hook for its `unsafe ref`, so
  the plan's rule would have let `Shared[List[Int]]` through. 9.11
  removes the constant.
- `Writer` and `Reader` are not sendable: they borrow their targets.
- A hook's reason in the error is its own `///`, so the compiler names no
  library type.
- `@exclusive` waits for 9.6, which gives it its meaning (since
  2026-12-22 it is no hook but `exclusive scoped structure`).

Nothing requires either property yet, so no program changes: 9.6's
`Thread.start` is the first to ask.

### 9.6 `Standard.Threads` (M) [threads phase 3, friction 25]

- `Thread[T].start(job)`, `join`, `detach` and `try_start` with options;
  dropping an unjoined `Thread` joins it. `sleep`,
  `available_parallelism` and `current_id`.
- `ScopedThread[T]` and `@exclusive` (the refreshed plan's decisions 5
  and 6).
- The book's chapter 16 is written again over `Thread[Job].start`.
  Today it teaches `Os.spawn`, a `ref unknown` and its warnings.

**Done** (2026-12-22). As planned, with two groups beside it:
`ThreadGroup[T]` and `ScopedThreadGroup[T]`, since a scoped handle cannot
go in a `List` and a loop has to start threads somewhere. The `@exclusive`
rule is `E101` (`lilac-typeck/src/places/loans.rs`): it follows field
paths, aliases, views and `ref` parameters, and `tests/loans.rs` holds its
cases. `docs/threads-plan.md` lists what differs from the plan. Globals
stay unchecked until its phase 6.

### 9.7 Talking between threads (M) [threads phase 4]

`Channel[T]`, the beginner's main tool; `WaitGroup` and `Barrier`;
`Once` and `Lazy[T]`; and atomics for every integer width. Chapter 16
gets a channel.

**Done** (2026-12-22). As planned; `docs/threads-plan.md` lists the small
differences. A global `Lazy` needed the constant evaluator to follow a
function's or a global's address through a `=>` function's parameter,
which it now does.

### 9.8 Proof: a Waffle-shaped program (S)

Workers load assets, with an arena each, and share them. The main
thread looks them up by `String`, and a render pass is left early. If
it shows workers waiting on `GeneralAllocator`'s one lock, per-thread
caches of its size classes come next.

**Done** (2026-12-22). `examples/assets` is the program, and
`bench/threads` the measurement. The one lock was a wall: with 16 threads
an allocation took 2,400 ns against 38 on one, and loading 512 text
assets went from 730 ms on one thread to 330 on four and back up to 400 on
sixteen. `GeneralAllocator` now has 16 shards, each with a lock, rather than
per-thread caches, which would need 9.14's thread-locals. On the same
machine 16 threads load the assets in under 60 ms, and one thread is as
fast as before.

What else it found:

- **A deadlock beginners will write.** A `Thread` declared after the sender
  it receives from is joined before that sender drops, so both wait
  forever. No design rules it out (any thread may hold a sender), so a
  Debug build now panics when every thread has waited for another for two
  seconds, as Go does (`lib/Standard/Os/deadlock.lilac`). It is off in a
  program with an `export`, through which a thread it did not start could
  come and end a wait (`@builtin.Build.export_count`), so in Waffle too,
  while SDL_mixer's bindings bring theirs.
- **`E080` for a borrow nobody keeps.** `pass.draw(ref mesh.read())` is
  refused when `mesh` is declared after `pass`, since `draw` might store
  it. 9.10's summaries should say that it does not.
- `String.lines` and `split` have no form that takes an allocator, so a
  parser's scratch strings cannot come from its arena.

### 9.9 Every reference is tracked (L) [memory safety 2]

9.6 found a hole this step has to close: a call given a `ref` *parameter*
or `ref` local of a scoped type may store its other arguments there, and
`E080` does not see it (`set: function (self, view: MemoryView[Int])`
called on a `v: ref Keep` with a view of a local list). `E101`'s
`Pass::keepers` closes it for exclusive values only.

Rule 2. `ref` and `readonly` locals and outs get sources, like scoped
locals: a method's reference points into its receiver, and a function's
into its reference parameters. `lent` and `E084` retire (`lent` stays a
while, as an alias with a fix), and a borrow ends at its last use
instead of at the end of its scope.

**Part 1 done** (2026-12-22): every `ref` and `readonly` local, out and
capture is tracked, and one that outlives its value is `E080`, returned from
a function or left behind by a block. Nothing in `Standard`, Waffle or the
games was refused but `Random.pick`, whose result is the list's: a method's
out of its own type parameter may point into its other arguments.

**Parts 2 and 3 done** (2026-12-22), together, since the first without the
second refused good code:

- `lent` and `E084` retired. `lent T` reads as `ref T`, and the editor offers
  the change. The bare `self` and `self: ref T` are one thing.
- A borrow ends at the last use of what holds it (`E079`). An implicit move
  marks its holders, and using a marked one is the error. A `ref` stored in
  a global or given to C counts as kept.
- The plan had a call keep nothing but what it hands back as a reference. A
  *handle* counts too (`file.writer()`): a value holding an address that no
  hook manages. Otherwise dropping `lent` would have lost the check on every
  writer, reader and allocator.
- One call taking both `ref a` and `a` moved is `E079`; it was missed.

Moved to 9.10: the stored-view hole above. Telling `writer.write(ref text)`,
which keeps nothing, from `keep.set(ref text)` takes its summaries. So does
an owner that keeps an `unsafe ref` it was given (`list.add(file.writer())`).

### 9.10 A reference keeps its place (XL) [memory safety 3]

Rule 3. While a reference will still be used, moving or replacing what
it points into is `E099`, except through it. Call summaries (inferred
or declared, as 9.1 decides), the arguments of one call checked against
each other, and the summaries shown on hover. `E079` becomes the move
case, and the book's "A word of warning" becomes "References keep their
place".

**Done** (2026-12-22), as a pass of its own over the checked program
(`stays.rs`). Summaries are inferred per instance; the plan's `List` example
is an error with its message, and nothing in `Standard`, Waffle or the games
was refused. The stored-view hole from 9.9 is closed (`E080`), and
`pass.draw(ref mesh.read())` is accepted, since `draw` stores nothing.
`@move` under a tracked reference is `E099`. It adds about a fifth to the
check of the largest project.

Not covered: globals (9.12), `Shared` aliases (9.11), generics that nothing
instantiates, whose parameters could own anything, and a handle put in a
container (`list.add(file.writer())`), which stays its programmer's promise.

### 9.11 `Shared` checks its accesses, and `Pool` (M) [memory safety 4]

- `Shared` counts its accesses atomically, through access hooks or
  guards as 9.1 decides, and `Weak` goes the same way. A change that
  overlaps another access panics and names the conflict.
- `Pool[T]` and `Handle[T]` (`Standard.Collections`) hand out handles
  with generation numbers. `Pool` needs nothing from the steps before
  it, so it comes forward if Waffle wants it first. **Done**
  (2026-12-22): `lib/Standard/Collections/pool.lilac`, chapter 8 of the
  book.

**Done** (2026-12-22). The hooks are narrower than 9.1 had them. Counting
every `value()` as a change until its last use would panic on
`$"{p.value().x} {p.value().y}"`, so the count is kept only where the
compiler sees that another handle's change could break a reference in use,
and a third hook, `@on_change`, asks before such a change. Most accesses cost
nothing. It is no protection between threads, so `Shared[T]` across threads
still needs a `T` that synchronizes itself, and `IS_SYNCHRONIZED` stays.
`Weak` needs none: its value is reached through `to_shared`. Waffle's and
The Lost Grammar's tests pass unchanged.

Not covered: a reference that a function hands back from inside a `Shared`
(Waffle's `Components.get`), whose access ends with the function.

**Two good programs panicked** (mended 2026-12-31, found by eight threads that asked for the names of one profile). A `Shared[Mutex[T]]` whose
value is replaced through the guard, after a reference into the old value that nobody uses any more, counted that reference, also with
one thread. Now a change asks only for references that are used after it. And a thread that waits for the lock has the `Mutex` in use, so the one
that had the lock couldn't change the value. Behind a lock each thread now counts for itself.

### 9.12 Globals (M) [memory safety 5]

A reference into a global is tracked like one into a local, and the
summaries say which globals a function may replace.

**Done** (2026-12-22). A global is a root like a local, in every
function's summary, so `grow_numbers()` under `ref NUMBERS.get(0)` is
`E099`, and a reference a function hands back from a global is followed.
Nothing in `Standard`, Waffle or the games was refused (none of the games
has a global).

Not covered: a function value whose type was cast away (the tables of
`Allocator`, `Writer` and `Reader`), a global a running `ScopedThread`
borrows (`E101`), and a global that two threads change.

### 9.13 Handles over local state (M) [memory safety 6]

`Allocator.from`, `Writer.from` and `Reader.from` over a local hide a
stored pointer behind a safe-looking call. Decide per type, with the
uses in `Standard` and Waffle in hand: a safe constructor takes a
global, a stateless type or a `Shared`, and over a local it is
`unsafe_from`, or the handle is scoped. `ArenaAllocator` is settled by
9.2.

**Done** (2026-12-22):

- `Writer`, `Reader`, `BufferedWriter`, `BufferedReader` and `Formatter` are
  scoped structures, so none outlives what it writes to or reads from, and
  none is stored. The buffers are plain structures handed the writer on each
  call (`WriteBuffer`, `ReadBuffer`), which is how standard output and input
  keep theirs in globals.
- `GeneralAllocator` is a handle to its state on its own pages, as
  `ArenaAllocator` is: it may move while lists made from it are alive, and
  dropping it panics while anything it gave out is in use.
  `keep_forever` is for one that lives as long as the program, which the
  runtime's default allocator now is.
- `Allocator.from`, `over` and `from_raw` are `unsafe_from`, `unsafe_over`
  and `unsafe_from_raw`: an allocator has to be stored, so whoever writes one
  answers for where it is.

No game or example changed. A structure that wants a buffered log open keeps
the `File` and makes a writer per use; a type that owns both waits until
something needs it.

### 9.14 Thread-locals and named panics (M) [threads phase 5]

`name: thread_local T = constant`, a thread's name in its panic
message, and `RawMutex`'s Debug thread id kept in a thread-local.

**Done** (2026-12-22):

- `thread_local` globals of any type with nothing to drop (`E102`). A
  reference into one is no constant (`E038`) and is never kept where a
  parameter points (`E080`), since a scoped job outlives its thread.
- On native Linux a thread's mapping is sized by `@linux_tls_size`, a new
  leaf, and the main thread's area by what the program declares.
- `Threads.set_name`, `current_name` and `ThreadOptions.with_name`. The
  message is the runtime's: the optional platform hook `@panic_head` writes
  its start, so the compiler knows nothing of names.
- The thread's id is asked of the system once per thread
  (`Os.current_thread_id`), which `RawMutex`'s Debug check and
  `ReentrantMutex` both use.

Left for 9.15: a `thread_local` lent by `ref` to a scoped thread is a
global two threads change, which nothing checks yet.

### 9.15 Globals across threads (M–L) [memory safety 7, threads phase 6]

A global that code reached from two threads replaces has to be a
`Mutex`, an atomic or a `Lazy`. What each thread's start reaches comes
from the call graph, as for `E031`. Both plans leave it for a design of
its own, and that design also decides what `@entry` may write before
the first thread starts, such as `Heap.default_allocator`.

**Done** (2026-12-22, `docs/thread-globals-plan.md`):

- `E103`: a global that a thread's code uses may not change once a thread
  may run. Setting globals up first needs no lock; the compiler works out
  where setup ends.
- `@starts_thread(entry)` says what a thread runs. `Os.spawn_with` and
  `SDL.Mixer`'s filters say it, so the compiler knows no library.
- `E101` covers a global or `thread_local` lent to a scoped thread, used here
  or by a function called meanwhile.
- `Standard`'s exit hooks had a race, which the check found.
- No game or example needed a change. It adds about 5% to a check of The Lost
  Grammar.

Left out: the arms other builds pick (`Config::check_arms`) are not checked
for it, and nor is a generic nothing uses.

---

## Stage 10: Small steps, fitted in

None of these needs another, and none waits for stage 9. Each goes in
between two of stage 9's steps once Waffle or someone's program asks
for it.

### 10.1 Debug scopes (S) [8.2]

Every variable is in its function's scope, so two locals of one name in
different blocks both show. Each block gets a scope of its own.

**Done** (2026-12-22): each block that holds variables is a lexical block, and
an instruction belongs to the innermost one around it.

### 10.2 Pretty printers (S) [8.2]

`Int` shows as `{data = 9}`. A `.natvis` file (and lldb formatters)
belongs to `Standard`, not the compiler, which knows no library type: a
library's `lilac.toml` names it, and linking puts it in the PDB
(`lld-link /natvis:`).

**Done** (2026-12-22) for Windows, with every type in
`lib/Standard/standard.natvis` checked in WinDbg (Visual Studio reads the
same file, but was not tried). `link.natvis` names a file, a library's or a
project's. The compiler writes one itself for eithers, whose variants it
knows, and types in a PDB are spelled as C++, the only names a `.natvis` can
match. Not done: lldb formatters, since the lldb here cannot run them.

### 10.3 A reloaded library's debug file (S) [8.2]

A DLL names its PDB by its whole path, so a debugger attached to the
host locks the game's own `.pdb`, and the game's next build cannot
write it. Copying the PDB with the copy does not change the name the
DLL holds; a library build may need a PDB named per build. Without a
debugger attached, nothing locks it.

**Done** (2026-12-22): while something keeps `game.pdb` open, the build writes
`game.1.pdb` (or the next free number), which the new DLL names. Later builds
remove those nothing holds.

### 10.4 `@embed_file(path)` (S) [review 5]

A file's bytes as a constant, for shaders and fonts in small programs.
Nothing is cached between builds, so there is nothing to go stale.

**Done** (2026-12-22): a constant `@byte_buffer`, from a path relative to the
source file (`E104` when it cannot be read). The loader reads it.

### 10.5 What calls this? (S–M) [review 5]

A command that prints every path from one function to another, such as
from a game's `draw` to an allocation. The call graph and its
`reached from:` printer exist. It takes the target by name, so the
compiler knows no allocator, and it lists calls through function values
as unknown. A report only, never a promise that a path doesn't allocate.

**Done** (2026-12-22): `lilac calls <from> <to> [<file-or-dir>]`, a tree from
`to` back to `from`. A name may be the end of a path (`List.add`), and stands
for every instance of a generic.

### 10.6 `--timings` says what was slow (S) [review 5]

Instances per generic and code size per function. Worth it when compile
time starts to hurt.

**Done** (2026-12-22): it lists the ten generics with the most code over their
instances and the ten biggest functions, counted in LIR instructions, not
bytes: that is known without reading the object back, for `check` too.

### 10.7 Zeroing in Release (S) [review 4]

Measure big buffers that are written straight after. Do something only
if LLVM leaves the zeroing in.

**Measured** (2026-12-22), nothing to build. LLVM leaves it in for a buffer a
loop fills. Zeroing 64 KB costs about 0.7 µs, and filling it 1.0 µs. In The
Lost Grammar's release build the zeroings of a known size of 1 KB or more
are in setup, rare events and I/O, but for two of 1 KB a frame (about 10 ns
each). A hot path that needs a big
buffer already has two that are not zeroed each time: `Memory[T]`, and one
kept in a structure or global.

### 10.9 Constants have a color of their own (S)

`true`, `false` and other constants look like variables in the editor.

**Done** (2026-12-22): the language server marks a constant `readonly`, and
the VS Code extension (0.12.0) gives it the theme's color for constants. The
grammar names no constant, since `true` is one of `Standard`'s.

### 10.8 Tables for `@test_*` and `@layout_*` (S) [architecture 4.6]

The test and layout intrinsics fold to a table each, in place of a
generated `match`.

**Done** (2026-12-22), in lowering, so typeck still makes the `match` and
every check reads it: any `match` value over a `@bit_native` whose four or
more arms are the constants for 0, 1, 2, … is one bounds check and one read.

---

## Stage 11: CI passes on every system

11.1, one passing run, is still in [the roadmap](roadmap.md).

### 11.2 What that run has to show (S)

**Done** (2026-12-24), by the run of `eaf738ad`. These were written on Windows
and had only been linked for the other systems. Each has a test that runs it:

| What | Where it ran |
|---|---|
| Threads, and `thread_local` globals, in a native program | Linux and macOS |
| Loading, swapping and unloading a shared library | Linux and macOS |
| Waiting on an address (`__ulock_wait2`) | macOS |
| `examples/bare` boots | Linux, in QEMU |
| `examples/ios` starts in the Simulator | macOS |

---

## Stage 12: The compiler favours no operating system

Linux is the only system with intrinsics of its own. Windows and macOS are
reached through ordinary `extern`s in `Standard`. This moves Linux's out,
as assembly functions (6.4 in the finished stages).

What stays in the compiler is what it has to know to write a program at all:
the object format, how the system starts a program, and the main thread's
`thread_local` memory, which has to exist before any Lilac code runs. Every
system has its own version of that.

### 12.1 Unused assembly functions are left out

**Turned down** (2026-12-24). Something other than Lilac code may use one: the
linker enters `examples/bare` at its `boot`, and C or a linker script can name
one too. Dropping what Lilac doesn't call would break those. Keeping them costs a
few dozen bytes in a Linux program, and 40 ms in a build that has any, which is
assembling them once to report mistakes.

### 12.2 System calls (S–M)

**Done** (2026-12-24). `@linux_syscall` is `Os.Linux.system_call`, an assembly
function for x86-64 and one for AArch64. Anywhere else it is a `@compile_error`
that `Standard` words, with the calls that led to it. The two small runtimes in
`tests/libs` have their own.

### 12.3 `thread_local` memory, for any system (M–L)

**Done** (2026-12-24). `@linux_tls_size` and the layout that was hidden inside
`@linux_thread_clone` are `@thread_local_size()` and
`@thread_local_setup(area, bytes)`. The layout is LIR now
(`lilac_ir::runtime::thread_locals`), and a backend writes one function for
it: `@image_header`, the address of the ELF header.

- Where the system lays out a thread's memory, the size is 0 and there is
  nothing to set up. So it is on a machine with no system, where a
  `thread_local` is one global: thread-locals on a system of one's own still
  need the compiler to know how that system's programs are laid out.
- Both processors' layouts were run on 30,528 made-up program headers and
  compared with the ABI's rules written in C.

### 12.4 Starting a thread (M)

**Done** (2026-12-24). `@linux_thread_clone` is `Os.Linux.clone_thread`, an
assembly function per processor. **Not yet run on Linux:** it needs a green CI
run, like the rest of this stage.

### 12.5 Tidy up (S)

**Done** (2026-12-24). `E035` is retired and its page says what replaced it,
`Target::has_syscall` is gone, `SPEC.md` §3 says what an intrinsic is, and
`docs/math-plan.md` plans `cpuid` as an assembly function. `@spin_hint` stays:
each processor has its own instruction for it.

---

## Stage 13: Loose ends

None needs another.

### 13.1 `STDLIB.md` describes what exists (M)

It calls itself "design inventory, not implemented". It lists types that
don't exist (`RwLock`, `Unique`, `Rc`, `Arc`), and its "known language gaps"
were mostly closed long ago. Make it a map of the library as it is, and
move anything still wanted here.

**Done** (2026-12-24). It is a map of every namespace, and a test checks that
it names every public type (`crates/lilac-parse/tests/standard_docs.rs`). What
it still wanted is at the end of stage 14.

### 13.2 Bounds panics say the index and the length (S)

**Done** (2026-12-24). "index out of bounds" is "index 7 is out of bounds: the
length is 5". A runtime with no `@format` for `@bit_native` keeps the old words.

### 13.3 An editor hint for `else break` (S)

**Done** (2026-12-24). An `else break` after a `loop if` is faded, and a quick
fix removes it.

### 13.4 Readable values in lldb (S–M)

On Linux and macOS a debugger still shows `Int` as `{data = 9}`. `Standard`
gets lldb formatters like its `.natvis`. It needs a working lldb, so a Linux
or macOS machine, or CI. Also open `Standard`'s `.natvis` in Visual Studio
once, which has only been tried in WinDbg.

**Done** (2026-12-25), but for the look in Visual Studio. A build with debug
information writes `obj/lilac_<name>.py`, which lldb loads with `command script
import`: it shows the program's eithers, and loads the files libraries name
(`link.lldb`, `Standard`'s is `standard_lldb.py`). It works with a PDB's names and
with DWARF's. Tried live on Windows with the lldb inside Rider; Linux and macOS
run the same test in CI. That test also found that a breakpoint on a local's
line stopped at the start of the function first, with every value still zero.
A function's memory is now set up on its first line.

### 13.5 Globals across threads, everywhere (S–M)

**Done** (2026-12-24). `lilac check` looks for `E103` in each other build that
picks a top-level arm of the project's own. A generic nothing uses needed
nothing: the check starts from what enters the program, so code nothing calls
is never at fault.

### 13.6 `s += x` in a loop (S)

**Done** (2026-12-25), with no new hook. `x += y` hands the operator the value of
`x` itself in place of a copy, wherever `x` is, for all five operators and any
type. So `self.text += line` copies nothing: 20,000 of them onto a field took
4.45 s, and now take 0.18 s.

It copies as before where the operator could see `x` some other way, so no result
changes. `s += s` is found as it runs, by the address. The rest goes by what the
types can hold and by what the operator reaches (`lilac-typeck/src/stays/in_place.rs`,
SPEC "Operators").

### 13.7 Conversions that have to be asked for (M)

**Done** (2026-12-24). The hook is `@cast`. What follows is the design as agreed.

A `@conversion` runs by itself wherever the type is expected, and `as` is
the same thing written out. So a type can't offer a conversion that only
`as` may use. A second hook does that:

```lilac
@cast: function (from: Float64) Float32 => from.to_float32_rounded()

small: Float32 = big as Float32    // runs it
small: Float32 = big               // E043, and the fix adds `as Float32`
```

- `as` looks for a `@conversion`, then a `@cast`. Nothing else looks for a
  `@cast`: not assignments, arguments, operators or `match`.
- It is one step like a `@conversion`, takes its source by value or
  `readonly`, and cannot fail. Declaring both for one pair of types is an
  error.
- `@has_hook(@cast, …)` finds one, like any hook.
- **In `Standard`, `as` goes between any two number types.** Agreed on
  2026-12-24: whoever writes a cast expects to lose something, so each does
  the usual thing:

  | Cast | What it does | The same as |
  |---|---|---|
  | integer to float, or to a narrower float | rounds to the nearest | `to_floatN_rounded` |
  | float to integer | drops the fraction: `3.9` is 3, `-3.9` is -3. Past the ends it gives the nearest end, and NaN gives 0 | `to_intN_truncated` |
  | integer to a narrower one, or one of the other sign | keeps the low bits: 300 as `Uint8` is 44 | `to_intN_wrapping` |

- The methods stay: the long names for code that wants to say what happens,
  and `to_uint8()`, which fails when the number doesn't fit. `E043` on a
  plain assignment offers `as` first, then those.
- A literal that doesn't fit is still an error: `300 as Uint8` is a mistake,
  not a cast of a value.
- **Not** where a value could be invalid rather than inexact: a number to a
  `Scalar` or to an either still goes through the function that can fail.
- **People can find out exactly what a cast does.** The step isn't done
  without all of these:
  - the book's chapter 3 teaches it: the table above, an example of each row
    with its output (which the book's test runs), and when to use a method
    that can fail instead;
  - appendix A has the full table, for looking up: every pair of kinds, the
    ends of each range, NaN, the infinities and `-0.0`;
  - every `@cast` in `Standard` has a `///` doc saying what is lost, with an
    example;
  - hovering `as` in the editor shows the conversion it runs and that doc,
    for your own types too. Today it shows nothing;
  - the `E043` page explains `@conversion` and `@cast` side by side, and
    `SPEC.md` has the rules.
- `@cast` is a working name.

---

## Stage 14: Gaps in `Standard`

### 14.1 Files and folders (M)

List a folder, create, rename and remove one, and ask a file's size and
times. Waffle gets these from SDL today. `docs/io-plan.md` left them for a
plan of their own, so start with a short one.

**Done** (2026-12-24), as `docs/files-plan.md` says. Removing a folder with all
that is in it is left out: done by path it can be tricked into removing
something else.

### 14.2 What kind of character is this? (M)

`is_letter`, `is_digit`, `is_whitespace` and the rest on `Scalar` and
`Character`, `digit_value`, and comparing and searching text without regard
to case (`docs/string-plan.md`, phase 6).

**Done** (2026-12-24). Every scalar is checked against Unicode's own files.

### 14.3 UTF-16 and C strings (M)

A UTF-16 view, `from_utf16`, and `String` to and from C text
(`docs/string-plan.md`, phase 7). `Os.Windows` then converts in one place.

**Done** (2026-12-24). A number out of a string stays `Int.parse(text)`: a
`to_int` beside it would be a second way to say the same.

### 14.4 `RwLock` and `Semaphore` (S–M)

Many readers or one writer, and a counted limit (`docs/mutex-plan.md`, 7).
Each gets a model that tries every interleaving, as the channel has.

**Done** (2026-12-24). A global may now also be built by a `=>` function whose
body is an `if` value, so `Semaphore.new(0)` is an error at compile time.

### 14.5 Work spread over threads (M)

A thread pool, and `parallel_for` over chunks of a list
(`docs/threads-plan.md`, "Later"). Scoped threads exist, so the work may
borrow the list. The pool is an ordinary value that ends its threads when it
drops: nothing to set up or shut down.

**Done** (2026-12-24): `Threads.parallel(ref list).for_each(work)`, and
`for_each_on(pool, work)` on a `ThreadPool`. A million square roots, twenty deep,
took 4.5 ms on 16 threads against 36 ms on one. For ten thousand items a kept
pool pays (0.07 ms against 0.36) and starting threads does not (0.6 ms).

Its tests found two compiler bugs, both fixed. `mutex.lock().value() += 1`
unlocked before it stored, so additions were lost. More widely, a reference into a
temporary outlived it. And a job that borrows, given to a generic that stores it,
could stop the compiler instead of being an error.

### 14.6 Examples in the docs are tested (S–M)

A `lilac` block in a `///` comment is built and run like the book's
listings, with the same tags (`docs/c-interop-plan.md`).

**Done** (2026-12-24), a little differently: the 59 examples are pieces of
programs, so each is compiled inside a small program that has what it uses, and
none is run. Two showed code that no longer compiled.

### 14.7 String speed (M)

`bench/string` first, against Rust and Swift where they are installed, then
only what it shows (`docs/string-plan.md`, phase 8).

**Done** (2026-12-24), with 15.1, since what `bench/string` showed first was not
about strings. Swift isn't installed, so it compares with Rust. In nanoseconds, a
byte of 100 kB of English text unless it says otherwise:

| | Before | After | Rust |
|---|---|---|---|
| `==` and `compare` | 0.20, 0.46 | 0.03 | 0.01 |
| copying through a `Format` | 0.99 | 0.22 | |
| finding text that isn't there | 0.30 | 0.11 | 0.02 |
| walking scalars | 16 | 1.2 | 0.4 |
| `uppercased` | 1.6 | 0.31 | 0.03 |
| `replacing` spaces | 17 | 9 | 1.2 |
| appending a word (each) | 35 | 21 | 1.9 |
| making a long string (each) | 247 | 86 | 42 |
| sorting 100,000 strings (each) | 4,590 | 490 | 77 |

What was behind it, for every program:

- `memcpy` and its like went one byte at a time on Windows and Linux.
- Copying a slice or list ran a loop over elements even when a copy is only
  bytes. `@copies_bits(T)` tells.
- Small structures were copied as one piece right after being written as two,
  which makes a processor wait.
- `<` on strings copied both of them.

Text still compares by its characters, not its bytes, which is part of what is
left. The rest waits for vector instructions (stage 16). Copy-on-write is not
worth it: a copy of a short string allocates nothing.

---

## Stage 15: Speed

15.1 and 15.2 are small and help everyone. The rest makes `sin`, `exp` and
the others as quick as C's while still exactly rounded. Today `Float64.sin`
takes about 300 ns, against 3.5 ns in C. The design is in
[`math-speed-plan.md`](math-speed-plan.md), and the CPU setting in
[`math-plan.md`](math-plan.md), phase 8.

### 15.1 Functions are private to the program (S) [speed 1]

LLVM keeps every call, because it assumes something outside could make it.
Marking functions internal let it inline across the program and made `exp`
40% quicker in a trial.

- Modules are now written in parts at `O0`, which need their functions
  visible to each other. Only a whole module can do this.
- **Measure** Waffle's demo and The Lost Grammar too, and the time a Release
  build takes.

**Done** (2026-12-24), with 14.7. `exp` went from 13 to 7.5 ns and `ln` from 16 to
11. At first the other functions got 15% slower: LLVM had put the big
software multiply-add inside a small, busy function, so that one is now never
inlined. With LLVM's joining of scalar operations (SLP) off as well, every
function is faster, by 14% on average. The demo builds in 8.2 s instead of 9.9 and
is 12% smaller; The Lost Grammar is 20% smaller.

### 15.2 `Float.sin(x)` (S–M) [speed 0]

Agreed on 2026-12-24:

- **`Float` is an alias for `Float64`**, on every target and in every
  project. It is not a setting: a library written for one size could fail to
  compile, or be laid out differently, under the other. Games write `Float32`
  where size matters.
- **What math writes as a function is one of the type's.** `sin(x)` is a new
  value made from `x`, not something `x` has: `Float.sin(x)`,
  `Float.sqrt(x)`, `Float.pow(x, y)`, `Float.atan2(y, x)`.
- **Adjusting a number you have stays a method**, so it reads in a chain:
  `speed.abs().min(limit)`. That is `abs`, `floor`, `round`, `min`, `max`,
  `clamp` and `lerp`, with the questions (`is_nan`) and the conversions.

`math-speed-plan.md`, step 0, has the whole list. It renames about 130 calls
in Waffle and The Lost Grammar, so it is one sitting. The old spelling's
error names the new one.

**Done** (2026-12-24). Integers keep `n.pow(3)`, since their `checked_pow` and
its family are methods too.

### 15.3 Choosing the CPU (M) [math 8]

`build.cpu` and `--cpu=` (`baseline` by default, `native`, or a name), and
`@builtin.Target.Features`, so a library can use an instruction only where
the CPU has it. Needed by 15.7 and stage 16.

**Done** (2026-12-24). It covers x86 and 64-bit Arm; the others build for their
baseline. `lilac check` tries the arms behind a feature both ways. The names and
what each can do come from Clang (`tools/cpu-table/gen.py`).

### 15.4 Shorter polynomials (S–M) [speed 2]

The generator fits minimax polynomials with a certified error. Needed by the
next two.

**Done** (2026-12-24), in `tools/math-reference/minimax.py`.

### 15.5 `Float32`, every function (M) [speed 3]

About 100 times quicker, as quick as C. Each is checked on all 2^32 inputs.
Games use these most, so they come before `Float64`.

**Done** (2026-12-24). Each function's worst error over 3 million inputs is at
least 8 times below the margin it is rounded with; every input was checked once
15.6 made that quick enough.

- Most take 4 to 9 ns, where they took 100 to 3,800. The C library, which does not
  round exactly, takes 2 to 9: it picks code with fused multiply-add while running
  (15.7), and Lilac's baseline cannot.
- `gamma`, `ln_gamma`, `erfc` and `cbrt` are quicker than C's.
- **`@unlikely()`** is new: it marks an arm that seldom runs, so that the slow path
  stays out of the quick one.

### 15.6 `Float64`, one family at a time (L) [speed 4]

Exponentials, logarithms, hyperbolics, trigonometry, inverse trigonometry,
powers and roots, then `erf` and `gamma`. A commit each, within 1.5 times C
on the usual ranges.

**Done** (2026-12-24), all families in one commit, since they share their tables
and pair arithmetic. The target is not met:

- They take 8 to 60 ns on any processor, where they took 125 to 3,800: 10 to 130 times quicker.
- That is 2 to 4 times C for most, and 6 to 11 for `atan`, `asin`, `acos` and
  `log10`. C is off in the last digit now and then, so it needs no pairs, and it
  uses fused multiply-add (15.7). `cbrt`, `gamma` and `ln_gamma` are near C or
  ahead.
- Each function's error was measured over 6 million inputs: at most 2^-63.3, with
  a margin of 2^-62.4. 4,000 fresh rows each agree with the reference.
- `Float32` on every input (15.5) agrees with it, for all 28 functions of one
  number: 25 minutes on 16 cores, `cargo test --release -p lilac-cli --test math
  -- --ignored`.
- **For every program:** a Release build inlines more of the functions that pass a
  small structure. `bench/string` is 10 to 20% faster, for 6% more code and 14%
  more build time.

### 15.7 Fused multiply-add (M) [speed 5]

Used where 15.3 says the CPU has it, with the same results bit for bit.

**Done** (2026-12-24). `Float64`'s functions are 1.5 to 2 times quicker with
`--cpu=native` (`gamma`, `cbrt` and `tan` more), most within 2 to 4 times C.
`x.multiply_add(a, b)`, `floor`, `ceil`, `trunc` and `round_even` are one
instruction there. The tests of numbers run a third time that way.

### 15.8 A setting for fast math (S–M)

**Measured, and not built** (2026-12-24). Rounding a quick result without the
check saves 1 to 2 ns: 10% of a `Float64` function and a quarter of a `Float32`
one. (`erf` would gain more, 26 to 11 ns, since its slow way is very slow.) That is
too little for a setting that changes results. Being as quick as C would take a
second set of functions, less exact by design, and `Float32` is already close.
What follows is the plan it had, in case vectors (16.4) change the answer.

`build.math = "precise"` (the default) or `"fast"`, with a flag and a
constant in `@builtin.Build` for libraries to read. Fast skips the check that
a result is exactly rounded, and the slow path behind it, so the last digit
may differ. Each function's docs give its error in both.

- **After 15.5 and 15.6**, whose quick paths it uses. Until then there is
  nothing to skip to.
- **Measured first, and only built if it is worth it.** `Float32` may be as
  quick as C while exact, and then only `Float64` and vectors gain.
- **It covers the functions of 15.2 only.** `+`, `*` and comparisons never
  change. Letting the compiler rearrange arithmetic, as C's `-ffast-math`
  does, breaks checks for NaN and gives different answers on different
  machines.
- A constant worked out while compiling gives what the program would. A
  shared library and its program have to agree on the setting, so it goes in
  the fingerprint.

---

## Stage 16: Vector instructions

What an intrinsic is for: one operation, and each processor's own
instruction for it. The design is `docs/math-plan.md`, phase 10. A program
that needs 4 lanes runs everywhere, only slower where the CPU lacks them.

### 16.1 `@vector(T, N)` (L)

The type, its layout (the same as C's), how it is passed to C, arithmetic,
comparisons and masks, and loads and stores.

**Done** (2026-12-24), but for passing one to C by value, which is `E028`: C
passes a vector in a register or in memory by the features a file is compiled
with, so there is no one rule to follow. A `ref` crosses.

### 16.2 Moving lanes (M)

Shuffle, select, insert and extract, conversions, and adding a vector up.

**Done** (2026-12-24). A shuffle's lanes are constants after the two vectors:
`@vector_shuffle(a, b, 0, 4, 1, 5)`. The conversions are the scalars'
(`@int_to_float`), and `@vector_reinterpret` reads the same bytes as another
vector. Every operation is compared with the scalar one on generated inputs.

### 16.3 `Standard.Simd` (L)

`Float32x4` and the others, with operators, so a beginner writes `a * b + c`
and never sees an intrinsic.

**Done** (2026-12-25) for `Float32`, `Float64`, `Int32` and `Uint8`, in one
register of 16 bytes and of 32 (`Float32x4`, `Float32x8`); the other widths wait
until something needs them. `WideFloat32` is the one that fills this build's
registers. `load` and `store` take a list's view and check its end, and a
comparison gives a `Mask32x4`, which `select` takes. It is `Standard.Simd`, since
there is no `Standard.Math`. On the way, a literal beside an operand took the
type an overload wants for `==` only; now it does for every operator
(`position * 2.0`). A dot product of two lists of 4,096 `Float32`s takes 0.9 µs
where one number at a time takes 4.3, and 0.5 µs with `--cpu=native`. A program
that uses none of it compiles about 8% slower.

### 16.4 Math on vectors (L)

`sqrt`, `sin`, `exp` and the rest on every lane at once, with the same exact
results, or quicker ones under 15.8's setting. Lanes gain the most from it,
since one that needs the slow path holds up the others.

**Done** (2026-12-25) for the `Float32` vectors: `exp`, `exp2`, `ln`, `sin`, `cos`,
`sin_cos`, `tan`, `asin`, `acos`, `atan`, `atan2` and `pow`, each lane the same bits as
the `Float32` function. `bench/simd every` compared all 4,294,967,296 `Float32`s, and
over a billion pairs for the last two. They are 1.4 to 2 times quicker a number
than one at a time, and 2 to 4 times with `--cpu=native`. They need no table, which
lanes read one by one. The other functions, and those of the `Float64` vectors,
wait until something needs them: `Float64`'s work in pairs of numbers, so lanes
would gain little on a processor with 16-byte registers.


16.5, vectors and matrices for games, is still in [the roadmap](roadmap.md).

### 16.5 Vectors and matrices for games (M) [math 9]

**Done** (2026-12-28). `Standard.Math` has vectors, matrices, `Quaternion`, transforms, shapes
and easing curves, and Waffle and The Lost Grammar use it. The plan is `docs/math-types-plan.md`.

- **What was measured.** `Matrix4 * Matrix4` with `Simd` takes 3 ns instead of 10, with the same
  bits, so it is used there. Vectors stay plain numbers. Building a hello-world from
  nothing takes 3.5% longer, and checking Waffle's editor 1%.
- **The move.** Waffle has only `to_f32`, `to_u32` and `to_i32` left in `Waffle.Math`. Its world's
  `Rect` is `Standard`'s. The interface's, a corner and a size that change apart from each other,
  is `UI.Bounds` now, so that no file meets two `Rect`s. Every picture came out the same.
- **Not done.** Waffle's shader check still refuses matrices, until a shader wants one. The guide
  in `docs/graphics-engine` shows the Waffle of 2026-12-21 and has vectors of its own.

---

## Stage 17: iPhone

Only its desktop half is done. The rest is still in [the roadmap](roadmap.md).

### 17.3 `Mobile` and its desktop backend (S)

**Done** (2026-12-25), with the whole surface of 17.4, 17.5 and 17.6 on the
simulated phone. Their iPhone parts are not written: how the store's and the
notifications' delegates get in before the app has launched has to be tried on
a Mac first. No environment variable picks what the store does (`Store.simulate`
does), and nothing checks the thread while running: `E103` does it while compiling.

Rules of the surface:

- A game names only `Mobile`. Each function matches a constant,
  `BACKEND`, with the desktop backend as the `else`, so a platform with
  no backend runs simulated.
- Everything that answers later answers through `Mobile.poll()`, called
  once a frame. Callbacks only push plain data onto a locked queue. Game
  code never runs inside one.
- Calls come from the main thread. Debug checks it.
- `Mobile.start()` goes in `main` before `SDL.run_app`, because Apple
  wants the notification delegate and purchase observer in place before
  launch finishes.
- What fails at once is `else error: Mobile.Error`. What fails later is
  an event. An option only one platform uses is a field the other
  ignores.

```lilac
main: function () nothing {
    Mobile.start()
    SDL.run_app(ref game)
}

game: function () nothing {
    Mobile.Store.add_product("coins_100", .Consumable)
    Mobile.Store.fetch()
    Mobile.Notifications.request_permission()
    ...
    loop if Mobile.poll() -> event: Mobile.Event {
        match event {
            .Purchased -> purchase: Mobile.Purchase {
                save.grant(purchase.product)    // keep it first,
                Mobile.Store.finish(purchase)   // then tell the store
            }
            ...
        }
    }
}
```

The desktop backend lets a game's store and notification logic run, and
be tested, on a PC. It sells the products the game added at made-up
prices. `Store.simulate(.Succeed | .Cancel | .Fail | .Pending)`, or
`LILAC_MOBILE_STORE=cancel`, picks what the next `buy` does.
`Notifications.pending()` lists what is scheduled. Each service prints
one line unless `Mobile.quiet()`.

**Tests:** `libraries/Mobile/tests` covers the queue, every store outcome
and the notification bookkeeping. `ios_link.rs` links a program using
`Mobile` for the three iOS targets.

---

## Stage 20: Closures

A function written where it is used, with the variables around it:

```lilac
Threads.parallel(ref pixels).for_each(function (pixel) { pixel.light += amount })
names.sort_by(function (a, b) => a.age < b.age)
```

Agreed on 2026-12-24. It is short for what a program writes today: a structure
with a field for each variable the function uses, and a `run`. So nothing goes on
the heap, and a call to one is inlined like any other.

- **The variables are found, never listed.** What the body uses from around it
  is what it captures.
- **Whoever receives it says whether it may borrow.** A parameter or variable
  of type `scoped function (…) …` takes one that borrows its variables. One of
  type `function (…) …` takes one that owns them, each copied or moved by the
  usual rules. `scoped` means what it does before `structure`.
- **`return` leaves the closure**, not the function around it.

### 20.1 A parameter that takes any function (L)

`work: function (item: ref E) nothing`, with no `ref`, takes a plain function, a
closure, or a structure with a `@call` hook. It is generic without saying so: a
copy is compiled for each. Such a type is an error today (`E077`), so nothing
changes meaning. `ref function` stays the address of one plain function.
`Standard`'s `sort_by`, `parallel` and `ThreadPool.start` take these instead of a
structure with a `run`.

**Done** (2026-12-24): SPEC.md §4, "Closures"; `closures.rs` in `lilac-typeck`. `Once.run`
takes one too. `for_each`'s index is a method of its own, `for_each_with_index`.

### 20.2 Closures that borrow (XL)

`function (…) outs => value` or `{ … }` as a value. Parameter types and outs may
be left out where the type expected says them. It is a `scoped` value, so the
checks for `E072`, `E080`, `E099`, `E100`, `E101` and `E103` have to see its
captures as they see a scoped structure's fields. Each gets a test that fails
without it.

**Done** (2026-12-24): a closure *is* a scoped structure, with a field for each variable, so
no check needed changing; `crates/lilac-cli/tests/closures.rs` has the cases.
Also `name: function (…) … { … }` in a function, a closure with a name.

### 20.3 Closures that own what they use (L)

For a job that outlives the function that made it. A value that only moves is
gone afterwards, and using it is `E063`, which names the closure that took it.
The editor shows on hover what a closure borrows and what it takes.

**Done** (2026-12-24). What only borrows (`self`, a `ref`) cannot be kept: `E106`.

### 20.4 Warnings that can be turned off (M)

A closure that owns `total` and says `total += 1` changes its own copy. That can
be meant (a counter kept from call to call), so it is allowed, but it is easy to
mean the other one. It is worth a warning, and the compiler has none today: what
it notices about style goes to the editor as a faded hint.

So first a short plan: which few things deserve a warning, and how a program says
"this one is meant" at the place itself. A build that prints a warning nobody can
silence is worse than none, and so is one that prints many. Until it is done the
editor's hint says it.

**Done** (2026-12-24): `docs/warnings-plan.md`. The rule is that a warning is never wrong, or
the code has a plain way to say "this is meant", so there is nothing to turn off.
`W001`, the only one, is a closure that sets its copy and never reads it. A
counter reads its copy, which is the sign that it is meant.

### 20.5 The book (M)

A chapter after function values, and shorter listings where a structure with a
`run` was only there to be passed on.

**Done** (2026-12-24): in chapter 13 itself, which now starts from closures and leaves
`ref function` for what is stored.

**Left out for now:** a list of different closures, which needs each one on the
heap behind a common shape.

---

## Stage 21: From the language review

An outside review of the book, and the answers to it, are in
[`language-design-feedback.md`](language-design-feedback.md). Its claims were
checked against the compiler on 2026-12-27. Where a step here differs from the
review, the step is what was agreed.

### 21.1 Three mistakes in the book (S)

**Done** (2026-12-27), as written here.

- Chapter 15 ends by saying that a function returning a `ref` to its own local
  compiles. It is `E080`, as chapter 4 shows.
- Chapter 4 says nothing can tell a last-use move from a copy. An `@on_copy`
  that does more than copy can: chapter 15's `Ticket` prints `second is 1`, or
  `2` when `first` is read afterwards. Show both runs side by side in chapter 15,
  and say that a value which must change does so in a method, not in `@on_copy`.
- Chapter 15's list of what copies leaves out a type that holds one that only
  moves, such as a structure with a `Box`.

### 21.2 A view's `next` copies only when asked (S)

**Done** (2026-12-27). `first` and `last` too. The games and both test projects needed no
change.

`MemoryView.next` and `next_back` hand back a `readonly T`, so the loop says
which it wants:

```lilac
loop if view.next() -> line: String            // a copy, as today
loop if view.next() -> line: readonly String   // copies nothing
```

The review asked for a `next_read` beside `next`. This needs no second name.
Tried on 2026-12-27: ten passes over a million strings took 260 ms in place of
630, and Waffle, The Lost Grammar, `tests/standard` and `tests/language` all
check as they are.

- `first` and `last` the same way, if nothing speaks against it.
  `Iterator.next` stays: it makes its values.
- Tests: a line held across the next step, the list changed while one is held
  (`E099`), and a list of what cannot be copied.
- The book's loops over strings read in place, chapters 8, 10 and 12 first.

### 21.3 Overflow checks as a setting (S–M)

**Done** (2026-12-27). `@builtin.Build.overflow_checks`. It covers the shifts and bit
positions of the `BitsN` types too, whose panics were Debug's. Checked arms are
checked with it the other way (`builds.rs`). Waffle's demo in Release, off screen: 0.42 ms
a frame with and without, and no difference in processor time beyond the noise. A
sum over 100,000 `Int32`s: 38 µs with, 4.8 µs without, since it can use no vectors.

`build.overflow-checks` and `--overflow-checks=on|off`: on in Debug and off in
Release unless it says otherwise, as today. `Standard` reads a constant in
`@builtin.Build` in place of the mode.

- It goes in the fingerprint, so a library and its program agree.
- `wrapping_*`, `checked_*`, `saturating_*` and `overflowing_*` never change.
- Tests: Release with checks and Debug without, on the same inputs, and what is
  worked out while compiling (`E085`).
- **Measure** what the checks cost Waffle's demo, and say so in chapter 14.

### 21.4 Requirements that can be named (M)

**Done** (2026-12-27). Two gaps, found by trying the review's `@require`:

- **A test inside a function taught nothing.** `if @is_copyable(T)` guarded the
  code under it, but `if can_copy[T]()` did not. A `=>` function that takes nothing
  now proves at a call what its body proves (`Checker::read_through`).
- **`@has_hook` was too exact for operators**: `function (T, T) Bool` was true of
  `Int`'s `<` and false of `String`'s, which takes `readonly`s. For an operator's
  hook it now answers as the operator would find it. No new test was needed.

Trying it on a function that sorts found two more:

- **What a ruled-out arm calls was still built**: `items.sort()` behind a false
  test reported what `sort` needs, before the author's message. Such an instance now
  waits, and is never built when nothing else asks for it
  (`Checker::request_call`). A type the arm names is still built whole.
- **A test counted only inside its `if`.** It now counts after one that leaves too.

So `@require` was not added. `if not can_sort[T]() { @compile_error("…") }` at the
top of a function is as short, says why in the author's words, and what follows
relies on the test. The editor's hover lists those (`lilac-lsp`'s `requirements.rs`).

### 21.5 `lilac report` (L)

**Done** (2026-12-28). `lilac report matches|unsafe|copies` lists what is in the project,
one line a place, and counts what is in libraries (`--verbose` lists it). Each ends
with what it does not cover. It reads the checked bodies (`lilac-driver/src/report.rs`).
Every copy with a hook that the generated code makes in Waffle's editor, The Lost
Grammar, `examples/assets` and both test projects, 1,172 in all, is in the report. The
editor's hint for copies was left out: nobody has asked for it yet.

One command for what is worth looking at now and then, and is neither an error
nor a warning. It changes no build, and always exits 0 for a program that
compiles.

- **`lilac report matches`**: each `match` statement on an either that leaves
  variants out with no `else`, and which. `else {}` says it is meant. The review
  asked for a warning that is off by default. `docs/warnings-plan.md` has no
  settings for warnings, and this keeps it so.
- **`lilac report unsafe`**: where safety rests on the author: raw memory,
  casts through `ref unknown`, `unsafe ref` fields, addresses of functions found
  while running, and `extern` calls. It says what it does not cover, since an
  empty report proves nothing.
- **`lilac report copies`**: each copy that runs a hook, and each implicit move,
  from what the ownership pass decided. Plain copies are left out: marking every
  `Int` would hide the rest. The editor may show the same as a hint that can be
  turned off.

### 21.6 `.new()` where the type is known (M)

**Done** (2026-12-28), both. `.name(…)` where a type is expected calls that type's own
function, by the rule of `x: Type.name(…)`: one with no `self`, which makes exactly one
of the type. The editor fades a type that a declaration says twice, with a fix that
removes it, and completes the functions after the dot. What was open:

- **A variant and a function of one name** can't be: a type declares a name once.
- **Functions that can fail** are called where any other may be.
- **The expected type reaches** as far as it does for a bare `.Variant`.
- **A local** may be `x: List[Int] = .new()` too. The hint offers the shorter form.

`Standard` said a type twice in 209 places, and does no more. Its generated code is the same.

`names = .new()`, `Player { items = .new() }` and `add(.new())`: a function of the
type that is expected there.

- **Not for a local**, which has `players: List[Player].new()`. About 930 lines in
  `Standard`, the examples and the games write `= List[Player].new()` all the
  same, so an editor hint that shortens it comes first, and may be enough.
- Settle before building: a tag of an either with the same name, functions that
  can fail, and how far into an argument the expected type reaches.

### 21.7 Values as generic arguments, and `Array` (XL)

Arrays on the stack are as useful as lists and were much harder to use: `@array(T, N)` had no
methods. The plan, in five steps, is [`generic-values-plan.md`](generic-values-plan.md).

**Done** (2026-12-28):

- **Any constant may be a generic argument**: `Row[T, N: Int]`, `Logger["net", true]`,
  `Grid[.Rows]`. Inside, it is a constant.
- **`Array[T, N]`** in `Standard`: `List`'s names with no heap, always full of values, and
  a constant index past the end is an error when compiling.
- **Elements with hooks**, such as `Array[String, 3]`, copy and drop one by one.
- **Values in braces**: `Array[Int, 3] { 1, 2, 3 }`, for `List`, `Set` and `Map` too, by a
  type's `@from_values`.
- The book's chapter 8 teaches it, and the examples use it. Waffle and The Lost Grammar
  change when nobody else works on them.

### 21.8 Closures without the word `function` (S)

**Done** (2026-12-27). The parser decides by what follows the `(…)`: a body, or
outs and then a body. Written where it is no argument, a closure with `=>` is told to
start with `function`. The tree is the long form's, so nothing after the parser
changed. `tests/language`'s `closures` has each form.

As an argument of a call, a closure may leave out `function`,
and one with no parameters may leave out the `()` before a block too:

```lilac
pool.start({ sender.send(value) })
parallel(ref lights).for_each((light) { light += amount })
people.sort_by((a, b) => a.age < b.age)
call_twice(() => box.read() + 1)
convert(numbers, (item) result: Bool { result = item > 1 })
```

- **Only the spelling changes**: it is the same closure as the long form, which
  stays. What it may use, keep and change does not.
- **Only directly as an argument.** Elsewhere `(ready) { … }` is a condition and
  its block, so `function` is still written there, and a named closure stays
  `twice: function (x) => x * 2`.
- The parser has to tell `(a + b) * c` from `(a, b) => …` by what follows the
  closing `)`. Settle how a result's name after it is read, and what the error
  says for a closure half typed or written where the short form may not be.
- Then the short form in SPEC, STDLIB, the book, `Standard`'s docs, the editor's
  completion and highlighting, and the layout tool. Tests: each form beside its
  long one, nested ones, and calls whose arguments merely start with `(`.
- **Not taken**: `-> light { … }` (an arrow at the start), parameters inside the
  braces, a hidden `it`, and a block after the call's `)`, which would look like a
  loop whose `return` and `break` do something else.

### 21.9 `release-unsafe` (M)

**Done** (2026-12-27). `@check_failed` is how a library says which of its panics are for
mistakes. It came within a few percent of what the table below says is possible, apart
from text that has to ask for memory. Sorting only looked slower: the list measured was
half in order. In random order it took half the time, and `List.sort` was made quicker
in every mode on the way. Overflow wraps, as in Release.

Agreed 2026-12-27: a mode for someone who is sure of their program and wants all the
speed there is, without turning each check off. It is Release without the runtime
checks: overflow, shifts, indexes, views, `Shared`'s references, arenas' live counts,
`@array_at` and division.

- **What a program writes itself stays**: its `@panic`s, and `else` for what can fail.
  Only a check that guards against a mistake goes, so `Standard` has to say which of
  its panics those are.
- A failed check is then taken as impossible, which the optimizer builds on. The book
  says plainly what that means: a wrong index can change anything.
- `overflow-checks = true` still brings those back. It is a mode of its own in
  `@builtin.Build`, so in the fingerprint too, and any runtime can read it.
- Tests: `tests/standard` and `tests/language` in it, without what tests a check.

Measured with a throwaway compiler that took every panic as impossible, so this is the
most it can give (2026-12-27, against Release):

| What | Overflow checks on | No checks |
|---|---|---|
| Move 20,000 entities | +31% | -15% |
| Flood fill of a 256x256 grid | -4% | -31% |
| 10,000 map lookups | +28% | -10% |
| Sort 20,000 numbers | +12% | +22% |
| Build a text of 5,000 numbers | +20% | -31% |
| `List.get` in a loop | +1% | -70% |
| Make a long string | +8% | -51% |

### 21.10 Overflow checks on in every mode (M)

**Done** (2026-12-27): a program does the same in Debug and in Release,
and `release-unsafe` or `overflow-checks = false` is the way out. The table in 21.9 is what
it costs. Part of that is `Standard`'s own arithmetic on counts and positions,
which cannot overflow. Using `wrapping_*` in the places every list, view and map goes
through was tried on 2026-12-27 and not kept: map lookups went from +30% to +18%, and
the flood fill and the sorts got a little quicker, but reading a list in a tight loop
got a third slower and text no quicker. Most of the cost is in the program's own
arithmetic, so it is the price of the default.

---

## Stage 22: Seeing a change sooner

A change to Waffle's code takes about 5 seconds to build before it can be
seen. **The goal is under 1 second** after a change to one function of a game, in a
Debug build. Nothing was kept between builds until now, since compile times
did not hurt. They do now.

**22.1 to 22.4 are done.** With `check-unused = false`, the editor builds from
nothing in 2.2 seconds, and in 0.07 when nothing changed. Under
`lilac build --watch`, a small edit takes 1.3 seconds from saving the file, or 0.8 when it is inside
functions (22.5). Before them,
Waffle's editor, one Debug build on 2026-12-27 (601 files, 17,360 functions
checked, 4,543 in the program; the release build of the compiler):

| Part | Time |
|---|---|
| Reading, names and conditional items | 0.53 s |
| **Checking** | **2.10 s** |
| Lowering, pruning, and verifying | 0.64 s |
| Machine code and object files, on 8 threads | 1.35 s |
| Linking | 0.19 s |
| **All of it** | **4.9 s** |

The match-3 takes 4.2 s. A compiler built without optimizations takes 19 s for the
same editor, and `Waffle/tools/check.py` picks that one unless `LILAC` names another.

**What must hold in every step:** a build that reuses something gives the same
program and the same errors as one that starts from nothing. A test builds
both ways after each of many edits and compares them. What was kept
is thrown away when the compiler, the target or a setting differs, or when it
cannot be read whole, as after a power cut.

### 22.1 Where checking spends its time (M)

**Done** (2026-12-27). Waffle's editor, one Debug build, the best of several runs in
turn with the compiler from before; the program it writes is the same to the byte:

| | Before | After |
|---|---|---|
| Names and conditional items | 0.29 s | 0.15 s |
| Checking | 1.82 s | 0.85 s |
| The whole build of the editor | 4.5 s | 3.4 s |
| The whole build of the match-3 | 3.8 s | 2.9 s |
| `lilac check` of the editor | 2.9 s | 1.8 s |

What a sampling profile showed, and what was done:

- **Every operator, conversion and f-string hole copied the whole list** of its
  hook's overloads, hundreds long, to find one. They are now found by the
  type of a parameter (`hooks.rs`). This alone was 40% of checking.
- **The reference check built names for errors** it did not report, and copied what
  each callee does at every call.
- **Two passes that ask about each function alone** now share up to 8 threads
  (`parallel.rs`): the reference errors and the constants.
- **The race check walked every function**, and now walks those the program reaches.
- **The names each file sees** were copied as text for every file, twice a build.
  Now files share the text.
- **Tables use a quicker hash** (`lilac_span::hash`).

What is left is spread evenly but for one thing: about 30% of the
main thread's time goes to Windows' memory allocator. A quicker one would be a new
dependency, which was declined.

### 22.2 Checking only what is used, when asked (M)

**Done** (2026-12-27). `check-unused = false` under `[build]`, or
`--check-unused=off`, has `lilac build` leave out what mounted libraries declare and
the program does not use. Checking everything stays the default. The project's own
code is always checked, and `lilac check`, `lilac test` and the editor check
everything whatever the setting says.

With another program running on the machine:

| | On | Off |
|---|---|---|
| Checking the editor | 1.07 s | 0.36 s |
| Lowering and pruning it | 0.56 s | 0.18 s |
| The whole build of the editor | 3.9 s | 2.75 s |
| The whole build of the match-3 | 3.3 s | 2.4 s |

The program is the same either way: `check_unused.rs` compares five, and the
editor and the match-3 were compared by hand. An `assembly` function counts as used, since
a linker script may start the program at one.

### 22.3 Parts that did not change are not written again (M-L)

**Done** (2026-12-27), and with it a build in which nothing changed.
Waffle's editor with `check-unused = false`:

| | Time | Object files written |
|---|---|---|
| From nothing | 2.9 s | 64 of 64 |
| Another text in one function | 1.74 s | 1 |
| Two statements in a file of 1,100 lines | 2.0 s | 6 |
| A kind of `List` nothing had | 2.5 s | 20 |
| A line added atop `list.lilac` | 2.8 s | 51 |
| Nothing changed | 0.07 s | none, and nothing is compiled |

- **A part is known by its LLVM code**, before any pass, and how it is to be written:
  what is in the object can come from nowhere else. An object with the same is
  kept, after a look that the file is whole.
- **Functions go to a part by their source file**, not by size, so an edit moves no
  other function. A part holds only what its functions use, which halved
  the object files. There are up to 64, where there were 8, for the same time.
- **Line numbers are in debug information**, so a line added near the top of a file
  has all of that file's functions written again.
- **A build in which nothing changed** is known by every file and folder the last
  one read, the linker's inputs, the settings and the compiler. Libraries the
  linker finds by itself (`kernel32.lib`) are taken as the system's, unchanged.
- `rebuild.rs` compares every object with a build from nothing, byte for byte,
  after each of ten edits, and after objects and records are spoiled.

### 22.4 A compiler that stays open (L)

**Done** (2026-12-27). `lilac build --watch` builds, and again after each save, until
Ctrl+C. Waffle's editor with `check-unused = false`, another text in one function, from
saving the file to a finished program. The three ran in turn, seven times each:

| | Median | Best |
|---|---|---|
| A build by 22.3's compiler | 1.66 s | 1.65 s |
| A build now | 1.44 s | 1.42 s |
| Under `--watch` | 1.29 s | 1.22 s |

- **Unchanged files are not parsed again** (`ParsedFiles`). Each is still read and its text
  compared, which takes 0.05 s for 600 files and cannot be wrong.
- **Every build gained 0.2 s**: the parser and the resolver share the syntax trees they
  used to copy, and a compiler about to end frees nothing first.
- **It looks for changes by listing folders**, with no dependency and no `unsafe`, for
  about 8% of one core. It notices one after 0.05 s, on average.
- **A mistake does not end it**, in a source or in `lilac.toml`.
- The goal of a second is not reached: 22.5 has the rest.

### 22.5 What did not change is not worked out again (XL)

**The first part is done** (2026-12-27): under `lilac build --watch`, an edit inside functions
has only the edited files' functions checked, whether they are the project's, Waffle's or
`Standard`'s. This took the place of starting with the libraries: it covers an edit
in a library too, and nothing has to be followed from one to the other. An
edit that changes a declaration, or a file with a closure, checks everything.
From saving the file, both watches in turn, seven times each:

| Waffle's editor | 22.4 | Now |
|---|---|---|
| Another text in `main.lilac` | 1.44 s (best 1.35) | 1.15 s (best 1.02) |
| A statement in one of Waffle's files | 1.26 s (best 1.21) | 1.13 s (best 1.02) |

346 random edits, in the editor, Waffle and `Standard`, made what a plain build does each time:
the same objects, or the same errors.

**The second part is done** (2026-12-28): lowering. A part of the program is not
lowered to LLVM when nothing it is made from changed, which a fingerprint of its LIR
and of all that names tells beforehand. Lowering to LIR, and adding the stack
traces, are shared out among threads instead: that is as quick, helps every
build, and leaves nothing to keep right between two. Both compilers in turn, medians:

| Waffle's editor | Before | Now |
|---|---|---|
| Watch: another text in `main.lilac` | 1.14 s | 0.80 s |
| Watch: a statement in one of Waffle's files | 0.98 s | 0.80 s |
| `lilac build` after another text | 1.40 s | 1.09 s |
| `lilac build` from nothing | 2.3 s | 2.3 s |

145 more random edits made what a build from nothing makes.

The timings above are with `check-unused = false`. What is left is for every debug build, not
the watch alone, which is quick enough (decided 2026-12-28). With the settings a project
has by default, Waffle's editor takes 1.9 s after a small edit, 3.0 s from nothing and 1.6 s
to check. **Checking on several threads** is what would help most: it is 0.87 s of every
`build`, `check` and `test`. The passes that only read checked bodies are
done (2026-12-28): ownership and the summaries of `E099` run on several threads, and
`E103` no longer starts over for each function it finds. Medians of seven, on a
busier machine than above:

| Waffle's editor, as its project says | Before | Now |
|---|---|---|
| `lilac build` after another text | 2.37 s | 2.00 s |
| `lilac build` from nothing | 3.40 s | 2.99 s |
| `lilac check` | 2.07 s | 1.63 s |

The bodies themselves are still one thread's: checking one may ask for others (a
generic's instances), so they cannot just be shared out as lowering's are. About 40%
of their time was Windows' memory allocator, so the compiler has its own now
(2026-12-28, `crates/lilac-alloc`). In a run of its own, a build after another text went
from 1.93 s to 1.61 s, one from nothing from 3.09 s to 2.55 s, and `lilac check` from
1.51 s to 1.00 s.

**The bodies stay on one thread** (decided 2026-12-28, by measuring). They are 280 ms of the
765 ms that checking Waffle's editor takes. Sharing them out could save about 180 ms, for a type
table and an order of errors that several threads agree on. The passes after them still did 250 ms
on one thread, and those only read: finding accesses, function values and what `E103` walks.
They are shared out now, with the same findings to the byte on nine projects. Medians of 15:

| The check alone | Before | Now |
|---|---|---|
| Waffle's editor | 661 ms | 535 ms |
| The Lost Grammar | 794 ms | 638 ms |

So 22.5 is done.
Release builds (11.5 s, optimized as one piece) stay as they are: there the
program's speed counts.

---

## Stage 23: Quicker and better tests, and code that updates itself

### 23.1 `lilac test` skips what can't have changed

A test that passed is skipped while nothing it reaches has changed. The summary counts
them, and `--all` runs every test.

| | Tests | Can be skipped | Read the world |
|---|---:|---:|---:|
| The Lost Grammar | 326 | 176 | 150 |
| Waffle | 449 | 246 | 203 |

- **It saves less time than it skips tests.** The 176 take 27 s of the 313 s that The Lost Grammar's tests
  take one by one: its long ones read its pictures and rooms, and a test that reads a file always runs.
- **Each test has a number** made from the program's IR (`lilac-ir/src/test_inputs.rs`): every function,
  global variable, constant and layout it reaches, and all that runs around every test. Moving a
  line changes no number, but for a test that uses `@trace_site`. Making them takes 0.1 s for 13,600 functions.
- **`lilac.toml` says which system calls don't count.** `[test] repeatable` lists functions that give a test
  the same answer every time: in `Standard`, taking memory, writing, ending the program and locks.
  Any other `extern` or `assembly function` makes a test always run. `varying` lists what reads the
  world without calling anything.
- **Starting a thread counts as the world**, since no two runs go alike: 29 of Waffle's tests.
- `lilac test --timings` lists what the tests that always run read.
- **One gap is known.** The function that lists the tests (`Testing.run`) counts by the text of its file, since
  its code changes with each new test. A constant from another file that only it uses would go unseen. It uses none.

### 23.2 Tests with made-up inputs

`Testing.for_any((numbers: List[Int]) { ... })` tries a block with a hundred made-up inputs, from the simplest to larger ones. When one fails, `lilac test` shows
the smallest that fails in the same place, as code to paste into a test. The plan and what others do: `docs/made-up-inputs-plan.md`.

- Any type that can be saved can be made up, with nothing written for it. `for_any_from` is for values that have to fit together.
- The inputs are the same each time. `--seed=N` picks others and `--inputs=N` so many. Such a test is skipped like any other while nothing changed.
- A trap, a stack that ran out and a loop without end (stopped after 20 seconds) are shown with the input too, but no smaller one is looked for.
- 36 planted mistakes are each shown with the input a person would have picked. `tests/standard`'s `Math` uses it, and texts, maps, sorting, JSON and bytes.
- **Found:** `Box == Box` compared addresses. It compares what is in them now.
- **Found on the way:** the check of globals (`E103`) took a function in an arm that a constant rules out for one that runs, and what a thread pool runs for what a thread starts with.

### 23.3 `lilac fix` (S-M)

**Done** (2026-12-29).
`lilac fix` makes every fix the compiler is sure of in the project's own files, and
`--check` shows them.

- **Each fix says whether it is sure.** Sure: a missing `ref` where the type says so, the
  `using` of a name that one namespace has, `object`, `enum` and `lent`, `:` for `=` in a
  structure's fields, `()` for `nothing`, `never` in a function type, and `function` left out of a closure. Not
  sure, and left with their errors: a misspelled name, a lone `}` in an f-string, a name that several namespaces
  have, and what gives something up (`as`, `@move`, `unsafe`, a `ref` that no type asks for).
- **Rounds.** One error hides others, so it compiles again after each round, in memory, and
  writes the files once at the end. While a file doesn't parse only its syntax is
  fixed: what it declares is missing, and a `using` for that would be wrong.
- **It never leaves more errors than there were.** Fixes that do are taken back, and it says so.
- Line endings and a byte-order mark stay. Arms for other systems are fixed too.
- The editor's "Fix All" does one round of the same for a file.
- **Tried on Waffle's sources:** 1,373 mistakes planted in seven folders, some 200 in each.
  1,348 fixes brought back every `ref` and keyword, and five of the folders compiled again at once. The
  other two needed a person to pick between namespaces that share a name, which hid 5 more fixes. What was not
  fixed was a `using` that nothing needed.

**What a library renamed.** A library lists it in its `lilac.toml`, by the release that did it:

```toml
[renamed."0.3"]
"Standard.Io.ByteReader" = "Standard.Io.MemoryReader"
```

- A program that says the old name gets the new one in its error, and that fix is sure. It works for
  namespaces, types, functions, globals and constants, and for what a type has: fields, functions, variants. An
  entry covers what is inside. A name that moved to another namespace gets its `using` as well.
- **The list is looked at before any other guess.** `Bytes.ByteReader` is a new type, so `lilac fix` was sure
  that a program with the old `Io.ByteReader` wanted `using Standard.Bytes`. It didn't.
- **It can't go stale.** `lilac check`, `lilac test` and the editor find an entry whose new name isn't there, or whose
  old one is, in the list of the project or of any library it uses. `lilac build` doesn't, so a library's mistake
  stops no program. Names in another system's arm count.
- **It stays short.** A third release in a list is an error that says to take the oldest out.
- A library's paths start with its own name, whatever it is mounted as. A project can have a list too.
- `Standard` starts with eight entries, for what it renamed since `0.2.0`. The allocators'
  functions that became `unsafe_…` are not among them: no fix writes `unsafe` unasked.
- **What others do** (read on 2026-12-29):
  - [Go](https://go.dev/blog/inliner) keeps the old function, marked `//go:fix inline`, with a call of the new one as its body. That can
    change arguments too, and one kept name is one more to keep. It taught us that a file's `using`s are part of the fix.
  - [Rust](https://doc.rust-lang.org/reference/attributes/diagnostics.html) has only words on `#[deprecated]`; a replacement that `cargo fix` can write is
    [still unstable](https://doc.rust-lang.org/unstable-book/language-features/deprecated-suggestion.html). It once
    [replaced a whole path by its last name](https://github.com/rust-lang/rust/issues/84637). Here only the part that changed is
    written, and there is a test for each way to say a name.
  - [Swift](https://github.com/swiftlang/swift-book/blob/main/TSPL.docc/ReferenceManual/Attributes.md) says it on an alias with the old name, which may be `unavailable`, so that using it is an error with
    the new name. That is what a missing name is here, without the alias.
  - [Kotlin](https://kotlinlang.org/docs/api-guidelines-backward-compatibility.html) goes from a warning to an error to hidden over several releases. Lilac takes a name out at
    once, so the list has to say it.
  - [Dart](https://github.com/flutter/flutter/blob/master/docs/contributing/Data-driven-Fixes.md) is closest: a data file in the library, looked at through the
    file's imports even when the old name is gone. It has no end to its list and doesn't notice an entry that is wrong; its tests do.
  - [Rules mined from pull requests](https://arxiv.org/html/2308.14687v2) went wrong in a third of cases. Among the
    reasons were types they didn't know and arguments that changed. So a name is looked up with its type here, and arguments are left alone.

### 23.4 A test that only reads files is skipped too

A test that passed is skipped while its code and all it looked at outside are as they were. The plan, what others do and each odd case: `docs/files-tests-read-plan.md`.

| | Tests | Skipped before | Skipped now | Every test | A second run |
|---|---:|---:|---:|---:|---:|
| The Lost Grammar | 326 | 176 | 289 | 173 s | 11 s |
| Waffle | 481 | 255 | 297 | 102 s | 118 s, then 60 to 80 s |

- **The times** are of a computer that others used too, so they only say how large the difference is.
- **The program under test says what it looks at**, on standard error, and `lilac test` goes by what the files hold: all that The Lost Grammar's tests read is 11 MB.
- **What counts is what was there before the test began.** So a test that writes a file and reads it again is skipped as well. What it looks at for the first time, just after somebody
  changed it, is only known after one more run: 38 of Waffle's tests.
- **Checked** with 28 edits that could fool it, against a run of every test each time (`tests/files_tests_read.rs`), and in The Lost Grammar with a changed character and a
  changed solid: the four tests that read those ran besides the 37 that always do, and the same five failed as with `--all`.
- **What always runs in Waffle** mostly uses SDL. A library over C can take part with a list of its own in `lilac.toml`.

### 23.5 Libraries over C take part in that

A test that used SDL always ran, though SDL often gives it the same answer each time. Now a library can say what its C code looks at, and `libraries/SDL` does. The plan, the list
and what is left off it: `docs/files-tests-read-plan.md`, "Other libraries".

- **`Testing.tell_look(.Contents, path)`** is all that is new for a library, beside the list `[test] repeatable` that its `lilac.toml` could have before.
- **SDL's list** has its functions for files, memory, errors, streams and pictures in memory, properties, and what only lets something go. Each was looked up in SDL's headers. Time, events, devices, windows,
  sound and the graphics card aren't there, nor what a variable can change.
- **What a program is linked with counts by contents**, shared libraries too: with another `SDL3.dll` in its place every test runs again.
- **Waffle**, on a copy with 514 tests: 208 always ran, and 151 do now, so 363 are skipped and not 306. **The time is about the same**, 77 to 109 s on a computer that others used too, against 59 to 110 s before: 58 of
  those left start SDL with a window or a graphics card, and they are the slow ones.
- **What would help next in Waffle** is on its side: `Io.rename` and `Io.list_folder` for the 10 tests that call SDL's own, past any wrapper.
- **Checked** with 13 edits against a run of every test each time, among them another shared library in the place of the first (`tests/files_tests_read.rs`), and in Waffle with a damaged font: the same 13 tests failed as with `--all`.

### 23.6 A mistake in a function that nothing calls yet is found

`Thread[CountJob].start` with a job that `Standard` refuses was only an error once `main` came to it. `lilac check`, `lilac test` and the editor now say it at once, and that nothing calls the function
yet. `lilac build` and what gets into a program stay as they were.

- **The rule**: a function of the project that nothing names yet counts as called, but a `@compile_error` in its own body is for its callers.
- **What others do.** Zig doesn't look at a function nobody calls, and people complain of that; its reason is code for other systems. Rust reports such errors only in
  `cargo build`, since `cargo check` leaves out the work of finding them; Lilac's check does that work anyway. C++ reports a plain `static_assert(false)` at once, and
  since P2593 one in a template only when that is used. So here a function that only code for another system or an unused generic function names is left alone.
- **Not found**: functions that only call each other, a file checked alone without `--target=` (its default is a machine with no system), and what another build would find (`lilac check --target=…` does).
- **Checked** on Windows, Linux, macOS and iOS over Waffle, its demo and match-3, The Lost Grammar, the examples, the libraries' tests and the tests of `Standard` and the language: nothing was found, and nothing wrongly reported.
- **The cost** is under 1% of the processor time of a check of Waffle or The Lost Grammar, since the search for what is used now copies no names (`tests/uncalled.rs` has the cases).

### 23.7 Environment variables that a test reads count

A test that asked for an environment variable always ran, and so did one whose C code goes by one. Now the variable's value counts, as what is in a file does.
The plan, with what others do: `docs/files-tests-read-plan.md`, "Environment variables".

- **`Process.environment_variable` tells** `lilac test` which one it reads. Nothing has to be listed.
- **`[test.variables]`** in a `lilac.toml` is for what C reads: `SDL_CPU_FEATURE_MASK = ["C.SDL_ConvertSurface"]`. `libraries/SDL` names six variables for eleven functions of pictures and sound in memory, each found in SDL's code.
- **Waffle**, on a copy with 559 tests: 236 always ran, and 224 do now. With `SDL_CPU_FEATURE_MASK=-avx2` the 12 tests of pictures run again, and pass. The plan said about 20: the others
  start SDL, a thread or a clock too, or call `SDL_LoadWAV` and `SDL_SavePNG`, which open a file and tell nobody.
- **What would help next in Waffle** is on its side: `Io.rename`, `Io.list_folder` and SDL's functions with `_IO` for the 16 tests that call SDL's own. Only 4 of them would be skipped then: the others have another reason too.
- **Another processor** has all tests run again, since SDL chooses its way by that.

## Stage 25: Less copying, and the rest of the review

### 25.1 The book and the spec

Appendix A points to the new chapter numbers. Chapters 4, 6 and 19
show where to run the three reports. Chapter 12 shows how to reuse
one string with `read_line`. SPEC §1 covers the obligations of
`@uninitialized()`, including early exits and padding.

### 25.2 Borrowed lines and pieces

`String.view()` borrows the text. `line_view()` and `split_view()`
lend a `StringView` at each step. The owning `lines()` and `split()`
are unchanged. The search in chapter 12 calls `to_string()` only
for matches. In `bench/views` the case-sensitive search over 20,000
lines with 200 matches took 12.46 ms with `lines()` and 10.06 ms
with `line_view()` (best of seven on Windows x86-64, Release).
Both searches start with the file contents in memory.

### 25.3 Sequential iteration

`List` and `Array` lend each element to `for_each`. A readonly walk
uses `view().for_each`. A `Range` passes the integers in order.
In the same benchmark, 100,000 integer updates took 60.8 µs with
an indexed loop and 60.7 µs with `List.for_each`.

### 25.4 Copies and moves in the editor

`lilac.copyHints` turns on inlay hints. They come from the same
findings as `lilac report copies`. The language server tests compare
the positions and messages with and without an explicit move.

### 25.5 A reminder after a release-unsafe build

The last progress line explains the risk of omitted runtime checks.
Quiet and JSON builds omit it.

---

## Stage 26: Memory safety

### 26.1 References lent during calls

A function summary retains the pair of inputs when one changes while
a reference into another is in use. Each call substitutes its arguments
and reports E099 when the two meet. This includes captures, globals,
forwarded calls and a reference read after a callback. Opaque references
and accesses checked by borrowing hooks keep their existing rules.

Waffle's check phase took 640.5 ms before and 639.0 ms after (best of
four runs of `lilac check --timings`, release compiler on Windows x86-64).

### 26.2 A string added to itself

Formatting into an existing string finishes reading the holes before
changing the string. Literal appends and fresh constructors still write
directly. `StringWriter` and buffers over one also protect the source.
A formatted append can now need temporary storage beyond 22 bytes.

Best times in ns per operation, Windows x86-64 Release, `bench/string`:

| Operation | Before | After |
|---|---:|---:|
| Append a word | 22.26 | 18.59 |
| Append a number | 52.16 | 51.95 |
| Make a short string | 28.35 | 35.59 |
| Make a long string | 83.03 | 77.36 |

---

## Stage 27: The review of stage 25

### 27.1 Quicker lines

Both walks call `String.line_break` on valid UTF-8. It skips eight
ordinary ASCII bytes at once and recognizes CRLF as one break. Tests
put every kind of break at different offsets, with accents and emoji.

In three runs of `bench/views` (Windows x86-64 Release, best of seven
per run), the best search over 20,000 lines went from 12.90 to 2.03 ms
for `lines()` and 10.24 to 0.43 ms for `line_view()`. The unrelated
indexed and callback loops both went from 60.8 to 60.5 µs.

### 27.2 Searching without regard to case

Skip standalone ASCII bytes that cannot begin a match. Fall back to
whole characters at non-ASCII starts, including the Kelvin sign, and
at boundaries where another scalar can join the ASCII one.

Best times in ms over three runs of `bench/views`, Windows x86-64 Release.
Folding the query was only a small part of the original cost.

| Operation | Before | After |
|---|---:|---:|
| Compare in place, ignoring case | 11.1211 | 2.2205 |
| Fold owned lines first | 3.9097 | 3.8526 |
| Fold the query 20,000 times | 1.0627 | 1.0456 |
| Case-sensitive, owned | 2.1445 | 2.1392 |
| Case-sensitive, borrowed | 0.4186 | 0.4203 |
| Indexed loop | 0.0598 | 0.0596 |
| Callback loop | 0.0596 | 0.0597 |

### 27.3 Underlines for copies and moves

With `lilac.copyHints` enabled, VS Code draws a solid line for a copy
with a hook, dots for a move and dashes for a possible copy. The
colors are theme settings. Hover includes the explanation and type.
The server answers only for the requested compiled document version.
A null reply leaves the old decorations tracked by the editor.

Checked in VS Code with Dark Modern and Light Modern while editing
above and inside the marked values. The server test checks all three
ranges and hovers against the report and checks an edit and recompile.

### 27.4 Testing the ends of a piece of text

Added `StringView.starts_with`, `ends_with` and `is_empty`. The first
two take a `Format`. Kept `find`, `contains` and `contains_ignoring_case`
on `readonly String`. Gathering a format copies an existing query on
each line. In `bench/views` (Windows x86-64 Release, best of three runs)
that change took the borrowed search from 0.418 to 1.080 ms and the
case-insensitive search from 2.241 to 2.702 ms. The owned comparisons
were 2.197 and 2.129 ms, and 3.973 and 3.882 ms respectively.
Query folding was 1.067 and 1.034 ms. The indexed and callback loops
were 59.5 and 59.6 µs before, 60.4 and 60.3 µs in the experiment.

The final progress line of `release-unsafe` now says that if a skipped
check would fail, anything can happen.

---

## Stage 29: Debug, Release and `Map` are quick

29.3 is on the roadmap.

### 29.1 `Map` with small keys

The four million lookups take 12 ms, from 37 in the same run (47 when first measured), and 8 in Rust. Three things were
slow: a hash made for long text, a key copied for each look, and buckets looked at one by one. The table is
in groups of eight slots now, with a tag of each key in one word. Folly's F14 counts the keys that went past a full group, as
this does, so removing one leaves nothing behind.

Two things didn't help and were left out: Wyhash without its buffer for short text (LLVM removes it already), and
reading the end of a short text as one word.

### 29.2 Debug programs are quicker

| In Debug | Before | After |
|---|---:|---:|
| Walk 13 million bytes | 1,504 ms | 177 ms |
| Look numbers up in a `Map` | 1,117 ms | 310 ms |
| Add 10 million nodes to lists | 1,590 ms | 415 ms |
| Make a million small lists | 1,684 ms | 735 ms |
| The Lost Grammar's tests, built and run | 276 s | 66 s |
| Waffle's editor, built from nothing | 6.7 s | 7.4 s |
| Its objects | 95 MB | 66 MB |

(The `Map` was the one of 29.1 in both.) What was slow, by what it cost:

- **Every value went through memory**, several times for one `+`. `sroa` puts temporaries in registers. Named variables stay in memory, held there
  by an empty line of assembly with their address, so a debugger shows them as before.
- **Each function linked a frame for the stack trace**, a `+` too. One that can only fail links it where it fails.
  The place the frames hang from is found without a call.
- **`List.read` checked its index twice** and went through four functions. It checks once now, and `UnsafeSlice.unsafe_get` does the rest.
- **Places were zeroed just before they were written.** `lilac_ir::written_first` finds those.

The build of the editor takes a ninth longer, a little over the tenth that was the limit. Smaller objects win back some of what the
pass costs. `dse` gained another tenth of the time for a third more of it, and was left out. LLVM's own inliner gained nothing.

### 29.3 Release builds use every core

| | Before | After |
|---|---:|---:|
| Waffle's editor, built in Release | 47 s | 10 s |
| `bench/`, the mean of its times | 1.00 | 0.82 |
| The Lost Grammar's 14 longest tests, in Release | 1.00 | 0.92 |
| Waffle's `speed_tool`, the lines that time the processor | 1.00 | 0.55 to 0.93 |

- **An optimized build is written in up to 16 parts**, one for each 25,000 instructions (`parts/optimized.rs`). A part holds a type's functions
  together, and copies of the small functions of other parts, which LLVM may inline and then drops. A small program is one part, as before, and so is Release-Small,
  since the copies make a program about a fifth larger.
- **Small values travel in registers** (`lower/convention.rs`). Every argument and result went through memory, which LLVM only
  undoes where it sees both ends of a call. Splitting alone made programs 5 to 15% slower; with this they are quicker than before it, split or not.
  Debug programs gained another tenth to a third.
- **A function with two results returns from one place.** LLVM joins several `return`s of a pair into one it can't take apart, and every
  walk over a view kept its flag in memory.
- **The slow ways of the `Float32` functions take a `Float64`**, which let the quick ones widen their argument in place. They
  otherwise wait for the call before them, 2.6 times as long.

The time that is left is mostly LLVM's, on the largest part.

---

## Stage 30: A panic can stay in its thread, and programs can start others

The rest of it is on the roadmap.

### 30.1 A contained thread

`Threads.ContainedThread` is a thread whose panic ends only that thread (`docs/self-host-plan.md`, "A panic that stays in its thread"). `join` gives the job back, or a `PanicReport`
with the message, the thread's name and the trace. Any other panic ends the program, as before. The compiler has no part in it.

- **What it held has an answer.** A `Mutex`, `ReentrantMutex`, `Once` or `Lazy` it held is broken, and so is an `RwLock` it wrote to: taking it panics
  and names the thread. Who waits for the lock, or at a `Condvar` with it, wakes to be told. An `RwLock` it only read, a
  place in a `Semaphore` and standard output are given back, since nothing there is half changed.
- **Threads it started** are told to stop and are waited for, detached ones too. They stop by themselves when they wait, sleep, take a
  lock or allocate; only a long calculation has to ask `is_stopping()`. A panic in one of them is the contained thread's own.
- **`unsafe_start_in_own_memory`** gives it an allocator of its own, all of which goes after a panic.
- **Nothing is paid where it isn't used.** A lock and an allocation read one global more. Only a contained thread keeps a list of what it holds.
- **The allocators never panic with their lock held**, so running out of memory in one thread doesn't break the
  allocator for all.
- **The models found a mistake**: a broken mutex has to wake all who sleep on it, also when its state says that nobody waits. The
  thousand jobs found more, all in threads that are stopped halfway through something others count on.

A thousand jobs with outside locks and a thousand with their own memory, a third of which panic, end well in Debug and in Release
(`tests/contained`). After 3,000 panics of a job with 8 MB and a thread of its own, the program had 2.2 MB, as at its start.

What it can't see: a channel's sender that is lost with a job is never closed, and a `WaitGroup` that waits for it waits on. Both have to be
joined first. A panic in a library that was loaded still ends the program.

### 30.2 What `Standard` lacks for tools

- **`Process.Command` starts another program**, with its arguments as a list and no shell. What it writes is taken while its input
  is written, on one thread, so neither waits for the other for ever. A program that isn't there is an error that says so.
- **A dropped `ChildProcess` ends its program.** `detach` lets it go on.
- **`Process.environment_variable`** gives any variable, and **`ThreadPool.with_options`** takes the stack size.
- A small program starts `lld`, and has the same output, errors and exit code as `lld` alone (`start_program.rs`). Waffle's
  `GameBuild`, which starts the compiler through SDL, worked on a copy with a `Command` in its place.
- **It has run on Windows only.** The programs are linked for all six native targets, and CI runs them on Linux and macOS.

### 30.3 Bytes and JSON

- **`Standard.Bytes`** has `ByteWriter`, `ByteReader` and, over an `Io.Writer`, `ByteStream`. **`Standard.Json`** has the same three, and
  `JsonValue` for JSON whose shape isn't known. The table of what each does with odd input is in the [saving plan](saving-plan.md).
- **Nothing in the input is believed.** A count is checked against the bytes that are left before memory is taken.
- 100,000 damaged inputs of each, from fixed seeds, were an error with a place, or were still right and read back the same. 400,000 more
  JSON texts were taken and refused just as Python's `json` does.
- **Waffle, on a copy:** `Data/binary` went, and `Data/document` and `Models/json` keep only what is Waffle's own. All 458 tests passed.
  `Data/document` can't go whole: its files are lines of `name = "value"` with remarks, not JSON.
- **Speed**, 200,000 records against Rust with `serde_json`, on a computer in use, so roughly: bytes 17 ms to write and 22 ms to read (Rust 11 and 21).
  JSON 260 ms to write and 320 ms to read (Rust 50 and 68), 235 ms as a `JsonValue` (Rust 200). A `Float64` with
  17 digits is a large part of that: writing one takes over half a microsecond, since `Standard` works those out with large integers.
- A number with more than 780 digits before the point was read ten times too large. That is fixed. Floats with few digits are written and read without large integers.

### 30.4 Any type saves itself

- **`Json.save(player)`, `Json.load[Player](text)`, `Bytes.save` and `Bytes.load`**, with nothing to write for a type without private fields. One with
  private fields has the methods `save` and `load`, a line each. How others do it and what came of that is in the [saving plan](saving-plan.md).
- **The compiler** got `@build`, `@variant_count`, `@variant_name` and `@sees_all_fields`, and `@fields` takes eithers and any type of field. It knows no name
  of `Standard`: `tests/language`'s `build_values` does all of it with types of its own.
- **What can't be saved is an error that names the field**: "this is about the field `Player.part`, a `File`". One test for each kind.
- **100,000 damaged saves** never panicked or hung, and took at most twice the memory that the good one needs.
- **Waffle, on a copy:** 2,000 objects with all their parts, with two methods of a line each in `Object`. Bytes took 5 ms to save and 9 ms to load, where its
  hand-written saves take 10 and 12. **The Lost Grammar, on a copy:** a grimoire with its pages came back the same.
- **Speed**: JSON as quick as by hand. Bytes take 1.4 times as long to save and 1.9 times as long to load. 200 types add as much to a build as when they are
  written by hand.
- **Two rules changed for libraries.** A mounted library can't reach what is `private` in the project's root, and doesn't look for names there. A program that had a
  type called `List` didn't build before.

### 30.5 Bytes that survive a change

- **`Archive.save(player)` and `Archive.load[Player](bytes)`**, with nothing to write in a type and nothing to remember: a save is read when fields came, went or
  moved, when a number got wider or a field became an `Optional`. What comes of a change is what comes of it in JSON.
- **What everything is made of stands once in front**, and only values after it, as in Avro. How others do it, and why no numbers for fields are
  needed, is in the [saving plan](saving-plan.md).
- **A new name** is the one thing that needs a line, in the type's `load`: `from.renamed("hitpoints", "health")`. It works for JSON too.
- **As small as bytes:** 9,607,088 bytes for `bench/saving`'s 200,000 records, where `Bytes.save` has 9,607,189. A small save is less than half as large, since
  no names of types are in it. Saving takes 1.2 times as long as `Bytes`, loading 1.15 times, and loading as another type 1.7 times.
- **50,000 damaged archives** never did more than fail. What is passed over takes time for its bytes only, whatever they claim.
- **Fixed.** `Bytes.save` panicked for an either with a `save` of its own.

### 30.6 Floats as text, without large integers

- **The same text and the same numbers, sooner.** Russ Cox's method of January 2026: one exact step for the shortest text, for `fixed` and `scientific`,
  and for reading. What it was chosen from, with links, is in the [math plan](math-plan.md), phase 6.
- **In nanoseconds**: a float of 17 digits is written in 46 (before 837, Rust 57) and read in 31 (before 664, Rust 14); 1.5 in 45 and 24 (before 92 and 73,
  Rust 45 and 8). In a Debug build, 17 digits take 342 and 230 (before 9,651 and 3,874). Reading is still slower than in Rust, mostly for the format that
  `parse` takes: by itself it is 17 against 14.
- **JSON of 200,000 records** (`bench/saving`): 80 ms to write by hand (before 295) and 188 to read (before 341).
- **The table has 840 bytes**, and the script that writes it proves that it is exact enough. A program that prints no float is no larger. One that does is 7 KB
  smaller in Release and 27 KB in Debug, since large integers are only for `fixed` and `scientific`, and one that reads floats is 3 and 14 KB larger.
- **Checked against Rust and `ryu`:** every `Float32` both ways (4.3 billion, 2 minutes on 16 threads), the middles between them, and 300 million other
  floats. The test has the inputs that come nearest to rounding wrong, found by the same search as the proof.

---

## Stage 32: An API for tools that read and change code

The rest of it is on the roadmap.

### 30.7 Waffle on `Standard.Bytes` and `Standard.Json`

`Data/binary` is gone from Waffle. `Data/document` keeps its `name = "value"` lines and their remarks, with values in JSON. Nothing old is kept readable. The Lost
Grammar's spell books changed with it.

### 32.1 The tree of a file (M)

**Done** (2026-12-29). A program can ask for all of a file as a tree: its statements, values and names, with the comments, and with
code that is broken. The compiler's own parser makes it, so there is no second one to teach new syntax.

- **`libraries/Lilac` has it** as `CodeTree` and `Node`: `file.ask_tree()`, or `CodeReader` for code that is in no file.
  `code.ask_public_items("Waffle.Game")` lists what a namespace offers, with its documentation. In C it is `lilac_compiler_read`, and the
  door is at version 2.
- **Every byte is in it.** All 13.8 MB of code here, in Waffle and in The Lost Grammar come back as they were, and so do 3,000
  files damaged at random.
- **A node outlives an edit.** Of 130,000 statements that single random edits should have left alone, 28 were lost and none was taken for
  another one. An undo brings back what was gone. Several edits before the next look can mix some up: 80 of 226,000 after eight.
- **It takes 14 ms after an edit**, and 1.4 MB, for Waffle's largest file (142 KB). A normal build does no
  work for it: `lilac check` of a small program takes 0.42 s with and without.
- **`lilac fmt` lays out by it**, in place of marks that the parser made for it alone. The marks are gone.
- **Waffle's cards read their code with it**, on a copy so far: `Flow/tokens` and `Flow/expression` (940 lines) are gone, for 840 that
  turn the tree into what the cards know. All words of 618 files came out the same, and of 75,355 values 78 differ. About 60 of those
  were looked at. The old reader had each wrong, or neither made sense of it: closures, `\u{…}` in a text, and values inside of a list. A value takes 14 µs, where it took 3.

It has run on Windows only.

### 32.2 What code means (M)

**Done** (2026-12-30). A program can ask what each part of a file is: its type, what a name stands for, what could stand in its
place, where it is used and who changes it. All of it is what the compiler knows anyway.

- **`libraries/Lilac` has it**: `file.ask_meaning()` for all of a file, and `ask_values`, `ask_fits`, `ask_fitting_places`,
  `ask_type_members`, `ask_uses` and `ask_flow` for one place. The door is at version 3.
- **An answer says which text it is about.** It comes at once, from the last check. What was written after that isn't known yet,
  and that is said.
- **99.7% of the 246,911 values in Waffle have a type.** The rest are generic code, and what is no value: file names to embed and
  the numbers of variants. A type that isn't known has a reason in plain words.
- **What fits is in an order that was measured.** For every 12th value, 8,628 in Waffle and 3,142 in The Lost Grammar, the list was asked for
  as if it weren't there. The Lost Grammar had no part in finding the order: a variable there comes first in 69% and
  among the first five in 92%, a member in 29% and 73%, a call in 23% and 62%. That is of what the list has at all: 16% of the
  calls and 21% of the members aren't in it.
- **It takes 1 ms, and 99 of 100 questions less than 9 ms**, for 50 answers. The slowest took 107 ms. All places for a dragged value in a
  file are there in 8 ms at most.
- **A check takes about 9% longer with it** (0.4 s of 4.5 for all of Waffle) and 41 MB more, of 1,353. A build keeps nothing.
- **A note leads to its card**: `file.ask_tree_of(text)`, `built.statement_at(line, column)`, `tree.same(node)`.
- **Waffle's flow tool has all types from it**, on a copy so far, and a card of a function in another file says that function's own words.

It has run on Windows only.

### 32.3 `lilac fmt` (M)

**Done** (2026-12-29). `lilac fmt` lays out a project's code in one style, with no settings. The
style is that of Waffle's guide and of the script that kept it there.

- **What it does.** One statement on a line, blank lines around blocks and between functions, one
  space or none between tokens, and lines of at most 100 characters: a long call has a line for each part, a long
  condition breaks at its `and`s, a long value goes under its `=>`. Fields on one line have commas, and
  no list has one at its end.
- **What it leaves.** Which calls are on several lines, blank lines between steps, comments, docs and text.
- **It never changes a program.** Each file is read again: the same tokens but for commas, the same comments, the
  same syntax tree, or the file stays as it is. No file here, in Waffle or in The Lost Grammar was refused.
- `--check` is for CI. The editor has "Format Document". A file that a program wrote says so on its first line, which every
  generator here did already, and is left alone.
- **Tried on everything:** the 900 files here, the same with their space scrambled, and 3,000 made-up programs
  come out the same the second time. With `Standard` and its tests laid out, all 864 tests of `tests/standard`
  and `tests/language` passed, in Debug and in Release. In Waffle and The Lost Grammar, which
  were in their script's style, 68 of 194,750 lines changed.
- `Standard` and the examples are not laid out yet: the owner looks at the style first.

### 32.4 Changing code (L)

**Done** (2026-12-30). A program changes code by its nodes: other code in one's place or around it, before or behind it, moving it, taking it
away. The answer is a list of places in the text. Nothing else is written again, to the last space, and one step takes all of it back.

- **`libraries/Lilac` has it**: `file.ask_change(.replace(node, "speed * 2.0"))` and the other edits of `CodeEdit`, `ask_rename`,
  `ask_extract_function`, `ask_extract_variable`, then `code.apply(change)` and `change.reversed()`. The door is at version 4.
- **`code.ask_would_accept(change)`** says which problems the project would have with it. It is a real check, of only the changed functions and what
  they use when no declaration changes.
- **What it can't do it says.** A value gets brackets where it needs them, a new name its `using`. A name that would hide
  another one is refused, and so is a function made of statements that leave a loop.
- **A thousand changes of each of 17 kinds**, made at random in the 125 files of `tests/standard`: each stayed in its place, to the last space, and its way back led back.
  Of the 17,034 the compiler accepted 11,566, 2,175 were refused with a reason and 3,293 had problems, which it named. A random value in another one's place seldom fits.
- **What was accepted compiles.** 1,763 accepted changes of `tests/standard`, The Lost Grammar and Waffle were made, and each project checked as a whole: none was wrong.
- **How quick.** An edit takes 0.8 ms, and 99 of 100 less than 10. `ask_would_accept` took 0.1 to 1.4 s on average, by the kind of change, on a computer that was
  busy. A rename takes the longest, since it changes declarations.
- **VS Code** has "Make a function of this", "Give this a name" and "Turn this `if` around". The first two are only worked out when somebody picks them.
- **What the random changes found in the compiler and the editor:** a variant in the arms of a `match` was no use of it, so a rename in VS Code left it out and broke the
  code. `self` and `@from_values` could be renamed. A closure that was the first to use a type ended a build with `check-unused = false`. The type of a
  call that is all of an `if`'s condition wasn't known.
- **What it can't see:** when only functions change, a caller that keeps a reference which the function now breaks, and a thread that another function started. The check
  after the change finds both.

It has run on Windows only.

### 32.10 What Waffle's move onto 32.4 found (M)

**Done** (2026-12-30). Two mistakes in changes, the memory of the compiler's library, and the waits while a check ran. The plan is
`docs/code-api-plan.md`, "What the library keeps in memory".

- **Neighbours can go in one change.** Taking away two statements with an empty line between them was refused, since both took that line along. The same went for
  two arguments of a call.
- **A statement that shares its line with a brace stays as it is** when something is put into its block (`if x } else {`, half typed). The whole
  block was written anew.

With Waffle's editor open, 949 files, as the same program asked both versions of the library:

| | Before | Now |
|---|---:|---:|
| Between two checks, after edits | 1.2 to 2.3 GB | 415 MB |
| At most, while the next check runs | 2.8 GB | 1.1 to 1.2 GB |
| `ask_would_accept`, at most | 1.6 to 1.7 GB | 560 MB |
| A check, in seconds of all processors | 18 to 20 | 13 to 15 |
| The longest wait for a small change while a check runs | 0.9 to 1.6 s | 0.04 to 0.18 s |

(Two runs of each by turns, with six checks and about a thousand changes in each, on a computer that others used too.)

- **Most of what it held nobody asked for.** The checked bodies of all functions (369 MB) were kept for lists that were made from them at once, the lists were
  there twice, and lists in trees and bodies had room for four things and held one.
- **A check keeps no code of the program any more**: 661 MB, of which the checks after it need a tenth. `lilac build` makes it as before.
- **Checks share the trees of files that didn't change**, and so do `ask_would_accept` and trying a function.
- **Windows kept what was freed**, up to 1 GB of it, at random. The library asks for it back after each check.
- **The waits were the old check being freed** on the thread that answers. An answer never waited for the check itself: changes are made from the text alone. Now that
  happens on the thread that checks.
- `lilac.copyHints` in VS Code begins a check when it is turned on, since the bodies that it is found in are gone.

The memory was measured on Windows only. The calls that have Linux and macOS give memory back are written and not tried.

### 32.11 No name, and half a line (S)

**Done** (2026-12-31). Two things that Waffle's cards met.

- **A declaration without a name has the mistake itself**, whatever it declares: `: function (a: Int) …`, `: Int = 3`, a field, a variant, a parameter. The mark of the
  function was at the file, and the others were two or three pieces of nothing, of which one took the type for a name. Now each is one node and one error.
- **`get_name()` and `type()` never take a parameter's for its function's.** A closure `(a: Int) Int { … }` was called `a` too.
- **What an `extern` function gives is in `outs()`**, where it was taken for its body.
- **Of a line that several statements or a brace are on, only the statement moves**, with its comments. `if a } else {` leaves `} else {`, as far in as the `if` it ends.
- **Of 50,706 made-up mistakes** (32.8) 244 have fewer errors than before and 5 have one more: 45,995 errors in all, where it was 46,234.
- **A `}` too many right behind a `(` no longer stops the parser** (found by CI's Mac): `a: Int = (})`. It went back one token for the `(` and stood at the brace that it had
  passed over. Now there is one way to go back, and looking ahead sees missing braces as going there does. The tests with made-up code try the same on every system, and other
  code with `LILAC_SEED`.
- **What longer runs with other code found.** In `0 => (b)` above an arm without its pattern, `=> w()`, the two were taken for a closure. And an `if` put into another one with the same
  condition could get the outer one's number: what still begins and ends where it did now counts for more than its words. Over 4,000 made-up programs, eight edits at a time, 805
  numbers went to another statement and 2,288,492 stayed; it was 812.

### 32.5 Trying a function (L)

**Done** (2026-12-30). `file.ask_try(place, List[String] { "4.0", "\"a lamp\"" })` runs a function without a build, and says what it gave, what each
statement made last, how often each went by, and where it stopped. It is for an editor that shows this while somebody types.

- **Nothing outside changes.** `lilac-interpret` runs LIR in memory of its own. It opens no file and starts nothing. What would come from
  outside isn't known, nor is what is worked out from that. A wild address, an endless loop, a stack or a memory without end
  all end the try and nothing else.
- **It agrees with a build.** All 214 tests of `tests/language` pass in it, and 624 of the 773 of `tests/standard`; the others need threads, files or
  the time, or take more than 20 million steps. More than 100,000 operations on numbers of every width match Rust's bit for bit, and 200,000 lanes of vectors the
  operations on one number. All 107 programs of `tests/language` can be tried one by one.
- **Size.** 3,200 lines, and 0.3 MB more in the compiler's library (10.5 to 10.8). `lilac` has none of it.
- **How quick.** A try takes 0.14 s for a small file and 0.4 s for one in Waffle, most of it the compile. The first is 0.2 and 0.8. These are the best of twelve, on a
  computer that was busy. The function itself runs 100 to 500 times slower than compiled in Debug: 150 million steps a second, and at most 50 million of them.
  Since the fix below it is about 90 million.
- **The same on every system.** On Linux and macOS a try took the arguments and the environment for empty, and on Linux a clock for 0: there `@entry` is given
  the first two, and a system call takes the address it writes to as a number. Now none of these is known. The tests compile for all three systems, wherever they run.
- **What can't be tried:** a function that is generic or belongs to a generic type.
- **Waffle's cards.** The functions tried of `Waffle/Audio`, `Waffle/Characters` and `Flow` give what they should. `trying.lilac` knows numbers, texts and
  17 functions of `Standard`; this knows whatever the function calls.
- **Also:** a `List` prints as its elements, as an `Array` does. A question that `libraries/Lilac` drops is taken back, so the compiler
  doesn't answer it.

### 32.6 What a running program made (M)

**Done** (2026-12-29). `build.notes = ["Enemies/bat.lilac"]`, or `--notes=`, has a file say what it does as it runs.

- **`@note`** is called as each function and statement begins, and `@note[T]` with what a statement made. It gets the value
  itself, lent where it lies. It is the one top-level hook that may be generic. The program defines it; `Standard` has none.
- **Nothing the program does changes.** The calls are left out where moves, copies and drops are decided. All 213 tests of
  `tests/language` pass with all of their 132 files noted, in Debug and in Release, and so do 715 of the 716 of
  `tests/standard`. The last has a `@format` that panics on purpose, which it does for `@note` too.
- **Off, it is no code.** Six whole programs, the two test projects among them, are byte for byte what the compiler before this
  made of them, in Debug and in Release.
- **It never notes itself:** nothing is noted on a thread while that runs `@note`.
- **What a function was given** is noted too since 2027-01-02, for Waffle's debugger: each parameter at its name, `self` among them,
  with what is behind a reference.
- **What it costs.** A loop of a million rounds with three statements, 5 million calls, in Release: 0.16 ms without notes, 0.3 ms
  with a `@note` that does nothing, 34 ms with one that counts and keeps the bits, 101 ms with one that writes each value as text. In
  Debug 1.6, 23, 505 and 1,707 ms. How much is kept is up to `@note`: those kept one entry for each line.
- **Size.** `tests/language`, 132 files and 449 types, with a `@note` that does nothing: 1.66 MB to 2.41 in Debug and 0.64 to 0.75 in Release. One
  that writes text: 2.57 and 1.07 MB. A type by itself is 80 bytes in Debug for the empty one and 1,070 for the one with text. In Release it is
  nothing measurable, since the calls are inlined, and each statement counts instead.
- **Waffle's cards without a copy of the script.** On a copy of Waffle a script ran for five frames both ways. Every card had the
  same count and value, and one more had its value: a card behind `=>`, where the copy had no room to say it. 320 lines
  (`noted_code`, `noted_build`) become 60 that say where the cards are.
- **Also:** an `Optional[T]` had a `@format` whatever `T` was, so asking first was no use (`docs/standard-changes.md`).

### 32.8 One mistake is one error (M)

**Done** (2026-12-30). What the parser drops after a mistake is gone from Waffle's cards. Now a mistake costs what it is in.

- **A missing condition** (`if {`, `if a > {`, `loop if {`, `match {`) and **a mistake in an arm** (`1 -> 2`, `1, 2 => z()`, two captures) are one error
  each. The block or the body is read, and so is all behind it.
- **A missing `}`** ends its block where a line is further out than the block's own, so the next function is whole. How far in lines
  begin counts only in a file with more braces of one kind than of the other.
- **Beyond the three cases:** a missing `{`, a brace too many, a wrong header (`f: function (n: Int nothing {`), a missing `=` or `,`, a hole
  in a text that nobody closed.
- **Measured** with 47,278 made-up mistakes, some in every file here (`crates/lilac-parse/tests/mistakes.rs`):

| | before | now |
| --- | --- | --- |
| errors for each mistake | 2.9 | 0.9 |
| mistakes with several errors | 22,744 | 1,881 |
| statements, arms and declarations lost before or behind it | 132,730 | 3,403 |
| what is around it and gone (its `if`, its function) | 30,558 | 8,832 |

  Some mistakes are right programs, so there is less than one error for each. 149 have more errors than before, nearly all of them one, and 610 lose more, mostly one
  thing on the line of the mistake: the parser used to go on in the middle of that line, which was luck when it
  helped and gave many errors when it didn't.
- **How others do it.** [rust-analyzer](https://raw.githubusercontent.com/rust-lang/rust-analyzer/master/crates/parser/src/grammar/expressions/atom.rs)
  reads an arm's body after a wrong pattern, and [its author](https://matklad.github.io/2023/05/21/resilient-ll-parsing-tutorial.html) says which
  tokens to stop at. [Swift](https://raw.githubusercontent.com/swiftlang/swift-syntax/main/Sources/SwiftParser/Parser.swift) looks at
  the indentation of a `}`, but only once its `{` is missing. [rustc](https://doc.rust-lang.org/nightly/nightly-rustc/src/rustc_parse/lexer/diagnostics.rs.html)
  uses indentation only to say which brace it is. [Bridge parsing](https://eelcovisser.org/publications/2009/JongeNKV09.pdf) finds blocks by layout,
  which is what `braces.rs` does.

### 32.9 A node says that it has a mistake (S)

**Done** (2026-12-30). Since 32.8 a function with a broken first line is a function in the tree, and Waffle needed 100 lines that know Lilac's grammar to
see that it isn't whole. Now the tree says so.

- **`node.has_mistake()`** is true where the parser reported something that is in none of the nodes inside: the `if` of `if {`, the call of `x(1`, the
  function of `broken: function ( nothing {`. **`contains_mistake()`** is for one anywhere in it, and **`has_mistake_in_head()`** for one in front of a body.
  The door is at version 5.
- **What shows itself only on a later line** is marked where it is: `program(` has the mistake, though the message is at the `}` below it.
- **What the parser can read has no mark:** `for i in 3 {` is three names, a number and a block, and the checker finds that nobody declared `for`. `x = 1 2` is two
  statements, which is right Lilac.
- **Checked** with the 50,080 made-up mistakes of 32.8: each one that is reported marks a node in the smallest thing that wasn't finished there, and no file
  without errors has a mark.
- **Also:** a character that no code has (`3 # 4`) took the place of the number behind it in the tree.
- **What 32.8 cost:** lexing and parsing `lib` takes about 5% more processor cycles than before it (15 and 25 alternating runs), a few thousandths of a second for
  4 MB. No one place is behind it. The marks add nothing that could be measured.

---

## Stage 33: Profiling

The rest of it is on the roadmap.

### 32.7 Waffle's tools on the compiler's library

Waffle's cards take the tree of a file, its meaning, the live values of a script (`@note`) and what a function gives (`ask_try`) from `lilac_compiler`. Its
interpreter and the changed copies of a project are gone. A guess at types is left, for text that no check has
seen yet. Finished games have none of it. What it found here: one mistake in a file hides much of the code around it from the tree, for
which the parser is being changed.

### 33.1 Parts, frames and numbers

`Standard.Profiling` measures what you name (`docs/profiling-plan.md`). `Profiling.measure("Finding paths")` ends with its block. A `Recording`
gives a report that prints as a table, a timeline, a trace that Chrome's and Perfetto's viewers open, and a profile in Lilac's own
[format](profile-format.md).

- **What it costs** (`bench/profiling`, on a computer that was never idle): 0.5 to 0.8 ns while nobody records. While somebody does, 15 to 30 ns
  on one thread, and 25 to 40 on eight. A thread's outermost part takes 20 to 45, and 30 to 60 on eight. With every core busy with other work all of
  that can double. A name with a hole in it takes 40 to 100, since the text has to be put together.
- **The clock was the hard part.** Windows' own takes 20 to 30 ns, and each part needs two looks. The processor's counter takes 9, and is used where the
  processor says that it is steady.
- **A program without it is no byte larger**: `bench/threads` has the same size as before, section for section, for Windows, Linux and
  macOS, in Debug and Release. One that unloads libraries has a counter more, and up to 80 bytes for its name.
- **Unused assembly of a library is left out of a program now.** It never was, so the clock's few lines would have been in every program, and each build
  would have started a second compiler to check them.
- **When the memory is full** the oldest goes, but the slowest frames stay whole. Every block says which parts are open, so nothing
  that is left becomes wrong.
- **Two mistakes that the tests found.** With one clock scale for each block, a part could end after the one around it. And who looked while threads went from one log to another
  could miss a part's end.
- **It has run on Windows only.** It is linked for all six native targets.

### 33.2 How much memory, and whose

`Profiling.look_at_memory()` says what the process owns, what allocators hold of that and what the program uses, who has the
rest, and why allocators hold more than is used. `recording.memory()` adds each size and type: how much was taken since the recording began, and how much
given back. Both print as tables, and the profile file has them too. An allocator gets a name with `.named("level")`, and one of your own joins with
`Heap.AllocatorListing`.

- **Everything adds up.** What is held is what is used and five reasons. What is in use is what was there before the recording, plus what was taken, less what was given back.
  Each is counted behind the lock that the allocator holds anyway, so it stays true while eight threads go on.
- **Off it costs nothing.** `bench/threads`, `bench/arena` and `bench/list` for Windows in Release are the same machine code as before, instruction for instruction, but for a few
  sizes in it. For macOS the code has the same size. For Linux one function is 6 bytes longer, since its blocks lie in another order. In Debug all are smaller. The only text that
  grew is line numbers in panics that have a digit more.
- **That took a rule in the compiler:** a global that nothing alive writes is its first value, so what stands behind a test of it goes.
- **On**, taking memory and giving it back costs 8 to 24 ns more on one thread and 13 to 48 on eight (`bench/profiling`, two runs on a busy computer). A look takes
  2.4 ms, and 3 to 9 after a million allocations were given back.
- **Tried hard**: a thousand contained threads, a third of which panic, while another thread looked 280 to 1,000 times and added everything up each time. That ran 40 times.
- **It agrees with Windows' own numbers** to within 1%: a test takes 200 MB and asks `Get-Process`. On Linux it asks `pmap`, and on macOS `vmmap`,
  but only CI has those: this ran on Windows only.
- **What it can't say.** An arena made before anybody looked is among "others" until it is used again. The first look at pages asked for directly doesn't
  know those from before. How much room lists keep for later (a list for 1,000 with 3 in it) isn't said: allocators don't know it.

### 33.3 Which function each thread is in

With `samples_per_second = 1000` in the `RecordingOptions`, a thread looks a thousand times a second where all others are, those of C libraries too, and
who called whom. The timeline has the samples, the profile file too, and the report says how long the threads worked in the program and in each library. The library `Profile` has the names of
the functions (33.5).

- **It holds no lock and takes no memory while a thread is stopped.** The stack is copied, the thread goes on, and only then are the calls followed, on the copy.
- **It is right.** A program whose four functions take 10, 20, 30 and 40 of 100 is measured within 2 of them in Debug and Release: 8.5, 21.0, 31.1 and 39.3 in Debug, 9.6, 18.7, 31.2 and 40.5 in Release, while the computer was busy with much else.
- **It never hangs.** Eight threads allocated and locked for ten minutes while they were sampled, in Debug and in Release: 3.5 million stops in Debug and 0.7 million in Release. In 116 and 129 cases a thread didn't answer, and the look went on without it.
- **A full computer** made it wrong at first: with more busy threads than cores a stop took 13 ms, and a program 18 times as long. Now a stop takes about 20 µs at any load, no thread loses more than 2 of 100 of its time, and it takes no turns from other programs.
  On 4 cores with 8 other busy threads there were 446 samples in 30 s before, and 12,252 in 15 s after, with 9.9, 19.4, 30.6 and 40.2 of 100 where 10, 20, 30 and 40 are right.
- **What it costs.** Stopping a thread, copying and letting it go took 14 µs. A program that doesn't record is the same machine code as before in Release (`bench/threads`, `bench/arena` and `bench/string`, for
  three systems). On Windows up to 512 bytes were added to every program, since the backend's own functions now say how to find their caller.
- **Frame pointers are off** unless you build with `--frame-pointers=on`. They cost about 2%: 1.6% by the best of eleven runs, 2.2% by the middle ones, over eight benchmarks, on a busy computer where single rows moved by a fifth both ways. Windows doesn't need them. Elsewhere a sample without them has
  the function alone.
- **A library that was loaded** records with its program now.
- **A mistake of 33.1 that turned up:** while somebody looked at a recording, no memory of it was used again. Quick threads and a slow look made 8.6 GB of a recording that may have 1 MB. Now it
  is twice what was allowed at most, and what is too much goes when the look is over.
- **A mistake that only a Mac showed:** the structure that macOS fills in with the process's memory was 8 bytes too short, so each look at the memory (33.2) wrote over something on the stack. Three tests crashed each time.
- **On a Mac** (Apple M1) the shares are right, but beside other tests they were wrong in 5 of 20 runs: a thread that waits for a processor counted as working. Samples there now go by the time that it really worked. Sampling cost 1.3 of 100, and 5.0 with 16
  busy threads beside it. It now takes fewer samples then, which should make 2. Both changes have yet to run there.
- **On Linux** only CI has run it.
- **What it can't say.** On a computer with more to do than it has cores, a sampled program loses some of its turns. Linux keeps 15 bytes of a thread's name. A stack
  deeper than 256 KiB is cut off. An arena of a library that was loaded isn't in the program's look at the memory.

### 33.4 Who allocates and who waits

A recording can note who allocates (`bytes_per_allocation_sample`) and who waits (`watches_waits`). `recording.allocations()` and `recording.waits()` give the
reports, the profile file has both, and `Profile` names the functions (`AllocationPlaces`, `WaitPlaces`).

- **A planted leak is named.** Of a million allocations in two functions, one of 16 bytes is never given back. The first line is `sell_tickets (planted.lilac:34)`, 16 bytes, `Ticket`.
- **A planted lock is named by who has it.** Six threads wait while one works with the lock for 200 ms: `held in count_the_money (planted.lilac:96), by the cashier: 1.27 s`, of 1.27 s that were waited.
- **Used but empty.** Every allocator gives zeroed memory, so what is still zero at a block's end was never written. The report shows it for each place. A list that was full once isn't found so.
- **What it costs.** A program that never records has the same instructions as before, in Release. A recording that doesn't ask costs what it did: 23.7 and 24.2 ns for an allocation, 94 and 90 with eight
  threads, 3.2 for a lock, before and after, by the best of eight runs in turn. With one allocation in 512 KiB noted an allocation takes 27 ns, where watching the memory alone took 25. Noting each one takes 510 ns, 2,400 with eight threads. While waits are noted a lock
  that is free takes 10 ns in place of 4, since it looks at the processor's counter: 1 of 100 for a thread that takes 1.5 million locks a second. Locks that others wait for cost nothing that shows (within 1.5%, 31 pairs of runs in
  turn, four programs of eight threads and one lock). Threads that do nothing but pass a number back and forth through two channels, one in 0.4 microseconds, take 20% longer. The computer was busy with much else.
- **What isn't there.** A wait that still goes on. Waits for an allocator's own lock, or for a `RawMutex` that stands alone. That a thread was ready and waited for a processor. A lock has no name, only its type and the places that use it. On Linux
  and macOS a program needs `--frame-pointers=on` for the places, and there it was linked and never ran.
- **Old mistakes that turned up:** `PageAllocator`'s and `CAllocator`'s typed functions didn't compile when they were used. On Windows two generic functions of different closures had each other's lines in a debugger, since all closures have one name.

### 33.5 The reader of profiles

The library `Profile`, in Lilac, for viewers and for `lilac profile`. `Symbols.load("game.exe").find(offset)` says which function an address in a program
belongs to, its file and line, and the functions that were inlined there, on any system for any other: it reads a PDB, DWARF 2 to 5 in an ELF or
Mach-O file, also in a universal one for several processors, and the object files that a macOS program names. `SavedProfile.load` reads what a recording saved, `PartTree` adds
its parts up by where they ran, and `Advice` says in sentences what is worth a look, or nothing.

- **It says what LLVM says.** A test links `tests/standard` for Windows, Linux and macOS, in Debug and Release, and compares up to two
  places in every function with `llvm-symbolizer`: about 159,000. Names, inlined functions, files and lines are the same. For a PDB the lines
  are compared with what `llvm-pdbutil` prints of the raw records, since LLVM's own reader gets some wrong in two ways that Windows' reader doesn't.
  C code with DWARF 3, 4 and 5 is compared too: that found that functions left out by the linker were listed.
- **It is quick.** All names of `tests/standard` (9,700 functions) take under 0.2 s with the loading, on each format, while other builds ran. The 126 MB PDB of
  `lilac` itself takes about 0.5 s for 74,000. A profile of 1.8 million parts (58 MB) takes 0.9 s to read.
- **A damaged file is an error.** 48,000 damaged files in one long run, and 1,000 in each run of the test: no panic, and never more memory than 40 times the file and 4 MiB. A
  profile is read with each of its bytes changed, and cut off at every seventh.
- **Samples have names.** `FunctionTimes.of(profile)` says how long the threads worked in each function, by itself and with all it called, and how far
  that may be off: `38.2% ±2.9`. The program whose four functions take 10, 20, 30 and 40 of 100 has them by name: 9.8, 20.0, 29.9 and 40.2 in Release, where the compiler had put the
  loop they share into each, and 10.4, 20.1, 30.5 and 38.8 in Debug. In 50 short runs with about 600 samples all 200 shares were as near as was said (95 of 100 would do), so it says rather too much than
  too little. A profile of 12,000 samples took about 0.1 s with its names.
- **No wrong names.** A program or library of another build is said to be one, and its functions are named by file and place, like those of a library without names. Nothing is
  asked of another computer that a profile names. A native Linux program has no build number, so there only the time says it: a file changed after the profile was written.
- **It reads what it needs, once.** Of a Windows program or library only the head, the list of what helps to debug it and the entry with the `.pdb`'s name are read, since
  graphics drivers have over 100 MB and nothing else of use. `FunctionTimes`, `AllocationPlaces` and `WaitPlaces` share the files that one of them opened (`SavedProfile.names`). Waffle's window had found both.
  Two of its profiles, asked for all three, before and after (the middle of 9 runs): 643 and 246 ms, 47,644 and 483 reads, 373 and 22 MiB read, at most 141 and 47 MiB
  of memory; and one whose own program is gone: 384 and 95 ms, 38,025 and 219 reads, 298 and 5 MiB, at most 113 and 11 MiB. The names now stay in memory as long as the profile does: there 46 MiB in place of 9. Programs for Linux and macOS are still read whole, but once.
- **What isn't there:** Comparing two profiles comes with `lilac profile` (33.6). A share says how sure it is for this run, not whether the next one is the same. Where Windows'
  libraries have no names here, a function of theirs is one row for each place in it. Debug information in
  files of its own (`-gsplit-dwarf`) isn't read, and `scripts/package.sh` doesn't copy the library yet.

**Overloads and closures that were inlined** had each other's lines in a PDB, for debuggers too. CodeView knows an inlined function by its name and its type alone, and
every type said "nothing". So `Int + Int` could be shown at the line of `Int + @bit_native`.

- **What others do.** Clang [makes the number](https://github.com/llvm/llvm-project/blob/llvmorg-18.1.8/llvm/lib/CodeGen/AsmPrinter/CodeViewDebug.cpp)
  of a function from its scope, its name and its type, and each C++ overload has its real type. rustc
  [does the same](https://github.com/rust-lang/rust/blob/master/compiler/rustc_codegen_llvm/src/debuginfo/mod.rs), but an array there is a pointer, since
  [Microsoft's reader ended with a crash](https://github.com/rust-lang/rust/issues/42800) on some.
- **What is here.** Hooks and closures have their real types on Windows, since only those can share a name. A scope for each would have changed the names
  that a debugger shows.
  DWARF has an entry for each function, so it never had the mistake.
- **What it changed**, in a Debug build of The Lost Grammar: 4,550 of 59,354 numbers stood for several functions, now none does. Windows' own reader
  (`dbghelp.dll`) gives another line at 777 of 19,716 places, and the same name at all of them. The PDB is 0.28% larger (2.4% with the types of all
  functions), and the processor time is the same: 46.8 s before and 46.4 s after, the middle of 16 builds each.

### 33.6 `lilac profile`

`lilac profile` builds the program in Release with its names, runs it, and says in words where the time and the memory went. The program needs no change: it records itself, and no other build has anything of that. Two tables:
your own functions, each with what libraries did for it, and all functions. The tool is the first of Lilac's own that is written in Lilac (`tools/profile`, 765 lines). `scripts/package.sh`
builds it and copies the library `Profile`, which `lilac init` writes as a comment. The book's part on where the time goes begins with it (chapter 14).

**`lilac profile --compare`** runs the program that was profiled last and the new one in turn, ten times each, and says "less", "more", "the same" or "not sure", with what the change may be. On a
computer with all cores taken, a program compared with itself had 198.42 and 201.45 ms of work: not sure, from -1.7% to +3.4%. A `split` that became a
`split_view` was found by its work (-10.2%), its length and its memory (-59.3%), and by the function it was in.

Of 60 answers about a program compared with itself, in 30 comparisons, 3 said that something had changed, as many as it announces, and none named a function.

**Who takes memory, what looks like a leak, and who keeps others waiting** are told too, when there is something to say. A function whose memory is still there from each quarter of the time, since it allocated first, looks like a leak; a level that was
loaded once doesn't. Of waits only those for locks and files are told, since a thread that sleeps or waits for work loses nothing. `--compare` has the memory that was taken in all, which is counted and not
estimated: 254.4 MiB twice was "the same, within 0.1%" with six runs. A program that only allocates took 2 to 5% longer for it, eight threads on one lock and one that only computes nothing that shows (21 pairs of runs).
With more than one thread it also says how many cores they had at work and, where the system says it, how long they waited for one, and it counts the page faults (33.9).

**`--build-only`** builds the program and prints its path as the only line on standard output, for whoever starts it themselves: Waffle's window, whose Stop button ends it. With `LILAC_PROFILE` it leaves a profile.

**A program that doesn't end by itself:** `--seconds=` and `--after=`, or Ctrl+C, and the profile is there all the same.

**What came out otherwise than thought.**

- *Samples can't say how long a program worked* when all cores are taken: 174 ms once, 76 ms another time. The system's own count can, so a profile has that now too.
- *To save the profile was a tenth of a short program.* It is made in memory first, and the file comes after.
- *A wait for Ctrl+C by ignoring it is inherited* on Windows by the program that should get it. So `lilac` and the tool each have a function that answers.

**What isn't there:** a list that grows forever and is dropped when `main` ends is no leak at the end, so it only shows as memory at most. Waits for signals and channels aren't told, though a few permits of a `Semaphore` can hold a program up as a lock does; the profile has them. A function whose last act is a call can be missing above it, since optimized code jumps there. Names of functions in Windows' own libraries, which would have to be downloaded.

**A Linux program says which build it is.** `lilac build` asks `lld` for a build id (`--build-id=sha1`, 20 bytes), for shared libraries too, and through a C compiler
with `--libc`. It is made from what the file holds, so building the same code twice still gives the same file. `lld`'s quicker `fast` has 8 bytes,
and a recording keeps 16. A `--link-arg` can ask for another kind. A program for a machine with no OS has none. Before, `Profile` could only go by the time when the program was written.

**Debug information costs an optimized build no speed.** It kept every named variable in memory for the debugger in Release too, which made a program that
searches a text 2.7 times slower (0.53 s instead of 0.20 s) and its code twice as large. Now only a build without optimizations does that. In Release a debugger shows
the variables that the optimizer left.

### 33.7 Live

A program's profile while it runs, for another program or for a panel of its own. `lilac profile --live` draws a table twice a second: what the program does just now and since it began, on how many cores, and with how much
memory. `--live=game` watches one that runs already. For viewers `Profile` has `LiveConnection` and `LiveProfile`, which answers for the whole recording or any stretch of it, again and again.

- **Who may look:** only programs of the same user on the same computer, and only at a program that lets them (`Profiling.allow_live()`), as each does that `lilac profile` built. They can't tell it anything.
- **How late it is:** a tenth of a second at most, when both have a core.
- **What it costs:** nothing is recorded while nobody watches. Then a part costs 28 to 43 ns, as in any recording.
- **A viewer that is slow or dies** keeps nobody waiting. It is told how many records it missed.
- **All parts go by one clock.** A system can let its clock go more than one in a hundred slower or quicker for a while to set it right. So what is summed up stays in ticks of the processor's counter, and the live table is the one that a file of the same bytes gives.
- **One viewer right after another:** the program notices that one has gone when it next sends something, up to a tenth of a second later. The next one waits for that, for five seconds at most, before it says that somebody else watches.
- **Nobody waits for one that stands still:** a second viewer gets that answer though the first one reads nothing. A program that lets one connect and then says nothing for 15 seconds, as in a debugger, is given up with an error of its own. And one that is sent away leaves the file alone that the first one keeps.
- **All that comes was sent before it is named.** A program makes new calls while a look is written, so what names one is taken first and sent last. A viewer that is told of one that it doesn't have says that the stream is damaged.
- **Quick with a long recording:** with 2,160,000 parts, less than 0.1 ms for functions and parts, and 1.4 ms for a stretch with a thousand of them.

**What isn't there:** a program of another user, or on another computer. On macOS it compiles, and nobody has run it there yet. On Linux all of it was run: another user can't even list who may be watched, and what a killed program left behind goes with the next one that lets itself be watched.

### 33.8 What a window asks of a profile

The library's part of Waffle's step. For any stretch of time and any threads: how long the threads worked in each function, a function's slowest lines, who called it and
what it called, and the tree of functions from the outside in and turned round. Each number says how sure it is.

- **Quick enough for a drag**: 12 to 25 ms with 1,000,000 samples, 4 to 7 with 100,000. Names are looked up once.
- **A function that calls itself** counts once wherever it is, and in a tree what is inside a node and its own time are always its total.
- **`Advice` says where**: a line, a moment or a function, so that a click can go there.
- **Checked** against adding up made-up samples one by one, with lines and inlined functions of a real program too.
- **A mistake it found**: a file with a very deep way through one library without names took time by the square of its depth.
- **The main thread is marked**, also where it only waits, and called that when nobody gave it a name.

### 33.9 How much each thread worked

`recording.work()`, and section 17 of a profile: how long each thread had a core, page faults, and how often a thread lost its core, by the system's own count.

- **Each system says another part of it**, and what one doesn't say is none, never 0. Two numbers that exist were left out, since they mean something else (the plan has them).
- **A thread that ended is there**, since it says what it did right before. After 4,096 the others are one sum.
- **Exact to a few hundredths of a millisecond on Windows**: a thread that worked 10 ms had 10.06. Windows' own times said 0.
- **It costs nothing** for a program that never records, and 38 µs and 6 for each thread when somebody looks.
- **The processor's counters** (instructions, cache misses), which were this step, are left out: a normal program gets none on Windows.

### 33.10 Waffle's window (done 2027-01-01)

Waffle's profiler is a viewer for every Lilac program now, `waffle-profiler`, and a panel in its editor, both over `lib/Profile`. It opens a
saved profile, watches a program that runs, keeps the last five recordings, and has what a game wants on top: frames and the graphics card.
It is described in Waffle's `docs/profiler.md`.

### 32.11 Waffle's cards ask for their changes (done 2027-01-01)

The cards change code through `lilac/change` and `lilac/accepts`. A value, a setting or a function gets another name there. One that other files
use keeps its own, and they are named. Scenes find a renamed setting's values by the script's `RENAMED`, which the editor writes.

### A temporary of an arm lasts as long as what borrows it

`print_line(if name == "" then "nobody" else make_name())` read freed memory: the arm made the `String` and a format with its address, dropped the
`String` at its own end, and then called `print_line`. The same went for every view, format or reference that left an arm of a value `if` or `match`
and pointed at something made in there. In a new local it was an error (`E072`), as an argument nobody looked.

- **What others do.** C++ keeps [every temporary to the end of the full expression](https://en.cppreference.com/w/cpp/language/lifetime), those in one side of `?:` too, and
  Clang has a flag for each that says if it is there. Rust drops them [at the end of the arm](https://doc.rust-lang.org/edition-guide/rust-2024/temporary-tail-expr-scope.html),
  which makes this an error of its borrow checker, and needs [`super let`](https://doc.rust-lang.org/unstable-book/language-features/super-let.html) for what `format_args!` and `pin!` make.
- **What is here.** Only those that the arm's value may point into last longer, so that locks and large values are still gone when their arm ends. They drop with the statement, if their arm ran:
  a flag for each, and none where the compiler knows which arm it is. Which ones is decided by the rule that `E080` goes by, so nothing lasts that points at a capture of its arm.
- **A new local may take one too.** `line: Format = if name == "" then "nobody" else make_name()` was `E072`. The choice is now a statement before the local, with a hidden local for each such temporary.
- **Still `E072`:** an existing local or an out set to one, and such a choice in the condition of a value `if` that captures.
- **Three more mistakes** came up. A view into what a scoped temporary owns (`view = make_shelf().view()`, with a list in the shelf) was no error, and pointed at a list that was gone. An arm's capture dropped before the arm's temporaries, so a temporary that reads the capture when it drops read freed memory. And a new local's format whose hole is a
  reference into a temporary (`$"{make_list().get(0)}"`) pointed at a list that was gone.

---

## Stage 24: Collections of things that can't be copied

The plan was `docs/conditional-hooks-plan.md`.

### 24.1 `if` around a hook

`if @is_copyable(T) { @on_copy: ... }` in a type: it has the hook only for the
arguments the condition holds of. The condition has to ask about the type's
parameters, which the plan left open, so that the body can always be checked.

### 24.2 `List`, `Map`, `Set` and `Pool` of anything

Each holds a type that only moves, and drops every value once through growing,
sorting, removing and `for_each` (`tests/standard/src/Collections/move_only`).
Moving a list and using it again names the element that kept it from copying.

---

## Stage 28: What the review of stage 26 found

### 28.1 Adding to a string without a copy

26.2 wrote each format with a hole into a string of its own first, which
allocated past 22 bytes. `String.add` writes past the end of the text now,
which keeps its length and its memory until the holes are read.

Best of three runs in ns for one `text.add(piece)`, Windows x86-64 Release:

| `piece` | Before 26.2 | After 26.2 | Now |
|---:|---:|---:|---:|
| 8 bytes | 23 | 20 | 16 |
| 40 bytes | 38 | 69 | 31 |
| 200 bytes | 89 | 132 | 84 |
| 2000 bytes | 791 | 881 | 768 |

### 28.2 Pairs that last as long as they may

A `KeyValue` or `PoolItem` used after its map or pool changed read freed
memory, since both held `unsafe ref`s. They are scoped now, and their walks
are types of their own (`MapIterator`, `PoolIterator`).

### 28.3 What 26.1 still missed

- **Two captures of one closure**: `call({ names.clear() print_line(first) })`,
  with `first` in `names`, and two fields of a scoped value.
- **A closure's captures were taken for fields of what it captured**, so
  whether an error came depended on the order of the captures.
- **A named function that changes a global** it is called over:
  `NAMES.for_each(ref wipe)`.
- **A `Shared` value changed through another handle** by a function that was
  lent a part of it: that panics now, as it does without the function.

A function value whose type was cast away is still not followed, and one
that changes a `Shared` value counts only by its exact type.

Checking Waffle's editor, the largest project, took 1.13 s before and about
1.1 s after, and no more accesses are counted while it runs.

---

## Stage 31: The compiler is a library

### 31.1 A door to the Rust compiler

`lilac_compiler.dll` (`crates/lilac-c-api`) has seven C functions: open a workspace, give it a message, take an answer, close
it, and three small ones. The messages are the language server's, and it is the same server (`lilac_lsp::workspace`), so an editor
and a program get the same answers. `libraries/Lilac` makes it a few safe types, and `examples/workspace` shows them.

| Checked | `lilac check` | The library, first | After a change | Memory between checks | At most |
|---|---:|---:|---:|---:|---:|
| `examples/workspace/lamp` | 0.3 s | 0.7 s | 0.7 s | 160 MB | 260 MB |
| Waffle's match-3 | 1.7 s | 4.1 s | 4.5 s | 580 MB | 1.3 GB |
| Waffle's editor | 2.8 s | 5.3 s | 5.3 s | 770 MB | 1.8 GB |

(The best of three runs. `lilac check` takes 130 MB, 860 MB and 1.2 GB at most, and gives it back.) The library is 9.6 MB, and has no LLVM.

- **It takes about twice as long as `lilac check`**: 0.2 s of that are the wait for more typing, and the rest is work for questions
  and slower memory. A second check needs the most memory, since the answers of the first stay until it is done.
- **It takes its memory from the system.** The compiler's own allocator would save a fifth of the processor's time, but keep 540 MB
  after the match-3 is closed. This way 25 MB stay.
- **Closing in the middle of a check** ends it and leaves no thread. The passes over the whole program didn't look at the flag that
  cancels, so it took up to 2.2 s. Now the longest stretch without a look is 0.3 s, and giving the memory back comes on top.
- **A file with a syntax error lost all of its `using`s**, so an editor knew nothing in a file while one typed. It keeps those that
  lead somewhere now.
- **Waffle's flow tool uses it** in place of `lilac check`, on a copy so far: what is wrong is on the cards, and the menu of a
  value has what is inside of it and where it is declared. With a mistake planted in the compiler it says so and still answers.

It has run on Windows only.

## Stage 34: A calculation that has no answer says so

`0.0 / 0.0`, `Float.sqrt(-1.0)` or `Float.ln(-1.0)` panics in Debug, where it happens, and says what it was. Before, a NaN came out of it, and what looked wrong
in the end was far from the mistake. [Its plan](nan-checks-plan.md) has the research, the full list and all numbers.

- **Only who makes a NaN is at fault.** One that goes in comes out, so `Float64.NAN`, `parse("nan")` and one from C or a file work as before.
- **What counts is IEEE 754's list** of invalid operations. `1.0 / 0.0` isn't on it and stays infinity.
- **A constant is refused where it's written** (`E085`).
- **The vectors of `Standard.Simd` don't check**, since a program works out all lanes and then picks.
- `build.nan-checks` and `--nan-checks=` turn it on and off, and `@builtin.Build.nan_checks` says so. Release gives NaNs as before, just as quickly.
- **It costs** a game's frame 3 to 7% in Waffle's Debug build, and a loop of nothing but arithmetic up to 1.8 times.
- **Waffle and The Lost Grammar make none** in all of their tests, pictures and trials.

---

## Stage 35: Libraries people look for first

### 35.1 Command line options

`CommandLine.read[Options]()` fills a structure from what the program was told; an `either` of structures is a program with commands
(`docs/command-line-plan.md`: how it looks, each decision, what it costs).

- **The compiler** got `@type_doc`, `@field_doc` and `@variant_doc`, so that the help is what the `///` comments say. A comment is now part of a program that reads
  one, which `lilac build --watch` didn't know. A condition that compares `@variant_count(T)` rules out code for the other kind of type.
- **`tools/profile`** reads its options with it, and the book's search tool does.
- **Not reached:** 38 KiB, which was the goal for what it adds to a program. It is 60 KiB in Release-Small and 78 in Release.

## Generic aliases

`Grid[T, SIZE: Int]: alias Array[Array[T, SIZE], SIZE]` (2027-01-01, asked for while the compiler is written again). It is found out once, as a
signature is, and each use puts its arguments in (`Checker::resolve_alias_use`), so an alias is still only another name. All arguments are
written, `N * 2` can't be worked out in one (`E093`), and messages show the type, never the alias's name.

## Appendix: where each old item went

"Roadmap" means it is still open, in [the roadmap](roadmap.md).

**Architecture review**

| Item | Here |
|---|---|
| 0.1, 0.3; 0.2 | 0.2; 0.3 |
| 1.1; 1.2 | 1.4; 4.3 |
| 2 | 4.1 |
| 3 | 4.2 |
| 4.1–4.5; 4.6 | 4.5; 10.8 |
| 5.1–5.3; 5.4 | 4.6; 4.7 |
| 6 | 6.1 |
| 7.1, 7.2; 7.3 | 6.2; roadmap |
| 8.1, 8.3, 8.4, 8.5; 8.2 | 4.3; roadmap |
| 9.1–9.4; 9.5, 9.6; 9.7 | 4.8; 4.3; 4.4 |
| 10.1, 10.2; 10.3; 10.4, 10.6 | 6.3; 6.5; 6.6 |
| 10.5; 10.7; 10.8 | 6.4; 6.7; roadmap |

**Book friction**

| Item | Here | Item | Here |
|---|---|---|---|
| step 0 | 0.4 | 20 | 5.4 |
| 1 | 2.2 | 21 | 5.6 |
| 2 | 5.1 | 22 | 5.2 |
| 3, 5, 17, 24, 29 | 2.4 | 23 | done; rename in 2.1 |
| 4 | 2.9 | 25 | 9.4 to 9.8 |
| 6 | 2.10 | 26 | done; book in 2.13 |
| 7 | 1.2 | 28 | 2.11 |
| 8 | 2.5; `for` declined | 30 | 2.4, 2.13 |
| 9, 10, 13, 27 | 2.1 | 31 | 5.3 |
| 11 | 5.8 | 32 | 2.12 |
| 12 | 5.7 | 34 | 4.7 |
| 14 | 2.7 | 35 | 2.6 |
| 15 | 2.8 | 36, 38 | done |
| 16 | 2.3 | 37 | declined; its help text in 2.7 |
| 19 | 5.5 | 18 | declined |

**Phone services**

| Phase | Here |
|---|---|
| 0 | 1.1 (C calls), 1.5 (a Mac, `[ios] info`) |
| 1; 2; 3; 4 | 3.1; 3.2; 3.3; 3.4 |
| 5, 6, 7 | roadmap |
| Android | roadmap |

**The review of 2026-12-20**

| Point | Here |
|---|---|
| 2 an index of the plans | 2.14 |
| 3.1 hashing and equality | 1.7. The rest of it was fixed in 1.2 |
| 3.2 thread lifetimes; 3.3 allocators | 9.4; 9.2 |
| 3.4 destruction is a use | 1.6 |
| 3.5 error numbers | a ground rule. The registry it asks for exists |
| 4 float equality | 1.8 |
| 4 uncovered variants as an editor action | already in 5.6 |
| 4 zeroing cost; 5 allocations, embedding, build reports | 10.7; 10.5, 10.4, 10.6 |
| 6 compiler order | already stage 4; its test is now in 4.5 |
| 1 a hint for an out never set | not needed: it is `E065` |
| 4 document zeroed against constructed | already in `SPEC.md`, and reading an empty place is an error |
| 5 layout checks | exists: `@layout_*`, and the C layout tests |
| 5 the same maths on every target | exists: exact results checked bit for bit, and CI runs it on x86-64 and Arm |
| 5 SIMD | `docs/math-plan.md`, phase 10: roadmap |

**Waffle's list** (`../Waffle/docs/roadmap.md`, "What Lilac needs")

| Item | Here |
|---|---|
| 1 shared libraries; 2 a hosted runtime | 7.1; 7.3 |
| 3 debug information; 4 walking fields | 8.1, 8.2 and 10.1 to 10.3; 8.3 |
| 5 compile time | 4.1 is done; 7.4 |
| 6 recovering from a panic; 7 interfaces | stage 8, Not now |
| 8 the scoped-local drop bug | 1.6 |

**The memory-safety plan** (`docs/memory-safety-plan.md`, "Phases")

| Phase | Here |
|---|---|
| 0 allocators and arenas | 9.2 |
| 1 `unsafe ref`; 2 every reference tracked; 3 a reference keeps its place | 9.3; 9.9; 9.10 |
| 4 `Shared` and `Pool`; 5 globals; 6 handles over local state | 9.11; 9.12; 9.13 |
| 7 threads | 9.15 |
| 8 checked builds | roadmap |
| open questions | 9.1 |

**The threads plan** (`docs/threads-plan.md`)

| Phase | Here |
|---|---|
| 1 the foundation | done |
| a refresh first | 9.4 |
| 2 thread safety in types; 3 `Standard.Threads`; 4 channels | 9.5; 9.6; 9.7 |
| 5 thread-locals; 6 globals across threads | 9.14; 9.15 |
