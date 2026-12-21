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

```lilac
// file: src/Waffle/Render/settings.lilac
using Waffle.Math
using Standard

/// What the player sees, in final pixels.
VIEW_W: Int => 384
VIEW_H: Int => 216
/// One extra pixel each side, so the picture can shift by a fraction of one.
MARGIN: Int => 1
/// The picture's size. Everything else follows from these.
FINAL_W: Int => VIEW_W + MARGIN * 2
FINAL_H: Int => VIEW_H + MARGIN * 2

/// The light domain: what the cascades know about, in world pixels.
DOMAIN_W: Int => 512
DOMAIN_H: Int => 320
CASCADES: Int => 5
/// Pixels between cascade 0's probes.
SPACING0: Int => 2
/// The domain moves in steps of the top cascade's spacing, so probes never swim.
DOMAIN_SNAP: Float32 => 32.0

half_view: function () Vector2 => Vector2.new(to_f32(FINAL_W) * 0.5, to_f32(FINAL_H) * 0.5)
probes0: function () Vector2 => Vector2.new(to_f32(DOMAIN_W / SPACING0), to_f32(DOMAIN_H / SPACING0))
domain_size: function () Vector2 => Vector2.new(to_f32(DOMAIN_W), to_f32(DOMAIN_H))

/// `2^n`.
pow2: function (n: Int) value: Int {
    value = 1
    i: Int = 0
    loop if i < n {
        value *= 2
        i += 1
    }
}
```

Everything else follows from these. The `MARGIN` is one extra pixel per side, the
price of smooth scrolling, as chapter 15 explains. The light domain is bigger than
the view, so that a light just off-screen still lights the screen.

## Tools

Every pass needs the device, the shader library and the G-buffer's scale.
Rather than pass each separately, there's one small value that holds them,
and makes textures and shaders for the passes.

```lilac
// file: src/Waffle/tools.lilac
/// What every pass is built with: the device, the shader library, and the
/// G-buffer's scale. A texture made here is released when its last copy
/// is dropped.
Tools: structure {
    /// G-buffer pixels per final pixel, per axis. 2 anti-aliases; 1 keeps
    /// every edge on the pixel grid, the way hand-placed pixels are.
    scale: Int

    private {
        device: SDL.GPU.Device
        library: unsafe ref ShaderLibrary
        new: function (device: SDL.GPU.Device, library: ref ShaderLibrary, scale: Int) Tools => Tools {
            device = device
            library = ref library
            scale = scale
        }

        /// A texture of any shape; panics when the device cannot make it.
        texture: function (self: readonly Tools, kind: TextureKind, format: TextureFormat, usage: SDL.GPU.TextureUsage, width: Int, height: Int, depth: Int) texture: Texture {
            made: Texture = Texture.new(self.device, kind, format, usage, width, height, depth) else -> error: SDL.Error {
                @panic($"making a {width} by {height} texture: {error}")
            }
            texture = made
        }

        /// Records work done once, at start-up: submit it with `finish`.
        record: function (self: readonly Tools) Recorder => Recorder.new(self.device)
    }

    /// Values for the shader `shaders/<name>.slang`, loading it the first time.
    shader: function (self: Tools, name: @byte_buffer) ShaderParameters => ShaderParameters.new(ref self.library, String.new(name))

    /// A texture the compute shaders fill and everything else samples.
    target: function (self: readonly Tools, format: TextureFormat, width: Int, height: Int) Texture =>
        self.texture(.Flat, format, SDL.GPU.TextureUsage.SAMPLER.compute_write(), width, height, 1)

    /// A texture draws fill and compute shaders then sample.
    drawn: function (self: readonly Tools, format: TextureFormat, width: Int, height: Int) Texture =>
        self.texture(.Flat, format, SDL.GPU.TextureUsage.SAMPLER.color_target(), width, height, 1)

    /// A depth texture for draws, in the most precise format the device has.
    depth: function (self: readonly Tools, width: Int, height: Int) depth: Texture {
        format: TextureFormat = .Depth32Float
        if not self.device.supports_texture_format(gpu_format(format), .Flat, SDL.GPU.TextureUsage.DEPTH_STENCIL_TARGET) {
            format = .Depth24Unorm
        }
        depth = self.texture(.Flat, format, SDL.GPU.TextureUsage.DEPTH_STENCIL_TARGET, width, height, 1)
    }

    /// The driver the device runs on: "vulkan", "metal" or "direct3d12".
    driver: function (self: readonly Tools) String => self.device.driver()
}
```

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

