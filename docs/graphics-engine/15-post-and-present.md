# 15. From light to pixels, and the engine object

Everything so far has been linear light in floating point. The last two stages turn
it into bytes, and then get those bytes onto a screen that's much larger than the
picture without making it look bad. With a window to show it in, the chapter ends with
the one object a game holds, and the input it reads.

## Bloom, tone curve, dither

Bloom simulates light spilling in a lens. The method is the now-standard one from
Jorge Jimenez: shrink the picture in a chain of half-size copies, then walk back up,
adding a blurred version of each smaller level to the next larger one.

```slang
// file: shaders/BloomDown.slang
// A chain of half-size copies, each a small tent of the last.
import engine;

struct BloomParams {
    float2 source_size;
};

ConstantBuffer<BloomParams> params;
[Linear] Sampler2D<float4> source;
[format("rgba16f")] RWTexture2D<float4> output;

[shader("compute")]
[numthreads(8, 8, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    float2 uv = (float2(id.xy) * 2.0 + 1.0) / params.source_size;
    float2 p = 1.0 / params.source_size;
    float3 c = source.SampleLevel(uv + float2(-p.x, -p.y), 0).rgb
             + source.SampleLevel(uv + float2(p.x, -p.y), 0).rgb
             + source.SampleLevel(uv + float2(-p.x, p.y), 0).rgb
             + source.SampleLevel(uv + float2(p.x, p.y), 0).rgb;
    output[id.xy] = float4(c * 0.25, 1.0);
}
```

```slang
// file: shaders/BloomUp.slang
// Back up the chain: this level plus a tent of the smaller one.
import engine;

struct BloomUpParams {
    float2 size;
    float radius;
};

ConstantBuffer<BloomUpParams> params;
Sampler2D<float4> current;
[Linear] Sampler2D<float4> smaller;
[format("rgba16f")] RWTexture2D<float4> output;

[shader("compute")]
[numthreads(8, 8, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    float2 uv = (float2(id.xy) + 0.5) / params.size;
    float2 p = params.radius / params.size;
    float3 blurred = smaller.SampleLevel(uv + float2(-p.x, 0), 0).rgb
                   + smaller.SampleLevel(uv + float2(p.x, 0), 0).rgb
                   + smaller.SampleLevel(uv + float2(0, -p.y), 0).rgb
                   + smaller.SampleLevel(uv + float2(0, p.y), 0).rgb;
    float3 c = current.Load(int3(id.xy, 0)).rgb + blurred * 0.25;
    output[id.xy] = float4(c, 1.0);
}
```

Four levels is all a picture this small can use.

The tone curve maps unbounded light to the display's 0..1. It's Krzysztof Narkowicz's
fit of the ACES film curve, which handles highlights gracefully. Then gamma, then one
step that low-resolution rendering especially needs: **dither**. A big flat pixel
with an 8-bit colour next to one a single step away shows up as visible banding in
gradients like a sky. Interleaved gradient noise, at less than one 8-bit step, removes
it at no perceptible cost.

```slang
// file: shaders/Tonemap.slang
// HDR to the screen's bytes: bloom, a filmic curve, and dither so the low
// resolution's big flat pixels do not band.
import engine;

struct TonemapParams {
    float2 size;
    float exposure;
    float bloom_amount;
    float saturation;
};

ConstantBuffer<TonemapParams> params;
Sampler2D<float4> color;
[Linear] Sampler2D<float4> bloom;
[format("rgba8")] RWTexture2D<float4> output;

float3 filmic(float3 x) {
    // Narkowicz's fit of the ACES curve.
    return saturate((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14));
}

float ign(float2 p) {
    return frac(52.9829189 * frac(dot(p, float2(0.06711056, 0.00583715))));
}

[shader("compute")]
[numthreads(8, 8, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    float3 c = color.Load(int3(id.xy, 0)).rgb;
    c += bloom.SampleLevel((float2(id.xy) + 0.5) / params.size, 0).rgb * params.bloom_amount;
    c = lerp(float3(dot(c, float3(0.3, 0.59, 0.11))), c, params.saturation);
    c = filmic(max(c, 0.0) * params.exposure);
    c = pow(c, 1.0 / 2.2);
    c += (ign(float2(id.xy)) - 0.5) / 255.0;
    output[id.xy] = float4(c, 1.0);
}
```

The pass holds the textures for the chain, and `Style` sets how much of each effect
is used.

