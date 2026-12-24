# 22. A game

All the pieces exist, and chapter 15 tied them together into the one object a
game holds. This chapter writes a small game over it: the test scene whose
pictures you've been looking at, a flight across the open world, and a custom
pass the engine has never heard of.

The game is the demo project from chapter 16, and it never names SDL or
Slang. It holds an `Engine`, `Texture`s, `Buffer`s and `Frame`s, and asks
`engine.input()` what the player is doing.

## A scene

The test scene is programmer art, and is here as an example of how to use the book. It
creates shapes (each with a normal style), then lays out instances. Occluders go first,
and everything else after, as the renderer expects. The rest of this function shows
walls, a facet, parallax backdrops, a tree, and a walk along the ground placing grass.

```lilac
// file: demo/src/scene.lilac
/// Every instance of the test scene: what stops light first.
TestScene: structure {
    book: ShapeBook
    instances: List[InstanceData]
    occluder_count: Int
    skin: List[SkinVertex]
    characters: List[SkinnedDraw]
}

build_test_scene: function () scene: TestScene {
    book: ShapeBook = ShapeBook.new()
    rough: NormalStyle { profile = .Round, radius = 10.0, strength = 0.9, noise_scale = 0.09, noise_strength = 1.6 }
    soft: NormalStyle { profile = .Round, radius = 14.0, strength = 0.5, noise_scale = 0.05, noise_strength = 0.5 }
    stone: NormalStyle { profile = .Bevel, radius = 6.0, strength = 0.8, noise_scale = 0.12, noise_strength = 0.8 }
    smooth: NormalStyle { profile = .Round, radius = 4.0, strength = 1.0, noise_scale = 1.0, noise_strength = 0.0 }

    first: Int = book.mark()
    book.ridge(-800.0, 800.0, 16.0, 400.0, ref terrain_y)
    terrain: Uint32 = book.finish(first, 48, 1.0, rough)

    first = book.mark()
    book.rectangle(Vector2.new(-30.0, -60.0), Vector2.new(10.0, 80.0))
    wall: Uint32 = book.finish(first, 4, 1.0, stone)

    first = book.mark()
    book.rectangle(Vector2.new(0.0, -60.0), Vector2.new(120.0, 80.0))
    wall_side: Uint32 = book.finish(first, 4, 1.0, stone)

    first = book.mark()
    book.rectangle(Vector2.new(0.0, 0.0), Vector2.new(40.0, 16.0))
    beam: Uint32 = book.finish(first, 4, 1.0, stone)

    first = book.mark()
    book.circle(Vector2.new(0.0, 0.0), 6.0, 1.0)
    disc: Uint32 = book.finish(first, 4, 2.0, smooth)

    first = book.mark()
    book.quad(Vector2.new(-1.4, 0.0), Vector2.new(-0.6, -7.0), Vector2.new(1.6, -14.0))
    book.quad(Vector2.new(1.6, -14.0), Vector2.new(1.4, -6.0), Vector2.new(1.4, 0.0))
    book.line(Vector2.new(1.4, 0.0), Vector2.new(-1.4, 0.0))
    blade: Uint32 = book.finish(first, 4, 4.0, smooth)

    first = book.mark()
    book.ridge(-1000.0, 1200.0, 32.0, 300.0, ref far_hills_y)
    far_hills: Uint32 = book.finish(first, 24, 0.5, soft)

    first = book.mark()
    book.ridge(-800.0, 1000.0, 24.0, 300.0, ref middle_hills_y)
    middle_hills: Uint32 = book.finish(first, 24, 0.5, soft)

    first = book.mark()
    book.ridge(-400.0, 700.0, 12.0, 260.0, ref near_bushes_y)
    near_bushes: Uint32 = book.finish(first, 24, 0.5, rough)

    // A tree: a trunk and two branches, and scalloped clumps of leaves.
    first = book.mark()
    book.quad(Vector2.new(-8.0, 2.0), Vector2.new(-3.0, -22.0), Vector2.new(-4.0, -50.0))
    book.quad(Vector2.new(-4.0, -50.0), Vector2.new(-8.0, -70.0), Vector2.new(-26.0, -86.0))
    book.line(Vector2.new(-26.0, -86.0), Vector2.new(-22.0, -90.0))
    book.quad(Vector2.new(-22.0, -90.0), Vector2.new(-6.0, -72.0), Vector2.new(0.0, -60.0))
    book.quad(Vector2.new(0.0, -60.0), Vector2.new(8.0, -76.0), Vector2.new(20.0, -92.0))
    book.line(Vector2.new(20.0, -92.0), Vector2.new(24.0, -88.0))
    book.quad(Vector2.new(24.0, -88.0), Vector2.new(8.0, -70.0), Vector2.new(5.0, -48.0))
    book.quad(Vector2.new(5.0, -48.0), Vector2.new(4.0, -22.0), Vector2.new(9.0, 2.0))
    book.line(Vector2.new(9.0, 2.0), Vector2.new(-8.0, 2.0))
    trunk: Uint32 = book.finish(first, 12, 1.0, NormalStyle { profile = .Round, radius = 6.0, strength = 1.0, noise_scale = 0.3, noise_strength = 0.6 })

    first = book.mark()
    book.scallop(Vector2.new(0.0, 0.0), 26.0, 11, 0.28)
    clump: Uint32 = book.finish(first, 12, 1.0, NormalStyle { profile = .Round, radius = 26.0, strength = 1.1, noise_scale = 0.22, noise_strength = 1.0 })

    // An arm: one outline, bent by moving a proxy mesh.
    first = book.mark()
    book.quad(Vector2.new(0.0, -6.0), Vector2.new(30.0, -9.0), Vector2.new(60.0, -3.0))
    book.quad(Vector2.new(60.0, -3.0), Vector2.new(66.0, 0.0), Vector2.new(60.0, 3.0))
    book.quad(Vector2.new(60.0, 3.0), Vector2.new(30.0, 9.0), Vector2.new(0.0, 6.0))
    book.quad(Vector2.new(0.0, 6.0), Vector2.new(-6.0, 0.0), Vector2.new(0.0, -6.0))
    arm: Uint32 = book.finish(first, 8, 2.0, smooth)
    skin: List[SkinVertex] = List[SkinVertex].new()
    arm_vertices: Uint32 = add_limb_mesh(ref skin, Vector2.new(-7.0, -10.0), Vector2.new(67.0, 10.0), 16, 30.0, 8.0)
    characters: List[SkinnedDraw] = List[SkinnedDraw].new()
    characters.add(SkinnedDraw {
        first_vertex = 0
        vertex_count = arm_vertices
        first_bone = 0
        shape = arm
        material = MATERIAL_SOIL
        flags = FLAG_OCCLUDER
        z0 = 0.0
        color = rgb(0.75, 0.35, 0.30)
    })

    instances: List[InstanceData] = List[InstanceData].new()

    // What stops light.
    instances.add(book.instance(terrain, MATERIAL_SOIL, FLAG_OCCLUDER, rgb(0.40, 0.30, 0.22)))
    instances.add(book.instance(wall, MATERIAL_STONE, FLAG_OCCLUDER, rgb(0.55, 0.53, 0.50)))
    i: Int = 0
    loop if i < 6 {
        item: InstanceData = book.instance(beam, MATERIAL_STONE, FLAG_OCCLUDER, rgb(0.35, 0.30, 0.26))
        item.translate = Vector2.new(to_f32(i) * 72.0 - 20.0, -130.0)
        instances.add(item)
        i += 1
    }
    lamp: InstanceData = book.instance(disc, MATERIAL_LAMP, FLAG_OCCLUDER, rgb(1.0, 0.62, 0.25))
    lamp.translate = Vector2.new(92.0, 22.0)
    instances.add(lamp)
    lamp.translate = Vector2.new(214.0, 40.0)
    lamp.color = rgb(0.35, 0.65, 1.0)
    instances.add(lamp)
    lamp.translate = Vector2.new(150.0, 150.0)
    lamp.color = rgb(0.5, 1.0, 0.6)
    instances.add(lamp)
    occluder_count: Int = instances.get_count()

    // What only the camera sees.
    side: InstanceData = book.instance(wall_side, MATERIAL_STONE, 0, rgb(0.42, 0.40, 0.38))
    side.axis_x = Vector2.new(0.0, 0.0)
    side.z_per_x = 1.0
    side.translate = Vector2.new(10.0, 0.0)
    instances.add(side)

    // The tree stands on the right bank.
    tree_foot: Vector2 = Vector2.new(292.0, terrain_y(292.0))
    bark: InstanceData = book.instance(trunk, MATERIAL_BARK, 0, rgb(0.42, 0.28, 0.18))
    bark.translate = tree_foot
    bark.z0 = -2.0
    instances.add(bark)
    leaves: Vector4 = rgb(0.30, 0.52, 0.16)
    instances.add(leaf_clump(book, clump, tree_foot + Vector2.new(-44.0, -86.0), 0.70, -1.0, leaves))
    instances.add(leaf_clump(book, clump, tree_foot + Vector2.new(46.0, -92.0), 0.75, -1.0, leaves))
    instances.add(leaf_clump(book, clump, tree_foot + Vector2.new(-26.0, -112.0), 1.0, -5.0, leaves))
    instances.add(leaf_clump(book, clump, tree_foot + Vector2.new(26.0, -118.0), 1.05, -6.0, leaves))
    instances.add(leaf_clump(book, clump, tree_foot + Vector2.new(0.0, -140.0), 1.0, -8.0, leaves))
    backdrop: InstanceData = book.instance(far_hills, MATERIAL_DISTANT, 0, rgb(0.30, 0.38, 0.50))
    backdrop.z0 = 900.0
    instances.add(backdrop)
    backdrop = book.instance(middle_hills, MATERIAL_DISTANT, 0, rgb(0.24, 0.34, 0.30))
    backdrop.z0 = 320.0
    instances.add(backdrop)
    backdrop = book.instance(near_bushes, MATERIAL_DISTANT, 0, rgb(0.05, 0.07, 0.05))
    backdrop.z0 = -150.0
    backdrop.translate = Vector2.new(0.0, 60.0)
    instances.add(backdrop)

    // Clutter: a deterministic walk along the ground.
    random: Random = Random.of(20241 as Uint32)
    x: Float32 = -500.0
    loop if x < 700.0 {
        y: Float32 = terrain_y(x)
        slope: Float32 = (terrain_y(x + 2.0) - terrain_y(x - 2.0)) / 4.0
        if slope.abs() < 0.6 {
            scale: Float32 = random.between(0.6, 1.3)
            angle: Float32 = random.between(-0.35, 0.35) + Float32.atan(slope)
            c: Float32 = Float32.cos(angle) * scale
            s: Float32 = Float32.sin(angle) * scale
            item: InstanceData = book.instance(blade, MATERIAL_LEAF, 0, rgb(random.between(0.2, 0.35), random.between(0.42, 0.6), random.between(0.12, 0.22)))
            item.axis_x = Vector2.new(c, s)
            item.axis_y = Vector2.new(-s, c)
            item.translate = Vector2.new(x, y + 1.5)
            item.z0 = random.between(-18.0, 4.0)
            instances.add(item)
        }
        x += random.between(1.0, 5.0)
    }

    scene = TestScene { book = book, instances = instances, occluder_count = occluder_count, skin = skin, characters = characters }
}
```

