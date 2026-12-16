# 12. Sky, clouds and fog

Three passes make the air. The sky is a gradient, the clouds are a real volume
marched per pixel, and the fog is a thin volume between the camera and whatever it
sees, lit by the same light field as everything else.

## The sky

A gradient and a sun disc. Nothing else is needed, because clouds and hills will
hide most of it. This is also the shortest example of a complete pass.

```slang
// file: shaders/Sky.slang
// The sky behind everything. Rays leave the camera through the screen.
import engine;

struct SkyParams {
    float2 half_view;
    float distance;
    float4 sun_direction;
    float4 sun_color;
    float4 zenith;
    float4 horizon;
};

ConstantBuffer<SkyParams> params;
[format("rgba16f")] RWTexture2D<float4> output;

[shader("compute")]
[numthreads(8, 8, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    float2 screen = float2(id.xy) + 0.5 - params.half_view;
    float3 ray = normalize(float3(screen, params.distance));
    // Height on screen, 0 at the bottom edge and 1 at the top.
    float up = saturate(0.5 - screen.y / (params.half_view.y * 2.0));
    float3 color = lerp(params.horizon.rgb, params.zenith.rgb, pow(up, 0.7));

    // The sun sits in front of the camera, whichever way it lights surfaces.
    float3 toward = normalize(float3(params.sun_direction.xy * 0.18, 1.0));
    float c = max(dot(ray, toward), 0.0);
    color += params.sun_color.rgb * (pow(c, 14000.0) * 30.0 + pow(c, 600.0) * 0.15);
    output[id.xy] = float4(color, 1.0);
}
```

```lilac
// file: src/Waffle/Render/sky.lilac
using Waffle.Math
using Standard
using Waffle.Shaders

/// The gradient behind everything. Publishes `background`.
SkyPass: structure {
    private {
        program: ShaderParameters
        output: Texture
    }

    new: function (tools: Tools) SkyPass => SkyPass {
        program = tools.shader("Sky")
        output = tools.target(.Rgba16Float, FINAL_W, FINAL_H)
    }

    run: function (self, frame: ref Frame) nothing {
        self.program.set[Vector2]("half_view", half_view())
        self.program.set[Float32]("distance", frame.view.distance)
        self.program.set[Vector4]("sun_direction", frame.lighting.sun_direction)
        self.program.set[Vector4]("sun_color", frame.lighting.sun_color)
        self.program.set[Vector4]("zenith", frame.lighting.zenith)
        self.program.set[Vector4]("horizon", frame.lighting.horizon)
        self.program.image("output", self.output)
        frame.dispatch(ref self.program, self.output.get_width(), self.output.get_height(), 1)
        frame.board.publish("background", self.output)
    }
}
```

The sun appears as a disc *in front of* the camera whichever direction it's lighting
surfaces from. The real light direction has a z pointing at the camera, because
surfaces need to be lit from the front to be visible, which means the sun is behind
the viewer, where it couldn't appear on screen. A convincing picture matters more
than consistency here.

## Volumetric clouds

Volumetric clouds are usually the most expensive thing in a 3D game. Here, they're
one of the cheapest passes, for a reason specific to this kind of engine. The screen
has only about 84,000 pixels, and the clouds live in a shallow slab far behind the world.

Consider what a pixel looks through. In the pinhole camera a point on the view ray
at parameter t is

```text
p(t) = (camera + s * t, D * (t - 1))
```

where `s` is the pixel's offset from the screen's centre, and z = 0 is `t = 1`. The
deck is the slab of z between 2200 and 2900, so t runs from `(D+2200)/D` to
`(D+2900)/D`. The march is short and always the same length, so 28 steps suffice.
Because the volume sits in world space, it parallaxes correctly and moves past as the
camera does, at about a fifth of the speed.

The noise is a tiling 128³ texture, baked once at startup. Value noise makes the
soft, large shapes and inverted Worley noise carves them into billows, which is
the standard approach from Andrew Schneider's Horizon clouds. A second channel holds
finer detail that erodes the edges.

