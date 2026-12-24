# Mobile

Notifications, the store, haptics, sharing, ratings and secure storage, by the
same calls everywhere. Mount it beside `Standard`:

```toml
[libraries]
Mobile = "path/to/libraries/Mobile"
```

```lilac
main: function () nothing {
    Mobile.start()
    Store.add_product("coins_100", .Consumable)
    Store.fetch()
    SDL.run_app(ref game)
}
```

Whatever a phone answers later comes out of `Mobile.poll()`, called once a frame.

**So far there is only the simulated phone**, on every system. It sells the
products a game adds at made-up prices, answers for the player, and prints what a
phone would show (`Mobile.quiet()` stops that). The iPhone's part needs a Mac to be
written against (`docs/roadmap.md`, stage 17); a game will not have to change for it.

To try what can go wrong:

- `Store.simulate(.Cancel)`, `.Fail`, `.Pending` or `.Offline` picks what the store
  does next. `Store.simulate_approval()` agrees to what is pending.
- `Mobile.start()` again does what starting the game again does: purchases that
  were not finished come back.
- `Notifications.simulate_permission(.Denied)` says no, `Notifications.pending()`
  lists what is scheduled, and `Notifications.simulate_open(id)` taps one.

Call it from one thread, the main one. The compiler refuses anything else (`E103`).

`lilac test` in `tests` runs its tests.