```lilac
// file: src/Waffle/Render/view.lilac
using Waffle.Math
using Standard

/// The camera, set per frame.
View: structure {
    camera: Vector2
    /// D: how far the camera is in front of z = 0.
    distance: Float32
    z_near: Float32
    z_far: Float32
    time: Float32

    /// The usual lens, looking at `camera`.
    at: function (camera: Vector2, time: Float32) View => View {
        camera = camera
        distance = 600.0
        z_near = -200.0
        z_far = 3000.0
        time = time
    }

    /// The world position of the light domain's corner: snapped, so the
    /// probes stay put in the world while the camera moves.
    domain_origin: function (self: View) Vector2 => Vector2.new(
        ((self.camera.x - to_f32(DOMAIN_W) * 0.5) / DOMAIN_SNAP).floor() * DOMAIN_SNAP,
        ((self.camera.y - to_f32(DOMAIN_H) * 0.5) / DOMAIN_SNAP).floor() * DOMAIN_SNAP
    )
}
```

`domain_origin` is the crucial detail in that file. It snaps to multiples of 32 so
that the light probes stay put in the world as the camera moves. If they moved with
the camera, the light would crawl.

`Style` is how far the picture leans from a photograph towards a painting (chapter
16), in one object that's read by every pass that has an opinion:

```lilac
// file: src/Waffle/Render/view.lilac
/// How far the picture leans from a photograph towards a painting. One
/// object, read by every pass that has an opinion.
Style: structure {
    /// Light on surfaces comes in steps, this many per doubling; 0 is smooth.
    bands_per_stop: Float32
    saturation: Float32
    exposure: Float32
    bloom: Float32
    /// The same steps of light, for clouds. 0 is smooth.
    cloud_bands: Float32
    /// How many steps a cloud's opacity comes in. 0 is smooth.
    cloud_layers: Float32
    /// What a cloud's colour is multiplied by where it is dark...
    cloud_shadow: Vector4
    /// ...and where it is bright.
    cloud_light: Vector4

    /// As close to a photograph as the engine goes.
    REALISTIC: Style => Style {
        bands_per_stop = 0.0
        saturation = 1.0
        exposure = 0.9
        bloom = 0.05
        cloud_bands = 0.0
        cloud_layers = 0.0
        cloud_shadow = Vector4.new(1.0, 1.0, 1.0, 1.0)
        cloud_light = Vector4.new(1.0, 1.0, 1.0, 1.0)
    }

    /// Hand-painted: stepped light, hue-shifted shadows, punchy colour.
    PAINTED: Style => Style {
        bands_per_stop = 1.6
        saturation = 1.35
        exposure = 1.0
        bloom = 0.02
        cloud_bands = 2.5
        cloud_layers = 3.0
        cloud_shadow = Vector4.new(0.62, 0.68, 1.0, 1.0)
        cloud_light = Vector4.new(1.08, 1.02, 0.92, 1.0)
    }
}
```

`Lighting` is the outdoors:

```lilac
// file: src/Waffle/Render/view.lilac
/// The light outdoors, set per frame.
Lighting: structure {
    style: Style
    /// Towards the sun, unit length; z points at the camera.
    sun_direction: Vector4
    sun_color: Vector4
    /// What cascade rays that reach the top see.
    sky: Vector4
    /// What is left where the cascades know nothing.
    ambient: Vector4
    zenith: Vector4
    horizon: Vector4
    /// How far light gets into solid things before it falls to 1/e, per channel.
    edge_depth: Vector4

    /// A clear afternoon.
    daytime: function (style: Style) Lighting => Lighting {
        style = style
        sun_direction = Vector4.new(0.42, -0.72, 0.55, 0.0)
        sun_color = Vector4.new(2.2, 1.95, 1.5, 0.0)
        sky = Vector4.new(0.55, 0.72, 1.0, 1.0)
        ambient = Vector4.new(0.05, 0.06, 0.08, 0.0)
        zenith = Vector4.new(0.20, 0.38, 0.70, 1.0)
        horizon = Vector4.new(0.75, 0.80, 0.85, 1.0)
        edge_depth = Vector4.new(6.0, 4.0, 3.0, 0.0)
    }
}
```

And `WaterBody`, one slab of water, covered in chapter 14:

```lilac
// file: src/Waffle/Render/view.lilac
/// One body of water: a slab parallel to the screen.
WaterBody: structure {
    left: Float32
    right: Float32
    level: Float32
    z_near: Float32
    z_far: Float32
    /// Per world pixel, per channel.
    extinction: Vector4
    scatter: Vector4
    /// The thin line where the top of the water meets its cut-away front:
    /// rgb multiplies the light there, a is its thickness in final pixels.
    /// 0 thickness draws none.
    line: Vector4

    /// No water: an empty slab, far below everything.
    NONE: WaterBody => WaterBody {
        left = 0.0
        right = 0.0
        level = 1000000.0
        z_near = 0.0
        z_far = 0.0
        extinction = Vector4.new(0.0, 0.0, 0.0, 0.0)
        scatter = Vector4.new(0.0, 0.0, 0.0, 0.0)
        line = Vector4.new(0.0, 0.0, 0.0, 0.0)
    }
}
```

## Buffers, written in a frame

Chapter 2's `Buffer` had no way for a game to fill it. Here is the whole
file: `write` takes a frame and a list, and the private helpers make a
buffer, or upload one in a copy pass at start-up.

```lilac
// file: src/Waffle/buffer.lilac (replaces the earlier file)
using Standard
using Standard.Collections
/// `count` `T`s on the GPU, over `SDL.GPU.Buffer`. Copying one shares
/// the GPU buffer.
Buffer[T]: structure {

    private {
        buffer: SDL.GPU.Buffer
        count: Int
    }

    private {
        /// Room for `count` `T`s, used as `usage` says.
        new: function (
            device: SDL.GPU.Device,
            count: Int,
            usage: SDL.GPU.BufferUsage
        ) buffer: Buffer[T] else error: SDL.Error {
            info: SDL.GPU.BufferCreateInfo = SDL.GPU.BufferCreateInfo.new(usage, @size_of(T) * count)
            made: SDL.GPU.Buffer = SDL.GPU.Buffer.new(device, info) else -> failed: SDL.Error {
                error = failed
                fail
            }
            buffer = Buffer[T] { buffer = made, count = count }
        }
    }

    /// Replaces its first `values.get_count()` elements, as `frame`'s next
    /// step: draws and dispatches recorded after it see the new values.
    write: function (self: readonly Buffer[T], frame: ref Frame, values: readonly List[T]) nothing {
        frame.write[T](self, 0, values.get_unsafe_slice())
    }

    /// How many `T`s it holds.
    get_count: function (self: readonly Buffer[T]) Int => self.count

    private {
        /// The whole buffer, as a copy names it.
        region: function (self: readonly Buffer[T]) region: SDL.GPU.BufferRegion {
            region = self.buffer.region()
        }
    }

    private {
        /// The `T`s of `range` (element indices); panics outside the buffer.
        region_range: function (self: readonly Buffer[T], range: Range) region: SDL.GPU.BufferRegion {
            size: Int = @size_of(T)
            region = self.buffer.region_of(Range.of(range.min() * size, range.max() * size))
        }
    }

    private {
        /// The `SDL.GPU.Buffer` under it.
        gpu: function (self: readonly Buffer[T]) readonly SDL.GPU.Buffer => ref self.buffer
    }
}

private {
    /// A buffer of `count` `T`s; panics when the device cannot make it.
    storage[T]: function (tools: readonly Tools, count: Int, usage: SDL.GPU.BufferUsage) buffer: Buffer[T] {
        made: Buffer[T] = Buffer[T].new(tools.device, count, usage) else -> error: SDL.Error {
            @panic($"making a buffer of {count} elements: {error}")
        }
        buffer = made
    }

    /// Uploads `items` to a new buffer.
    upload[T]: function (tools: readonly Tools, copy: ref SDL.GPU.CopyPass, uploader: ref Uploader, items: readonly List[T], usage: SDL.GPU.BufferUsage) buffer: Buffer[T] {
        buffer = storage[T](tools, items.get_count(), usage)
        offset: Int = uploader.add[T](items.get_unsafe_slice())
        uploader.to_buffer[T](ref copy, offset, buffer)
    }
}
```

## The scene on the GPU

`SceneBuffers` is everything a frame draws, in the GPU's memory, and it's the only
place that has to know how a `ShapeBook` becomes buffers. Note that the first
`occluder_count` instances are the ones that block light, a convention the light
pass relies on so it can draw only those.

