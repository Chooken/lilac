# Lilac roadmap

> Everything still to do, and nothing that is done (last tidied on
> 2026-12-28). [The record of what is finished](roadmap-done.md) has stages
> 0 to 10, 12 to 15, 20 to 22 and 25, plus the finished steps of 11, 16
> and 17. Steps keep their numbers when they move there.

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
| 26 | Two ways to read freed memory | nothing | M |
| 27 | What the review of stage 25 found | nothing | S-M |
| 24 | Collections of things that can't be copied | nothing | M |
| 23 | Quicker and better tests, and code that updates itself | nothing | L |
| 17 | iPhone: notifications and purchases | a Mac and a phone | L |
| 18 | Android | 17's surface | XL |
| 19 | Checked builds | a reason | L |

Sizes (S, M, L, XL) compare steps with each other.

**11 needs only a push.** Code for Linux and macOS is written on Windows, so
CI is what shows it working.

17 and 18 wait for hardware.

**26 is next, then 27, 24 and 23.** None of them needs anybody. Everything else waits for something: a
push, hardware or a reason. Waffle waits for nothing here.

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

## Stage 26: Two ways to read freed memory

Found on 2026-12-28 while reviewing stage 25. Both are older than it, but `for_each` and
`StringView` make them easy to meet. They come first, since ordinary code with nothing unsafe
in it breaks memory.

### 26.1 A closure that changes what its caller holds (M)

This compiles, and prints freed memory:

```lilac
names: List[String] = .new()
names.add("a string that is long enough for the heap")
names.for_each((name) {
    names.clear()
    print_line(name)
})
```

`E099` misses it in any function given a list and a closure, so the fix belongs in the
compiler and not in `for_each`:

```lilac
each: function (list: ref List[String], work: scoped function (ref String) nothing) nothing {
    work(ref list.get(0))
}
```

- **Why it is missed.** A body is walked as if its parameters had nothing to do with each
  other. In `each`, calling `work` changes what `work` points at, while an argument points into
  `list`. That is no clash there. At `each(ref names, …)` both are `names`, but the `Summary`
  only says that `each` may change what `work` holds.
- **The fix.** A `Summary` (`crates/lilac-typeck/src/stays.rs`, `stays/walk.rs`) also says that
  a reference into one parameter is in use while something in another is changed: which part of
  the first, and which `Change` of the second. "In use" is an argument waiting for the call that
  makes the change, or a reference used after it. `Walk::call` puts in what the caller gave for both, and
  where `breaks` says they clash it is `E099` at the call. When they are the caller's own
  parameters, it goes on into the caller's summary.
- A global is such a place too: `NAMES.for_each((name) { NAMES.clear() })`.
- No type or function is named, and nothing is added to the running program.
- **Must be errors:** the list cleared, grown or removed from inside `for_each` on a `List`, on
  its `view()`, and inside `sort_by`; an element of an `Array[String, 2]` replaced by
  the closure that was given it; the same through a function that passes the closure on.
- **Must still compile:** reading the list in the closure, changing another list, changing
  the element itself, and all of `Standard`, `libraries`, `examples`, Waffle and The Lost Grammar.
- The cases go in `crates/lilac-cli/tests/stays.rs`. The comments on `for_each` and the book's
  chapter 8, which today only warn, then say that it is an error.
- `lilac check --timings` on Waffle, before and after, since every body gets a larger summary.

### 26.2 A string added to itself (S)

```lilac
text: String = "a string that is long enough for the heap, one"
i: Int = 0
loop if i < 5 {
    text.add($"<{text}>")
    i += 1
}
```

This crashes. `String.add` writes the pieces of the format straight into the string. When it
grows, the old memory goes while a hole is still being read. With `text.view()` in the hole it
writes garbage instead.

- The old memory has to stay until the format is written, or the text has to be written somewhere
  else first. The second must not slow the usual `add`, which is one of the hottest calls.