```lilac
// file: src/Waffle/Render/post.lilac
using Waffle.Math
using Standard
using Standard.Collections
using Waffle.Shaders

BLOOM_LEVELS: Int => 4

size_of_texture: function (texture: readonly Texture) Vector2 =>
    Vector2.new(to_f32(texture.get_width()), to_f32(texture.get_height()))

/// Bloom, tone curve, dither: `color` to `final`.
PostPass: structure {
    private {
        down: ShaderParameters
        up: ShaderParameters
        tonemap: ShaderParameters
        chain_down: List[Texture]
        chain_up: List[Texture]
        final: Texture
    }

    new: function (tools: Tools) pass: PostPass {
        hdr: TextureFormat = .Rgba16Float
        pass = PostPass {
            down = tools.shader("BloomDown")
            up = tools.shader("BloomUp")
            tonemap = tools.shader("Tonemap")
            chain_down = List[Texture].new()
            chain_up = List[Texture].new()
            final = tools.target(.Rgba8Unorm, FINAL_W, FINAL_H)
        }
        width: Int = FINAL_W / 2
        height: Int = FINAL_H / 2
        i: Int = 0
        loop if i < BLOOM_LEVELS {
            pass.chain_down.add(tools.target(hdr, width, height))
            pass.chain_up.add(tools.target(hdr, width, height))
            width /= 2
            height /= 2
            i += 1
        }
    }

    run: function (self, frame: ref Frame) nothing {
        tools: Tools = frame.tools
        style: Style = frame.lighting.style
        color: Texture = frame.board.texture("color")
        i: Int = 0
        loop if i < BLOOM_LEVELS {
            source: Texture = if i == 0 then color else self.chain_down.read(i - 1)
            self.down.set[Vector2]("source_size", size_of_texture(source))
            self.down.texture("source", source)
            self.down.image("output", self.chain_down.read(i))
            frame.dispatch(ref self.down, self.chain_down.read(i).get_width(), self.chain_down.read(i).get_height(), 1)
            i += 1
        }
        i = BLOOM_LEVELS - 2
        loop if i >= 0 {
            target: Texture = self.chain_up.read(i)
            smaller: Texture = if i == BLOOM_LEVELS - 2 then self.chain_down.read(i + 1) else self.chain_up.read(i + 1)
            self.up.set[Vector2]("size", size_of_texture(target))
            self.up.set[Float32]("radius", 1.0)
            self.up.texture("current", self.chain_down.read(i))
            self.up.texture("smaller", smaller)
            self.up.image("output", target)
            frame.dispatch(ref self.up, target.get_width(), target.get_height(), 1)
            i -= 1
        }
        self.tonemap.set[Vector2]("size", size_of_texture(self.final))
        self.tonemap.set[Float32]("exposure", style.exposure)
        self.tonemap.set[Float32]("bloom_amount", style.bloom)
        self.tonemap.set[Float32]("saturation", style.saturation)
        self.tonemap.texture("color", color)
        self.tonemap.texture("bloom", self.chain_up.read(0))
        self.tonemap.image("output", self.final)
        frame.dispatch(ref self.tonemap, self.final.get_width(), self.final.get_height(), 1)
        frame.board.publish("final", self.final)
    }
}
```

The final texture is what the rest of the program calls the picture. The renderer's
`picture()` reads it from the board.

## All the passes together

With every pass written, here's the standard frame. A game that wants a different
frame builds its own list instead of calling this, or calls this and changes it.

```lilac
// file: src/Waffle/Render/renderer.lilac
/// The engine's frame, in order. Each step is an object of its own: add
/// only the ones a game wants, or put others between them.
add_standard_passes: function (renderer: ref Renderer, tools: Tools) nothing {
    renderer.add[GBufferPass]("g-buffer", GBufferPass.new(tools))
    renderer.add[LightFieldPass]("light field", LightFieldPass.new(tools, LightSettings.DEFAULT))
    renderer.add[SkyPass]("sky", SkyPass.new(tools))
    renderer.add[CloudsPass]("clouds", CloudsPass.new(tools, CloudSettings.DEFAULT))
    renderer.add[ShadePass]("shade", ShadePass.new(tools, ShadeSettings.DEFAULT))
    renderer.add[FogPass]("fog", FogPass.new(tools, FogSettings.DEFAULT))
    renderer.add[WaterPass]("water", WaterPass.new(tools))
    renderer.add[PostPass]("post", PostPass.new(tools))
}
```

## Presenting

A 384×216 picture has to fill a 1920×1080 or 2560×1440 screen, and how you do that
matters more than you'd think.

**Scale by whole numbers.** A non-integer scale makes some pixels wider than others, so
any moving pattern shimmers. A 1920×1080 screen is exactly 5×. A 2560×1440 screen is
6.67×, so it uses 6× and letterboxes. A Steam Deck at 1280×800 is 3×.

**Use nearest-neighbour.** A linear filter would smear each pixel into its neighbours,
giving up the crispness you paid for.

**Snap the camera, and scroll smoothly anyway.** If the camera moves by fractions of a
pixel, every pass recomputes slightly different results and edges shimmer. So the
frame is always drawn at a whole-pixel camera position. That alone would make
slow scrolling judder, one big pixel at a time, at the 5× scale. The fix is the extra
one-pixel margin that was reserved in chapter 8:

1. Round the camera down to a whole pixel, and remember the fraction.
2. Render the picture with one extra pixel on each side.
3. Upscale it to a texture of `scale` times its size, using nearest-neighbour.
4. Copy a window of that texture to the screen, offset by `fraction * scale` *screen*
   pixels.

The camera now moves in steps of one screen pixel rather than one big pixel, with
nothing recomputed. Slow pans look perfectly smooth, and the picture is still stable.

