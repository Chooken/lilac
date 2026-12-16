# An iOS game with SDL3

A full-screen SDL3 window where a square follows your finger and each tap
changes its color. `src/main.lilac` is an ordinary SDL program: `main` hands
the game to `SDL.run_app`, which starts UIKit's app loop on iOS and simply
calls the game elsewhere, so the same code also runs on a desktop.

`lilac build` makes `build/<triple>/debug/lilac_ios.app`. It links against
Xcode's SDK, writes `Info.plist` from `[ios]` in `lilac.toml`, copies in the
resources, the icon and the embedded frameworks, and signs the app.
`lilac run` also installs it and launches it, with the game's output shown
in your terminal.

## What you need

- A Mac with Xcode, opened once so it finishes installing. Add an iOS
  Simulator in Xcode (Settings, Components) if none is listed.
- CMake, to build SDL3: `brew install cmake`.
- Lilac built on the Mac, with its sysroot (`scripts/package.sh`, or
  `LILAC_SYSROOT` pointing at one).
- An SDL3 source release (3.2 or later) from
  <https://github.com/libsdl-org/SDL/releases>.

## In the Simulator

```bash
scripts/build-sdl-ios.sh ~/Downloads/SDL3-3.4.0
lilac run examples/ios
```

The script writes `examples/ios/sdl/iphoneos/libSDL3.a` and
`sdl/iphonesimulator/libSDL3.a`. `link-args` names them as
`sdl/{sdk}/libSDL3.a`, so each build picks the right one. `lilac run` boots
a Simulator if none is running (`--device="iPhone 16"` picks one), installs
the app and starts it.

## On your iPhone or iPad

A device runs only signed apps, and signing needs an Apple account (a free
one works, but its profiles last 7 days):

1. Turn on Developer Mode on the device (Settings, Privacy & Security),
   connect it, unlock it and trust the Mac.
2. Have Xcode install a provisioning profile for the bundle identifier.
   Create a new iOS App project in Xcode with the same bundle identifier
   as `bundle-id` in `lilac.toml` (change both to something of your own,
   such as `com.yourname.lilac-ios`). Pick your team under Signing &
   Capabilities, then run it once on the device. You only do this once
   per bundle identifier.
3. Put your team's ID in `lilac.toml` (`team = "ABCDE12345"`; Xcode shows
   it under Signing & Capabilities, or developer.apple.com under
   Membership).
4. Then:

   ```bash
   lilac run examples/ios --target=aarch64-apple-ios
   ```

`lilac build` finds the profile itself: the newest unexpired one in
Xcode's profiles folder that covers `team` and `bundle-id`. An exact
identifier is preferred over a wildcard. It signs with the `Apple
Development` certificate and the profile's entitlements. If more than
one certificate matches, set `identity` to one listed by
`security find-identity -v -p codesigning`. `profile` and `entitlements`
take a file of your own instead. With more than one device connected, pass
`--device=` with an identifier from `xcrun devicectl list devices`.

## Your own game

Copy this folder, then in `lilac.toml`:

- Set `bundle-id` and `display-name`.
- Set `icon` to a 1024×1024 PNG.
- Set `resources` to a folder of assets, which goes into the app beside
  the program.
- Adjust `orientations` and `devices`.

`lilac init` writes every `[ios]` setting into a new project's `lilac.toml`,
each with its default and a line on what it does.