```slang
// file: shaders/CloudNoise.slang
// A tiling volume of noise: r holds billowy shapes, g finer detail.
import engine;

struct CloudNoiseParams {
    int size;
};

ConstantBuffer<CloudNoiseParams> params;
[format("rgba8")] RWTexture3D<float4> output;

float3 hash3(int3 p) {
    float3 q = float3(float(p.x), float(p.y), float(p.z));
    return frac(sin(float3(dot(q, float3(127.1, 311.7, 74.7)),
                           dot(q, float3(269.5, 183.3, 246.1)),
                           dot(q, float3(113.5, 271.9, 124.6)))) * 43758.5453);
}

int3 wrap(int3 p, int period) {
    return ((p % period) + period) % period;
}

// Distance to the nearest of one random point per cell, 0 at a point.
float worley(float3 uvw, int period) {
    float3 p = uvw * float(period);
    int3 cell = int3(floor(p));
    float best = 1.0;
    for (int z = -1; z <= 1; z++) {
        for (int y = -1; y <= 1; y++) {
            for (int x = -1; x <= 1; x++) {
                int3 at = cell + int3(x, y, z);
                float3 point = float3(at) + hash3(wrap(at, period));
                best = min(best, length(point - p));
            }
        }
    }
    return saturate(best);
}

float value_noise(float3 uvw, int period) {
    float3 p = uvw * float(period);
    int3 i = int3(floor(p));
    float3 f = p - floor(p);
    float3 u = f * f * (3.0 - 2.0 * f);
    float sum = 0.0;
    for (int z = 0; z < 2; z++) {
        for (int y = 0; y < 2; y++) {
            for (int x = 0; x < 2; x++) {
                float wx = x == 0 ? 1.0 - u.x : u.x;
                float wy = y == 0 ? 1.0 - u.y : u.y;
                float wz = z == 0 ? 1.0 - u.z : u.z;
                sum += hash3(wrap(i + int3(x, y, z), period)).x * wx * wy * wz;
            }
        }
    }
    return sum;
}

float value_fbm(float3 uvw, int period) {
    return value_noise(uvw, period) * 0.55
         + value_noise(uvw, period * 2) * 0.3
         + value_noise(uvw, period * 4) * 0.15;
}

float worley_fbm(float3 uvw, int period) {
    return (1.0 - worley(uvw, period)) * 0.625
         + (1.0 - worley(uvw, period * 2)) * 0.25
         + (1.0 - worley(uvw, period * 4)) * 0.125;
}

[shader("compute")]
[numthreads(4, 4, 4)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    float3 uvw = (float3(id) + 0.5) / float(params.size);
    float low = value_fbm(uvw, 4);
    float billows = worley_fbm(uvw, 4);
    // Worley carves the soft noise into billows.
    float shape = saturate((low - (1.0 - billows) * 0.6) / 0.4 + 0.25);
    float detail = worley_fbm(uvw, 12);
    output[id] = float4(shape, detail, 0.0, 1.0);
}
```

Then the march. At each step, take the density, then a second short march towards
the sun to see how much light gets here:

```slang
// file: shaders/Clouds.slang
// A real volume, seen through the pinhole: a slab of the world z_near..z_far
// filled with noise, marched per pixel, lit by a second march to the sun.
import engine;

struct CloudParams {
    float2 camera;
    float2 half_view;
    float distance;
    float z_near;
    float z_far;
    float deck_y;       // world y of the deck's centre
    float deck_half;    // half its thickness
    float coverage;     // 0: clear, 1: overcast
    float feature;      // noise repeats per world pixel
    float sigma;        // extinction per world pixel at full density
    float time;
    float bands_per_stop;   // light comes in steps, this many per doubling; 0 is smooth
    float layers;           // opacity comes in this many steps; 0 is smooth
    float4 shadow_tint;     // what the cloud's colour is multiplied by when dark...
    float4 light_tint;      // ...and when bright
    float4 sun_direction;
    float4 sun_color;
    float4 ambient;
};

ConstantBuffer<CloudParams> params;
Sampler2D<float4> background;
[Linear] [Repeat] Sampler3D<float4> noise;
[format("rgba16f")] RWTexture2D<float4> output;

static const int VIEW_STEPS = 28;
static const int LIGHT_STEPS = 5;

float density(float3 p) {
    float height = saturate(1.0 - abs(p.y - params.deck_y) / params.deck_half);
    if (height <= 0.0) { return 0.0; }
    float3 uvw = p * params.feature + float3(params.time * 0.002, 0.0, params.time * 0.001);
    float4 n = noise.SampleLevel(uvw, 0);
    float d = n.r - (1.0 - params.coverage) - (1.0 - height) * 0.6;
    d -= (1.0 - n.g) * 0.16 * saturate(1.0 - d * 3.0);
    return saturate(d * 3.0);
}

float henyey_greenstein(float cosine, float g) {
    float gg = g * g;
    return (1.0 - gg) / (12.566 * pow(1.0 + gg - 2.0 * g * cosine, 1.5));
}
```