```lilac
// file: src/Waffle/present.lilac
using Waffle.Math
using Waffle.Render
using Standard

private {
    /// Puts the finished picture on a window: a whole-number scale, letterboxed,
    /// and moved by the camera's fraction of a pixel, so slow scrolling is smooth
    /// although the picture only ever moves by whole pixels. It owns the window.
    Presenter: structure {
        private {
            claimed: SDL.GPU.ClaimedWindow
            tools: Tools
            scale: Int
            /// The picture at `scale`, margin included; none before the first frame.
            upscaled: Optional[Texture]
        }

        create: function (tools: Tools, window: SDL.Video.Window) presenter: Presenter {
            claimed: SDL.GPU.ClaimedWindow = SDL.GPU.ClaimedWindow.new(tools.device, window) else -> error: SDL.Error {
                @panic($"claiming the window: {error}")
            }
            presenter = Presenter { claimed = claimed, tools = tools, scale = 0, upscaled = .None }
        }

        /// Acquires the swapchain, so call it after the frame's passes and just
        /// before submitting. `fraction` is what `snap_camera` left over.
        present: function (self, cmd: ref SDL.GPU.CommandBuffer, picture: readonly Texture, fraction: Vector2) nothing {
            screen: SDL.GPU.SwapchainTexture = cmd.acquire_swapchain_texture(self.claimed) else -> error: SDL.Error {
                @panic($"acquiring the swapchain: {error}")
            }
            if not screen.is_available() {
                return  // minimized
            }
            window_w: Int = screen.get_width()
            window_h: Int = screen.get_height()
            scale: Int = (window_w / VIEW_W).min(window_h / VIEW_H).max(1)
            if scale != self.scale {
                self.scale = scale
                self.upscaled = .Some(self.tools.texture(.Flat, .Rgba8Unorm, SDL.GPU.TextureUsage.SAMPLER.color_target(), FINAL_W * scale, FINAL_H * scale, 1))
            }
            if self.upscaled.read() -> upscaled: readonly Texture {
                // Nearest-neighbour up to the whole picture, margin included...
                up: SDL.GPU.Blit = SDL.GPU.Blit.new(picture.gpu().blit_region(), upscaled.gpu().blit_region()).with_filter(.Nearest)
                cmd.blit(up)

                // ...then a window of it, one screen pixel at a time.
                view_w: Int = VIEW_W * scale
                view_h: Int = VIEW_H * scale
                margin: Int = MARGIN * scale
                shift_x: Int = (fraction.x * to_f32(scale)).to_int_truncated()
                shift_y: Int = (fraction.y * to_f32(scale)).to_int_truncated()
                source: SDL.GPU.BlitRegion = upscaled.gpu().blit_region().at(margin + shift_x, margin + shift_y, view_w, view_h)
                destination: SDL.GPU.BlitRegion = screen.blit_region().at((window_w - view_w) / 2, (window_h - view_h) / 2, view_w, view_h)
                cmd.blit(SDL.GPU.Blit.new(source, destination).with_filter(.Nearest).cleared(SDL.GPU.Color.TRANSPARENT))
            }
        }
    }
}
```

```lilac
// file: src/Waffle/present.lilac
/// The camera snapped to whole world pixels, and what snapping took off.
Snapped: structure {
    camera: Vector2
    fraction: Vector2
}

snap_camera: function (camera: Vector2) snapped: Snapped {
    whole: Vector2 = Vector2.new(camera.x.floor(), camera.y.floor())
    snapped = Snapped { camera = whole, fraction = camera - whole }
}
```

The swapchain's size is checked at every frame, so resizing the window changes the
whole-number scale correctly. A minimized window gives a null texture, handled at the
top.

`present` has to come after every pass has been recorded and just before the submit,
because acquiring the swapchain may wait for vsync, and you want that wait to be
against as little work as possible.

## The engine object

All the passes exist, and the picture can reach a window. What's left is the
one object a game holds. `Engine` does what's tedious and has to be done in a
specific order: starting SDL, creating the device, opening a window,
building the passes, reading the window's events, tearing it all down again.

```lilac
// file: src/Waffle/engine.lilac
using Waffle.Math
using Standard
using Standard.Heap
using Waffle.Shaders
using Waffle.Render

EngineSettings: structure {
    title: String
    /// Prefer the integrated GPU.
    low_power: Bool
    /// G-buffer pixels per final pixel: 2 smooths edges, 1 keeps them crisp.
    scale: Int
    /// False opens no window: for tests and tools.
    windowed: Bool
}

/// The one object a game holds: the device, the shaders and the frame. The
/// game calls it; it never calls the game.
Engine: structure {
    tools: Tools
    renderer: Renderer

    private {
        /// Refilled each frame with what changes per frame.
        uploader: Uploader
        /// On the heap, so `Tools` and the passes can point at it.
        library: unsafe ref ShaderLibrary
        presenter: Optional[Presenter]
        events: SDL.Events.EventPump
        clock_start: Uint64
        clock_frequency: Uint64
        player_input: Input
        /// Kept while the device lives, window or not.
        video: SDL.VideoSystem
        /// Last, so SDL quits after everything made from it.
        sdl: SDL.Sdl
    }
```

The private fields are everything SDL. A game holds an `Engine` and sees
`tools`, `renderer` and the methods, and nothing it could call SDL through.
The field order matters at the end: fields are dropped in order, so `sdl`
comes last, and SDL quits after everything made from it.

Starting up means starting SDL's subsystems, then asking for a device that
accepts the shader formats we can provide. The shader library goes on the
heap, since `Tools` and every pass point at it. A `Presenter` exists only if
there's a window, so the same code can run headless for tests and capture.

