# Phone services: plan

> Status: planned (2026-12-11), nothing built. Goal, from the owner:
> wrappers for notifications, in-app purchases and the other services a
> phone game needs, designed so Android can be added later without
> changing games. Builds on `docs/ios-plan.md`, which has to work on a
> Mac first.

How hard it is: **moderate, and almost none of it is in the compiler.**
Every iOS service is reachable from Lilac today through the Objective-C
runtime's C functions (`objc_msgSend` and its neighbours): `extern`
declarations, function values cast through `ref unknown`, and `export`
functions as the bodies of methods and blocks. No language feature is
missing. One ABI bug must be fixed first (phase 0). The work is in the
platform: Apple's delegates and callbacks, StoreKit's transaction rules,
App Store Connect setup, and testing on a phone.

Two libraries, neither of them `Standard` (`standard-not-blessed`):

- `ObjC`: the Objective-C runtime (objects, messages, classes, blocks).
  It is reusable for any Apple API, macOS ones too.
- `Mobile`: the portable surface games use. It has an Apple backend over
  `ObjC` and a simulated desktop backend; Android comes later.

## 1. What SDL already has

These stay in `libraries/SDL`, wrapped as a game needs them, not in
`Mobile`:

| need | SDL |
|---|---|
| going to the background and coming back, low memory, being closed | `SDL_EVENT_WILL_ENTER_BACKGROUND` and the others. They must be handled in an `SDL_AddEventWatch` callback (to save before the app is suspended), so the wrapper gets `SDL.on_lifecycle(ref handler)` |
| the notch and the home bar | `SDL_GetWindowSafeArea` |
| opening a web page | `SDL_OpenURL` |
| the player's languages | `SDL_GetPreferredLocales` |
| battery | `SDL_GetPowerInfo` |
| tilt and rotation | `SDL_OpenSensor` (accelerometer, gyroscope) |
| camera | `SDL_OpenCamera` |
| where to save | `SDL_GetPrefPath` |
| keeping the screen on | `SDL_DisableScreenSaver` |
| the on-screen keyboard | `SDL_StartTextInput` |
| phone or tablet | `SDL_IsTablet` |

SDL has no notifications, purchases, phone haptics (`SDL_haptic` is for
gamepads), share sheet, review prompt, game services or keychain. Those
belong to `Mobile`.

## 2. Shape

```
libraries/ObjC/           the runtime
libraries/Mobile/
    mobile.lilac            start, poll, Event, Error, open_settings
    Notifications/  Store/  Haptics/  Share/  Review/  Games/  SecureStorage/
    Apple/                  the iOS backend, over ObjC
    Desktop/                the simulated backend (Windows, Linux, macOS)
    Android/                later
    tests/                  a test project: its own lilac.toml, desktop backend
```

Rules:

- A game names only `Mobile.*`. Each portable function is one `match` on
  `Mobile`'s own constant `BACKEND` (`Apple`, `Desktop`, later `Android`),
  the way `Standard.Os` matches `PLATFORM`. The desktop backend is the
  `else`, so a platform with no backend yet runs simulated instead of
  silently doing nothing. The condition is constant, so a dead backend is
  never lowered and its `extern`s never link.
- Everything that answers later answers through one queue.
  `Mobile.poll()` returns the next `Mobile.Event`, and a game calls it
  each frame beside SDL's. Platform callbacks arrive on the main run loop
  or on other threads, so the queue is a `Sync.Mutex` global. A callback
  only copies plain data into Lilac values and pushes them; game code
  never runs inside a platform callback.
- Calls come from the main thread, which is UIKit's rule. Under
  `SDL.run_app` the game runs on it. Debug panics otherwise
  (`pthread_main_np`).
- `Mobile.start()` goes in `main`, before `SDL.run_app`. Apple wants the
  notification delegate and the purchase observer in place before the app
  finishes launching. Otherwise a tap that launched the app is lost, and
  so is a purchase interrupted on the last run.
- An option that only one platform uses is a field the other ignores
  (Android's notification channel, iOS's badge), never its own function.
- Ids are text the game chooses (notification ids, product ids), the
  same text on both stores.
- What can fail at once fails with `else error: Mobile.Error`. What
  fails later is an event. Every structure is built field by field
  (`no-zeroed-values`).

A game:

