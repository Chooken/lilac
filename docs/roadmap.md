# Lilac roadmap

> Everything still to do, and nothing that is done (last tidied on
> 2026-12-28). [The record of what is finished](roadmap-done.md) has stages
> 0 to 10, 12 to 15, 20 to 22 and 24 to 28, plus the finished steps of 11, 16,
> 17, 29 and 30. Steps keep their numbers when they move there.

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
| 23 | Quicker and better tests, and code that updates itself | nothing | L |
| 30 | A panic can stay in its thread, and programs can start others | nothing | L |
| 31 | The compiler is a library | nothing | M |
| 32 | An API for tools that read and change code | 31 | XL |
| 33 | Profiling, from Waffle, for every program | 30.2 and 30.3 | XL |
| 17 | iPhone: notifications and purchases | a Mac and a phone | L |
| 18 | Android | 17's surface | XL |
| 19 | Checked builds | a reason | L |

Sizes (S, M, L, XL) compare steps with each other.

**11 needs only a push.** Code for Linux and macOS is written on Windows, so
CI is what shows it working.

17 and 18 wait for hardware.

**29 is next.** Everybody waits for it many times a day, and it makes 23.1 smaller: a
test that runs several times quicker needn't be skipped as often. Then 23, 30, 31, 32 and 33. None of them needs anybody.
31 could come sooner, since the Rust compiler already survives its own panics.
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

## Stage 23: Quicker and better tests, and code that updates itself

