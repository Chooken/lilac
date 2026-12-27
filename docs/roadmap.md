# Lilac roadmap

> Everything still to do, and nothing that is done (last tidied on
> 2026-12-27). [The record of what is finished](roadmap-done.md) has stages
> 0 to 10, 12 to 15 and 20, and the finished steps of 11, 16 and 17. Steps
> keep their numbers when they move there. New stages start at 22.

The goals behind it:

- **A beginner's first programs need no apologies.** The book
  (`docs/book/`) explains nothing away.
- **The compiler favours no library and no operating system.** Someone
  can write another standard library, or an operating system of their own.
- **It is quick where games need it**, without asking a beginner to know
  why.
- **A phone game can be written in Lilac**, and Android can be added later
  without changing games.

## The order

| Stage | What | Needs | Size |
|---|---|---|---|
| 11 | CI passes on every system | one more run | M |
| 21 | From the language review | nothing | L, without 21.7 |
| 16 | Vectors and matrices for games (16.5) | a go-ahead | M |
| 17 | iPhone: notifications and purchases | a Mac and a phone | L |
| 18 | Android | 17's surface | XL |
| 19 | Checked builds | a reason | L |

Sizes (S, M, L, XL) compare steps with each other.

**11 needs only a push.** Code for Linux and macOS is written on Windows, so
CI is what shows it working.

**21 is next**, in the order of its steps. 21.1 and 21.2 are small and help
everyone. 21.8, shorter closures, needs none of the others and may go at any
point. 21.7 waits for a reason.

**16.5** can start on its first six steps at any time. Its last one changes
Waffle and The Lost Grammar. 17 and 18 wait for hardware.

Waffle waits for nothing here.

## Ground rules

- A step is one commit (or a few) that passes the `AGENTS.md` gates, and
  `AGENTS.md` and `SPEC.md` change in the step that changes what they say.
- A bug fix lands with a test that failed before it.
- A step that fixes something the book works around also fixes the book:
  the listing and the prose.
- A change to `Standard` is logged in `docs/standard-changes.md`. One
  that renames or changes a signature also updates `libraries/`,
  `examples/`, Waffle, and the guide's engine
  (`docs/graphics-engine/tools/engine`), which is Waffle's copy.
- Snapshots (`tests/ui/*.lir`, `*.ll`) stay byte-identical except where a
  step says otherwise. A re-bless is its own commit.
- A step that claims a speed-up is measured before and after
  (`lilac check --timings`, release compiler, `Standard` mounted).
- The compiler names no library type, function or convention.
- No new warnings. Optional advice is a faded editor hint.
- A plan never picks an error number. The step that adds the error takes
  the next free one in `lilac_error::codes`.
- An intrinsic is one operation that every processor has its own
  instruction for (arithmetic, atomics, vectors), or something only the
  compiler knows (sizes, layouts, reflection). What belongs to one
  operating system or one processor goes in a library, as an `extern` or
  an assembly function.

---

## Stage 11: CI passes on every system

### 11.1 One passing run (M)

`.github/workflows/ci.yml` has run five times, last on 2026-12-22 at commit
`a40e15b5`, and has never passed. In that run, `cargo test` failed on
Windows, Linux and macOS, and the iOS job failed at "Link for a device".
Formatting and clippy passed.

**Started** (2026-12-24). Of the 42 failures in that run, most came from a few
causes, each fixed since:

- GNU `ld` read the `@` of a hook's symbol as a version, so nothing linked
  through a C compiler on Linux. ELF objects spell it `$` now.
- Native Linux programs in Release lacked `bcmp`, which the optimizer calls.
- `--libc` programs on Linux didn't link C's math library.
- SDL's frameworks for iOS lacked CoreMedia.
- The rest were tests that assumed Windows, this machine's line endings, or a
  quick computer. The two macOS crashes were a test taking memory that macOS
  still used.

CI also names the failing tests on the run's page now, where no sign-in is
needed, and uses actions that run on Node.js 24.

The run of `eaf738ad` passed on Windows, Linux and iOS, with nothing skipped on
the first two. On macOS one test program failed, since it expected the words of
Intel's assembler. That is fixed, and waits for the next run.