```
main: function () nothing {
    Mobile.start()
    SDL.run_app(ref game)
}

game: function () nothing {
    Mobile.Store.add_product("coins_100", .Consumable)
    Mobile.Store.add_product("no_ads", .NonConsumable)
    Mobile.Store.fetch()
    Mobile.Notifications.request_permission()
    ...
    loop if running {
        loop if pump.poll() -> event: SDL.Event { ... }
        loop if Mobile.poll() -> event: Mobile.Event {
            match event {
                .Products -> products: Mobile.Products {
                    shop.show(products)
                }
                .Purchased -> purchase: Mobile.Purchase {
                    save.grant(purchase.product)    // keep it first,
                    Mobile.Store.finish(purchase)   // then tell the store
                }
                .NotificationPermission -> answer: Mobile.Permission {
                    if answer == .Granted {
                        Mobile.Notifications.schedule("lives", lives_full, .After(1800))
                    }
                }
            }
        }
    }
}
```

## 3. The portable surface

### Notifications (local)

- `request_permission()` asks the player once; `check_permission()`
  only asks the system. Both answer `.NotificationPermission(Permission)`,
  where `Permission` is `Granted`, `Denied` or `NotAsked`.
- `schedule(id, Notification, Trigger) else error`. `Notification` holds
  `title`, `body`, `sound: Bool`, `badge: Optional[Int]`, `data` (text
  given back when it is opened) and `channel` (Android only; default
  `"default"`). `Trigger` is `After(seconds)`, `At(unix_seconds)` or
  `Daily(hour, minute)`. Scheduling an id again replaces it.
- `cancel(id)`, `cancel_all()`, `set_badge(n)`.
- `.NotificationOpened(Opened)` (the id, its `data`, the action) when the
  player taps one, including the tap that launched the app. A
  notification that arrives while the game is open shows as a banner;
  `show_in_foreground(false)` turns that off.

### Store (in-app purchases)

- `add_product(id, ProductKind)`: `Consumable`, `NonConsumable` or
  `Subscription`. The kind decides what `finish` does on each store.
- `fetch()` answers `.Products(Products)`: each product's `id`,
  localized `title`, `description` and `price` text ("$0.99"), plus
  `price_micros: Int64` and `currency` (ISO code) for arithmetic, and the
  ids the store did not know. On failure it answers
  `.ProductsFailed(StoreError)`.
- `can_pay()`: false when parental controls forbid purchases.
- `buy(id)` answers with one of these events:
  - `.Purchased(Purchase)`
  - `.PurchasePending(id)`, for Ask to Buy or Android's pending payment
  - `.PurchaseCancelled(id)`
  - `.PurchaseFailed(id, StoreError)`

  A `Purchase` holds `product`, `transaction` (text) and `quantity`.
- `finish(purchase)`, after the game has saved what was bought. On iOS it
  finishes the transaction; on Android it consumes a consumable and
  acknowledges anything else. Until then the store keeps redelivering the
  purchase on every launch. Android refunds a purchase not acknowledged
  within three days, so this rule is in the docs and the example.
- `restore()` answers with `.Restored(Purchase)` for each purchase, then
  `.RestoreFinished` or `.RestoreFailed(StoreError)`.
- `StoreError` is one of `NotAllowed`, `Network`, `UnknownProduct`,
  `AlreadyOwned`, `Unavailable` or `Other(String)`, the last holding the
  store's own message.
- Receipts and checks on a server are the game's business. A purchase's
  `transaction` id is what Apple's and Google's server APIs take.

### Small services

- `Haptics.impact(.Light | .Medium | .Heavy | .Soft | .Rigid)`,
  `Haptics.selection()` and `Haptics.notify(.Success | .Warning | .Error)`.
- `Share.text(text)` and `Share.link(text, url)` answer
  `.ShareFinished(Bool)`.
- `Review.request()`: the system decides whether to show the prompt (at
  most three times a year on iOS), so nothing answers.
- `Mobile.open_settings()` opens the app's page in Settings, where a
  player who said no can turn notifications on.
- `SecureStorage.save(key, text)`, `load(key) else error` and
  `remove(key)`, for tokens and the like (the Keychain on iOS). The
  desktop backend keeps them in memory.

### Games (Game Center, later Play Games)

- `sign_in()` answers `.SignedIn(Player)` (`id`, `name`) or
  `.SignInFailed(Error)`.
- `submit_score(board, score)`, `unlock(achievement)` and
  `progress(achievement, percent)`.
- `show_leaderboard(board)` and `show_achievements()`.

## 4. `ObjC`