```lilac
// file: src/Waffle/Render/scene_buffers.lilac
using Waffle.Math
using Standard
using Standard.Collections
using Waffle.Shaders
using Waffle.Curves

/// Everything a frame draws, in the GPU's memory.
SceneBuffers: structure {
    instances: Buffer[InstanceData]
    instance_count: Uint32
    /// The first `occluder_count` instances are what light sees.
    occluder_count: Uint32
    shapes: Buffer[ShapeData]
    bands: Buffer[BandData]
    refs: Buffer[Uint32]
    curves: Buffer[CurveData]
    materials: Buffer[MaterialData]
    normals: Texture
    skin: Buffer[SkinVertex]
    bones: Buffer[BonePose]
    characters: List[SkinnedDraw]

    /// Sends a cooked book to the GPU and bakes its normals.
    create: function (tools: Tools, book: readonly ShapeBook, instances: readonly List[InstanceData], occluder_count: Int, materials: readonly List[MaterialData], skin: readonly List[SkinVertex], bone_count: Int, characters: List[SkinnedDraw]) scene: SceneBuffers {
        drawing: SDL.GPU.BufferUsage = SDL.GPU.BufferUsage.GRAPHICS_READ
        uploader: Uploader = Uploader.new(tools.device, 16777216) else -> error: SDL.Error {
            @panic($"making the scene's uploader: {error}")
        }
        uploader.begin() else -> error: SDL.Error {
            @panic($"mapping the scene's uploader: {error}")
        }
        setup: Recorder = tools.record()
        copy: ref SDL.GPU.CopyPass = ref setup.copy_pass()
        scene = SceneBuffers {
            instances = upload[InstanceData](tools, ref copy, ref uploader, instances, drawing)
            instance_count = to_u32(instances.get_count())
            occluder_count = to_u32(occluder_count)
            shapes = upload[ShapeData](tools, ref copy, ref uploader, book.shapes, drawing)
            bands = upload[BandData](tools, ref copy, ref uploader, book.bands, drawing)
            refs = upload[Uint32](tools, ref copy, ref uploader, book.refs, drawing)
            curves = upload[CurveData](tools, ref copy, ref uploader, book.curves, drawing.compute_read())
            materials = upload[MaterialData](tools, ref copy, ref uploader, materials, drawing.compute_read())
            normals = tools.target(.Rgba8Unorm, book.atlas_w, book.atlas_h)
            skin = upload[SkinVertex](tools, ref copy, ref uploader, skin, drawing)
            bones = storage[BonePose](tools, bone_count, drawing)
            characters = characters
        }
        uploader.end()
        bake_normals(tools, ref setup, book, scene)
        setup.finish()
    }

    /// Binds what every shader that draws curves reads.
    bind_shapes: function (self: readonly SceneBuffers, program: lent ShaderParameters) nothing {
        program.buffer[ShapeData]("shapes", self.shapes)
        program.buffer[BandData]("bands", self.bands)
        program.buffer[Uint32]("refs", self.refs)
        program.buffer[CurveData]("curves", self.curves)
        program.buffer[MaterialData]("materials", self.materials)
    }
}
```

`create` records its uploads and the normal bake into one `Recorder`, then
`finish`es it, which submits and waits: start-up work is done when
`create` returns. The uploader is the scene's own, big enough for the whole
book, and goes with it.

And this is where the normal bake from chapter 6 is launched: one dispatch per
shape, each writing its own rectangle.

```lilac
// file: src/Waffle/Render/scene_buffers.lilac
/// One dispatch per shape: each writes its own rectangle of the atlas.
bake_normals: function (tools: Tools, recorder: ref Recorder, book: readonly ShapeBook, scene: readonly SceneBuffers) nothing {
    bake: ShaderParameters = tools.shader("BakeNormals")
    bake.buffer[CurveData]("curves", scene.curves)
    bake.image("output", scene.normals)
    i: Int = 0
    loop if i < book.jobs.get_count() {
        job: readonly BakeJob = ref book.jobs.read(i)
        bake.set[Vector2Int]("atlas_min", Vector2Int.new(to_i32(job.atlas_x), to_i32(job.atlas_y)))
        bake.set[Vector2]("local_min", job.local_min)
        bake.set[Vector2]("local_per_texel", Vector2.new(job.local_per_texel, job.local_per_texel))
        bake.set[Uint32]("first_curve", job.first_curve)
        bake.set[Uint32]("curve_count", job.curve_count)
        bake.set[Int32]("profile", @tag(job.style.profile))
        bake.set[Float32]("radius", job.style.radius)
        bake.set[Float32]("strength", job.style.strength)
        bake.set[Float32]("noise_scale", job.style.noise_scale)
        bake.set[Float32]("noise_strength", job.style.noise_strength)
        bake.record_dispatch(ref recorder, job.width, job.height, 1)
        i += 1
    }
}
```

`ShaderParameters` keep their values, so the loop only sets what differs per
shape, and the curves and output are bound once. Notice how little ceremony
the by-name API needs: this is the whole CPU side of chapter 6.

## The interface