The arm's bones are computed every frame, and written into the scene's bone buffer
through the frame.

```lilac
// file: demo/src/scene.lilac
/// The arm's two bones at `time`, into `poses`.
pose_arm: function (time: Float32) poses: List[BonePose] {
    poses = List[BonePose].new()
    root: Vector2 = Vector2.new(100.0, -10.0)
    shoulder: Float32 = 0.5 + 0.35 * Float32.sin(time * 1.7)
    elbow: Float32 = 1.1 + 0.5 * Float32.sin(time * 2.3)
    upper: BonePose = BonePose.about(Vector2.new(0.0, 0.0), root, shoulder)
    joint: Vector2 = Vector2.new(30.0, 0.0)
    lower: BonePose = BonePose.about(joint, upper.apply(joint), shoulder + elbow)
    poses.add(upper)
    poses.add(lower)
}
```

## A game

Here's a game, as far as the engine is concerned: an object that owns its scene and asks
the engine to show it. This replaces the placeholder from chapter 16.

```lilac
// file: demo/src/main.lilac (replaces the earlier file)
using Waffle.Math
using Standard
using Standard.C
using Standard.Collections
using Standard.Io
using Standard.Os as Os
using Waffle
using Waffle.Shaders
using Waffle.Curves
using Waffle.Render
using Waffle.World

/// A game, as far as the engine is concerned: an object that owns its scene
/// and asks the engine to show it.
Demo: structure {
    scene: SceneBuffers
    lighting: Lighting
    water: WaterBody

    new: function (engine: ref Engine, painted: Bool) demo: Demo {
        test: TestScene = build_test_scene()
        print_line($"{test.instances.get_count()} instances, {test.occluder_count} occluders, {test.book.curves.get_count()} curves")
        demo = Demo {
            scene = SceneBuffers.create(engine.tools, test.book, test.instances, test.occluder_count, material_table(painted), test.skin, 2, test.characters)
            lighting = Lighting.daytime(if painted then Style.PAINTED else Style.REALISTIC)
            water = pond(painted)
        }
    }

    /// Writes this frame's bone poses.
    upload_bones: function (self, frame: ref Frame, time: Float32) nothing {
        self.scene.bones.write(ref frame, pose_arm(time))
    }

    /// One frame of play.
    play: function (self: ref Demo, engine: ref Engine) nothing {
        time: Float32 = engine.seconds()
        camera: Vector2 = Vector2.new(120.0 + time * 13.3, 20.0 + 30.0 * Float32.sin(time * 0.7))
        frame: Frame = engine.begin(ref self.scene)
        self.upload_bones(ref frame, time)
        engine.show(@move(frame), camera, time, self.lighting, self.water)
    }
```