The next run also has to show what was written since: starting a thread through
`Os.Linux.clone_thread` (12.4), lldb's values on Linux and macOS (13.4), and
`ObjC`'s tests on a Mac (17.2).

**Done when** one run is green on every job.

### 11.3 `Standard`'s values in Visual Studio (S)

Its `.natvis` has only been tried in WinDbg (13.4). Open a program in Visual
Studio once and look.

## Stage 21: From the language review

An outside review of the book, and the answers to it, are in
[`language-design-feedback.md`](language-design-feedback.md). Its claims were
checked against the compiler on 2026-12-27. Where a step here differs from the
review, the step is what was agreed.

What the review looked at and leaves alone: explicit types on locals, `=>`,
`loop`, a bare `return`, copies of lists that are independent, last-use moves,
and `W001` as the only warning.

### 21.1 Two mistakes in the book (S)

- Chapter 15 ends by saying that a function returning a `ref` to its own local
  compiles. It is `E080`, as chapter 4 shows.
- Chapter 4 says nothing can tell a last-use move from a copy. An `@on_copy`
  that does more than copy can: chapter 15's `Ticket` prints `second is 1`, or
  `2` when `first` is read afterwards. Show both runs side by side in chapter 15,
  and say that a value which must change does so in a method, not in `@on_copy`.
- Chapter 15's list of what copies leaves out a type that holds one that only
  moves, such as a structure with a `Box`.

### 21.2 A view's `next` copies only when asked (S)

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

`build.overflow-checks` and `--overflow-checks=on|off`: on in Debug and off in
Release unless it says otherwise, as today. `Standard` reads a constant in
`@builtin.Build` in place of the mode.

- It goes in the fingerprint, so a library and its program agree.
- `wrapping_*`, `checked_*`, `saturating_*` and `overflowing_*` never change.
- Tests: Release with checks and Debug without, on the same inputs, and what is
  worked out while compiling (`E085`).
- **Measure** what the checks cost Waffle's demo, and say so in chapter 14.

### 21.4 Requirements that can be named (M)

Two gaps, found by trying the review's `@require`:

- **A test inside a function teaches nothing.** `if @is_copyable(T)` guards the
  code under it, but `if can_copy[T]()`, whose `=>` body is that test, does not:
  the error is about the copy, not the message the author wrote. What a `=>`
  function without arguments tests has to count where it is called, through
  another such function too.
- **`@has_hook` is too exact for operators.** `@has_hook(@less_than, function (T,
  T) Bool)` is true for `Int` and false for `String`, whose `<` takes `readonly`s.
  A test is needed that asks whether `a < b` works on a `T`, answered by the
  lookup the operator itself uses.

Then, if it still earns its place, `@require(test)`: short for a
`@compile_error` in the `else`, and what follows it may rely on the test. The
editor's hover on a generic shows what it asks of its `T`: what it says itself,
apart from what its body needs.

### 21.5 `lilac report` (L)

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

`names = .new()`, `Player { items = .new() }` and `add(.new())`: a function of the
type that is expected there.

- **Not for a local**, which has `players: List[Player].new()`. About 930 lines in
  `Standard`, the examples and the games write `= List[Player].new()` all the
  same, so an editor hint that shortens it comes first, and may be enough.
- Settle before building: a tag of an either with the same name, functions that
  can fail, and how far into an argument the expected type reaches.

### 21.7 A number as a generic argument (XL)

`Array[T, N: Int]` in `Standard`, with `get` and `read` like a list, over
`@array(T, N)`. It reaches parsing, inference, symbol names and errors, and the
games and examples use `@array` 26 times in all. `docs/math-types-plan.md` does
without it.

**Starts when** fixed arrays, ring buffers or matrices of any size hurt without it.

### 21.8 Closures without the word `function` (S)

Agreed 2026-12-27. As an argument of a call, a closure may leave out `function`,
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

---

## Stage 16: Vector instructions

16.1 to 16.4 are done.

### 16.5 Vectors and matrices for games (M) [math 9]

