# 8. The frame as a list of objects

This chapter is the backbone of the renderer. It's short on graphics and long on
structure, and everything that follows hangs from it.

The goal is an engine you can take apart. A game should be able to drop the
clouds, replace the water, or put its own effect between two passes, without
changing the engine or even recompiling it conceptually. So:

- **Each pass is one object in one file**, with its own settings, shaders and
  textures. Nothing else knows what's inside.
- **The renderer is an ordered list of passes.** It knows nothing about clouds or
  water, only "run these in order".
- **Passes communicate through a board**, a little table of named textures. A
  pass reads what earlier passes published and publishes what it made. It never
  names another pass.

Lilac has no inheritance, and doesn't need it. It has what
`Standard.Heap.Allocator` and `Standard.Io.Writer` use: **an interface is an
object's address plus function references**. A type is a pass by having a `run`
function, and that's the entire contract.

## Numbers that define the picture

<<< src/Waffle/Render/settings.lilac#uses,sizes >>>

Everything else follows from these. The `MARGIN` is one extra pixel per side, the
price of smooth scrolling, as chapter 15 explains. The light domain is bigger than
the view, so that a light just off-screen still lights the screen.

## Tools

Every pass needs the device, the shader library and the G-buffer's scale.
Rather than pass each separately, there's one small value that holds them,
and makes textures and shaders for the passes.

<<< src/Waffle/tools.lilac#tools >>>

`Tools` is copied freely: into every pass, into every frame. Copying it
copies a device handle (shared, so nothing is made or freed), a reference to
the library and an `Int`. A texture it makes releases itself with its last
copy, so `Tools` owns nothing and has nothing to clean up.

`record` gives a `Recorder` for work done once, at start-up, such as the
scene's uploads below. Everything that runs every frame records through
the frame instead.

## What a frame looks at

Four plain values describe a frame. Think of these as the arguments to a pure
function from the world to the picture.

`View` is the camera. Chapter 13 will explain `distance`.

<<< src/Waffle/Render/view.lilac#uses,view >>>

`domain_origin` is the crucial detail in that file. It snaps to multiples of 32 so
that the light probes stay put in the world as the camera moves. If they moved with
the camera, the light would crawl.

`Style` is how far the picture leans from a photograph towards a painting (chapter
16), in one object that's read by every pass that has an opinion:

<<< src/Waffle/Render/view.lilac#style >>>

`Lighting` is the outdoors:

<<< src/Waffle/Render/view.lilac#lighting >>>

And `WaterBody`, one slab of water, covered in chapter 14:

<<< src/Waffle/Render/view.lilac#water >>>

## Buffers, written in a frame

Chapter 2's `Buffer` had no way for a game to fill it. Here is the whole
file: `write` takes a frame and a list, and the private helpers make a
buffer, or upload one in a copy pass at start-up.

<<< src/Waffle/buffer.lilac replace >>>

## The scene on the GPU

`SceneBuffers` is everything a frame draws, in the GPU's memory, and it's the only
place that has to know how a `ShapeBook` becomes buffers. Note that the first
`occluder_count` instances are the ones that block light, a convention the light
pass relies on so it can draw only those.

<<< src/Waffle/Render/scene_buffers.lilac#uses,buffers >>>

`create` records its uploads and the normal bake into one `Recorder`, then
`finish`es it, which submits and waits: start-up work is done when
`create` returns. The uploader is the scene's own, big enough for the whole
book, and goes with it.

And this is where the normal bake from chapter 6 is launched: one dispatch per
shape, each writing its own rectangle.

<<< src/Waffle/Render/scene_buffers.lilac#bake >>>

`ShaderParameters` keep their values, so the loop only sets what differs per
shape, and the curves and output are bound once. Notice how little ceremony
the by-name API needs: this is the whole CPU side of chapter 6.

## The interface

<<< src/Waffle/Render/pass.lilac#uses,pass >>>

There's some apparent trickery in `of[T]`, so let's go through it. `ref T.run`
is the address of `T`'s `run` method, whose first parameter is `self`, a `ref T`.
The `Pass` stores it with that first parameter erased to `ref unknown`. A `ref`
is a pointer whichever way it's typed, so calling through the erased version is
exactly calling the original. Two casts through `ref unknown` are how Lilac
insists you say "I know what I'm doing".

If `T` has no suitable `run`, the instance `Pass.of[T]` doesn't compile, and you get
an error at your `add[T]` call. So in spite of the erasure, this is statically
checked: **a type is a pass by having `run: function (self, frame: ref Frame) nothing`**.