`capture` renders the frame 24 times before reading it back, so that the bounced light can
settle. In a running game that's invisible, and in a screenshot it's the difference
between the right brightness and too dark.

```lilac
// file: demo/src/main.lilac
    /// Renders a view until the bounced light has settled, and saves it.
    capture: function (self: ref Demo, engine: ref Engine, camera: Vector2, name: readonly String) nothing {
        profiler: Profiler = Profiler.new(ITERATIONS)
        view: View = View.at(camera, 1.0)
        frame: Frame = engine.begin(ref self.scene)
        self.upload_bones(ref frame, view.time)
        i: Int = 0
        loop if i < ITERATIONS {
            engine.renderer.render(ref frame, view, self.lighting, self.water)
            i += 1
        }
        back: Readback = frame.read_back(engine.renderer.picture())
        print_line($"{name}: {profiler.finish(ref frame).fixed(2)} ms per frame")
        back.wait().save($"{name}.bmp") else -> error: String {
            @panic(error)
        }
    }

    measure: function (self: ref Demo, engine: ref Engine, camera: Vector2) nothing {
        Profiler.new(ITERATIONS).measure_passes(ref engine, View.at(camera, 1.0), self.lighting, self.water, ref self.scene)
    }
}

ITERATIONS: Int => 24
```