Waffle's vectors move to `Standard.Math`, with matrices, rotations, transforms and
shapes beside them, all at once. The plan is `docs/math-types-plan.md`.

- **Settled** (2026-12-25): the vectors move here rather than exist twice.
- **Waits** for the go-ahead. The last step changes Waffle, The Lost Grammar and the
  guide, so nobody else may be working in them then. The first six don't.

---

## Stage 17: iPhone

The iOS build is written (`docs/ios-plan.md`) but has never run on a Mac or a
phone. 11.1 covers what CI can show. The rest needs the hardware.

### 17.1 A phone runs a program (S–M) [was 1.5]

- Run `examples/ios` in the Simulator by hand, then on a phone, and fix what
  that finds.
- Check the question App Review may ask: `__ulock_wait2` is a private
  `libSystem` symbol. Its public replacement needs iOS 17.4.

Moderate work, and almost none of it in the compiler: the Objective-C
runtime is a C API, so `extern`s, function values and `export`s reach
every iOS service. The difficulty is Apple's side: delegates, the store's
rules, App Store Connect, and testing on a phone.

Two libraries, neither in `Standard`:

```
libraries/ObjC/        the Objective-C runtime, for any Apple API
libraries/Mobile/
    mobile.lilac         start, poll, Event, Error, open_settings
    Notifications/  Store/
    Apple/               the iOS backend, over ObjC
    Desktop/             a simulated backend (Windows, Linux, macOS)
    tests/               a test project on the desktop backend
```

SDL already covers going to the background, the safe area, opening a web
page, languages, battery, tilt, the camera, save folders, keeping the
screen on, the keyboard and tablet detection. Those get wrappers in
`libraries/SDL` as games need them. Lifecycle events must be handled
inside an `SDL_AddEventWatch` callback, so that wrapper is
`SDL.on_lifecycle(ref handler)`.

### 17.2 `ObjC` (M)

**Written** (2026-12-25), and links for both Macs from Windows. It has not run yet:
its tests need a Mac, which CI has. Two things differ from the list below. A class
is an `ObjC.Object` like any other, and messages go by names such as `ask_int` and
`tell_object`. On macOS it needs no C library, since `[imports]` names `libobjc`.

- **`Object`** is an owned `id`: `@on_copy` retains and `@on_drop`
  releases, so Lilac's ownership does the reference counting.
  `Object.owned(raw)` takes a +1 result and `Object.borrowed(raw)`
  retains a +0 one. A null is an `Optional`.
- **`Class.named`** and **`Selector.named`**. A missing class panics,
  naming the framework to add to `[ios] frameworks`.
- **Messages:** `objc_msgSend` is declared once, and each message shape
  has a private helper that casts it to the method's C signature.
- **`ObjC.string`**, **`ObjC.text`**, and the little of `NSNumber`,
  `NSArray`, `NSDictionary` and `NSError` the backends read.
- **`AutoreleasePool`**, move-only. Under SDL the run loop pass never
  ends, so every backend function and delegate method opens its own.
- **Blocks** are built on the stack with an `export` as `invoke`. An API
  that keeps one copies it.
- **`ClassBuilder`** makes delegate classes with `export`s as methods.
  Delegates are single objects whose state is in Lilac globals.
- **`ObjC.constant(name)`** reads exported values through `dlsym`, since
  Lilac has no `extern` data.
- **Test** (macOS, in CI, linked with `--libc -framework Foundation`): an
  `NSString` round trip, a built class called back, and a block run by
  `enumerateObjectsUsingBlock:`.

17.3, `Mobile` on a simulated phone, [is done](roadmap-done.md), with the surface of
17.4 to 17.6. The rules it keeps to are written there, and hold for what follows.

### 17.4 Notifications (S–M)

The surface:

- `request_permission()` and `check_permission()` answer
  `.NotificationPermission` (`Granted`, `Denied` or `NotAsked`).
- `schedule(id, Notification, Trigger) else error`. A `Notification` has
  `title`, `body`, `sound`, `badge: Optional[Int]`, `data` and `channel`
  (Android only). A `Trigger` is `After(seconds)`, `At(unix_seconds)` or
  `Daily(hour, minute)`. Scheduling an id again replaces it.