```lilac
// file: src/Waffle/Render/pass.lilac
using Waffle.Math
using Standard
using Standard.Collections
using Standard.Heap
using Waffle.Shaders
using Standard.Testing

/// One step of the frame, whatever its type: the object's address and its
/// `run`, as `Standard.Heap.Allocator` is an allocator's address and its
/// functions. A type is a pass by having
///
///     run: function (self, frame: ref Frame) nothing
Pass: structure {
    name: @byte_buffer
    enabled: Bool

    private {
        target: ref unknown
        runner: ref function (target: ref unknown, frame: ref Frame) nothing
        destroyer: ref function (target: ref unknown) nothing
    }

    of[T]: function (name: @byte_buffer, target: ref T) pass: Pass {
        pass = Pass {
            name = name
            enabled = true
            target = ref target as ref unknown
            runner = ref T.run as ref unknown as ref function (target: ref unknown, frame: ref Frame) nothing
            destroyer = ref destroy_object[T] as ref unknown as ref function (target: ref unknown) nothing
        }
    }

    run: function (self, frame: ref Frame) nothing {
        self.runner(self.target, ref frame)
    }

    destroy: function (self) nothing {
        self.destroyer(self.target)
    }
}

destroy_object[T]: function (target: ref T) nothing {
    get_default_allocator().unsafe_destroy[T](ref target)
}
```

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

```lilac
// file: src/Waffle/Render/pass.lilac
/// Named values that later ones replace: what `Board` keeps its textures in.
Published[T]: structure {
    private {
        names: List[String]
        values: List[T]
    }

    new: function () Published[T] => Published[T] { names = List[String].new(), values = List[T].new() }

    clear: function (self) nothing {
        self.names.remove_range(Range.of(0, self.names.get_count()))
        self.values.remove_range(Range.of(0, self.values.get_count()))
    }

    /// `value` is now what `name` means.
    publish: function (self, name: @byte_buffer, value: T) nothing {
        i: Int = 0
        loop if i < self.names.get_count() {
            if self.names.read(i) == name {
                self.values.get(i) = value
                return
            }
            i += 1
        }
        self.names.add(name)
        self.values.add(value)
    }

    /// What `name` means now.
    find: function (self: readonly Published[T], name: @byte_buffer) value: Optional[T] {
        value = .None
        i: Int = 0
        loop if i < self.names.get_count() {
            if self.names.read(i) == name {
                value = .Some(self.values.read(i))
                return
            }
            i += 1
        }
    }

    /// The names published so far, each after a space.
    list: function (self: readonly Published[T]) known: String {
        known = String.new("")
        i: Int = 0
        loop if i < self.names.get_count() {
            known.add($" {self.names.read(i)}")
            i += 1
        }
    }
}

/// What the frame's passes hand each other, by name. A pass reads what
/// earlier passes published and publishes what it made, and never names
/// another pass, so any of them can be left out, replaced or added to.
Board: structure {
    /// The pass now running, for the error when it asks for too much.
    running: @byte_buffer

    private {
        textures: Published[Texture]
    }

    new: function () Board => Board { running = "", textures = Published[Texture].new() }

    clear: function (self) nothing {
        self.textures.clear()
    }

    /// `texture` is now what `name` means, for the rest of the frame.
    publish: function (self, name: @byte_buffer, texture: Texture) nothing {
        self.textures.publish(name, texture)
    }

    /// What `name` means now. Asking for what nothing has published is a
    /// mistake in how the passes are put together, and stops the program.
    texture: function (self: readonly Board, name: @byte_buffer) found: Texture {
        published: Optional[Texture] = self.textures.find(name)
        texture: Texture = published.get() else {
            @panic($"the `{self.running}` pass needs `{name}`, which no earlier pass has published. So far:{self.textures.list()}")
        }
        found = texture
    }
}
```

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