- `Object`: an owned `id`. `@on_copy` retains it (`objc_retain`) and
  `@on_drop` releases it (`objc_release`), so Lilac's ownership does the
  reference counting. `Object.owned(raw)` takes a +1 result (`alloc`,
  `new`, `copy`, `init`); `Object.borrowed(raw)` retains a +0 one. A
  null is `Optional`, never a null `Object`.
- `Class.named(text)` calls `objc_getClass`. When the class is missing it
  panics, naming the framework to add to `[ios] frameworks`.
  `Selector.named(text)` calls `sel_registerName`.
- Messages: `objc_msgSend` is declared once. Each message casts `ref
  objc_msgSend` through `ref unknown` to the `ref export function (…)` of
  the method's C signature, which is what clang does. There is one
  private helper per shape (`send_object`, `send_object_object`,
  `send_void_object`, `send_bool`, …), since a generic argument cannot be
  a function reference. The x86-64 Simulator would need
  `objc_msgSend_stret` for a structure return over 16 bytes, but nothing
  here returns one.
- `ObjC.string(Format) Object` builds an `NSString` with
  `initWithBytes:length:encoding:` over the gathered bytes.
  `ObjC.text(Object) String` reads one back through `UTF8String`.
  Minimal `NSNumber`, `NSArray`, `NSDictionary` and `NSError` (its
  message as text) cover what the backends read.
- `AutoreleasePool`: move-only; `objc_autoreleasePoolPush` on creation
  and `objc_autoreleasePoolPop` on drop. Under SDL the game loop runs
  inside one run loop pass that never ends, so without a pool of their
  own, autoreleased objects would pile up forever. Every backend
  function and every delegate method opens one.
- Blocks: a block literal is a structure (`isa`, `flags`, `reserved`,
  `invoke`, `descriptor`, then the captures). Mobile's blocks capture
  plain data at most (a request number). Each one is built on the stack
  with `isa = _NSConcreteStackBlock` and no copy or dispose helpers, and
  its `invoke` is an `export`. Every API that keeps a block copies it
  (`_Block_copy` copies the bytes), so the stack one may end with the
  call. Calling a block we are handed (a delegate's completion handler)
  reads its `invoke` and passes the block first.
- `ClassBuilder`: `objc_allocateClassPair` over `NSObject`,
  `class_addMethod` with an `export` as the body and its type encoding
  (`"v@:@@"`), `class_addProtocol` and `objc_registerClassPair`.
  Delegates are singletons whose state lives in Lilac globals, so they
  need no instance variables. `class_addMethod` also adds methods to a
  class we do not own: SDL's app delegate, found at run time, for push.
- `ObjC.constant(name)` reads an exported `NSString *` such as
  `UIApplicationOpenSettingsURLString` through `dlsym`. Lilac has no
  `extern` data, so `_NSConcreteStackBlock` comes the same way. An
  `extern` global would be a small language feature; this plan does not
  need one.

## 5. The Apple backend

- Notifications: `UNUserNotificationCenter`.
  - `Mobile.start` sets the delegate (a `ClassBuilder` class): its
    `willPresentNotification` method answers the banner options, and
    `didReceiveNotificationResponse` pushes `.NotificationOpened`.
  - Requests use `UNMutableNotificationContent`, with
    `UNTimeIntervalNotificationTrigger` or
    `UNCalendarNotificationTrigger`.
  - Completion handlers run on a background queue, which is why the event
    queue has a mutex.
  - The badge uses `setBadgeCount:withCompletionHandler:` on iOS 16 and
    later, else `applicationIconBadgeNumber`.
- Store: StoreKit's Objective-C API (see open decision 1).
  - `Mobile.start` adds the `SKPaymentQueue` observer.
  - `SKProductsRequest` has a delegate.
  - The price is formatted with `NSNumberFormatter` in the product's
    `priceLocale`. `price_micros` comes from the `NSDecimalNumber`
    multiplied by 10^6.
  - The backend keeps each unfinished `SKPaymentTransaction` keyed by its
    id, for `finish`. Failed and cancelled transactions are finished at
    once, as StoreKit requires.
  - `SKPaymentQueue.canMakePayments` answers `can_pay`.
- Haptics: `UIImpactFeedbackGenerator`, `UISelectionFeedbackGenerator`
  and `UINotificationFeedbackGenerator`, made once and prepared ahead.
- Share: `UIActivityViewController`, presented on the key window's root
  view controller. On iPad it needs a popover anchor (the window's
  centre), or UIKit raises an exception.
- Review: `SKStoreReviewController requestReviewInScene:`. Settings:
  `openURL:` with `UIApplicationOpenSettingsURLString`.
- Secure storage: the Security framework's C API (`SecItemAdd`,
  `SecItemCopyMatching`, `SecItemUpdate`, `SecItemDelete`) over a
  `CFDictionary`. The `kSec…` keys come from `dlsym`.