```lilac
// file: demo/src/main.lilac
pond: function (painted: Bool) WaterBody => WaterBody {
    left = 29.0
    right = 251.0
    level = 78.0
    z_near = -40.0
    z_far = 200.0
    extinction = Vector4.new(0.030, 0.011, 0.008, 0.0)
    scatter = Vector4.new(0.05, 0.16, 0.18, 0.0)
    line = if painted then Vector4.new(0.62, 0.92, 0.88, 1.0) else Vector4.new(0.72, 0.80, 0.82, 1.0)
}
```

## A pass the engine has never heard of

This is what modularity buys you. The game adds a vignette, which reads `color`, darkens
the corners and publishes `color`. Nothing else needs to change.

```lilac
// file: demo/src/main.lilac
/// A pass the engine has never heard of: it reads `color`, darkens the
/// corners, and publishes the result as `color`.
VignettePass: structure {
    strength: Float32

    private {
        program: ShaderParameters
        output: Texture
    }

    new: function (tools: Tools, strength: Float32) VignettePass => VignettePass {
        strength = strength
        program = tools.shader("Vignette")
        output = tools.target(.Rgba16Float, FINAL_W, FINAL_H)
    }

    run: function (self, frame: ref Frame) nothing {
        self.program.set[Vector2]("half_view", half_view())
        self.program.set[Float32]("strength", self.strength)
        frame.read(ref self.program, "color")
        self.program.image("output", self.output)
        frame.dispatch(ref self.program, self.output.get_width(), self.output.get_height(), 1)
        frame.board.publish("color", self.output)
    }
}
```

```slang
// file: shaders/Vignette.slang
// A game's own pass: darkens the corners of `color`.
import engine;

struct VignetteParams {
    float2 half_view;
    float strength;
};

ConstantBuffer<VignetteParams> params;
Sampler2D<float4> color;
[format("rgba16f")] RWTexture2D<float4> output;

[shader("compute")]
[numthreads(8, 8, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    float4 pixel = color.Load(int3(id.xy, 0));
    float2 from_centre = (float2(id.xy) + 0.5 - params.half_view) / params.half_view;
    float fall = saturate(1.0 - dot(from_centre, from_centre) * 0.5 * params.strength);
    output[id.xy] = float4(pixel.rgb * fall, pixel.a);
}
```

Here's the part that matters: `render_variations`, below, takes passes away and adds one
in, on a running engine, with no engine change.

![With clouds off](images/without_clouds.png)

*Clouds disabled. `background` is just the sky, and the shade pass doesn't know.*

![With fog and water off](images/without_fog_or_water.png)

*Fog and water disabled. The post pass reads what shade published.*

![With a vignette](images/with_vignette.png)

*The game's own pass, added before `post`, at a strength the game changed afterwards
through the `ref` that `add_before` gave back.*