- `cancel(id)`, `cancel_all()`, `set_badge(n)` and
  `show_in_foreground(false)`.
- `.NotificationOpened` when the player taps one, including the tap that
  started the app.

On iOS this is `UNUserNotificationCenter`, with a `ClassBuilder`
delegate. Its completion handlers run on a background queue, which is
why the event queue is locked. The badge is `setBadgeCount:` from iOS 16.

### 17.5 The store (L)

The surface:

- `add_product(id, .Consumable | .NonConsumable | .Subscription)`.
- `fetch()` answers `.Products` (localized title, description and price
  text, plus `price_micros` and `currency`, and the ids the store didn't
  know) or `.ProductsFailed`.
- `can_pay()`.
- `buy(id)` answers `.Purchased`, `.PurchasePending`,
  `.PurchaseCancelled` or `.PurchaseFailed`.
- `finish(purchase)`, once the game has saved it. Until then the store
  delivers it again at every launch, and Android refunds it after three
  days.
- `restore()` answers `.Restored` for each, then `.RestoreFinished` or
  `.RestoreFailed`.
- `StoreError` is `NotAllowed`, `Network`, `UnknownProduct`,
  `AlreadyOwned`, `Unavailable` or `Other(String)`. Checking receipts on
  a server is the game's own business.

On iOS this is an `SKPaymentQueue` observer and an `SKProductsRequest`
delegate. Failed and cancelled transactions are finished at once, as
StoreKit requires.

**By hand, on a phone:** `examples/mobile`, with a button per service and
a checklist. Purchases need a sandbox account, an app record and products
in App Store Connect, and the Paid Apps agreement.

**To find out on a Mac first:** that the notification delegate and the
payment observer may be set before `UIApplicationMain` runs. If not,
`start` moves into SDL's `didFinishLaunching`, through a method added to
its delegate class.

### 17.6 The small services (S)

`Haptics` (`impact`, `selection`, `notify`),
`Share` (`text`, `link`, answering `.ShareFinished`),
`Review.request()`, `Mobile.open_settings()`, and `SecureStorage`
(`save`, `load`, `remove`, over the Keychain). On iPad the share sheet
needs a popover anchor, or UIKit raises an exception.

### 17.7 Games (M)

`sign_in`, `submit_score`, `unlock`, `progress`,
`show_leaderboard` and `show_achievements`, over GameKit. It comes with
`[ios] capabilities = ["push", "game-center"]`, which checks the
profile's entitlements before signing and says what to turn on.

### 17.8 Push (S)

`.PushToken`, by adding a method to SDL's app delegate at
run time. Sending a push needs a server and is out of scope.

---

## Stage 18: Android

Its own plan, bigger than iOS was. It starts with a document.

- The targets `aarch64-linux-android` and `x86_64-linux-android`, the
  NDK's sysroot, and a check that Android allows the system calls
  `Standard` makes.
- A shared library, which `lilac build` already writes: SDL's Java activity loads `libmain.so` and
  calls its `SDL_main`.
- A generated Gradle project, since Play Billing and Play Games come from
  Maven, plus a keystore for signing and `adb` for `lilac run`.
- A Java helper in `Mobile/Android`, and JNI from Lilac: `jni.h` through
  `lilac-bindgen`, called through function values.

| `Mobile` | iOS | Android |
|---|---|---|
| `request_permission` | `requestAuthorizationWithOptions:` | `POST_NOTIFICATIONS` (13 and later) |
| `schedule` | `UNNotificationRequest` | `AlarmManager` and a receiver |
| `channel`, `badge` | ignored, the app badge | `NotificationChannel`, ignored |
| `fetch`, `buy` | `SKProductsRequest`, `addPayment:` | `queryProductDetailsAsync`, `launchBillingFlow` |
| `finish` | `finishTransaction:` | `consumeAsync` or `acknowledgePurchase`, by product kind |
| `restore` | `restoreCompletedTransactions` | `queryPurchasesAsync` |
| `Haptics`, `Share` | feedback generators, `UIActivityViewController` | `Vibrator`, `ACTION_SEND` |
| `Review`, `Games` | `SKStoreReviewController`, GameKit | Play In-App Review, Play Games v2 |
| `SecureStorage` | Keychain | Android Keystore |
| push | APNs | needs Firebase, so deferred |