```lilac
// file: src/Waffle/engine.lilac
    start: function (settings: EngineSettings) engine: Engine {
        sdl: SDL.Sdl = SDL.Sdl.start() else -> error: SDL.Error {
            @panic($"starting SDL: {error}")
        }
        video: SDL.VideoSystem = sdl.video() else -> error: SDL.Error {
            @panic($"starting SDL's video: {error}")
        }
        events: SDL.EventSystem = sdl.events() else -> error: SDL.Error {
            @panic($"starting SDL's events: {error}")
        }
        // A machine with no gamepad support still runs, without gamepads.
        gamepads: Optional[SDL.GamepadSystem] = .None
        if sdl.gamepads() -> started: SDL.GamepadSystem {
            gamepads = .Some(started)
        }
        formats: SDL.GPU.ShaderFormat = SDL.GPU.ShaderFormat.SPIRV.msl()
        device: SDL.GPU.Device = SDL.GPU.Device.new(SDL.GPU.DeviceCreateInfo.new(formats).with_low_power(settings.low_power)) else -> error: SDL.Error {
            @panic($"making the GPU device: {error}")
        }
        made: ShaderLibrary = ShaderLibrary.new(GpuDevice { device = device }, ShaderSettings.default()) else -> error: String {
            @panic($"starting the shader library: {error}")
        }
        library: ref ShaderLibrary = ref get_default_allocator().unsafe_create[ShaderLibrary](@move(made))
        tools: Tools = Tools.new(device, ref library, settings.scale)

        presenter: Optional[Presenter] = .None
        if settings.windowed {
            window: SDL.Video.Window = SDL.Video.Window.new(video, SDL.Video.WindowSettings.new(settings.title, VIEW_W * 4, VIEW_H * 4).resizable()) else -> error: SDL.Error {
                @panic($"opening the window: {error}")
            }
            presenter = .Some(Presenter.create(tools, window))
        }

        uploader: Uploader = Uploader.new(device, 1048576) else -> error: SDL.Error {
            @panic($"making the frame's uploader: {error}")
        }
        engine = Engine {
            tools = tools
            renderer = Renderer.new()
            uploader = @move(uploader)
            library = ref library
            presenter = @move(presenter)
            events = SDL.Events.EventPump.new(events)
            clock_start = SDL.Time.performance_counter()
            clock_frequency = SDL.Time.performance_frequency()
            player_input = Input.new(gamepads)
            video = video
            sdl = sdl
        }
        add_standard_passes(ref engine.renderer, tools)
    }
```

And the frame's public face. **The game calls the engine, and the engine
never calls the game.** There are no callbacks, no inheritance, no virtual
`update()`. The game has a loop that decides what to do:

```lilac
loop if engine.next_frame() {
    frame: Frame = engine.begin(ref scene)
    scene.bones.write(ref frame, poses)
    engine.show(@move(frame), camera, time, lighting, water)
}
```

`begin` gives the frame, pointed at the scene, so the game can write what
changed into its buffers. `show` takes it back, renders the passes into it,
presents and submits. A frame is move-only, so a game cannot show one twice
or keep writing to one it has shown.

```lilac
// file: src/Waffle/engine.lilac
    /// Handles the window's events and picks up edited shaders. False once
    /// the player has closed the window.
    next_frame: function (self) running: Bool {
        self.player_input.start_frame()
        loop if self.events.poll() -> event: SDL.Events.Event {
            self.player_input.handle(event)
        }
        self.library.reload_changed()
        running = not self.player_input.quit_requested()
    }

    /// What the player is doing this frame, as `next_frame` read it.
    input: function (self: readonly Engine) readonly Input => ref self.player_input

    /// Seconds since `start`.
    seconds: function (self: readonly Engine) Float32 =>
        ((SDL.Time.performance_counter() - self.clock_start).to_float64_rounded() / self.clock_frequency.to_float64_rounded()).to_float32_rounded()

    /// This frame, drawing `scene`: write what changed into its buffers,
    /// then `show` it.
    begin: function (self: ref Engine, scene: ref SceneBuffers) frame: Frame {
        frame = Frame.over(self.tools, ref scene, ref self.renderer.get_board(), ref self.uploader)
    }

    /// The driver the GPU runs on: "vulkan", "metal" or "direct3d12".
    driver: function (self: readonly Engine) String => self.tools.driver()

    /// Records the frame, puts it on the window and submits. `camera` may
    /// be anywhere: the picture is drawn at a whole pixel, and the leftover
    /// fraction is taken up when it is shown.
    show: function (self, frame: Frame, camera: Vector2, time: Float32, lighting: Lighting, water: WaterBody) nothing {
        recording: Frame = @move(frame)
        snapped: Snapped = snap_camera(camera)
        self.renderer.render(ref recording, View.at(snapped.camera, time), lighting, water)
        if self.presenter.get_ref() -> presenter: ref Presenter {
            presenter.present(ref recording.recorder.outside(), self.renderer.picture(), snapped.fraction)
        }
        recording.submit()
    }
```

Tear-down runs in `@on_drop`, in the only order that works: wait for the
GPU, then let the fields go, the device after everything that uses it.
Because it's a hook, you can't forget to do it.

```lilac
// file: src/Waffle/engine.lilac
    @on_drop: function (self) nothing {
        self.wait_for_idle()
        get_default_allocator().unsafe_destroy[ShaderLibrary](ref self.library)
    }

    private {
        wait_for_idle: function (self: readonly Engine) nothing {
            self.tools.device.wait_for_idle() else -> error: SDL.Error {
                Standard.Io.print_error_line($"waiting for the GPU at the end: {error}")
                return
            }
        }
    }
}
```

## Input

`next_frame` hands every window event to an `Input`, and a game asks it what
the player is doing. Its names are the engine's, with SDL's numbers as
tags: a game says `.W` and `.South`, and never sees a scancode.

Keys are named by their place on the keyboard, not by what is printed on
them, which is what movement keys want: `.W` is the key above `.S` on every
layout.

<details>
<summary>The keys</summary>