- What a hole prints is the string as it was before the `add`, and it may be deep inside: a structure
  whose `@format` prints a `ref` to the string.
- Look for the same mistake wherever a `Formatter` writes into something a hole can read, such as
  `add_line`.
- **Done when** the string, its `view()`, one of its characters and such a structure all print
  right, for text that grows from inline to the heap and on the heap, in Debug and Release.

---

## Stage 27: What the review of stage 25 found

Stage 25 was reviewed on 2026-12-28 and stays as it is. These make it better.

### 27.1 Quicker lines (S)

Finding the line breaks takes most of the time of `lines()` and `line_view()`: about 12 ms
for 20,000 lines (858 KB), as much as `lines()` takes with all its copies. Both go through
the text a character at a time with `Unicode.next_grapheme_boundary`.

- **They need no characters.** Unicode always ends a character before and after a line break,
  but between `\r` and `\n`. So a scan of the bytes finds the same lines: `0x0A` to `0x0D`,
  and the UTF-8 of U+0085, U+2028 and U+2029.
- Most bytes are none of those. `Memory`'s functions and `skip_graphemes` already look at a
  word at a time and show how.
- One private function finds the next break, for both.
- **Done when** both give what they gave before on made-up text with every kind of break,
  accents and emoji, and `bench/views` shows them several times quicker.

### 27.2 Quicker searching that ignores case (S-M)

The search of the book's chapter 12 took 24 ms with `contains_ignoring_case`, and 15 ms the old
way, which folds each line and then uses `contains` (best runs, Release, not a quiet computer).
25.2 only measured the search that minds case.

- Measure first which part it is. `String.find_folded` tries a match at every character, and
  finds where the next one starts with `next_grapheme_boundary`. It is likely that, more than
  folding the query again for each line.
- An ASCII byte with another after it is a whole character, but for `\r\n`, so the next start is
  one byte on. `end_of_folded` has that test already.
- A quick look at the first byte rules out most starts. Careful: some characters outside ASCII fold
  to ASCII letters, such as the Kelvin sign to `k`, so only an ASCII byte may be ruled out so.
- `String.find_ignoring_case` gets quicker with it.
- **Done when** `bench/views` has this search too, it is no slower than the old way, and
  `tests/standard`'s cases for `ß` and accents pass, with a new one for the Kelvin sign.

### 27.3 Copies and moves underlined (S-M)

Decided 2026-12-28: in place of words between the code, the editor underlines the value that is
copied or moved, and the hover says which. Nothing in the text shifts. It also ends a likely
flicker: the server gives no inlay hints from an edit until the next compile is done, while VS Code
moves an underline along with the text by itself.

