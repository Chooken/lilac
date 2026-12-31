# Lilac roadmap

> Everything still to do, and nothing that is done (last tidied on
> 2026-12-28). [The record of what is finished](roadmap-done.md) has stages
> 0 to 10, 12 to 15, 20 to 28 and 31, plus the finished steps of 11, 16,
> 17, 29, 30, 32 and 33. Steps keep their numbers when they move there.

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
| 29 | Debug, Release and `Map` are quick | nothing | L |
| 30 | A panic can stay in its thread, and programs can start others | nothing | L |
| 32 | An API for tools that read and change code: the rest of Waffle's side | nothing | M |
| 33 | Profiling, from Waffle, for every program | 30.2 and 30.3 | XL |
| 17 | iPhone: notifications and purchases | a Mac and a phone | L |
| 18 | Android | 17's surface | XL |
| 19 | Checked builds | a reason | L |
| 35 | Libraries people look for first: 35.1, command line options, comes before the compiler in Lilac | nothing | XL |
| 34 | Programs in a web browser | nothing for 34.1; optional, whenever wanted | L |

Sizes (S, M, L, XL) compare steps with each other.

**11 needs only a push.** Code for Linux and macOS is written on Windows, so
CI is what shows it working.

17 and 18 wait for hardware.

**30, 32 and 33 are next.** None of them needs anybody.
[The compiler in Lilac](self-host-plan.md) comes after these, and needs 29 to 31 first.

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
- `Standard` is friendly, safe and quick for most work, and forces nobody to do things its way. The
  layer below stays public (`Standard.Os`, `Process.arguments()`), and the docs show the good way first.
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

## Stage 29: Debug, Release and `Map` are quick

Measured on 2026-12-29, on a machine in use, with loops like a compiler's (`docs/self-host-plan.md`, "What was measured
first").

29.1, a quicker `Map`, 29.2, quicker Debug programs, and 29.3, Release builds on every core, [are done](roadmap-done.md).

## Stage 30: A panic can stay in its thread

The design is in `docs/self-host-plan.md`, "A panic that stays in its thread". It changes the decision of 2026-12-21 for a thread that asks for it. Any
other panic still ends the program.

30.1, a contained thread, 30.2, starting programs, 30.3, bytes and JSON, 30.4, any type saves itself, 30.5, bytes that survive a change, 30.6, quicker floats as text, and 30.7, Waffle on `Standard.Bytes` and `Standard.Json`, [are done](roadmap-done.md).

## Stage 23: Tests that needn't run again

All of it [is done](roadmap-done.md).

## Stage 32: An API for tools that read and change code

The plan is `docs/code-api-plan.md`, and all of its steps are [done](roadmap-done.md), Waffle's move (32.7), what a mistake costs (32.8), where it is (32.9) and how much memory the library takes (32.10) among them. What is left is
in Waffle: its cards still change code in their own way (`src/Flow/editing.lilac`), in place of asking for it (32.4) (M).

---

## Stage 33: Profiling

The plan is `docs/profiling-plan.md`. Waffle measures functions, memory and named parts of a frame, on Windows. That moves to `Standard`, for
every program and system, and `lilac profile` runs a program and says where its time went. Waffle keeps what is about games, and ships its
window as a viewer for any Lilac program. Named parts, how much memory there is, which function each thread is in, who allocates and who waits, the reader and
`lilac profile` are [done](roadmap-done.md) (33.1 to 33.6), and so are looking at a program while it runs (33.7) and how much each thread worked (33.9). What is left is Waffle's side (M).

The processor's own counters (instructions, cache misses, wrong guesses at branches) are off the list (2026-12-30): Windows gives them to administrators only, macOS has two of the
four, and many Linux systems refuse them. **Instructions and cycles for `--compare` come when somebody measures on a Mac or on Linux.** What was found is in the plan.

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

## Stage 34: Programs in a web browser

Optional, like Android: whenever somebody wants it. It doesn't wait for
[the compiler in Lilac](self-host-plan.md), since nearly all of it is in `Standard` and in
Waffle, which stay. Waffle's part is in its own roadmap, phase 9.