```slang
// file: shaders/Clouds.slang
[shader("compute")]
[numthreads(8, 8, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    float D = params.distance;
    float2 s = float2(id.xy) + 0.5 - params.half_view;
    float3 behind = background.Load(int3(id.xy, 0)).rgb;

    float t0 = (D + params.z_near) / D;
    float t1 = (D + params.z_far) / D;
    float dt = (t1 - t0) / float(VIEW_STEPS);
    float3 along = float3(s, D);
    float per_t = length(along);
    float step_length = dt * per_t;
    along /= per_t;

    // z grows away from the camera in the world; the sun's z points at it.
    float3 to_sun = normalize(float3(params.sun_direction.xy, -params.sun_direction.z));
    float light_step = params.deck_half * 0.5 / float(LIGHT_STEPS);
    float cosine = dot(along, to_sun);
    float phase = lerp(henyey_greenstein(cosine, 0.75), henyey_greenstein(cosine, -0.2), 0.5) * 12.566;

    float3 transmit = float3(1, 1, 1);
    float3 inscatter = float3(0, 0, 0);
    for (int i = 0; i < VIEW_STEPS; i++) {
        float t = t0 + (float(i) + 0.5) * dt;
        float3 p = float3(params.camera + s * t, D * (t - 1.0));
        float d = density(p);
        if (d <= 0.0) { continue; }
        float depth = 0.0;
        for (int k = 0; k < LIGHT_STEPS; k++) {
            depth += density(p + to_sun * light_step * (float(k) + 0.5)) * light_step;
        }
        float tau = params.sigma * depth;
        // Beer's law, with the dark rims a powder of droplets gives.
        float sunlit = exp(-tau) * (1.0 - exp(-tau * 2.0 - 0.2));
        float3 light = params.sun_color.rgb * sunlit * phase + params.ambient.rgb;
        float3 step_transmit = exp(-params.sigma * d * step_length);
        inscatter += transmit * (1.0 - step_transmit) * light;
        transmit *= step_transmit;
        if (transmit.g < 0.01) { break; }
    }
```

Three lines hold most of the look:

- `exp(-tau)` is Beer's law, how much sunlight survives to this point.
- `(1 - exp(-tau*2 - 0.2))` is the powder term. A real cloud's edges are darker than
  its interior when you look towards the sun, because a droplet there scatters
  light that has barely been scattered at all towards you. This one term is the
  difference between clouds and smoke.
- `phase` mixes a forward-scattering Henyey-Greenstein lobe with a backward one, so
  clouds light up near the sun without going dark away from it.

## Posterized clouds

A smooth volume is out of place in a painted picture, but the volume is still useful,
since it gives you real clouds with real light direction. So quantize it, the same
way the shade pass quantizes surfaces:

```slang
// file: shaders/Clouds.slang
    float opacity = 1.0 - transmit.g;
    if (params.bands_per_stop > 0.0 && opacity > 0.0) {
        // Paint it: one colour per step of light, in a few flat layers.
        float3 own = inscatter / opacity;
        float luma = max(dot(own, float3(0.3, 0.59, 0.11)), 1e-4);
        float level = pow(2.0, round(log2(luma) * params.bands_per_stop) / params.bands_per_stop);
        own *= (level / luma) * lerp(params.shadow_tint.rgb, params.light_tint.rgb, smoothstep(0.35, 1.2, level));
        float shown = params.layers > 0.0 ? round(opacity * params.layers) / params.layers : opacity;
        output[id.xy] = float4(lerp(behind, own, shown), 1.0);
        return;
    }
    output[id.xy] = float4(behind * transmit + inscatter, 1.0);
}
```