- Games: `GKLocalPlayer`'s `authenticateHandler`, a block that may hand
  back a view controller to present. Then `GKLeaderboard
  submitScore:…` and `GKAchievement reportAchievements:`. Needs the
  Game Center entitlement.
- Push (last): `registerForRemoteNotifications`. The token arrives in the
  app delegate's `didRegisterForRemoteNotificationsWithDeviceToken:`,
  which is added to SDL's delegate class at run time, and comes out as
  `.PushToken(text)`. Needs the `aps-environment` entitlement. Sending a
  push needs a server and is out of scope.

## 6. The desktop backend

It lets a game run its whole store and notification logic on a PC, and
`lilac test` check it:

- The store knows the products the game added, with made-up titles and
  `$0.99` prices. `Store.simulate(.Succeed | .Cancel | .Fail | .Pending)`
  picks what the next `buy` does, and `LILAC_MOBILE_STORE=cancel` sets it
  from outside. Owned non-consumables come back from `restore` for the
  rest of the run.
- Permission is `Granted`. A scheduled notification is listed by
  `Notifications.pending()`, and at its time it prints one line to
  standard error.
- Haptics, share and review print one line each, or nothing under
  `Mobile.quiet()`.

## 7. Build and manifest

- `[ios] info`: extra `Info.plist` keys (text, booleans, arrays of text;
  the TOML reader has no numbers), for usage strings such as
  `NSUserTrackingUsageDescription` and for `UIBackgroundModes`. A key the
  build writes itself is `E076`.
- `[ios] capabilities = ["push", "game-center"]`: the build checks the
  chosen profile's entitlements (`aps-environment`,
  `com.apple.developer.game-center`). If one is missing, the build fails
  before signing with what to turn on and where. Today the app would
  only fail at run time with Apple's own message.
- Frameworks: the backend finds classes by name at run time, so it links
  no framework symbol, but the framework must be loaded. The example's
  and the template's `[ios] frameworks` list `UserNotifications`,
  `StoreKit`, `GameKit` and `Security`, and a missing one is the
  `Class.named` panic above.

## 8. Phases

Sizes compare the phases with each other.

| phase | what | size |
|---|---|---|
| 0 | The C ABI widening fix (below); `[ios] info`; `examples/ios` working on a Mac | S–M |
| 1 | `ObjC` | M |
| 2 | `Mobile`'s portable surface, the event queue, the desktop backend, its tests | S |
| 3 | Notifications on iOS | S–M |
| 4 | Store on iOS | L |
| 5 | Haptics, share, review, settings, secure storage | S |
| 6 | Game Center; `[ios] capabilities` | M |
| 7 | Push token | S (most of it is Apple account setup) |

Phases 0 to 4 are what the owner asked for. The rest can wait until a
game needs them.

**Phase 0, the ABI fix.** Clang marks 8- and 16-bit C arguments
`zeroext`/`signext` on Apple arm64 and x86-64: `bool` and `unsigned
char` zero-extend, `signed char` and `short` sign-extend. On those
targets the caller must widen them to 32 bits, and clang's callees rely
on it. AArch64 Linux has no such marks. Lilac emits none:
`take: extern function (b: CBool, c: Uint8, s: Int8, h: Int16)` lowers
to `declare void @take(i8, i8, i8, i16)` for `aarch64-apple-ios`, where
clang has `(i1 zeroext, i8 zeroext, i8 signext, i16 signext)`. The same
holds for an `export`'s small return value read by C.
`crates/lilac-cli/tests/c_abi.rs` filters these attributes out of its
comparison, so it cannot see the difference. SDL calls with `bool`
arguments have this bug today and work only because the upper bits
happen to be zero. Objective-C passes `BOOL` (a `bool` on arm64)
everywhere, so it must be fixed first.

Clang (18, `bool`, `unsigned char`, `signed char`, `short`, `unsigned`
arguments) widens on x86-64 Linux and macOS, 32-bit x86, 32-bit Arm,
RISC-V, Apple arm64 and WebAssembly. It does not widen on AArch64 Linux
or Windows, and on x86-64 Windows it widens only `bool`. RISC-V 64 also
sign-extends every 32-bit integer, `unsigned` included. Structures are
never widened on any target.