```lilac
// file: demo/src/main.lilac
/// The three test views, in one style, on a fresh engine.
render_style: function (low_power: Bool, scale: Int, painted: Bool, prefix: readonly String) nothing {
    engine: Engine = Engine.start(EngineSettings { title = String.new("Lilac engine"), low_power = low_power, scale = scale, windowed = false })
    print_line($"driver: {engine.driver()}, low power requested: {low_power}")
    demo: Demo = Demo.new(ref engine, painted)
    demo.capture(ref engine, Vector2.new(140.0, 0.0), $"{prefix}above")
    demo.capture(ref engine, Vector2.new(140.0, 78.0), $"{prefix}waterline")
    demo.capture(ref engine, Vector2.new(140.0, 130.0), $"{prefix}below")
    demo.measure(ref engine, Vector2.new(140.0, 0.0))
}

/// Proves the passes are independent: take some away, add one in.
render_variations: function () nothing {
    engine: Engine = Engine.start(EngineSettings { title = String.new("Lilac engine"), low_power = false, scale = 1, windowed = false })
    demo: Demo = Demo.new(ref engine, true)
    camera: Vector2 = Vector2.new(140.0, 0.0)
    engine.renderer.set_enabled("clouds", false)
    demo.capture(ref engine, camera, "without_clouds")
    engine.renderer.set_enabled("clouds", true)
    engine.renderer.set_enabled("fog", false)
    engine.renderer.set_enabled("water", false)
    demo.capture(ref engine, camera, "without_fog_or_water")
    engine.renderer.set_enabled("fog", true)
    engine.renderer.set_enabled("water", true)
    vignette: ref VignettePass = ref engine.renderer.add_before[VignettePass]("post", "vignette", VignettePass.new(engine.tools, 0.9))
    vignette.strength = 1.4
    demo.capture(ref engine, camera, "with_vignette")
}

/// A window, the camera drifting, for `seconds`.
run_window: function (seconds: Float32) nothing {
    engine: Engine = Engine.start(EngineSettings { title = String.new("Lilac engine"), low_power = false, scale = 1, windowed = true })
    demo: Demo = Demo.new(ref engine, true)
    frames: Int = 0
    loop if engine.next_frame() and engine.seconds() < seconds {
        if engine.input().was_pressed(.Escape) {
            break
        }
        demo.play(ref engine)
        frames += 1
    }
    print_line($"{frames} frames in {seconds} seconds")
}
```

Each mode is an environment variable, because native Windows programs have no
command-line arguments.

```lilac
// file: demo/src/main.lilac
/// Native Windows passes no arguments, so a mode is an environment variable.
has_variable: function (name: @byte_buffer) found: Bool {
    buffer: @array(@bit8, 8) = @array(@bit8, 8) {}
    found = Os.environment_variable(name, ref @array_at(ref buffer, 0x0), 0x8).is_some()
}

main: function () nothing {
    if has_variable("ENGINE_OPEN_WORLD") {
        run_open_world(true, has_variable("ENGINE_LOW_POWER"))
    } else if has_variable("ENGINE_WINDOW") {
        run_window(5.0)
    } else {
        render_style(false, 2, false, "")
        render_style(false, 1, true, "painted_")
        render_style(true, 2, false, "low_")
        render_style(true, 1, true, "low_painted_")
        render_variations()
    }
}
```

## The open world demo

The second demo has what a streamed game needs: a permanent book of props, and a source
of chunks.