```lilac
// file: src/Waffle/frame.lilac
using Standard
using Standard.Collections
using Waffle.Math
using Waffle.Render
using Waffle.Shaders

/// One frame of GPU work, and all a pass gets to see: the camera, the
/// light, the water and the scene, and through the board what the passes
/// before it made.
///
/// It records statefully. Neither the game nor the passes begin or end
/// anything: `dispatch`, `draw`, `Buffer.write` and `read_back` each open
/// what they need, and `submit` (or dropping the frame) ends what is open
/// and sends the work. `engine.begin` gives one and `engine.show` takes it.
///
/// ```
/// frame: Frame = engine.begin(ref scene)
/// scene.bones.write(ref frame, poses)
/// engine.show(@move(frame), camera, time, lighting, water)
/// ```
Frame: structure {
    tools: Tools
    /// Set by `Renderer.render`, with `lighting` and `water`.
    view: View
    lighting: Lighting
    water: WaterBody
    scene: unsafe ref SceneBuffers
    board: unsafe ref Board
    private {
        recorder: Recorder
        /// The engine's per-frame staging memory.
        uploader: unsafe ref Uploader
        /// Whether `uploader` was mapped this frame yet.
        staged: Bool
        readbacks: List[Shared[ReadbackSlot]]

        over: function (tools: Tools, scene: ref SceneBuffers, board: ref Board, uploader: ref Uploader) frame: Frame {
            frame = Frame {
                tools = tools
                view = View.at(Vector2.new(0.0, 0.0), 0.0)
                lighting = Lighting.daytime(Style.REALISTIC)
                water = WaterBody.NONE
                scene = ref scene
                board = ref board
                recorder = Recorder.new(tools.device)
                uploader = ref uploader
                staged = false
                readbacks = List[Shared[ReadbackSlot]].new()
            }
        }

        /// Panics if the frame was already sent.
        check_unsent: function (self: readonly Frame) nothing {
            if self.recorder.is_submitted() {
                @panic("a frame was submitted twice")
            }
        }

        /// Ends what is open and submits, giving any readbacks their
        /// fence; with `wait`, waits for the GPU too.
        send: function (self, wait: Bool) nothing {
            if self.recorder.is_submitted() {
                return
            }
            fence: Optional[SDL.GPU.Fence] = self.recorder.submit_now(wait or self.readbacks.get_count() > 0)
            if fence.read() -> done: readonly SDL.GPU.Fence {
                i: Int = 0
                loop if i < self.readbacks.get_count() {
                    self.readbacks.get(i).value().fence = .Some(done)
                    i += 1
                }
                if wait {
                    wait_for(done)
                }
            }
        }
    }

    /// Runs `program`, a compute shader, over `width` by `height` by
    /// `depth` threads.
    dispatch: function (self, program: lent ShaderParameters, width: Int, height: Int, depth: Int) nothing {
        program.record_dispatch(ref self.recorder, width, height, depth)
    }

    /// Draws `vertices` vertices `instances` times with `program`, a
    /// graphics shader, into `targets`.
    draw: function (self, program: lent ShaderParameters, targets: readonly DrawTargets, vertices: Int, instances: Int) nothing {
        program.record_draw(ref self.recorder, targets, vertices, instances)
    }

    /// Copies `values` into `buffer` from element `first` on, as the
    /// frame's next step: what runs after it sees them.
    write[T]: function (self, buffer: readonly Buffer[T], first: Int, values: UnsafeSlice[T]) nothing {
        if first < 0 or first + values.get_count() > buffer.get_count() {
            @panic($"writing {values.get_count()} values from {first} into a buffer of {buffer.get_count()}")
        }
        if self.staged {
            self.uploader.begin_more() else -> error: SDL.Error {
                @panic($"mapping the frame's uploads: {error}")
            }
        } else {
            self.uploader.begin() else -> error: SDL.Error {
                @panic($"mapping the frame's uploads: {error}")
            }
            self.staged = true
        }
        offset: Int = self.uploader.add[T](values)
        self.uploader.end()
        self.uploader.to_buffer_range[T](ref self.recorder.copy_pass(), offset, buffer, Range.of(first, first + values.get_count()))
    }

    /// Copies `texture` back from the GPU, as it is at this point of the
    /// frame. Its texels must be 4 bytes.
    read_back: function (self, texture: readonly Texture) back: Readback {
        if texture.get_format().bytes_per_texel() != 4 {
            @panic($"read_back takes 4-byte texels, and this texture has {texture.get_format().bytes_per_texel()}")
        }
        count: Int = texture.get_width() * texture.get_height()
        downloader: Downloader[Uint32] = Downloader[Uint32].new(self.tools.device, count) else -> error: SDL.Error {
            @panic($"making room to read a texture back: {error}")
        }
        downloader.from_texture(ref self.recorder.copy_pass(), texture)
        slot: Shared[ReadbackSlot] = Shared[ReadbackSlot].new(ReadbackSlot { fence = .None })
        self.readbacks.add(slot)
        back = Readback { downloader = downloader, width = texture.get_width(), height = texture.get_height(), slot = slot }
    }

    /// SDL passes begun so far this frame: each switch between copying,
    /// computing and drawing on other targets is one. A debug overlay
    /// counts them, since on tiled GPUs each costs a store and a load.
    pass_count: function (self: readonly Frame) Int => self.recorder.passes

    /// Ends what is open and sends the work to the GPU. Nothing can be
    /// recorded after it, and submitting again panics.
    submit: function (self) nothing {
        self.check_unsent()
        self.send(false)
    }

    /// Sends the work and waits for the GPU to finish it: for tools,
    /// tests and timing. Like `submit`, it can be done once.
    finish: function (self) nothing {
        self.check_unsent()
        self.send(true)
    }

    /// Binds the board's `name` to the shader's texture of that name.
    read: function (self, program: lent ShaderParameters, name: @byte_buffer) nothing {
        program.texture(String.new(name), self.board.texture(name))
    }

    /// Sets the camera, which every picture-space shader declares.
    bind_camera: function (self, program: lent ShaderParameters) nothing {
        program.set[Vector2]("camera", self.view.camera)
        program.set[Vector2]("half_view", half_view())
        program.set[Float32]("distance", self.view.distance)
    }

    /// Sets what `rc.slang` reads: where the light field is.
    bind_light_field: function (self, program: lent ShaderParameters) nothing {
        program.set[Vector2]("domain_origin", self.view.domain_origin())
        program.set[Vector2]("domain_size", domain_size())
        program.set[Vector2]("probes", probes0())
        program.set[Float32]("spacing", to_f32(SPACING0))
        self.read(ref program, "cascade0")
    }

    /// Sets the water's extent, for shaders that treat it as a place.
    bind_water_extent: function (self, program: lent ShaderParameters) nothing {
        program.set[Float32]("water_left", self.water.left)
        program.set[Float32]("water_right", self.water.right)
        program.set[Float32]("water_level", self.water.level)
        program.set[Float32]("water_z_near", self.water.z_near)
        program.set[Float32]("water_z_far", self.water.z_far)
    }

    @on_drop: function (self) nothing {
        self.send(false)
    }
}
```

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

```lilac
// file: src/Waffle/readback.lilac
using Standard
using Standard.Collections