What goes wrong without it. `int widen(short s) { return s; }` compiles
to a bare `ret` on Apple arm64 and x86-64: it trusts the caller to have
widened `s`. AArch64 Linux widens it itself (`sxth`). So the upper bits
are read as part of the value:

- **Today, with no widening at all:** the upper bits are whatever the
  register held. A `bool` or `Uint8` can arrive as junk, and that
  usually works only by luck.
- **With zero-filling:** every unsigned value arrives right. A negative
  8- or 16-bit signed value arrives as a large positive one: −1 is
  `0x0000FFFF`, so `widen` returns 65535.

Signedness matters only in that second case, and that case is rare.
Across all of `libraries/` and `Standard`, 682 extern slots are unsigned
8/16-bit or `bool`. Only five SDL functions take a signed one by value:
`SDL_SetJoystickVirtualAxis`, `SDL_SetJoystickVirtualBall`,
`SDL_WriteS8`, `SDL_WriteS16LE` and `SDL_WriteS16BE`. Two more return
one (`SDL_GetJoystickAxis`, `SDL_GetGamepadAxis`), which is safe, since
Lilac assumes nothing about what it receives.

The fix (decided 2026-12-11): sizes in the compiler, signs in the
bindings. The compiler learns nothing about signedness.

- **Zero-fill what Lilac produces.** Lilac zero-extends every 8- and
  16-bit C scalar it hands to C, on every target. That means call
  arguments and an `export`'s result, where the slot is a bare `@bitN`
  or a structure wrapping exactly one (`abi_slot`'s `true`). An extra
  widening costs one instruction where C does not need it, so there is
  no per-target table. RISC-V 64 also needs every 32-bit integer
  sign-extended, which is a rule of size, not sign.
- **Assume nothing Lilac receives** (an `export`'s parameters, a call's
  result). That also covers GCC, whose x86-64 callers do not widen even
  though clang-built code relies on it.
- **Signed small values go through the binding.** A sign-extended 32-bit
  integer in the register is exactly what C expects for a widened
  `signed char` or `short`. So `lilac-bindgen` declares such a parameter
  (and an `export`'s result) as `CInt`, and the caller converts with
  `as`, which sign-extends. Hand-written `extern`s follow the same rule,
  written in `AGENTS.md`. One exception: Apple arm64 packs stack
  arguments by size, so past the eighth integer argument the binding
  keeps the small type and `SKIPPED.md` says why. None of the five SDL
  functions comes close.
- **Structures are unchanged.** Clang never widens a structure's
  contents on any target. A real structure still goes through `classify`;
  a C structure with one `uint8_t` field comes out of `lilac-bindgen`
  over `Uint8`, two levels deep, so it passes as a structure and is not
  widened. Eithers pass as their C structure, as before.
- **Plumbing.** `CSignature` adds `zeroext` on those call arguments and
  on an export's 8- and 16-bit result.
- **Test.** `c_abi.rs` stops filtering the attributes and checks that
  Lilac widens every argument clang widens: zero for unsigned, and for
  signed ones the 32-bit slot bindgen writes.

## 9. Tests

- Host, every OS: `libraries/Mobile/tests` (`lilac test`, the desktop
  backend). It covers the queue, each store flow under each simulated
  outcome, notification bookkeeping, and argument errors. It also checks
  that a portable call with no backend arm lands on the desktop one.
- Every OS: `crates/lilac-cli/tests/ios_link.rs` also links a program
  using `Mobile` for the three iOS triples against the stand-in SDK.
  Classes are found by name, so it needs no framework stubs.
- macOS only (skipped elsewhere): a run test for `ObjC`, linked with
  `--libc` and `-framework Foundation`. It does an `NSString` round trip,
  calls a class built with a Lilac method, and passes a block to
  `-[NSArray enumerateObjectsUsingBlock:]`, which Foundation calls
  synchronously.
- By hand, on a phone: `examples/mobile`, with a button per service
  (notify in 10 seconds, buy, restore, haptics, share, review) and a
  checklist in its README.

## 10. Android, later

Android is its own plan, and a bigger one than iOS was:

- Targets: `aarch64-linux-android`, plus `x86_64-linux-android` for the
  emulator.
- A shared library. Android starts an app in Java; SDL's `SDLActivity`
  loads `libmain.so` and calls `SDL_main`. `lilac build` makes only
  executables today.
- The NDK's sysroot. `Standard`'s Linux layer makes raw system calls,
  which Android's seccomp filter mostly allows; that needs checking.
- Packaging: Play Billing and Play Games come from Maven as Android
  libraries, so the practical build is a generated Gradle project that
  `lilac build` writes and runs, producing an AAB for Play.
  - Signing uses a keystore.
  - `lilac run` uses `adb install` and `am start`.
- Java: SDL's classes, plus `Mobile`'s helper (`libraries/Mobile/Android/java`),
  which wraps `BillingClient`, `NotificationManager` with `AlarmManager`,
  vibration, share intents and Play's review API.
- JNI from Lilac:
  - `SDL_GetAndroidJNIEnv()` and `SDL_GetAndroidActivity()`.
  - `jni.h` bound by `lilac-bindgen`.
  - The `JNIEnv` table called through function values, using the `…A`
    forms, which take arrays instead of C varargs.
  - Java's `native` methods call Lilac `export`s named `Java_…`.

How the surface maps:

| Mobile | iOS | Android |
|---|---|---|
| `request_permission` | `requestAuthorizationWithOptions:` | `POST_NOTIFICATIONS` (13+; granted before) |
| `schedule` | `UNNotificationRequest` | `AlarmManager` and a receiver that posts the notification |
| `channel` | ignored | `NotificationChannel` (required) |
| `badge` | the app badge | ignored |
| `.NotificationOpened` | the delegate's response | the launch or `onNewIntent` intent |
| `fetch` | `SKProductsRequest` | `queryProductDetailsAsync` |
| `buy` | `SKPaymentQueue addPayment:` | `launchBillingFlow` |
| `finish` | `finishTransaction:` | `consumeAsync` / `acknowledgePurchase` |
| `restore` | `restoreCompletedTransactions` | `queryPurchasesAsync` |
| `Haptics` | feedback generators | `performHapticFeedback` / `Vibrator` |
| `Share` | `UIActivityViewController` | `ACTION_SEND` chooser |
| `Review` | `SKStoreReviewController` | Play In-App Review |
| `Games` | GameKit | Play Games Services v2 (sign-in is automatic) |
| `SecureStorage` | Keychain | Android Keystore |
| push token | APNs | FCM, which needs Firebase: deferred |

## 11. To check on a Mac

- That `UNUserNotificationCenter` and `SKPaymentQueue` accept a delegate
  and an observer before `UIApplicationMain` runs (`Mobile.start` in
  `main`). If they do not, `start` moves into SDL's
  `didFinishLaunching`, through a method added to its delegate.
- That the stack blocks are copied by every API they are given to.
- Testing purchases. Simulator purchases need Xcode's StoreKit testing,
  which only works when Xcode launches the app, so `lilac run` cannot use
  it. The test path is a phone with a Sandbox account, which needs:
  - an app record in App Store Connect;
  - the products created there;
  - the Paid Apps agreement signed.

  The desktop backend covers the game's own logic.
- StoreKit's Objective-C API has been deprecated since iOS 18 (replaced
  by StoreKit 2, which is Swift only). It still works, and developers
  report it working on iOS 26. `SKStoreReviewController` is deprecated
  the same way, replaced by Swift's `AppStore.requestReview(in:)`.
- `__ulock_wait2` (`docs/ios-plan.md`) is still the other App Store
  question.

## 12. Decisions

1. **The store's API** (decided 2026-12-11): StoreKit's Objective-C API
   through `ObjC`. It is all Lilac, needs nothing new in the build, and
   works on today's iOS. The alternative was StoreKit 2 through a small
   Swift file in the library: its `@_cdecl` functions would be C entry
   points for the backend. That needs the build to run Xcode's `swiftc`
   and to link the Swift runtime with lld. The runtime is in iOS since
   12.2, and Swift objects name their libraries in linker options, which
   lld reads, but this is unverified. The backend boundary is the same
   either way, so moving later changes no game.
2. **Scope of the first cut** (decided 2026-12-11): phases 0 to 4,
   notifications and purchases, with the rest when a game needs them.
3. **The widening rule** (decided 2026-12-11, phase 0): sizes in the
   compiler, signs in the bindings. The compiler zero-fills every 8- and
   16-bit value it hands to C and assumes nothing about what it
   receives. A signed small parameter is declared 32-bit in its binding.
   - Rejected: a `signed structure` marker. It would be a language
     feature for five SDL functions, when the binding can already say
     it.
   - Rejected: signed builtin scalars (`@int8`). They would duplicate
     every bit type through typeck, LIR and the backends, when Lilac
     keeps signedness in operations.
