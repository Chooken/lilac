# iOS games: plan

> Status: built (2026-12-11), not yet run on a Mac. Goal, from the owner: write an iOS
> game in Lilac over SDL3, with `lilac build` doing as much as it can,
> bundling and signing included. Building may need a Mac (Xcode's SDK,
> `codesign`, the Simulator); a phone build needs an Apple developer
> account.

The compiler gains a target and its link facts. Everything about how an
app starts belongs to libraries (`standard-not-blessed`): `Standard`
learns that iOS is a Darwin system, and the `SDL` wrapper hands control
to SDL's UIKit loop. The build tool learns to make an app bundle.

## 1. Targets

- `Os::Ios` (`ios`, `@builtin.Os.Ios`), and the ABI component
  `simulator` (`Abi::Simulator`). The accepted triples are:
  - `aarch64-apple-ios`: devices.
  - `aarch64-apple-ios-simulator`: the Simulator on Apple silicon.
  - `x86_64-apple-ios-simulator`: the Simulator on an Intel Mac.

  `x86_64-apple-ios` (no device has it) and `simulator` on any other OS
  are `ParseError::Unsupported`.
- `Os::is_apple()` (macOS or iOS) replaces every `Os::Macos` test that
  means "Darwin": the C ABI (`abi.rs`), the entry wrapper's C `main`
  shape (`LC_MAIN`), the thread-local trace head, `@builtin.Target.libc`
  (libSystem is the C library), the 16 KiB page, and
  `passes_c_aggregates`.
- `LinkInfo`: Mach-O, with `platform` (`macos`, `ios`,
  `ios-simulator`). iOS has no `toolchain/` stub. It links against the
  SDK (below), since a game needs UIKit, Metal and the other frameworks,
  whose stubs only the SDK has.

## 2. Standard

`match` is not exhaustive, so an `Os` function with no `.Ios` arm would
quietly do nothing. The fix is not to add `.Ios` beside each of the 39
`.MacOs` arms, but `Standard.Os.PLATFORM`, a constant of Standard's own
either `Platform` (`Windows`, `Linux`, `Darwin`, `None`), read from
`@builtin.Target.os`. Every portable function matches on it. Both
targets keep using the raw namespace `Os.MacOs`: the libSystem calls are
the same on iOS. This stays library code; another library decides for
itself.

Not changed: `__ulock_wait2` is a private libSystem symbol. Apps that
use it run, but App Store review may flag it. iOS 17.4 and macOS 14.4
added `os_sync_wait_on_address`, the public replacement. Moving to it is
a separate change, made when the minimum version allows.

## 3. Manifest: `[ios]`

Read only when the target's OS is iOS:

| key | default | what |
|---|---|---|
| `bundle-id` | none, required | `CFBundleIdentifier` |
| `display-name` | `project.name` | the name under the icon |
| `version` | `"1.0"` | `CFBundleShortVersionString` |
| `build-number` | `"1"` | `CFBundleVersion` |
| `minimum-version` | `"15.0"` | `MinimumOSVersion`, `-platform_version` |
| `devices` | `"universal"` | `"iphone"`, `"ipad"` or `"universal"` |
| `orientations` | `["landscape"]` | `"portrait"`, `"portrait-upside-down"`, `"landscape"` |
| `icon` | none | a 1024×1024 PNG, compiled by `actool` |
| `resources` | `[]` | files and folders copied into the bundle |
| `frameworks` | `[]` | system frameworks to link (`-framework`) |
| `embed` | `[]` | `.framework`s or `.dylib`s copied into `Frameworks/` and signed |
| `link-args` | `[]` | linker arguments for iOS builds only |
| `team` | none | the signing team ID |
| `identity` | `"Apple Development"` | the `codesign` identity |
| `profile` | found | a `.mobileprovision` |
| `entitlements` | from the profile | a `.plist` |
| `info` | `{}` | more `Info.plist` keys; one the build writes itself is `E076` |
| `device` | the only one connected | the device `lilac run` installs on |

## 4. `lilac build` for iOS

1. Compile and link. The linker is the sysroot's `lld` with
   `-syslibroot <SDK>` (`SDKROOT`, else `xcrun --sdk iphoneos` or
   `iphonesimulator --show-sdk-path`), `-lSystem`, the frameworks,
   `-rpath @executable_path/Frameworks` and `-platform_version ios[-simulator]
   <minimum> <SDK version>`.
2. Write `<name>.app/` in the mode folder:
   - the executable;
   - `Info.plist`, generated, including the `DT*` keys and an empty
     `UILaunchScreen`, so the app runs full screen;
   - `PkgInfo`;
   - the resources, copied;
   - `Assets.car` and the icon entries (`xcrun actool`) when `icon` is
     set;
   - `Frameworks/` holding `embed`.
3. Sign it:
   - Simulator: ad-hoc (`codesign -s -`).
   - Device: the profile is copied in as `embedded.mobileprovision`.
     With no `profile` set, the build searches
     `~/Library/MobileDevice/Provisioning Profiles` (Xcode's place, and
     Xcode 16's `~/Library/Developer/Xcode/UserData/Provisioning
     Profiles`) for an unexpired profile whose application identifier
     matches `<team>.<bundle-id>` or a wildcard, preferring an exact
     match. The entitlements are the profile's own (`security cms -D`,
     then `plutil -extract Entitlements`). The embedded frameworks are
     signed first, then the app with `--entitlements`.

## 5. `lilac run`

`lilac run` builds, then:
- **Host target:** runs the executable with the arguments after `--`.
- **Simulator:** `xcrun simctl boot` (when none is booted), `install`,
  then `launch --console-pty`, so standard output shows in the terminal.
- **Device:** `xcrun devicectl device install app`, then `device process
  launch --console`.

## 6. SDL

- Add `aarch64-apple-ios` to the SDL bindings' targets. bindgen accepts
  iOS targets. Layouts on iOS are those of macOS, so only the
  `SDL_PLATFORM_IOS` declarations are new.
- `Sdl.run_app(main)` in the wrapper: on iOS it is `SDL_RunApp`, which
  starts UIKit and calls `main` once the app has launched; elsewhere it
  calls `main` directly. A game's `main` is one line, and the same code
  builds for every target.
- `scripts/build-sdl-ios.sh`: builds a static `libSDL3.a` for the device
  and the Simulator with CMake.
- `examples/ios`: an SDL window that follows a touch, with an `[ios]`
  section and the list of frameworks static SDL3 needs.

## Tests

- Unit tests: triples (parse, render, reject), `link_info`, iOS link
  arguments, `Info.plist` text, choosing a profile from a list,
  manifest keys (`E076` for a bad `bundle-id`, `devices`, orientation).
- `numeric_link.rs`-style object emission for the three iOS triples
  (no linking: the SDK is not on Windows or Linux).
- On a Mac only: a Simulator run test of `examples/ios`, skipped
  elsewhere.