```lilac
// file: src/Waffle/key.lilac
using Standard
using Standard.C

/// A key by its place on the keyboard, whatever the layout prints on
/// it: `.W` is the key above `.S` on every keyboard, so movement keys stay
/// together on AZERTY and Dvorak too. A key with no name here is
/// `.Unknown`.
Key: either(CInt) {
    Unknown = 0
    A = 4
    B = 5
    C = 6
    D = 7
    E = 8
    F = 9
    G = 10
    H = 11
    I = 12
    J = 13
    K = 14
    L = 15
    M = 16
    N = 17
    O = 18
    P = 19
    Q = 20
    R = 21
    S = 22
    T = 23
    U = 24
    V = 25
    W = 26
    X = 27
    Y = 28
    Z = 29
    Digit1 = 30
    Digit2 = 31
    Digit3 = 32
    Digit4 = 33
    Digit5 = 34
    Digit6 = 35
    Digit7 = 36
    Digit8 = 37
    Digit9 = 38
    Digit0 = 39
    Return = 40
    Escape = 41
    Backspace = 42
    Tab = 43
    Space = 44
    Minus = 45
    Equals = 46
    LeftBracket = 47
    RightBracket = 48
    Backslash = 49
    NonUsHash = 50
    Semicolon = 51
    Apostrophe = 52
    Grave = 53
    Comma = 54
    Period = 55
    Slash = 56
    CapsLock = 57
    F1 = 58
    F2 = 59
    F3 = 60
    F4 = 61
    F5 = 62
    F6 = 63
    F7 = 64
    F8 = 65
    F9 = 66
    F10 = 67
    F11 = 68
    F12 = 69
    PrintScreen = 70
    ScrollLock = 71
    Pause = 72
    Insert = 73
    Home = 74
    PageUp = 75
    Delete = 76
    End = 77
    PageDown = 78
    Right = 79
    Left = 80
    Down = 81
    Up = 82
    NumLockClear = 83
    KpDivide = 84
    KpMultiply = 85
    KpMinus = 86
    KpPlus = 87
    KpEnter = 88
    Kp1 = 89
    Kp2 = 90
    Kp3 = 91
    Kp4 = 92
    Kp5 = 93
    Kp6 = 94
    Kp7 = 95
    Kp8 = 96
    Kp9 = 97
    Kp0 = 98
    KpPeriod = 99
    NonUsBackslash = 100
    Application = 101
    Power = 102
    KpEquals = 103
    F13 = 104
    F14 = 105
    F15 = 106
    F16 = 107
    F17 = 108
    F18 = 109
    F19 = 110
    F20 = 111
    F21 = 112
    F22 = 113
    F23 = 114
    F24 = 115
    Execute = 116
    Help = 117
    Menu = 118
    Select = 119
    Stop = 120
    Again = 121
    Undo = 122
    Cut = 123
    Copy = 124
    Paste = 125
    Find = 126
    Mute = 127
    VolumeUp = 128
    VolumeDown = 129
    KpComma = 133
    KpEqualsas400 = 134
    International1 = 135
    International2 = 136
    International3 = 137
    International4 = 138
    International5 = 139
    International6 = 140
    International7 = 141
    International8 = 142
    International9 = 143
    Lang1 = 144
    Lang2 = 145
    Lang3 = 146
    Lang4 = 147
    Lang5 = 148
    Lang6 = 149
    Lang7 = 150
    Lang8 = 151
    Lang9 = 152
    Alterase = 153
    Sysreq = 154
    Cancel = 155
    Clear = 156
    Prior = 157
    Return2 = 158
    Separator = 159
    Out = 160
    Oper = 161
    Clearagain = 162
    Crsel = 163
    Exsel = 164
    Front = 165
    Kp00 = 176
    Kp000 = 177
    Thousandsseparator = 178
    Decimalseparator = 179
    Currencyunit = 180
    Currencysubunit = 181
    KpLeftparen = 182
    KpRightparen = 183
    KpLeftbrace = 184
    KpRightbrace = 185
    KpTab = 186
    KpBackspace = 187
    KpA = 188
    KpB = 189
    KpC = 190
    KpD = 191
    KpE = 192
    KpF = 193
    KpXor = 194
    KpPower = 195
    KpPercent = 196
    KpLess = 197
    KpGreater = 198
    KpAmpersand = 199
    KpDblampersand = 200
    KpVerticalbar = 201
    KpDblverticalbar = 202
    KpColon = 203
    KpHash = 204
    KpSpace = 205
    KpAt = 206
    KpExclam = 207
    KpMemstore = 208
    KpMemrecall = 209
    KpMemclear = 210
    KpMemadd = 211
    KpMemsubtract = 212
    KpMemmultiply = 213
    KpMemdivide = 214
    KpPlusminus = 215
    KpClear = 216
    KpClearentry = 217
    KpBinary = 218
    KpOctal = 219
    KpDecimal = 220
    KpHexadecimal = 221
    LeftCtrl = 224
    LeftShift = 225
    LeftAlt = 226
    LeftGui = 227
    RightCtrl = 228
    RightShift = 229
    RightAlt = 230
    RightGui = 231
    Mode = 257
    Sleep = 258
    Wake = 259
    ChannelIncrement = 260
    ChannelDecrement = 261
    MediaPlay = 262
    MediaPause = 263
    MediaRecord = 264
    MediaFastForward = 265
    MediaRewind = 266
    MediaNextTrack = 267
    MediaPreviousTrack = 268
    MediaStop = 269
    MediaEject = 270
    MediaPlayPause = 271
    MediaSelect = 272
    AcNew = 273
    AcOpen = 274
    AcClose = 275
    AcExit = 276
    AcSave = 277
    AcPrint = 278
    AcProperties = 279
    AcSearch = 280
    AcHome = 281
    AcBack = 282
    AcForward = 283
    AcStop = 284
    AcRefresh = 285
    AcBookmarks = 286
    Softleft = 287
    Softright = 288
    Call = 289
    Endcall = 290
}
```

</details>

