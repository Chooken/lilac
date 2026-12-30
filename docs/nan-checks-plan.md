# A calculation that has no answer says so

> Done (2026-12-30), as stage 34 of the [roadmap](roadmap-done.md).

`0.0 / 0.0` is a NaN. Every comparison with it is false, and it spreads through all that is worked
out from it, so what looks wrong in the end is far from the mistake. In Debug an operation or a
function of `Standard` that makes one panics where it happens, as an `Int` that overflows does.

## What others do

(r) was read, (s) is only a search's summary, (m) is from memory.

| Who | What it does |
|---|---|
| [Python](https://docs.python.org/3/library/math.html) (r) | `math.sqrt(-1.0)` raises `ValueError`. A function of `math` gives a NaN only when one went in. That is the rule here |
| [Julia](https://docs.julialang.org/en/v1/manual/faq/) (r) | `sqrt(-2.0)` is a `DomainError`. Its operators give NaN (m) |
| [Clang's sanitizer](https://clang.llvm.org/docs/UndefinedBehaviorSanitizer.html) (r) | `float-divide-by-zero` is there, but in no group: the result is defined, and 1 / 0 is no mistake in many programs. It asks about the divisor, not about NaNs |
| Unreal (s) | `ENABLE_NAN_DIAGNOSTIC` in Debug builds: its vectors look for a NaN when they are made. That finds one after it went in, and false ones in memory nobody has written |
| Unity (s) | refuses a NaN where a program gives it one, as a position |
| [glam](https://docs.rs/glam/latest/glam/f32/struct.Vec3.html) (r) | `normalize` panics under `glam_assert` when the result isn't finite, and `normalize_or_zero` never |
| [Godot](https://docs.godotengine.org/en/stable/classes/class_vector3.html) (r) | `normalized()` of a vector of length 0 is 0 |
| Zig, Swift | nothing found. `0.0 / 0.0` is a NaN in both (m) |
| The processor's own traps (s) | can stop at an invalid operation, but as a signal of the system, and an optimizer has to be told. Nothing found on Apple's processors having them |
| [FloatTracker](https://arxiv.org/abs/2403.15632), 2024 (r) | tells a NaN that is *made* from one that is passed on or lost in a comparison, since the first is the mistake. It found real ones in libraries for simulations. About 100 times slower |

## What counts

IEEE 754 calls these invalid operations. The standard's own text couldn't be read (its PDF has no
readable letters), so the list is from Annex F of
[C23's draft](https://www.open-std.org/jtc1/sc22/wg14/www/docs/n3220.pdf) (r), which takes them over
function by function. Each makes a NaN from numbers that are none, and nothing else does.

| Operation | No answer for |
|---|---|
| `+`, `-` | infinity - infinity |
| `*` | 0 * infinity |
| `/` | 0 / 0, infinity / infinity |
| `%` | an infinity on the left, 0 on the right |
| `multiply_add` | as `*`, then as `+` |
| `sqrt` | below 0 |
| `ln`, `log2`, `log10`, `log` | below 0; a base below 0, of 0 or 1 |
| `ln_1p` | below -1 |
| `asin`, `acos`, `atanh` | past 1 and -1 |
| `acosh` | below 1 |
| `sin`, `cos`, `tan`, and those of `_pi` | an infinity |
| `pow` | a number below 0 to a power that isn't whole |
| `root` | the 0th, or an even one of a number below 0 |
| `gamma` | whole numbers below 0, and -infinity |

`1.0 / 0.0` is no invalid operation: it is infinity, which compares and adds as one would expect.
It stays.

## Settled

- **`@builtin.Build.nan_checks`**, `build.nan-checks` and `--nan-checks=`, beside the ones for
  overflow and like them. On in Debug, off everywhere else. The compiler knows no more of it than that.
- **An operator asks about what goes in**, not whether a NaN came out. A constant is then refused where
  it is written (`E085`), and each case has its own words.
- **An elementary function asks about its result**, and only on its slow way: the quick way never
  has a NaN to give, so most calls pay nothing. The message has the numbers: `Float64.ln(-1.0) is not a number`.
- **A NaN that goes in comes out.** `min`, `max`, `lerp`, `clamp`, `inverse_lerp` and `remap` need nothing
  of their own: they are made of the operators, or make none.
- **`parse("nan")` gives a NaN.** The text says so, so nothing was calculated. `NAN`, `from_bits` and what comes
  from C or a file are the same.
- **Casts stay.** They make none, and what they do with one is in their names (`to_int32_truncated`).
- **The vectors of `Standard.Simd` don't check.** A lane has no `if`: a program works out both sides for
  all lanes and then picks, so a lane that has no answer is often one nobody wants. That goes for their
  functions too, so `Float32x4.ln` of -1 is a NaN where `Float32.ln` panics.
- **`Standard.Math` checks by itself**, being made of `Float32`s and `Float64`s. `normalized()` of a vector with no
  direction stays `ZERO`, as in Unity and Godot: it is what a program wants of a
  player who stands still.
- **`fract` and `ulp` of an infinity** panic. Neither is IEEE's, but both made a NaN from a number.
- **Inside the elementary functions nothing is checked.** They use NaN for "not sure", and infinities come up
  where a sum's error means nothing. They compute in a private `PlainFloat`
  (`plain_float.lilac`), a `Float64` whose operators never panic.

## What it costs

On this computer, the best of three runs (Waffle's drawing in Debug with the checks: of two; The Lost Grammar: of four). "Off" is `--nan-checks=off`.

| | Debug, off | Debug, on | Release, off | Release, on |
|---|---:|---:|---:|---:|
| `x * 0.999 + 0.25`, a million times | 4.6 ms | 8.4 ms | 1.16 ms | 1.16 ms |
| `1.0 / (x + 1.0)`, a million times | 6.7 ms | 10.4 ms | 3.15 ms | 3.16 ms |
| the sum of a list of a million | 8.6 ms | 9.6 ms | 0.57 ms | 0.59 ms |
| 1000 bodies that pull each other | 35 ms | 55 ms | 2.6 ms | 4.8 ms |
| `Float64.sin`, once (`bench/math`) | 126 ns | 120 ns | 9.5 ns | 11.0 ns |
| `Float32.ln`, once, with the sum around it | 50 ns | 51 ns | 4.4 ns | 8.0 ns |
| Waffle: a game's frame, where everything moves (five scenes) | 3.5 to 22.3 ms | 3.7 to 23.6 ms | 0.40 to 2.71 ms | 0.40 to 2.75 ms |
| Waffle: to draw 1000 people who all move | 9.9 ms | 15.5 ms | 1.96 ms | 2.42 ms |
| Waffle: to draw 8000 objects while the camera turns | 6.8 ms | 8.0 ms | 1.00 ms | 1.20 ms |
| The Lost Grammar: a frame in the refectory | 1.74 ms | 1.84 ms | 0.193 ms | 0.202 ms |
| The Lost Grammar: the castle built anew there | 23.7 ms | 24.3 ms | 1.89 ms | 1.95 ms |
| The Lost Grammar's program | 21.0 MB | 24.0 MB | 8.0 MB | 8.2 MB |
| To build it from nothing | 6.1 s | 6.7 s | | |

- **Debug**: a loop of nothing but arithmetic takes up to 1.8 times as long, a game's frame 3 to 7% longer. The elementary functions cost what they
  did, since they don't check inside.
- **Release changes nothing** with the checks off. All of `bench/math` as one part is the same code as before, but for four functions that are an
  instruction longer and two whose instructions differ a little. A large program is optimized in parts, and which function shares a part with which other one
  changes with every change of the program: so `tan` took a quarter longer there in a build of two parts.
- **Release with them** would cost a game's own frame 0 to 5%, and Waffle's drawing 13% over all scenes, and up to 42% in the smallest of them.

## What it found

- **Waffle and The Lost Grammar make no NaN.** In Debug, with the checks: Waffle's whole `tools/check.py` (531 tests, both samples with the same
  pictures, the editor and the flow tool playing by themselves) and The Lost Grammar's 326 tests and 118 pictures, the same as without.
- **`Standard`** made two: `ulp` and `fract` of an infinity. `move_toward` from an infinity to the same one made a third, which was a mistake: it is there already.
- **Four tests here** asked for one on purpose. They use the intrinsics now, `Float64.NAN`, or say what each build does.
- **A mistake in the checks themselves**: `multiply_add` refused a NaN that only passed through, beside an infinity. The test that compares every pair
  of twelve special numbers with the intrinsics found it.

## Decided

The owner, on 2026-12-30: **Debug alone checks**, and the setting is called **`nan-checks`**. Who wants it in Release says `nan-checks = true`.

A cheaper way would look at the result first and only then at what went in. It hasn't been tried: a constant would then need another way to be refused.