```lilac
// file: demo/src/open_world_demo.lilac
using Waffle.Math
using Standard
using Standard.C
using Standard.Collections
using Standard.Hash
using Standard.Io
using Waffle
using Waffle.Shaders
using Waffle.Curves
using Waffle.Render
using Waffle.World

/// The props book: what every chunk's instances can name. It never unloads.
Props: structure {
    book: ShapeBook
    blade: Uint32
    lamp: Uint32
    trunk: Uint32
    clump: Uint32
    wall: Uint32
    wall_side: Uint32
    far_hills: Uint32
    middle_hills: Uint32

    build: function () props: Props {
        book: ShapeBook = ShapeBook.in_atlas(WORLD_ATLAS_W, WORLD_ATLAS_H, PROPS_ROOM_W, PROPS_ROOM_H)
        smooth: NormalStyle { profile = .Round, radius = 4.0, strength = 1.0, noise_scale = 1.0, noise_strength = 0.0 }
        stone: NormalStyle { profile = .Bevel, radius = 6.0, strength = 0.8, noise_scale = 0.12, noise_strength = 0.8 }
        soft: NormalStyle { profile = .Round, radius = 14.0, strength = 0.5, noise_scale = 0.05, noise_strength = 0.5 }

        first: Int = book.mark()
        book.quad(Vector2.new(-1.4, 0.0), Vector2.new(-0.6, -7.0), Vector2.new(1.6, -14.0))
        book.quad(Vector2.new(1.6, -14.0), Vector2.new(1.4, -6.0), Vector2.new(1.4, 0.0))
        book.line(Vector2.new(1.4, 0.0), Vector2.new(-1.4, 0.0))
        blade: Uint32 = book.finish(first, 4, 4.0, smooth)

        first = book.mark()
        book.circle(Vector2.new(0.0, 0.0), 6.0, 1.0)
        lamp: Uint32 = book.finish(first, 4, 2.0, smooth)

        first = book.mark()
        book.rectangle(Vector2.new(-30.0, -60.0), Vector2.new(10.0, 80.0))
        wall: Uint32 = book.finish(first, 4, 1.0, stone)

        first = book.mark()
        book.rectangle(Vector2.new(0.0, -60.0), Vector2.new(120.0, 80.0))
        wall_side: Uint32 = book.finish(first, 4, 1.0, stone)

        first = book.mark()
        book.quad(Vector2.new(-8.0, 2.0), Vector2.new(-3.0, -22.0), Vector2.new(-4.0, -50.0))
        book.quad(Vector2.new(-4.0, -50.0), Vector2.new(-8.0, -70.0), Vector2.new(-26.0, -86.0))
        book.line(Vector2.new(-26.0, -86.0), Vector2.new(-22.0, -90.0))
        book.quad(Vector2.new(-22.0, -90.0), Vector2.new(-6.0, -72.0), Vector2.new(0.0, -60.0))
        book.quad(Vector2.new(0.0, -60.0), Vector2.new(8.0, -76.0), Vector2.new(20.0, -92.0))
        book.line(Vector2.new(20.0, -92.0), Vector2.new(24.0, -88.0))
        book.quad(Vector2.new(24.0, -88.0), Vector2.new(8.0, -70.0), Vector2.new(5.0, -48.0))
        book.quad(Vector2.new(5.0, -48.0), Vector2.new(4.0, -22.0), Vector2.new(9.0, 2.0))
        book.line(Vector2.new(9.0, 2.0), Vector2.new(-8.0, 2.0))
        trunk: Uint32 = book.finish(first, 12, 1.0, NormalStyle { profile = .Round, radius = 6.0, strength = 1.0, noise_scale = 0.3, noise_strength = 0.6 })

        first = book.mark()
        book.scallop(Vector2.new(0.0, 0.0), 26.0, 11, 0.28)
        clump: Uint32 = book.finish(first, 12, 1.0, NormalStyle { profile = .Round, radius = 26.0, strength = 1.1, noise_scale = 0.22, noise_strength = 1.0 })

        first = book.mark()
        book.ridge(-3000.0, 12000.0, 64.0, 400.0, ref far_hills_y)
        far_hills: Uint32 = book.finish(first, 24, 0.1, soft)

        first = book.mark()
        book.ridge(-3000.0, 12000.0, 48.0, 400.0, ref middle_hills_y)
        middle_hills: Uint32 = book.finish(first, 24, 0.1, soft)

        props = Props {
            book = book
            blade = blade
            lamp = lamp
            trunk = trunk
            clump = clump
            wall = wall
            wall_side = wall_side
            far_hills = far_hills
            middle_hills = middle_hills
        }
    }

    /// The layers drawn wherever the camera goes.
    backdrops: function (self: readonly Props) items: List[InstanceData] {
        items = List[InstanceData].new()
        far: InstanceData = self.book.instance(self.far_hills, MATERIAL_DISTANT, 0, rgb(0.30, 0.38, 0.50))
        far.z0 = 900.0
        items.add(far)
        middle: InstanceData = self.book.instance(self.middle_hills, MATERIAL_DISTANT, 0, rgb(0.24, 0.34, 0.30))
        middle.z0 = 320.0
        items.add(middle)
    }
}
```

`TestWorld` is a `ChunkSource`, built from one function of the chunk's key. `load` runs on
a worker thread. It only reads `props` and the clutter rules, which don't change, and
creates its own output.

```lilac
// file: demo/src/open_world_demo.lilac
/// A `ChunkSource` that makes the world up: the same function of the key
/// every time. A shipped game cooks these to files with `ChunkFiles`.
TestWorld: structure {
    props: unsafe ref Props
    clutter: Clutter

    /// Terrain sample spacing: multiples of it are shared by every chunk,
    /// so two neighbours cut the very same curves.
    STEP: Float32 => 16.0

    load: function (self, key: ChunkKey) chunk: ChunkData {
        box: Rect = key.box()
        book: ShapeBook = ShapeBook.in_atlas(WORLD_ATLAS_W, WORLD_ATLAS_H, CELL_SIZE, CELL_SIZE)

        // The whole ground past the chunk's edges, then the part inside.
        left: Float32 = ((box.low.x - 64.0) / STEP).floor() * STEP
        right: Float32 = ((box.high.x + 64.0) / STEP).ceil() * STEP
        whole_first: Int = book.mark()
        book.ridge(left, right, STEP, box.high.y + 256.0, ref terrain_y)
        whole_count: Int = book.mark() - whole_first
        first: Int = book.mark()
        clip_into(ref book, whole_first, whole_count, box)
        count: Int = book.mark() - first
        if count == 0 {
            chunk = ChunkData.empty(key, book)
            return
        }
        rough: NormalStyle { profile = .Round, radius = 10.0, strength = 0.9, noise_scale = 0.09, noise_strength = 1.6 }
        terrain: Uint32 = book.finish_within(first, 32, 1.0, rough, box.low, box.high)
        book.bake_from(whole_first, whole_count)

        chunk = ChunkData.empty(key, book)
        ground: InstanceData = chunk.book.instance(terrain, MATERIAL_SOIL, FLAG_OCCLUDER, rgb(0.40, 0.30, 0.22))
        ground.shape = terrain + LOCAL_SHAPE
        chunk.instances.add(ground)
        chunk.occluder_count = 1

        // Only the chunk that holds the surface gets anything standing on it.
        middle: Float32 = (box.low.x + box.high.x) * 0.5
        if box.contains(Vector2.new(middle, terrain_y(middle))) {
            self.furnish(ref chunk, box)
            self.clutter.scatter(self.props.book, key, box, chunk.book.curves, first, count, ref chunk.instances)
        }
    }

    private {
```