```lilac
// file: src/Waffle/mouse_button.lilac
using Standard
using Standard.C

/// A mouse button.
MouseButton: either(Uint8) {
    Left = 1
    Middle = 2
    Right = 3
    /// The first side button, often "back".
    X1 = 4
    /// The second side button, often "forward".
    X2 = 5
}
```

```lilac
// file: src/Waffle/gamepad_button.lilac
using Standard
using Standard.C

/// A gamepad button by its place: `.South` is the bottom face button,
/// A on an Xbox pad and Cross on a PlayStation one.
GamepadButton: either(CInt) {
    South = 0
    East = 1
    West = 2
    North = 3
    Back = 4
    Guide = 5
    Start = 6
    LeftStick = 7
    RightStick = 8
    LeftShoulder = 9
    RightShoulder = 10
    DpadUp = 11
    DpadDown = 12
    DpadLeft = 13
    DpadRight = 14
    Misc1 = 15
    RightPaddle1 = 16
    LeftPaddle1 = 17
    RightPaddle2 = 18
    LeftPaddle2 = 19
    Touchpad = 20
    Misc2 = 21
    Misc3 = 22
    Misc4 = 23
    Misc5 = 24
    Misc6 = 25
}
```

```lilac
// file: src/Waffle/gamepad_axis.lilac
using Standard
using Standard.C

/// A gamepad stick direction or trigger. Sticks run from -1 to 1
/// (positive is right or down) and triggers from 0 to 1.
GamepadAxis: either(CInt) {
    LeftX = 0
    LeftY = 1
    RightX = 2
    RightY = 3
    LeftTrigger = 4
    RightTrigger = 5
}
```

Every key, mouse button and gamepad button has three answers: whether it is
held now, and whether it went down or came up this frame. A gamepad is
opened when it is plugged in and numbered from 0 in the order the pads
arrived.