private {
    /// Where a submitted frame leaves the fence its readbacks wait on.
    ReadbackSlot: structure {
        fence: Optional[SDL.GPU.Fence]
    }
}

/// A texture on its way back from the GPU, from `Frame.read_back`. It is
/// there once the frame is submitted and the GPU has run it.
///
/// ```
/// back: Readback = frame.read_back(engine.renderer.picture())
/// frame.submit()
/// picture: Picture = back.wait()
/// ```
Readback: structure {

    private {
        downloader: Downloader[Uint32]
        width: Int
        height: Int
        slot: Shared[ReadbackSlot]
    }

    /// Whether the GPU has finished the frame it was read in.
    is_ready: function (self: readonly Readback) ready: Bool {
        ready = false
        if self.slot.read().fence.read() -> fence: readonly SDL.GPU.Fence {
            ready = fence.is_signaled()
        }
    }

    /// Waits for the GPU, then gives the texels. Panics when the frame
    /// has not been submitted, since it would wait for ever.
    wait: function (self: readonly Readback) picture: Picture {
        if self.slot.read().fence.read() -> fence: readonly SDL.GPU.Fence {
            wait_for(fence)
        } else {
            @panic("a readback was waited on before its frame was submitted")
        }
        mapping: SDL.GPU.Mapping = self.downloader.map() else -> error: SDL.Error {
            @panic($"reading back a texture: {error}")
        }
        pixels: List[Uint32] = List[Uint32].new()
        pixels.add_slice(self.downloader.items(mapping))
        self.downloader.unmap(mapping)
        picture = Picture { width = self.width, height = self.height, pixels = pixels }
    }
}
```

```lilac
// file: src/Waffle/picture.lilac
using Standard
using Standard.Collections

/// A picture read back from the GPU: `width` by `height` texels, row by
/// row from the top, each the texel's 4 bytes (red, green, blue, alpha
/// for `.Rgba8Unorm`) as one `Uint32`.
Picture: structure {
    width: Int
    height: Int
    pixels: List[Uint32]

    /// Saves it as a BMP file at `path`.
    save: function (self: readonly Picture, path: Format) nothing else error: String {
        text: String = String.new(path)
        save_bmp(self.pixels.get_unsafe_slice(), self.width, self.height, text) else -> failed: SDL.Error {
            error = String.new($"saving {text}: {failed}")
            fail
        }
    }
}
```

```lilac
// file: src/Waffle/bitmap.lilac
using Standard