`own` is the cloud's colour, with its opacity divided out. Its brightness snaps to
steps in log space, and the step selects a tint, blue-violet in the shadows and warm
in the light. Then the opacity snaps to `layers` steps, which gives the flat
overlapping layers of a matte painting. Both are per-pixel decisions on a smooth
field, and because the field is smooth, the band boundaries are clean curves.

![The clouds in the painted style](images/painted_above.png)

*The same volume, posterized. The band edges are clean curves because the field
underneath them is smooth.*

The parameters come from `Style`: `cloud_bands = 2.5` and `cloud_layers = 3` in the
painted preset, and 0 in the realistic one, which skips this block. Here's the pass:

```lilac
// file: src/Waffle/Render/clouds.lilac
using Waffle.Math
using Standard
using Waffle.Shaders

/// One deck of cloud: a slab of noise, far behind the world.
CloudSettings: structure {
    z_near: Float32
    z_far: Float32
    /// World y of the deck's centre, and half its thickness.
    deck_y: Float32
    deck_half: Float32
    /// 0: clear, 1: overcast.
    coverage: Float32
    /// Noise repeats per world pixel.
    feature: Float32
    /// Extinction per world pixel at full density.
    sigma: Float32

    DEFAULT: CloudSettings => CloudSettings {
        z_near = 2200.0
        z_far = 2900.0
        deck_y = -380.0
        deck_half = 300.0
        coverage = 0.5
        feature = 0.0013
        sigma = 0.022
    }
}

NOISE_SIZE: Int => 128

/// A real volume of cloud over `background`, which it replaces. In a
/// painted `Style` its light and its opacity come in steps.
CloudsPass: structure {
    settings: CloudSettings

    private {
        program: ShaderParameters
        noise: Texture
        output: Texture
    }

    new: function (tools: Tools, settings: CloudSettings) pass: CloudsPass {
        pass = CloudsPass {
            settings = settings
            program = tools.shader("Clouds")
            noise = tools.texture(.Volume, .Rgba8Unorm, SDL.GPU.TextureUsage.SAMPLER.compute_write(), NOISE_SIZE, NOISE_SIZE, NOISE_SIZE)
            output = tools.target(.Rgba16Float, FINAL_W, FINAL_H)
        }
        setup: Recorder = tools.record()
        bake: ShaderParameters = tools.shader("CloudNoise")
        bake.set[Int32]("size", to_i32(NOISE_SIZE))
        bake.image("output", pass.noise)
        bake.record_dispatch(ref setup, NOISE_SIZE, NOISE_SIZE, NOISE_SIZE)
        setup.finish()
    }

    run: function (self, frame: ref Frame) nothing {
        style: Style = frame.lighting.style
        sky: Vector4 = frame.lighting.sky
        frame.bind_camera(ref self.program)
        self.program.set[Float32]("z_near", self.settings.z_near)
        self.program.set[Float32]("z_far", self.settings.z_far)
        self.program.set[Float32]("deck_y", self.settings.deck_y)
        self.program.set[Float32]("deck_half", self.settings.deck_half)
        self.program.set[Float32]("coverage", self.settings.coverage)
        self.program.set[Float32]("feature", self.settings.feature)
        self.program.set[Float32]("sigma", self.settings.sigma)
        self.program.set[Float32]("time", frame.view.time)
        self.program.set[Float32]("bands_per_stop", style.cloud_bands)
        self.program.set[Float32]("layers", style.cloud_layers)
        self.program.set[Vector4]("shadow_tint", style.cloud_shadow)
        self.program.set[Vector4]("light_tint", style.cloud_light)
        self.program.set[Vector4]("sun_direction", frame.lighting.sun_direction)
        self.program.set[Vector4]("sun_color", frame.lighting.sun_color)
        self.program.set[Vector4]("ambient", Vector4.new(sky.x * 0.4, sky.y * 0.4, sky.z * 0.4, 1.0))
        frame.read(ref self.program, "background")
        self.program.texture("noise", self.noise)
        self.program.image("output", self.output)
        frame.dispatch(ref self.program, self.output.get_width(), self.output.get_height(), 1)
        frame.board.publish("background", self.output)
    }
}
```