What there is (tried on 2026-12-31): the compiler writes objects for `wasm32-unknown-unknown`, and a
function without a library, linked by hand with LLVM's `wasm-ld`, ran in Node. `lilac build` refuses to link one,
and a program with `Standard` stops at "`Standard.Os` needs a C library on a target with no OS".

### 34.1 A program without graphics on a page (M)

- **Research first**: what a page gives and in which form (plain JavaScript imports, WASI, Emscripten's),
  how Rust, Zig and Odin do it, and debug information in browsers.
- **Linking.** `lilac build` links a `.wasm` with the `lld` there is, and writes the page and the
  small script that starts it. `lilac run` shows it. The stack, the memory's growth, and what is exported.
- **`Standard.Os` on a page**: memory, clocks, random bytes, printing to the console, the exit and a panic with its
  trace, and files that were loaded before. It is one more platform behind `Os`: the compiler
  gets no name of a browser's. What a page can't do (other programs, folders, a terminal) is an error
  while compiling, as elsewhere.
- **An address has 32 bits there** and `Int` has 64: `tests/standard` and `tests/language` run in Node, in Debug and Release. (A
  check of `tests/standard` has 15 errors now, constants of more than 32 bits in a `@bit_native`.)

### 34.2 Without threads (M)

- Most pages have none: a browser only allows them to a page whose server sends two special headers. So a build
  has them or hasn't, and `Standard` and `Sync` are right in both: a lock that nobody can hold is free, and
  waiting for ever is a panic.
- What needs a thread says so while compiling. `Threads.parallel` works alone.
- A page mustn't be kept waiting, so nothing sleeps on its main thread. A program gives back control after each
  frame, as `SDL.run_app` has it on iOS.

### 34.3 SDL on a page (M)

Waits until a release of SDL has its WebGPU part, which came into SDL's main branch as an experiment in November 2026.
Then Waffle can begin.

---

## Stage 35: Libraries people look for first

What keeps people from using Lilac is mostly that it has so few libraries (2026-12-31). None of this waits for
self-hosting, or holds it up. Each step begins with a look at how others do it, and a plan.

| Step | Where | What |
|---|---|---|
| **35.1 Command line options** (M) | `Standard` (decided) | A program says which options it takes, and gets their values, the help text and errors with "did you mean". It is what the docs and the book show for a program's arguments. `main` takes none, or everyone would think that is the way to read them. `Process.arguments()` stays for whoever wants to read the raw text, and its doc points to the parser (decided) |
| **35.2 Packages** (L) | `lilac` | Dependencies with versions in `lilac.toml`, a file that keeps what was picked, and a check that a download is what it was |
| **35.3 Networking** (M) | `Standard` | TCP, UDP, and looking up an address |
| **35.4 HTTP** (XL) | `Standard` (decided) | A client, and a server that is a pleasure to write a web backend with: routes, JSON to and from a program's own structures, files, and shutting down cleanly. The goal is tens of thousands of connections at once, so its first step is a look at how the best servers do that on each system (`io_uring`, completion ports, `kqueue`), and async input and output (below) comes with it. **Nobody installs anything for encryption: `lilac build` is all it takes** (decided). How: 35.10 |
| **35.5 Dates, times and time zones** (M) | `Standard` | |
| **35.6 Compression** (M) | `Standard`, since HTTP needs it | Deflate, gzip and zip, which packages want too |
| **35.7 Checking what was downloaded** (M) | A library | SHA-256, signatures, and comparing without telling by the time it takes |
| **35.8 Regular expressions** (M) | A library | Never slow on a bad text: no way to make one take exponential time |
| **35.9 SQLite** (S) | A library | Bindings and a safe layer |
| **35.10 Encryption for HTTPS** (L) | `Standard`, below HTTP | A proven C library, linked in and shipped with Lilac for every target, so that nothing has to be installed. A program that doesn't use it has none of it. It has to work without a C runtime (Mbed TLS is the first to look at), and `lilac.toml` has to let a library bring a static one, which SQLite can use too. Trusted certificates come from the system. A hole found in it means a new version of ours, quickly |
| **35.11 Interfaces for the web** (L) | A library | Pages made of parts, as React does it. After HTTP, which it is a good test for. To be thought about then |

Then logging, CSV, pictures and sound files, when a program needs one.

## Waiting for a reason

Agreed as worth having, or left possible. Each says what would start it.

| What | Starts when |
|---|---|
| **LIR by index** (L): numbers in place of names inside the compiler | a profile shows that names cost much; 22.1's did not |
| **A second backend.** Its first step is moving the pure float and memory routines out of LLVM text (L); 12.3 does part of that | someone wants one |
| **Async input and output**, as tasks with their own stacks, not `async`/`await` (`docs/threads-plan.md`) | 35.4 begins: its server is to hold tens of thousands of connections |
| **"stack overflow in thread …"** in place of a plain crash | the crash confuses someone |
| **Trying every state of a small model**, as `channel_model.rs` does for `Sync.Channel`, as a library for tests | a program has rules between threads or doors that a test keeps missing |
| **Tasks as a race**, where the first to finish cancels the others | a program waits for the quickest of several |
| **A build with a data-race detector** | a race that `E100` to `E103` miss |
| **`@on_drop` needs `@on_copy`, or a word for neither** (`docs/moves-plan.md`, phase 5) | beginners still trip over moves |
| **Interfaces**: a named set of `@has_…` tests | tables of functions written by hand hurt |
| **Choosing CPU code while running** | baseline builds are too slow after 15.6 |
| **A list of different closures**, each on the heap behind a common shape (20) | a game keeps such a list |
| **More of `Standard.Simd`**: other widths, and the `Float64` vectors' `sin` and the rest (16.3, 16.4) | a program needs one |
| **A queue open at both ends, a priority queue, `binary_search`, times and durations as types, any environment variable, starting another program** | a program needs one |

## Ideas nobody has agreed to

Found in the older plans, and listed so they aren't lost. Each needs a yes
before it becomes a step.

- **Tools:** a `lilac doc` site, errors and completion inside `lilac.toml`, and lines for
  `//!` docs of a whole namespace.
- **Projects:** several projects in one workspace, settings per mode or target, several targets in one build, and
  static libraries.
- **The book, from the review:** a walkthrough that makes one program faster and
  shows how to tell, and more examples of Lilac's own in place of the Rust
  book's.
- **The review's test for `Standard`**: load, share and unload the regions of a
  world, counting allocations. Best done in Waffle or The Lost Grammar.
- **From the second review:** what a generic turns out to need, shown in the editor
  beside what it says it needs, and which generics make a program big (`--timings` lists the
  largest already).
- **Language:** slices, constants on a generic type that can use its `T`, and a literal
  of several scalars as a `Character`.
- **Numbers:** `Complex`, big integers, `Decimal`, fixed point, and
  arithmetic on `Float128`.

## Not planned

- **A new form for `@sendable` and `@shareable`**, for now. Five were looked at, and each was
  either too unlike the rest of Lilac or cluttered the type (`docs/conditional-hooks-plan.md`).
- **`for` loops and `return` with a value.** Declined.
- **C's `-ffast-math`**, or any setting that changes plain arithmetic. One for
  quicker math functions was measured, and saves too little (15.8).
- **Listing the services a function uses in its signature** (files, the clock). It is much
  to read for a beginner. A test hands those things in instead.
- **Number types with limits**, such as a month from 1 to 12. A `=>` constructor that panics
  is already an error while compiling for a constant outside them (`E085`).
- **Going on after a panic in the same thread.** One that ends only a thread that asked for it is
  stage 30.
- **Bitwise operators on `Int`.** They belong to the `Bits` types.
- **A control-flow graph between HIR and LIR.** Nothing is broken. Revisit it
  if a fourth pass has to encode loops and early exits.

## Risks

- **17's rules are Apple's.** What the delegates may do before launch is only
  known on a Mac.
- **Apple could remove StoreKit 1.** Games only see `Mobile.Store`, so the
  backend can move to StoreKit 2 without changing them.
