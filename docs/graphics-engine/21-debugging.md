# 21. Measuring and debugging

A graphics engine is hard to debug because the failure is usually a picture that looks
slightly wrong. These are the tools that have been the most useful for this one.

## Unit tests

Everything that doesn't need a GPU is covered by `test` blocks, right next to the code.
Run them all with:

```bash
lilac test
```

That's 30 tests in the finished engine. They cover compiling every shader for both
targets and the slot plans, input, the board's rules, SVG parsing, clipping, chunk
files, relocating chunks into slots, clutter placement, worker threads, and audio
filter maths. Under `lilac test`, `ShaderSettings` is strict, so a test that misuses a
shader fails instead of printing a message and carrying on. Clipping and clutter are the kind of code where a mistake is invisible until
a player walks across one specific spot, and tests are the only sensible defence.

## Timing a pass

SDL_GPU has no timestamp queries, so you can't ask how long something took on the GPU. A
crude method works well, though. Record one pass many times into a command buffer, submit
it, wait, and divide. `render_only` is why the renderer can do it.

```lilac
// file: src/Waffle/Render/profiler.lilac
using Waffle.Math
using Standard
using Standard.Io

/// SDL_GPU has no timestamp queries, so a pass is timed by running only it,
/// many times, in one command buffer, and waiting for the GPU.
Profiler: structure {
    iterations: Int
    frequency: Uint64

    new: function (iterations: Int) Profiler => Profiler {
        iterations = iterations
        frequency = SDL.Time.performance_frequency()
    }

    /// Milliseconds since the performance counter read `before`.
    since: function (self: Profiler, before: Uint64) Float64 =>
        (SDL.Time.performance_counter() - before).to_float64_rounded() * 1000.0 / self.frequency.to_float64_rounded()

    /// Submits `frame`, waits, and says how long each of the iterations took.
    finish: function (self: Profiler, frame: lent Frame) each: Float64 {
        before: Uint64 = SDL.Time.performance_counter()
        frame.finish()
        each = self.since(before) / self.iterations.to_float64_rounded()
    }

    /// Prints each enabled pass's cost. A whole frame must have run first,
    /// so that every pass finds what it reads on the board.
    measure_passes: function (self: Profiler, engine: ref Engine, view: View, lighting: Lighting, water: WaterBody, scene: ref SceneBuffers) nothing {
        renderer: ref Renderer = ref engine.renderer
        pass: Int = 0
        loop if pass < renderer.pass_count() {
            if renderer.is_enabled(pass) {
                frame: Frame = engine.begin(ref scene)
                i: Int = 0
                loop if i < self.iterations {
                    renderer.render_only(pass, ref frame, view, lighting, water)
                    i += 1
                }
                print_line($"  {renderer.pass_name(pass)}: {self.finish(ref frame).fixed(2)} ms")
            }
            pass += 1
        }
    }
}
```

There are three things to know when you read the numbers.

**The clock starts at the submit**, so what you get is the GPU's work and not the time
it took to record it. Recording is far slower in Debug, where every by-name call is
checked code with no optimisation, than in Release. Read a pass's cost in either build, but judge a frame rate
only in Release.

**Use enough iterations.** A submit and a fence wait have a fixed cost of their own, and
running a pass many times shares it out. The demo uses 24.

**The low-end GPU is the one that matters.** A desktop GPU will run anything in this book
in well under a millisecond, which tells you nothing. Keep a low-end device to test on,
and ask for it with `EngineSettings.low_power = true`.

## Looking at intermediate results

The most valuable debug tool is being able to see any texture on the board. With a pass
in the list, you can show anything you like:

```lilac
run: function (self, frame: ref Frame) nothing {
    // A temporary debug pass: show the sun's visibility in place of the picture.
    self.program.texture("input", frame.board.texture("sun"))
    self.program.image("output", self.output)
    frame.dispatch(ref self.program, self.output.get_width(), self.output.get_height(), 1)
    frame.board.publish("final", self.output)
}
```

Put it last, give `output` the format `post` gives `final`, and use a small shader that
copies its input and applies a scale to bring the values into view, and you have a viewer
for anything. `renderer.published(name)` gives you the same textures from outside, for a
readback.

And you can turn passes off. Each of these is one line, and answers the question "which
pass did that?":

```lilac
engine.renderer.set_enabled("fog", false)
engine.renderer.set_enabled("water", false)
```

## External tools

**RenderDoc** works with SDL_GPU on Vulkan, and shows you every pass, its textures and
its bindings. Attach it before anything else when a pass is outright black.