- **Three looks:** a copy that runs a hook, a move, and a value in a generic that may copy
  (`Finding::ownership` has the three). Each has a color of its own that a theme or a user can change
  (`contributes.colors` in the extension's `package.json`, with a default for light and dark), and a line
  of its own (solid, dotted, dashed), for those who can't tell the colors apart.
- **The extension draws them** as decorations (`createTextEditorDecorationType`), from a request of
  our own for a file's places, as `lilac/lir` is one. A server's diagnostics can't do it: their
  colors stand for errors and warnings, and they fill the Problems list. Semantic tokens can
  underline, but not in another color than the text's.
- **The hover** is the server's usual one with a line more, such as "Copied here: runs
  `String`'s `@on_copy`" or "Moved here: its last use". So other editors have that much too.
- The extension keeps what it has drawn until a newer compile answers, and asks again after each.
- The inlay hints go. The setting stays `lilac.copyHints` and stays off unless asked for. The
  extension's README and the book's chapter 4 say what it looks like now.
- **Done when** the underlined places are those of `lilac report copies` in the language server's test, the
  hover names the right one of the three, and somebody has looked at it in VS Code, in a light and a
  dark theme, while typing above and inside an underlined value.

### 27.4 The rest of `StringView` (S)

- `starts_with`, `ends_with` and `is_empty`, which parsers use all the time.
- `contains`, `find` and `contains_ignoring_case` take a `Format`, as `String`'s do. If that costs
  time for a `String` given as it is, keep it and write down why instead.
- The last line of a `release-unsafe` build says "undefined behavior". Say "anything can happen",
  as the book does.

### Advice for whoever takes 26 and 27

- **Do 26.1 before 26.2, and both before 27.** They are about safety, and 27 is not.
- **Write the failing test first**, from the programs in 26, and see it fail. A test of freed memory
  uses text of more than 22 bytes, since shorter ones are kept in the string itself. It fails only
  sometimes, so run it in Debug and Release and compare the whole output.
- **For 26.1, begin with what must still compile.** The risk is refusing good code. Build Waffle and
  The Lost Grammar with it early, not at the end, and look at every new error by hand: it is either
  a real mistake or a fault in the rule. Don't change their code to make it pass.
- **Summaries go to a fixed point.** What is added may only grow with the summaries it is
  made from, or the answer depends on the order (`fixpoint.rs`). `crates/lilac-cli/tests/rebuild.rs`
  must still pass, since a rebuild uses the same answers.
- **Don't fix 26.1 in `Standard`.** `Threads.parallel` keeps its list to itself, but doing that here would
  also refuse reading the list in the closure.
- **Measure with nothing else running.** The numbers above moved by up to a third while other work ran.
  Take the best of several runs, before and after on the same day, and write down every case that
  changed, the slower ones too.
- **One commit a step**, with the gates of `AGENTS.md` passed for each. Behaviour and tidying go in
  different commits.
- Whoever does 24 next: `for_each` and `StringView` are new since its plan was written, so a list
  of things that can't be copied has to work with `for_each` too.

---

## Stage 24: Collections of things that can't be copied

From the second language review, agreed 2026-12-28. The plan is
`docs/conditional-hooks-plan.md`.

### 24.1 `if` around a hook (M)

`if @is_copyable(T) { @on_copy: ... }` in a type: the hook is there only where the condition
holds. Only hooks may go inside, and what is inside is always checked.

- **Done when** a type of one's own copies for a `T` that copies and moves for one that
  doesn't, also when it holds a list of itself, and copying one that can't says which part is
  in the way.

### 24.2 `List`, `Map`, `Set` and `Pool` of anything (S-M)

`List[File]` is an error today, even empty. With 24.1 it moves, as `File` does.

- **Done when** each of the four holds a type that only moves, through growing, removing and
  sorting, and every value drops exactly once.

---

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

### 23.3 `lilac fix` (S-M)

The compiler already knows the fix for many errors, and the editor offers it. `lilac fix`
applies them to a whole project, so that a change to the language or to `Standard` doesn't
need a script. Moving Waffle to `Standard.Math` took three.

- Only fixes that are sure: a missing `ref`, a missing `using`, an old keyword. A
  did-you-mean is a guess, and stays a suggestion.
- It applies what doesn't overlap, compiles again, and stops when nothing is left or
  nothing changes. `--check` shows what it would do.
- `Standard` can say what something renamed is called now, and `lilac fix` follows it. That
  needs a word in the language, so it is decided before it is built.
- **Done when** the old names of the last few renames update a small project, and running
  it twice changes nothing the second time.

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

- **Tools:** a formatter (editor fixes that insert code wait for one), a
  `lilac doc` site, errors and completion inside `lilac.toml`, and lines for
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
- **Going on after a panic.** A panic ends the program.
- **Bitwise operators on `Int`.** They belong to the `Bits` types.
- **A control-flow graph between HIR and LIR.** Nothing is broken. Revisit it
  if a fourth pass has to encode loops and early exits.

## Risks

- **17's rules are Apple's.** What the delegates may do before launch is only
  known on a Mac.
- **Apple could remove StoreKit 1.** Games only see `Mobile.Store`, so the
  backend can move to StoreKit 2 without changing them.