Three ideas from looking at Blood (https://blood-lang.org), agreed 2026-12-28.

### 23.1 `lilac test` skips what can't have changed (M)

The Lost Grammar's 326 tests take about five minutes in Debug, after any change.
`lilac test` keeps which tests passed, and runs one again only when something it reaches
has changed.

- **What a test reaches** is what the call graph says after pruning: the functions, the
  tables and globals they use, and what those call. The compiler already follows contents
  rather than numbers for its kept objects (22.3 and 22.5), and a test's number is made the
  same way, with the compiler, the target, the mode and `@embed_file`'s files in it.
- **A test that reads the world always runs:** one that reaches a file, a clock, the
  environment, another program or randomness from the system. The compiler names no
  library function, so it goes by what every one of those ends in: an `extern` or an
  `assembly function`. Memory comes from the system too, so `Standard` has to be able to say
  which of its own don't count. How it says so is the first thing to settle.
- **A failed test always runs again.** `--all` runs everything, and CI does.
- The summary says how many were skipped, so nobody takes a skipped test for a run one.
- **Done when** a change to one function of The Lost Grammar runs only the tests that reach
  it, and a list of edits, each tried with and without skipping, gives the same failures.

### 23.2 Tests with made-up inputs (M)

A test takes inputs that `Standard.Testing` makes up, and runs many times. When it fails,
the runner looks for a smaller input that fails too, and shows that one.

- **Written by hand today:** `tests/standard`'s `Math` has a `Samples` structure and a counting
  loop in each test, and shows whatever input failed first.
- **It keeps the random choices, not the values.** Making those choices smaller and fewer
  shrinks any value made from them, so no type has to say how it shrinks.
- **The same inputs every time**, unless asked: a failure prints a seed, and
  `lilac test --seed=` runs that one again.
- It is a library. What the compiler or `lilac test` must know of it is as little as the
  panic mark is today.
- **Done when** `tests/standard`'s `Math` uses it, and a planted mistake is shown with an input a
  person would have picked.

### 23.3 `lilac fix` follows a new name (S)

`lilac fix` itself [is done](roadmap-done.md). What is left is that a library can say what
something renamed is called now, and `lilac fix` follows it. Agreed: a list in the library's
`lilac.toml`, with no new syntax, the same for every library.

```toml
[renamed."0.3"]
"Standard.Math.lerp" = "Standard.Math.mix"
"Standard.Text" = "Standard.Strings"
```

- **It stays short.** An entry for a type or a namespace covers everything in it. Entries are
  grouped by the version that renamed them, and a group goes when it is two releases old. A
  project older than that is updated one release at a time.
- **It can't go stale.** Checking the library is an error where a new name isn't there, or an
  old one still is. So a name that changes twice has its entry changed, not a second one.
- Only public names, and only the name: changed arguments aren't said here.
- The compiler reads it only when a name is missing. The error says the new name, and that fix is sure.
- **Done when** the old names of the last few renames update a small project, and running it
  twice changes nothing the second time.

---

## Stage 29: Debug, Release and `Map` are quick

Measured on 2026-12-29, on a machine in use, with loops like a compiler's (`docs/self-host-plan.md`, "What was measured
first").

29.1, a quicker `Map`, 29.2, quicker Debug programs, and 29.3, Release builds on every core, [are done](roadmap-done.md).

## Stage 30: A panic can stay in its thread

The design is in `docs/self-host-plan.md`, "A panic that stays in its thread". A trial held: 100 of 200 threads panicked and the program went
on, with no change to the compiler. It changes the decision of 2026-12-21 for a thread that asks for it. Any
other panic still ends the program.

### 30.1 A contained thread (L)

- `join` gives the job back, or a report with the message and the trace. The job is lost with a panic.
- **What it leaves behind** has an answer each: a lock is marked broken, and taking it panics and names the thread that left it. The
  threads it started are waited for. Memory and files stay taken.
- Giving its memory back is the `unsafe` choice: an allocator of its own, which goes away whole. For that a thread, and those it starts, can have
  a default allocator of their own.
- On Windows, Linux and macOS. The rule for broken locks is modelled as the locks are (`lock_models.rs`).
- **Done when** a program that starts a thousand jobs, a third of which panic at random places with locks, threads and memory in hand, goes
  on, never hangs, and with the `unsafe` choice uses no more memory at the end.

30.2, starting programs, and 30.3, bytes and JSON, [are done](roadmap-done.md).

### 30.4 Any type saves itself (L)

- `Bytes.save(player)` and `Json.save(player)`, with nothing to write for a simple type. Part 2 of the [saving plan](saving-plan.md): it
  adds to `@fields` and brings `@build`.
- Before stage 4 of the [self-hosting plan](self-host-plan.md), where the new compiler begins to save its answers.
- **Done when** the plan's checks hold, on copies of Waffle and The Lost Grammar too.

### 30.5 Bytes that survive a change (M)

- A format as small as bytes that an older or newer program can read, by the names of fields. Part 3 of the
  [saving plan](saving-plan.md). Not needed for the new compiler, so it can wait for a game's saves.
- **Done when** each row of the plan's table has a test, with a save from before the change.

### 30.6 Quicker floats as text (S-M)

- `Standard` works out a float of many digits with large integers, about 0.65 µs to write one. That is a large part of why
  JSON is 4 to 6 times slower than Rust's. Writing and reading with a table of powers of ten needs them for hardly any number.
- Look first at what the quickest libraries do now and at the newest papers, for both directions.
- Every result stays as it is: `float_format_differential.rs` compares with Rust, and it gets the hardest known inputs.
- **Done when** `bench/saving` and a benchmark of printed floats show the gain, and no program is larger for a float it doesn't print.

### 30.7 Waffle on `Standard.Bytes` and `Standard.Json` (S)

- Agreed: `Data/binary` goes. `Data/document` keeps its `name = "value"` lines with their `#` remarks, and uses `Standard.Json` for the
  values. No old file is kept readable: shaders, world files and spell books are made again.
- It was tried on a copy with 30.3, where all of Waffle's tests passed. The Lost Grammar's spell books use `binary` too.
- It waits until nobody has unfinished changes in those files.

## Stage 31: The compiler is a library

### 31.1 A door to the Rust compiler (M)

- A shared library with a small door for C: open a workspace, give it a message, take an answer, close it. The messages are the language
  server's, which already works on them in memory and survives a panic.
- Waffle opens it in place of starting `lilac check`. What the door lacks is found there, while it is cheap to change.
- It reads and checks. Building goes on in a program beside it, so that a crash of LLVM can't take Waffle with it.
- Its size and memory are measured in Waffle: checking Waffle's own editor takes 1 GB, and a game should take far less.
- **Done when** Waffle shows errors, members and definitions through it, and a mistake planted in the compiler leaves Waffle running with
  its last answers.

## Stage 32: An API for tools that read and change code

The plan is `docs/code-api-plan.md`. Waffle's visual editor has a lexer, a parser, a guess at types and an
interpreter of its own, because it can't ask. In steps: the whole tree of a file (M), what it means (M), `lilac fmt` (M), changes (L),
trying a function (L), and what a running program made (M).

---

## Stage 33: Profiling

The plan is `docs/profiling-plan.md`. Waffle measures functions, memory and named parts of a frame, on Windows. That moves to `Standard`, for
every program and system, and `lilac profile` runs a program and says where its time went. Waffle keeps what is about games, and ships its
window as a viewer for any Lilac program. In steps: named parts (M), how much memory and whose (M), which function each thread is in (L), who
allocates and who waits (M), names and lines (L), `lilac profile` (M), live (M), Waffle's side (M), and the processor's counters (M).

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
| **LIR by index** (L): numbers in place of names inside the compiler | a profile shows that names cost much; 22.1's did not |
| **A second backend.** Its first step is moving the pure float and memory routines out of LLVM text (L); 12.3 does part of that | someone wants one |
| **Async input and output**, as tasks with their own stacks, not `async`/`await` (`docs/threads-plan.md`) | a server with tens of thousands of connections |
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
| **Networking, JSON, regular expressions, compression** | a program needs one |

## Ideas nobody has agreed to

Found in the older plans, and listed so they aren't lost. Each needs a yes
before it becomes a step.

- **Tools:** a `lilac doc` site, errors and completion inside `lilac.toml`, and lines for
  `//!` docs of a whole namespace.
- **Projects:** package dependencies with versions, several projects in one
  workspace, settings per mode or target, several targets in one build, and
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