The pass replaces `background` with the sky behind the clouds. Disable it and
`background` is the bare sky, and the shade pass doesn't know the difference.

On the integrated GPU this costs 1.05 ms, and it's the second most expensive pass in
the frame. If you need to save time, dropping the light steps from 5 to 3 is nearly
invisible, and rendering at half resolution with a bilinear upsample is fine for
something this soft. Avoid that second option for the painted style, as the crisp
band edges are the point.

## Fog and light shafts

A shaft of light is what you see when dust in the air is lit in some places and
shadowed in others. So to get shafts you integrate along the view ray through a
participating medium, and for each point ask how much light gets there. In a 3D
engine that's froxels, a whole 3D grid of light and density. **You don't need them**,
because the sun's visibility and the cascades are already computed in 2D at every
point of the plane, so you can sample them in passing.

For each pixel, 16 slices march from the camera to the surface. Each slice sits at
some z, and the pinhole gives its world position. There, look up three things: how
dense the fog is, the sun's visibility, and the fluence from the cascades.

```text
slice z  ->  world = camera + screen * (D + z) / D
         ->  density: base * wisps * height falloff
         ->  light: ambient + sun * visibility + fluence
```

This uses the GI data directly. Fog next to a torch glows the torch's colour, with
no extra work, and the fog's shafts follow the same occluders as everything else. Because each slice looks up at its own world position, the shafts
parallax with depth like the things around them.

```slang
// file: shaders/Fog.slang
// Fog along each view ray, in slices through z. Light comes from the sun
// visibility and the cascades at the slice's own world position, so shafts
// follow the same occluders as everything else and parallax with depth.
import engine;
import rc;

struct FogParams {
    float2 camera;
    float2 half_view;
    float2 domain_origin;
    float2 domain_size;
    float2 probes;
    float spacing;
    float distance;
    float density;
    float height_scale;     // pixels for the density to fall to 1/e going up
    float base_height;      // world y where the density is `density`
    float z_start;
    float z_end;
    float phase;            // the share of the light scattered towards the camera
    float time;
    float water_left;
    float water_right;
    float water_level;
    float water_z_near;
    float water_z_far;
    float4 sun_color;
    float4 ambient;
};

ConstantBuffer<FogParams> params;
Sampler2D<float4> color;
[Linear] Sampler2D<float> sun;
[format("rgba16f")] RWTexture2D<float4> output;

static const int STEPS = 16;

float hash(float2 p) {
    return frac(sin(dot(p, float2(127.1, 311.7))) * 43758.5453);
}

float noise(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    float2 u = f * f * (3.0 - 2.0 * f);
    return lerp(lerp(hash(i), hash(i + float2(1, 0)), u.x), lerp(hash(i + float2(0, 1)), hash(i + float2(1, 1)), u.x), u.y);
}

[shader("compute")]
[numthreads(8, 8, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    float4 pixel = color.Load(int3(id.xy, 0));
    float2 screen = float2(id.xy) + 0.5 - params.half_view;
    float end = min(pixel.a, params.z_end);
    float dz = max(end - params.z_start, 0.0) / float(STEPS);
    float stretch = sqrt(1.0 + dot(screen, screen) / (params.distance * params.distance));

    float3 transmittance = float3(1, 1, 1);
    float3 inscatter = float3(0, 0, 0);
    for (int i = 0; i < STEPS; i++) {
        float z = params.z_start + (float(i) + 0.5) * dz;
        float w = (params.distance + z) / params.distance;
        float2 world = params.camera + screen * w;
        float2 here = world - params.domain_origin;

        float height = params.base_height - world.y;
        float wisps = 0.6 + 0.8 * noise(world * 0.02 + float2(params.time * 0.05, z * 0.004));
        float sigma = params.density * wisps * exp(-max(height, 0.0) / params.height_scale);
        if (world.y > params.water_level && world.x > params.water_left && world.x < params.water_right
            && z > params.water_z_near && z < params.water_z_far) {
            sigma = 0.0;    // Water.comp's job
        }
        float tr = exp(-sigma * dz * stretch);

        float3 light = params.ambient.rgb;
        if (all(here >= 0.0) && all(here < params.domain_size)) {
            float shaft = sun.SampleLevel(here / params.domain_size, 0).r;
            light += params.sun_color.rgb * shaft + fluence_at(here, params.probes, params.spacing);
        } else {
            light += params.sun_color.rgb;
        }
        inscatter += transmittance * (1.0 - tr) * light * params.phase;
        transmittance *= tr;
    }
    output[id.xy] = float4(pixel.rgb * transmittance + inscatter, pixel.a);
}
```