**Vulkan validation layers** catch API misuse: wrong usage flags, bad barriers. They were
not available on the machine used for this guide, which means a misuse that happens to
work on these drivers may remain. Run with them on before you ship.

**Debug names.** Inside Waffle, `SDL.GPU.CommandBuffer.push_debug_group` and
`pop_debug_group` name a stretch of work, which makes RenderDoc's output readable.

**Counting passes.** `frame.pass_count()` says how many SDL passes the frame began. On
a tiled GPU, each costs a store and a load of its targets, so a number that grows when
you add a draw is worth a look: draws on the same `DrawTargets` share one pass, and a
draw on other targets, or a dispatch, between two of them splits it.

## A field guide to wrong pictures

Some of these happened while this engine was being built, and the rest are what its
design is most likely to produce.

| What you see | What it was |
| --- | --- |
| Solid white picture | Fog density too high, with the sun's brightness scattered straight into the camera |
| Black picture, no error | Almost always a swapped sign in the camera or a depth range that clips everything |
| Lit from behind | A sign in `front` in the G-buffer shader |
| Light crawls when scrolling | The light domain isn't snapped to the top cascade's spacing |
| Glowing walls | The bilinear fix is off, or a wall's thinner than a texel |
| A bright line around everything standing in water | `Resolve` kept the nearest z, not the farthest |
| The pond has visible walls | The left/right test must be at z = 0, in the column the ray crosses it |
| Notches in the waterline | It was moved by the small ripples, not only the swell |
| A hairline across a clipped chunk | Two rows of caps a tiny distance apart weren't merged |
| A panic when a slot is reused | An evicted slot's `occluders` wasn't reset |
| A bright rim along chunk borders | Normals baked from the clipped outline instead of the padded one |
| A shader says "has no `X`; did you mean `Y`?" | The pass and shader disagree on a name: fix either one |
| `entry point not found` from SDL | Slang names every SPIR-V entry point `main`, and Metal's keep their source name |

Notice what isn't in the table: a value landing in the wrong field, or a resource bound to
the wrong slot. Those don't produce a wrong picture here, because the by-name API turns
them into a message on the console.

## Lilac rules you'll trip over

Every one of these stopped a build of this engine at least once.

| What goes wrong | What to write |
| --- | --- |
| `==` and `!=` need exactly one type on both sides | `count == 0 as Int`, `q != (0.0 as Float32)` |
| An operator on your own type takes exactly what its hook says, so a bare literal doesn't fit | `v * (0.5 as Float32)` |
| `x * -0.12` and `-20.0 + y` don't compile with a `Float32` | `0.0 - x * 0.12`, `y - 20.0` |
| `as` exists only where every value fits, so not between `Int` and `Uint`, or `Int32` and `Uint32` | `x.to_uint32_wrapping()` |
| `@size_of(T)` is a `@bit_native` | `(@size_of(T) as Uint).to_int_wrapping()`, or a helper like `byte_size` |
| `return` takes no value | Name the out and assign it |
| A call that can fail must be handled where it's made | `if f() -> value: T { … }`, or `value: T = f() else { … }` |
| A guard works only on a declaration, and its block has to leave | Use the capture form otherwise |
| `List.pop` gives an `Optional`, so it has no `-> capture` of its own | `match list.pop() { .Some -> d: T { … } .None { … } }` |
| A `match` used as a value needs an `else` | Add one, even when every variant is named |
| `ref` of a call's by-value result is `E010` | A `readonly` parameter takes the value bare, or name it first |
| `ref self.field` through a `readonly` self is `E082` | Read it, or make the method take bare `self` |
| `ref self.field` through a bare `self` given to a `ref` parameter is `E084` | Declare the parameter `lent` if it keeps nothing, else the method `self: ref T` |
| `readonly` isn't allowed on an ordinary structure field | Use a `ref` |
| A multi-line call needs commas | Only structure literals are separated by newlines |
| `@compile_error` has to sit in an arm that's decided at compile time | Put it under a test like `@is_same(T, U)` |
| A type of your own called `Box` is ambiguous beside `Standard.Box` (`E029`) | Choose another name, or a `using … as` |
| Every file needs its own `using`s | There's no inheritance between files of a folder |

## Debugging the Lilac side

`lilac build` includes stack traces in Debug mode, so a panic shows you the whole chain,
which is what you want when `Board.texture` panics deep in a pass.

`--timings` shows where compile time goes, if the project gets large.

Remember that native Windows programs get no command-line arguments, so use environment
variables for test modes, the way `main` does at the end of the next chapter.