`destroyer` is the same trick with `destroy_object[T]`, a generic function whose
instance knows how to free a `T` from the heap and run its `@on_drop`.

## The board

<<< src/Waffle/Render/pass.lilac#board >>>

The names are short and a frame publishes about a dozen, so a list searched
from the front is all `Published` needs. It is generic, so the test below
can try its rules on `Int`s, with no GPU.

A disabled pass doesn't publish anything, and the pass after it reads whatever
was last published under that name. That's the entire mechanism for optional
passes. `"color"` is simply "the picture so far": shade publishes it, fog replaces
it with a foggy version, water replaces that with a watery one. Take fog away and
water reads shade's output, with no change to either.

If a pass needs something nobody published, it stops, and says exactly who needs
what:

```text
the `shade` pass needs `sun`, which no earlier pass has published. So far: albedo normal light surface
```

## The frame

Passes receive one `Frame`, which holds everything they may look at, and
everything they do goes through it. It records statefully: a pass never
begins or ends anything. `dispatch`, `draw`, `Buffer.write` and `read_back`
each open the SDL pass they need through the frame's `Recorder`, and
`submit`, or dropping the frame, ends what is open and sends the work.
Like the command buffer's, `submit` leaves the frame in place, and a
second one panics. It also has three helpers for what many passes have in common.

<<< src/Waffle/frame.lilac >>>

`write` copies the values into the engine's uploader, mapping it the first
time in a frame and again, without cycling, for each later write, then
queues the copy. A buffer written halfway through the frame is seen with
its new values by what runs after, and with its old ones by what ran
before, because the GPU runs the frame's work in order.

Recording stays on one thread. A frame is one command buffer, SDL's
command buffers belong to the thread that acquired them, and the
swapchain belongs to the window's thread. Nothing in the frame is shared,
so nothing is locked.

A readback is what tests and screenshots use. The frame gives it a slot,
and fills in the slot's fence when it is submitted, so the readback knows
when its texels are there:

<<< src/Waffle/readback.lilac >>>

<<< src/Waffle/picture.lilac >>>

<<< src/Waffle/bitmap.lilac >>>

And a test of the board's rules. These tests don't touch the GPU, so they run
anywhere `lilac test` does:

<<< src/Waffle/Render/pass.lilac#tests >>>

## The renderer

Now the part that holds the list. It's about a hundred lines, with no
knowledge of what any pass does.

<<< src/Waffle/Render/renderer.lilac#uses,renderer >>>

`add[T]` moves the pass to the heap, so its address is stable, and hands back a
`ref T`. A game keeps that reference to change a setting later:

```lilac
fog: ref FogPass = ref renderer.add[FogPass]("fog", FogPass.new(tools, FogSettings.DEFAULT))
fog.settings.density = 0.002
```

`render` points the frame at the view, lighting and water, and starts a new
frame on its recorder, so the first pass on each target clears it again.
A frame can be rendered more than once before it is submitted, which is
how a screenshot lets the bounced light settle.

`render_only` runs one pass by itself, on the assumption that a full frame has
already published what it reads. That's what makes per-pass timing possible on an
API without timestamp queries, as chapter 21 shows.

## Adding a pass of your own

Here's all you need to know to write a pass, which is about to become routine:

```lilac
MyPass: structure {
    private {
        program: ShaderParameters
        output: Texture
    }

    new: function (tools: Tools) MyPass => MyPass {
        program = tools.shader("My")
        output = tools.target(.Rgba16Float, FINAL_W, FINAL_H)
    }

    run: function (self, frame: ref Frame) nothing {
        frame.read(ref self.program, "color")
        self.program.image("output", self.output)
        frame.dispatch(ref self.program, self.output.get_width(), self.output.get_height(), 1)
        frame.board.publish("color", self.output)
    }
}
```

A game writes passes the same way: chapter 22's demo adds one, with no
SDL in sight.

The next chapters are eight of these.

## The picture so far

The frame runs in this order, each step publishing textures for the next:

```text
g-buffer     albedo  normal  light  surface
light field  air  sdf  cascade0  sun
sky          background
clouds       background (replaces)
shade        color
fog          color (replaces)
water        color (replaces)
post         final
```

World coordinates throughout: **x right, y down, z away from the camera.** Normals
have z pointing at the camera. One world unit is one final pixel at z = 0.