![Light shafts](images/above.png)

*The shafts come from a row of beams just above the top of the picture.*

The fog stops at the pixel's z, using the depth `Resolve` stored in the alpha
channel, and it passes that depth along for water.

Inside the water slab it's zero. Water has its own medium, and the water pass handles
it.

```lilac
// file: src/Waffle/Render/fog.lilac
using Waffle.Math
using Standard
using Waffle.Shaders

FogSettings: structure {
    density: Float32
    /// Pixels for the density to fall to 1/e going up.
    height_scale: Float32
    /// World y where the density is `density`.
    base_height: Float32
    z_start: Float32
    z_end: Float32
    /// The share of the light scattered towards the camera.
    phase: Float32

    DEFAULT: FogSettings => FogSettings {
        density = 0.0009
        height_scale = 110.0
        base_height = 80.0
        z_start = 0.0
        z_end = 1400.0
        phase = 0.3
    }
}

/// Light shafts and distance haze, over `color`.
FogPass: structure {
    settings: FogSettings

    private {
        program: ShaderParameters
        output: Texture
    }

    new: function (tools: Tools, settings: FogSettings) FogPass => FogPass {
        settings = settings
        program = tools.shader("Fog")
        output = tools.target(.Rgba16Float, FINAL_W, FINAL_H)
    }

    run: function (self, frame: ref Frame) nothing {
        frame.bind_camera(ref self.program)
        frame.bind_light_field(ref self.program)
        frame.bind_water_extent(ref self.program)
        self.program.set[Float32]("density", self.settings.density)
        self.program.set[Float32]("height_scale", self.settings.height_scale)
        self.program.set[Float32]("base_height", self.settings.base_height)
        self.program.set[Float32]("z_start", self.settings.z_start)
        self.program.set[Float32]("z_end", self.settings.z_end)
        self.program.set[Float32]("phase", self.settings.phase)
        self.program.set[Float32]("time", frame.view.time)
        self.program.set[Vector4]("sun_color", frame.lighting.sun_color)
        self.program.set[Vector4]("ambient", frame.lighting.ambient)
        frame.read(ref self.program, "color")
        frame.read(ref self.program, "sun")
        self.program.image("output", self.output)
        frame.dispatch(ref self.program, self.output.get_width(), self.output.get_height(), 1)
        frame.board.publish("color", self.output)
    }
}
```

## Tuning fog

Fog's parameters are touchier than they look, because the sun is several times
brighter than 1. Density is per world pixel, so a value of 0.01 means your scene is
gone within a hundred pixels. In its first working version this pass had a higher
density and scattered all of its light towards the camera, and the picture turned
solid white. The defaults, a density of 0.0009 and a `phase` of 0.3, came out of that.

| Parameter | Lower it if | Raise it if |
| --- | --- | --- |
| `density` | The picture is washed out | Hills have no depth |
| `height_scale` | Fog should pool in valleys | It should fill the sky |
| `phase` | Shafts are too bright | Shafts are invisible |
| `z_end` | Far layers disappear | Far layers are too crisp |

Sixteen slices with no jitter would band badly for a sharp feature, but shafts through
an SDF-softened shadow aren't sharp. Per-pixel jitter isn't a good idea at this
resolution, since the noise reads as texture on a picture this small and there aren't
enough pixels for a denoiser to work with. That's a general lesson of
low-resolution rendering: techniques built around noise and a temporal filter don't
transfer, and it's better to use fewer, smoother samples.

The pass costs 0.74 ms on the integrated GPU.