```lilac
// file: src/Waffle/input.lilac
using Standard
using Standard.Collections
using Waffle.Math

/// The most gamepads `Input` follows at once.
MAX_GAMEPADS: Int => 8

private {
    /// One gamepad that is plugged in.
    GamepadState: structure {
        id: Uint32
        /// Open, so SDL sends its events; none when it would not open.
        pad: Optional[SDL.Events.Gamepad]
        buttons: Buttons
        axes: @array(Float32, 8)
    }

    /// Which of up to 512 buttons are down, and which went down or up this
    /// frame.
    Buttons: structure {
        down: @array(Bool, 512)
        pressed: @array(Bool, 512)
        released: @array(Bool, 512)

        none: function () Buttons => Buttons {
            down = @array(Bool, 512) {}
            pressed = @array(Bool, 512) {}
            released = @array(Bool, 512) {}
        }

        start_frame: function (self) nothing {
            self.pressed = @array(Bool, 512) {}
            self.released = @array(Bool, 512) {}
        }

        set: function (self, index: Int, down: Bool) nothing {
            if index < 0 or index >= 512 {
                return
            }
            at: @bit_native = index.to_uint_wrapping() as @bit_native
            was: Bool = @array_at(ref self.down, at)
            if down and not was {
                @array_at(ref self.pressed, at) = true
            }
            if was and not down {
                @array_at(ref self.released, at) = true
            }
            @array_at(ref self.down, at) = down
        }

        is_down: function (self: readonly Buttons, index: Int) Bool => in_range(index) and @array_at(ref self.down, index.to_uint_wrapping() as @bit_native)
        was_pressed: function (self: readonly Buttons, index: Int) Bool => in_range(index) and @array_at(ref self.pressed, index.to_uint_wrapping() as @bit_native)
        was_released: function (self: readonly Buttons, index: Int) Bool => in_range(index) and @array_at(ref self.released, index.to_uint_wrapping() as @bit_native)
    }

    in_range: function (index: Int) Bool => index >= 0 and index < 512
}

/// What the player is doing, rebuilt from the window's events each frame
/// (`Engine.next_frame`): keys by their place, the mouse, and gamepads.
/// `is_down` is true while held; `was_pressed` and `was_released` are
/// true for the one frame it changed in.
///
/// ```
/// input: readonly Input = engine.input()
/// if input.is_down(.D) {
///     player.x += speed * seconds
/// }
/// if input.was_pressed(.Space) or input.was_button_pressed(0, .South) {
///     player.jump()
/// }
/// ```
Input: structure {

    private {
        keys: Buttons
        mouse: Buttons
        mouse_at: Vector2
        motion: Vector2
        wheel: Vector2
        gamepads: List[GamepadState]
        quit: Bool
        /// Where gamepads are opened; none when SDL could not start them.
        gamepad_system: Optional[SDL.GamepadSystem]

        new: function (gamepad_system: Optional[SDL.GamepadSystem]) Input => Input {
            keys = Buttons.none()
            mouse = Buttons.none()
            mouse_at = Vector2.new(0.0, 0.0)
            motion = Vector2.new(0.0, 0.0)
            wheel = Vector2.new(0.0, 0.0)
            gamepads = List[GamepadState].new()
            quit = false
            gamepad_system = gamepad_system
        }

        /// Forgets what changed last frame, before this frame's events.
        start_frame: function (self) nothing {
            self.keys.start_frame()
            self.mouse.start_frame()
            self.motion = Vector2.new(0.0, 0.0)
            self.wheel = Vector2.new(0.0, 0.0)
            i: Int = 0
            loop if i < self.gamepads.get_count() {
                self.gamepads.get(i).buttons.start_frame()
                i += 1
            }
        }

        /// Takes in one of SDL's events.
        handle: function (self, event: SDL.Events.Event) nothing {
            match event {
                .Quit {
                    self.quit = true
                }
                .WindowCloseRequested {
                    self.quit = true
                }
                .KeyDown -> key: SDL.Events.KeyEvent {
                    if not key.is_repeat {
                        self.keys.set(@tag(key.scancode) as Int, true)
                    }
                }
                .KeyUp -> key: SDL.Events.KeyEvent {
                    self.keys.set(@tag(key.scancode) as Int, false)
                }
                .MouseMotion -> moved: SDL.Events.MouseMotion {
                    self.mouse_at = Vector2.new(moved.x, moved.y)
                    self.motion = self.motion + Vector2.new(moved.dx, moved.dy)
                }
                .MouseButtonDown -> pressed: SDL.Events.MouseButtonEvent {
                    self.mouse.set(@tag(pressed.button) as Int, true)
                }
                .MouseButtonUp -> released: SDL.Events.MouseButtonEvent {
                    self.mouse.set(@tag(released.button) as Int, false)
                }
                .MouseWheel -> turned: SDL.Events.MouseWheel {
                    self.wheel = self.wheel + Vector2.new(turned.x, turned.y)
                }
                .GamepadAdded -> id: Uint32 {
                    self.add_gamepad(id)
                }
                .GamepadRemoved -> id: Uint32 {
                    at: Int = self.gamepad_index(id)
                    if at >= 0 {
                        self.gamepads.remove(at)
                    }
                }
                .GamepadButtonDown -> pressed: SDL.Events.GamepadButtonEvent {
                    at: Int = self.gamepad_index(pressed.gamepad)
                    if at >= 0 {
                        self.gamepads.get(at).buttons.set(@tag(pressed.button) as Int, true)
                    }
                }
                .GamepadButtonUp -> released: SDL.Events.GamepadButtonEvent {
                    at: Int = self.gamepad_index(released.gamepad)
                    if at >= 0 {
                        self.gamepads.get(at).buttons.set(@tag(released.button) as Int, false)
                    }
                }
                .GamepadAxisMotion -> moved: SDL.Events.GamepadAxisMotion {
                    at: Int = self.gamepad_index(moved.gamepad)
                    axis: Int = @tag(moved.axis) as Int
                    if at >= 0 and axis >= 0 and axis < 8 {
                        @array_at(ref self.gamepads.get(at).axes, axis.to_uint_wrapping() as @bit_native) = moved.value
                    }
                }
            }
        }

        add_gamepad: function (self, id: Uint32) nothing {
            if self.gamepad_index(id) >= 0 or self.gamepads.get_count() >= MAX_GAMEPADS {
                return
            }
            pad: Optional[SDL.Events.Gamepad] = .None
            if self.gamepad_system.read() -> system: readonly SDL.GamepadSystem {
                if SDL.Events.Gamepad.open(system, id) -> opened: SDL.Events.Gamepad {
                    pad = .Some(opened)
                }
            }
            self.gamepads.add(GamepadState { id = id, pad = pad, buttons = Buttons.none(), axes = @array(Float32, 8) {} })
        }

        gamepad_index: function (self: readonly Input, id: Uint32) index: Int {
            index = 0
            loop if index < self.gamepads.get_count() {
                if self.gamepads.read(index).id == id {
                    return
                }
                index += 1
            }
            index = -1
        }

        /// Gamepad `pad`'s state; panics past the last one.
        pad: function (self: readonly Input, pad: Int) state: readonly GamepadState {
            if pad < 0 or pad >= self.gamepads.get_count() {
                @panic($"there is no gamepad {pad}: {self.gamepads.get_count()} are plugged in")
            }
            state = ref self.gamepads.read(pad)
        }
    }

    /// Whether `key` is held down.
    is_down: function (self: readonly Input, key: Key) Bool => self.keys.is_down(@tag(key) as Int)

    /// Whether `key` went down this frame.
    was_pressed: function (self: readonly Input, key: Key) Bool => self.keys.was_pressed(@tag(key) as Int)

    /// Whether `key` came up this frame.
    was_released: function (self: readonly Input, key: Key) Bool => self.keys.was_released(@tag(key) as Int)

    /// Where the mouse is, in the window's coordinates.
    mouse_position: function (self: readonly Input) Vector2 => self.mouse_at

    /// How far the mouse moved this frame.
    mouse_motion: function (self: readonly Input) Vector2 => self.motion

    /// How far the wheel turned this frame: positive `y` is away from the
    /// player.
    mouse_wheel: function (self: readonly Input) Vector2 => self.wheel

    is_mouse_down: function (self: readonly Input, button: MouseButton) Bool => self.mouse.is_down(@tag(button) as Int)
    was_mouse_pressed: function (self: readonly Input, button: MouseButton) Bool => self.mouse.was_pressed(@tag(button) as Int)
    was_mouse_released: function (self: readonly Input, button: MouseButton) Bool => self.mouse.was_released(@tag(button) as Int)

    /// How many gamepads are plugged in; they are numbered from 0 in the
    /// order they arrived.
    gamepad_count: function (self: readonly Input) Int => self.gamepads.get_count()

    is_button_down: function (self: readonly Input, pad: Int, button: GamepadButton) Bool => self.pad(pad).buttons.is_down(@tag(button) as Int)
    was_button_pressed: function (self: readonly Input, pad: Int, button: GamepadButton) Bool => self.pad(pad).buttons.was_pressed(@tag(button) as Int)
    was_button_released: function (self: readonly Input, pad: Int, button: GamepadButton) Bool => self.pad(pad).buttons.was_released(@tag(button) as Int)

    /// Where `axis` of gamepad `pad` is: -1 to 1 for a stick, 0 to 1 for a
    /// trigger.
    axis: function (self: readonly Input, pad: Int, axis: GamepadAxis) Float32 =>
        @array_at(ref self.pad(pad).axes, (@tag(axis) as Int).to_uint_wrapping() as @bit_native)

    /// Whether the player asked to close the game.
    quit_requested: function (self: readonly Input) Bool => self.quit
}
```

`handle` and `start_frame` are private, so only the engine feeds it. The
tests feed it SDL's events by hand, and check that the engine's names are
SDL's numbers:

```lilac
// file: src/Waffle/input_tests.lilac
using Standard
using Standard.Testing
using Waffle.Math