```lilac
// file: demo/src/open_world_demo.lilac
        /// Lamps and trees, placed by a generator seeded from the chunk.
        furnish: function (self, chunk: ref ChunkData, box: Rect) nothing {
            key_bytes: UnsafeSlice[Byte] = UnsafeSlice[Byte].new(ref chunk.key as ref unknown as ref Byte, (@size_of(ChunkKey) as Uint).to_int_wrapping())
            random: Random = Random.of((Wyhash.hash(0x51, key_bytes) as Uint64).to_uint32_wrapping())
            props: readonly Props = ref self.props

            lamp_x: Float32 = random.between(box.low.x + 40.0, box.high.x - 40.0)
            lamp: InstanceData = props.book.instance(props.lamp, MATERIAL_LAMP, FLAG_OCCLUDER, rgb(1.0, random.between(0.4, 0.8), 0.25))
            lamp.translate = Vector2.new(lamp_x, terrain_y(lamp_x) - 34.0)
            chunk.instances.add(lamp)
            chunk.occluder_count = chunk.instances.get_count()

            foot_x: Float32 = random.between(box.low.x + 60.0, box.high.x - 60.0)
            foot: Vector2 = Vector2.new(foot_x, terrain_y(foot_x))
            bark: InstanceData = props.book.instance(props.trunk, MATERIAL_BARK, 0, rgb(0.42, 0.28, 0.18))
            bark.translate = foot
            bark.z0 = -2.0
            chunk.instances.add(bark)
            leaves: Vector4 = rgb(0.30, 0.52, 0.16)
            chunk.instances.add(leaf_clump(props.book, props.clump, foot + Vector2.new(-44.0, -86.0), 0.70, -1.0, leaves))
            chunk.instances.add(leaf_clump(props.book, props.clump, foot + Vector2.new(46.0, -92.0), 0.75, -1.0, leaves))
            chunk.instances.add(leaf_clump(props.book, props.clump, foot + Vector2.new(-26.0, -112.0), 1.0, -5.0, leaves))
            chunk.instances.add(leaf_clump(props.book, props.clump, foot + Vector2.new(26.0, -118.0), 1.05, -6.0, leaves))
            chunk.instances.add(leaf_clump(props.book, props.clump, foot + Vector2.new(0.0, -140.0), 1.0, -8.0, leaves))
        }
    }
}
```

```lilac
// file: demo/src/open_world_demo.lilac
grass_rule: function (props: readonly Props) ScatterRule => ScatterRule {
    shape = props.blade
    material = MATERIAL_LEAF
    spacing = 3.0
    chance = 0.8
    max_slope = 0.6
    scale_low = 0.6
    scale_high = 1.3
    lean = 0.35
    z_low = -18.0
    z_high = 4.0
    sink = 1.5
    color_low = rgb(0.20, 0.42, 0.12)
    color_high = rgb(0.35, 0.60, 0.22)
}
```

And a flight across it, with a report at the end.