private {
    /// Writes `pixels` (RGBA8, tightly packed, `width` by `height`) to `path`
    /// as a BMP.
    save_bmp: function (pixels: UnsafeSlice[Uint32], width: Int, height: Int, path: readonly String) nothing else error: SDL.Error {
        surface: SDL.Surface.Surface = SDL.Surface.Surface.new(width, height, SDL.Surface.PixelFormat.RGBA32) else -> failed: SDL.Error {
            error = failed
            fail
        }
        surface.write_pixels[Uint32](pixels) else -> failed: SDL.Error {
            error = failed
            fail
        }
        surface.save_bmp(path) else -> failed: SDL.Error {
            error = failed
            fail
        }
    }
}
```

And a test of the board's rules. These tests don't touch the GPU, so they run
anywhere `lilac test` does:

```lilac
// file: src/Waffle/Render/pass.lilac
test "the board hands back what was published last" {
    board: Published[Int] = Published[Int].new()
    board.publish("color", 1)
    board.publish("other", 2)
    board.publish("color", 2)
    expect_equal[Int](board.find("color").get_or(0), 2)
    expect_equal[Int](board.find("other").get_or(0), 2)
    board.clear()
    board.publish("color", 1)
    expect_equal[Int](board.find("color").get_or(0), 1)
    expect(board.find("other").is_none())
}
```

## The renderer

Now the part that holds the list. It's about a hundred lines, with no
knowledge of what any pass does.

```lilac
// file: src/Waffle/Render/renderer.lilac
using Waffle.Math
using Standard
using Standard.Collections
using Standard.Heap

/// The frame: an ordered list of passes, which it owns, and the board they
/// share.
Renderer: structure {
    private {
        passes: List[Pass]
        board: Board
    }

    new: function () Renderer => Renderer { passes = List[Pass].new(), board = Board.new() }

    /// Runs `pass` after those already added. It moves to the heap once, so
    /// it stays put; the answer is where, for changing its settings later.
    add[T]: function (self, name: @byte_buffer, pass: T) added: ref T {
        added = ref get_default_allocator().unsafe_create[T](pass)
        self.passes.add(Pass.of[T](name, ref added))
    }

    /// Runs `pass` just before the pass called `other`.
    add_before[T]: function (self, other: @byte_buffer, name: @byte_buffer, pass: T) added: ref T {
        at: Int = self.index_of(other)
        added = ref get_default_allocator().unsafe_create[T](pass)
        self.passes.insert(at, Pass.of[T](name, ref added))
    }

    /// A disabled pass is skipped: what it would publish, the pass after it
    /// finds as the pass before it left it.
    set_enabled: function (self, name: @byte_buffer, enabled: Bool) nothing {
        self.passes.get(self.index_of(name)).enabled = enabled
    }

    /// Records the whole frame into `frame`, seen as `view` says.
    render: function (self, frame: ref Frame, view: View, lighting: Lighting, water: WaterBody) nothing {
        self.prepare(ref frame, view, lighting, water)
        self.board.clear()
        i: Int = 0
        loop if i < self.passes.get_count() {
            if self.passes.read(i).enabled {
                self.run_pass(i, ref frame)
            }
            i += 1
        }
    }

    /// Records one pass alone, reading what the last whole frame published:
    /// how `Profiler` times them.
    render_only: function (self, which: Int, frame: ref Frame, view: View, lighting: Lighting, water: WaterBody) nothing {
        self.prepare(ref frame, view, lighting, water)
        self.run_pass(which, ref frame)
    }

    /// The board the passes share, which each frame points at.
    get_board: function (self) ref Board => ref self.board

    pass_count: function (self: readonly Renderer) Int => self.passes.get_count()

    pass_name: function (self: readonly Renderer, which: Int) @byte_buffer => self.passes.read(which).name

    is_enabled: function (self: readonly Renderer, which: Int) Bool => self.passes.read(which).enabled

    /// What the last frame published as `name`: for debug views and readbacks.
    published: function (self: readonly Renderer, name: @byte_buffer) Texture => self.board.texture(name)

    /// The finished picture of the last frame.
    picture: function (self: readonly Renderer) Texture => self.published("final")

    @on_drop: function (self) nothing {
        i: Int = 0
        loop if i < self.passes.get_count() {
            self.passes.get(i).destroy()
            i += 1
        }
    }

    private {
        prepare: function (self, frame: ref Frame, view: View, lighting: Lighting, water: WaterBody) nothing {
            frame.view = view
            frame.lighting = lighting
            frame.water = water
            frame.recorder.start_frame()
        }

        run_pass: function (self, which: Int, frame: ref Frame) nothing {
            self.board.running = self.passes.read(which).name
            self.passes.get(which).run(ref frame)
        }

        index_of: function (self: readonly Renderer, name: @byte_buffer) index: Int {
            index = 0
            loop if index < self.passes.get_count() {
                if String.new(self.passes.read(index).name) == name {
                    return
                }
                index += 1
            }
            @panic($"there is no pass called `{name}`")
        }
    }
}
```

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