---

## Stage 19: Checked builds

The compiler checks ordinary references. This is for the unsafe tier:
`unsafe ref`, C's memory, and the allocators themselves. In a checked build,
freed memory is held back for a while and marked, and touching it panics
instead of corrupting something else. It costs about twice the run time, and
only there. The design is in `docs/memory-safety-plan.md`, "Checked builds".

- The checks go in LIR, so any backend gets them.
- Two intrinsics mark memory as freed and live, so the compiler names no
  allocator.

Do it when a bug in unsafe code costs real time.

---

## Waiting for a reason

Agreed as worth having, or left possible. Each says what would start it.

| What | Starts when |
|---|---|
| **LIR by index** (L): numbers in place of names inside the compiler | compile time hurts |
| **A second backend.** Its first step is moving the pure float and memory routines out of LLVM text (L); 12.3 does part of that | someone wants one |
| **Async input and output**, as tasks with their own stacks, not `async`/`await` (`docs/threads-plan.md`) | a server with tens of thousands of connections |
| **"stack overflow in thread …"** in place of a plain crash | the crash confuses someone |
| **A build with a data-race detector** | a race that `E100` to `E103` miss |
| **`@on_drop` needs `@on_copy`, or a word for neither** (`docs/moves-plan.md`, phase 5) | beginners still trip over moves |
| **Interfaces**: a named set of `@has_…` tests | tables of functions written by hand hurt |
| **Choosing CPU code while running** | baseline builds are too slow after 15.6 |
| **A list of different closures**, each on the heap behind a common shape (20) | a game keeps such a list |
| **More of `Standard.Simd`**: other widths, and the `Float64` vectors' `sin` and the rest (16.3, 16.4) | a program needs one |
| **A queue open at both ends, a priority queue, `binary_search`, times and durations as types, any environment variable, starting another program** | a program needs one |
| **Networking, JSON, regular expressions, compression** | a program needs one |

## Ideas nobody has agreed to

Found in the older plans, and listed so they aren't lost. Each needs a yes
before it becomes a step.

- **Tools:** a formatter (editor fixes that insert code wait for one), a
  `lilac doc` site, errors and completion inside `lilac.toml`, and lines for
  `//!` docs of a whole namespace.
- **Projects:** package dependencies with versions, several projects in one
  workspace, settings per mode or target, several targets in one build, and
  static libraries.
- **`Standard`, from the review:** `for_each` on a list or range without threads,
  and the lines of a string one at a time, without a list of copies.
- **The book, from the review:** a walkthrough that makes one program faster and
  shows how to tell, and more examples of Lilac's own in place of the Rust
  book's.
- **The review's test for `Standard`**: load, share and unload the regions of a
  world, counting allocations. Best done in The Lost Grammar.
- **Language:** slices, constants on a generic type that can use its `T`, and a literal
  of several scalars as a `Character`.
- **Numbers:** `Complex`, big integers, `Decimal`, fixed point, and
  arithmetic on `Float128`.

## Not planned

- **`for` loops and `return` with a value.** Declined.
- **C's `-ffast-math`**, or any setting that changes plain arithmetic. One for
  quicker math functions was measured, and saves too little (15.8).
- **Going on after a panic.** A panic ends the program.
- **Bitwise operators on `Int`.** They belong to the `Bits` types.
- **A compile cache**, until compile times hurt.
- **A control-flow graph between HIR and LIR.** Nothing is broken. Revisit it
  if a fourth pass has to encode loops and early exits.

## Risks

- **21.2 changes a signature every loop uses.** The trial found nothing that
  breaks, but it only checked the programs. The step runs them.
- **21.4 can make a wrong promise**: a test that counts where it should not lets a
  body through that some `T` cannot compile.
- **17's rules are Apple's.** What the delegates may do before launch is only
  known on a Mac.
- **Apple could remove StoreKit 1.** Games only see `Mobile.Store`, so the
  backend can move to StoreKit 2 without changing them.