```lilac
// file: demo/src/open_world_demo.lilac
/// Flies across the world as fast as a game ever would, and reports every
/// frame's cost and any chunk that was not there when it was needed.
run_open_world: function (painted: Bool, low_power: Bool) nothing {
    engine: Engine = Engine.start(EngineSettings { title = String.new("Lilac engine"), low_power = low_power, scale = 1, windowed = false })
    props: Props = Props.build()
    clutter: Clutter = Clutter.new(0xC0FFEE)
    clutter.rules.add(grass_rule(props))
    clutter.keep_clear.add(Rect { low = Vector2.new(29.0, 0.0), high = Vector2.new(251.0, 400.0) })
    source: TestWorld = TestWorld { props = ref props, clutter = clutter }
    world: World = World.create(engine.tools, props.book, props.backdrops(), material_table(painted), ChunkSource.of[TestWorld](ref source), 2)
    lighting: Lighting = Lighting.daytime(if painted then Style.PAINTED else Style.REALISTIC)
    water: WaterBody = pond(painted)
    profiler: Profiler = Profiler.new(1)

    // Settle: everything around the start is loaded before the flight.
    camera: Vector2 = Vector2.new(-200.0, 40.0)
    settle: Int = 0
    loop if settle < 240 {
        frame: Frame = engine.begin(ref world.scene)
        world.update(ref frame, camera, Vector2.new(0.0, 0.0))
        profiler.finish(ref frame)
        Standard.Os.yield_thread()
        settle += 1
    }
    world.take_upload_count()

    // The flight: 8 world units a frame, a chunk every sixty frames at 60 Hz.
    frames: Int = 0
    holes: Int = 0
    upload_frames: Int = 0
    total_with_upload: Float64 = 0.0
    total_without_upload: Float64 = 0.0
    worst_with_upload: Float64 = 0.0
    worst_without_upload: Float64 = 0.0
    speed: Float32 = 8.0
    loop if frames < 800 {
        frame: Frame = engine.begin(ref world.scene)
        velocity: Vector2 = Vector2.new(speed * 60.0, 0.0)
        world.update(ref frame, camera, velocity)
        holes += world.holes_in_view(camera)
        engine.renderer.render(ref frame, View.at(camera, 1.0), lighting, water)
        cost: Float64 = profiler.finish(ref frame)
        uploaded: Int = world.take_upload_count()
        if uploaded > 0 {
            upload_frames += 1
            total_with_upload += cost
            worst_with_upload = worst_with_upload.max(cost)
        } else {
            total_without_upload += cost
            worst_without_upload = worst_without_upload.max(cost)
        }
        camera.x += speed
        frames += 1
    }
    without: Float64 = total_without_upload / (frames - upload_frames).to_float64_rounded()
    with: Float64 = total_with_upload / upload_frames.to_float64_rounded()
    print_line($"open world: {frames} frames, {upload_frames} with a chunk upload, {holes} holes in view")
    print_line($"  frames without an upload: mean {without.fixed(2)} ms, worst {worst_without_upload.fixed(2)} ms")
    print_line($"  frames with an upload: mean {with.fixed(2)} ms, worst {worst_with_upload.fixed(2)} ms")

    // Across a seam between chunks: the picture must not show it.
    camera = Vector2.new(480.0, 40.0)
    let_settle: Int = 0
    loop if let_settle < 60 {
        frame: Frame = engine.begin(ref world.scene)
        world.update(ref frame, camera, Vector2.new(0.0, 0.0))
        engine.renderer.render(ref frame, View.at(camera, 1.0), lighting, water)
        profiler.finish(ref frame)
        let_settle += 1
    }
    frame: Frame = engine.begin(ref world.scene)
    world.update(ref frame, camera, Vector2.new(0.0, 0.0))
    engine.renderer.render(ref frame, View.at(camera, 1.0), lighting, water)
    back: Readback = frame.read_back(engine.renderer.picture())
    frame.submit()
    back.wait().save("seam.bmp") else -> error: String {
        @panic(error)
    }
}
```

The flight ends by saving a picture centred on a chunk boundary, which is the seam
picture in chapter 18.

## Running everything

The engine's own project needs no program any more. Its `main` stays, empty,
so that it builds, and so `lilac test` there runs the library's tests. This
replaces the first light of chapter 1:

```lilac
// file: src/main.lilac (replaces the earlier file)
// This project is the engine's own: `src/Waffle` is the library games
// mount as `Waffle`, and `lilac test` here runs its tests. The demo and
// the open-world flight are a game of their own, in `demo/`.

main: function () nothing {
}
```

The demo runs from the engine's folder, where `shaders/` and `assets/` are.
The headless modes render pictures and print timings. They need no window,
so they run fine in a test script.

```bash
(cd demo && lilac build)
```

```bash
cp slang*.dll demo/build/debug/ && demo/build/debug/waffle-demo
```

To run it in a window, painted, for five seconds (Escape quits early):

```bash
ENGINE_WINDOW=1 demo/build/debug/waffle-demo
```

For the open-world flight:

```bash
ENGINE_OPEN_WORLD=1 demo/build/debug/waffle-demo
```

Add `ENGINE_LOW_POWER=1` to that to ask for the integrated GPU.

## No SDL in the game

That the game names no SDL is a rule, not a habit, and a script keeps it:

```bash
python -I tools/check_public.py
```

It reads every file of the library and fails on any public declaration, or
`using`, that mentions `SDL` or `Slang`. Function bodies are Waffle's
business, and `private` blocks are reached only from inside Waffle, so
neither counts. A game that compiles against the library cannot name what
the script let through, because nothing it let through names SDL.

## Shipping

The first Debug run cooks the shaders to `assets/shaders`, and every Debug
compile after it cooks again. Then:

```bash
(cd demo && lilac build --release)
```

Put two things in a folder: the executable from `demo/build/release`, and the
`assets` folder. That's a complete game: one executable that imports only
Windows' own libraries, with SDL linked in and no Slang and no C runtime.
Every picture from the default run comes out byte-for-byte the same in
Release as in Debug.

A Debug build cooks every shader it compiles, so the cooked files are never
older than the last Debug run. `COOKED_VERSION` guards the format, and a
Release build of an engine whose format changed refuses old files with a
message saying to run Debug once.