private {
    key_event: function (key: SDL.Events.Scancode, repeat: Bool) SDL.Events.KeyEvent =>
        SDL.Events.KeyEvent { scancode = key, is_repeat = repeat, window = 1 }
}

test "a key is pressed for one frame and down until released" {
    input: Input = Input.new(.None)
    input.start_frame()
    input.handle(SDL.Events.Event.KeyDown(key_event(.W, false)))
    expect(input.is_down(.W))
    expect(input.was_pressed(.W))
    expect(not input.is_down(.S))
    input.start_frame()
    input.handle(SDL.Events.Event.KeyDown(key_event(.W, true)))
    expect(input.is_down(.W))
    expect(not input.was_pressed(.W))
    input.start_frame()
    input.handle(SDL.Events.Event.KeyUp(key_event(.W, false)))
    expect(not input.is_down(.W))
    expect(input.was_released(.W))
    input.start_frame()
    expect(not input.was_released(.W))
}

test "the engine's keys are SDL's scancodes" {
    expect(@tag(Key.W) == @tag(SDL.Events.Scancode.W))
    expect(@tag(Key.Space) == @tag(SDL.Events.Scancode.Space))
    expect(@tag(GamepadButton.South) == @tag(SDL.Events.GamepadButton.South))
    expect(@tag(GamepadAxis.RightTrigger) == @tag(SDL.Events.GamepadAxis.RightTrigger))
    expect(@tag(MouseButton.X2) == @tag(SDL.Events.MouseButton.X2))
}

test "the mouse moves, clicks and scrolls" {
    input: Input = Input.new(.None)
    input.start_frame()
    input.handle(SDL.Events.Event.MouseMotion(SDL.Events.MouseMotion { x = 10.0, y = 20.0, dx = 3.0, dy = 4.0, window = 1 }))
    input.handle(SDL.Events.Event.MouseMotion(SDL.Events.MouseMotion { x = 12.0, y = 21.0, dx = 2.0, dy = 1.0, window = 1 }))
    input.handle(SDL.Events.Event.MouseWheel(SDL.Events.MouseWheel { x = 0.0, y = 1.0, window = 1 }))
    input.handle(SDL.Events.Event.MouseButtonDown(SDL.Events.MouseButtonEvent { button = .Left, x = 12.0, y = 21.0, clicks = 1, window = 1 }))
    expect_equal[Float32](input.mouse_position().x, 12.0)
    expect_equal[Float32](input.mouse_motion().x, 5.0)
    expect_equal[Float32](input.mouse_wheel().y, 1.0)
    expect(input.was_mouse_pressed(.Left))
    expect(input.is_mouse_down(.Left))
    input.start_frame()
    expect_equal[Float32](input.mouse_motion().x, 0.0)
    expect(input.is_mouse_down(.Left))
    expect(not input.was_mouse_pressed(.Left))
}

test "gamepads come and go, and their buttons and sticks are followed" {
    input: Input = Input.new(.None)
    input.start_frame()
    input.handle(SDL.Events.Event.GamepadAdded(7))
    expect_equal[Int](input.gamepad_count(), 1)
    input.handle(SDL.Events.Event.GamepadButtonDown(SDL.Events.GamepadButtonEvent { gamepad = 7, button = .South }))
    input.handle(SDL.Events.Event.GamepadAxisMotion(SDL.Events.GamepadAxisMotion { gamepad = 7, axis = .LeftX, value = -0.5 }))
    // An unknown pad's events are dropped.
    input.handle(SDL.Events.Event.GamepadButtonDown(SDL.Events.GamepadButtonEvent { gamepad = 9, button = .North }))
    expect(input.was_button_pressed(0, .South))
    expect(not input.is_button_down(0, .North))
    expect_equal[Float32](input.axis(0, .LeftX), -0.5)
    input.handle(SDL.Events.Event.GamepadRemoved(7))
    expect_equal[Int](input.gamepad_count(), 0)
}

test "closing the window asks to quit" {
    input: Input = Input.new(.None)
    expect(not input.quit_requested())
    input.handle(SDL.Events.Event.WindowCloseRequested(1))
    expect(input.quit_requested())
}
```

## A last check

At this point you have a whole frame, and a good moment to look at what it costs on
the integrated GPU (at scale 2, in the realistic style):

| Pass | ms |
| --- | --- |
| g-buffer | 0.72 |
| light field | 9.91 |
| sky | 0.07 |
| clouds | 1.05 |
| shade | 0.49 |
| fog | 0.74 |
| water | 0.19 |
| post | 0.10 |
| **Whole frame** | **12.4 to 13.3** |

On the RTX 4070 SUPER, the same frame takes about 0.45 ms.

That's about 13 ms on a low-end integrated GPU, which is under a 16.6 ms frame with
everything on. The light field is three quarters of it, and chapter 10 lists how to
reduce it.
