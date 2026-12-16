# 10. Radiance cascades

This is the chapter the rest of the engine exists for. Radiance cascades give you
real-time global illumination with no noise, no denoiser and a cost that doesn't
depend on how many lights there are. A torch, a thousand glowing mushrooms and the
sky all cost the same. They're also a remarkably good fit here, because the method
is at its best in 2D, and at 384×216 a modest GPU can afford a generous version.

## The idea

To light a point correctly you'd shoot rays in many directions and see what they
hit. Doing that per pixel is hopeless. Alexander Sannikov's insight is about what
detail you actually need:

- **Near a light or an edge**, what you see changes quickly with *position* and
  slowly with *direction*, since only a few directions matter and they're wide.
- **Far from it**, what you see changes slowly with position but quickly with
  direction, since a small far-away light only covers a sliver of your view.

Shadows in the real world obey this: a penumbra is sharp close to the caster and
blurry far away. So instead of one grid with many rays per probe, build a stack
of grids. The bottom level has many probes shooting a few short rays, and every
level above has a quarter as many probes in 2D, shooting four times as many rays,
each a chunk further out.

| Cascade | Probe spacing | Directions | Interval (pixels) |
| --- | --- | --- | --- |
| 0 | 2 | 4 | 0 to 2 |
| 1 | 4 | 16 | 2 to 10 |
| 2 | 8 | 64 | 10 to 42 |
| 3 | 16 | 256 | 42 to 170 |
| 4 | 32 | 1024 | 170 to 682 |

Each level's rays start exactly where the previous level's end:
`start(i) = 2(4^i - 1)/3` and `end(i) = start(i+1)`. Five levels reach 682 pixels,
which spans the 512×320 domain's diagonal. Since each level has half as many
probes per axis but four times the directions, **every cascade has the same number
of texels**. So the memory is fixed, 5 × 512×320 × 8 bytes = 6.5 MB, and so is
the cost per level.

Then you compute from the top down. Each level traces its short rays. A ray that
reaches its end without hitting anything picks up what the level above saw from
there, in that direction. By the time you reach cascade 0, each of its probes knows
the light arriving along its four directions, from the entire scene.

## Laying out a cascade

Each cascade is one texture, divided into a grid of tiles, one tile per direction.
Inside a tile, one texel per probe. This is the direction-first layout, and it means
a texture filter inside a tile interpolates between neighbouring probes in the same
direction, which is exactly what reading the light field needs.

```text
cascade 0: 2×2 tiles (4 directions), each tile 256×160 probes
cascade 1: 4×4 tiles (16 directions), each tile 128×80 probes
cascade 4: 32×32 tiles (1024 directions), each tile 16×10 probes
```

The merge has a pleasant simplicity. A direction `d` of level `i` covers four
directions of level `i+1`, numbered `d*4 + c` for `c` of 0 to 3. Its upper
radiance is their mean.

## The world as light sees it

Before tracing rays, the pass needs something to trace against. It draws the
occluders, the first `occluder_count` instances, into two domain-sized textures:
their emission (with alpha marking "solid") and their colour.

The domain is flat. All the gameplay happens at z = 0, and the light lives in that
plane. This is the central simplification of the 2.5D approach: backgrounds and
foregrounds parallax for the camera, but light is solved once in the plane where
the game is played.

```slang
// file: shaders/occluder_fragment.slang
// What light sees: solid or not, what it emits, what colour it bounces.
__exported import sprite_vertex;
__exported import curves;

struct Occluder {
    float4 emission : SV_Target0;   // rgb, a = 1 where solid
    float4 albedo : SV_Target1;
};

Occluder write_occluder(VsOut input) {
    if (winding_number(shapes[input.shape], input.local) == 0) {
        discard;
    }
    Material material = materials[input.material];
    Occluder o;
    o.emission = float4(input.color.rgb * material.emission, 1.0);
    o.albedo = float4(input.color.rgb, 1.0);
    return o;
}
```

```slang
// file: shaders/Occluder.slang
// Draws the gameplay slab into the light domain: flat, no parallax.
import engine;
import occluder_fragment;
import sprite_vertex;

struct OccluderParams {
    float2 domain_origin;
    float2 domain_size;
};

ConstantBuffer<OccluderParams> params;
StructuredBuffer<Instance> instances;

[shader("vertex")]
VsOut vs_main(uint vertex : SV_VertexID, uint instance : SV_InstanceID) {
    Instance item = instances[instance];
    float2 local = corner_of(vertex) * (item.bounds_max - item.bounds_min) + item.bounds_min;
    float2 world = item.axis_x * local.x + item.axis_y * local.y + item.translate;
    float2 uv = (world - params.domain_origin) / params.domain_size;

    VsOut o;
    o.clip = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.5, 1.0);
    o.local = local;
    o.shape = item.shape;
    o.material = item.material;
    o.tangent = float3(1, 0, 0);
    o.bitangent = float3(0, 1, 0);
    o.flags = item.flags;
    o.z = 0;
    o.color = item.color;
    o.pixels_per_unit = 1.0;
    return o;
}

[shader("fragment")]
Occluder fs_main(VsOut input) {
    return write_occluder(input);
}
```

The characters block light too, with the same skinning as in the G-buffer:

```slang
// file: shaders/SkinnedOccluder.slang
// One animated character into the light domain.
import engine;
import occluder_fragment;
import sprite_vertex;
import skin;

struct SkinnedOccluderParams {
    float2 domain_origin;
    float2 domain_size;
    uint first_vertex;
    uint first_bone;
    uint shape;
    uint material;
    float4 color;
};

ConstantBuffer<SkinnedOccluderParams> params;

[shader("vertex")]
VsOut vs_main(uint vertex : SV_VertexID) {
    Skinned s = skin_vertex(vertex, params.first_vertex, params.first_bone);
    float2 uv = (s.world - params.domain_origin) / params.domain_size;

    VsOut o;
    o.clip = float4(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.5, 1.0);
    o.local = s.rest;
    o.shape = params.shape;
    o.material = params.material;
    o.tangent = float3(1, 0, 0);
    o.bitangent = float3(0, 1, 0);
    o.flags = 1;
    o.z = 0;
    o.color = params.color;
    o.pixels_per_unit = 1.0;
    return o;
}

[shader("fragment")]
Occluder fs_main(VsOut input) {
    return write_occluder(input);
}
```

## Distance fields by jump flooding

Rays march much faster through a signed distance field, because at each step you
can safely move by the distance to the nearest solid. To build one per frame, use
**jump flooding**. Each texel stores the position of the nearest seed found so far.
Then, for step sizes 256, 128, ..., 1, each texel looks at eight neighbours that
far away and keeps the closest seed any of them knows about. It's nine lookups per
texel for each of ten passes, regardless of the scene. The tenth is an extra pass
with step 1 at the end (known as JFA+1), which repairs most of the small errors the
method leaves.

It runs twice, on two different questions:

- From the **air** texels: for each solid texel, where's the nearest air? This
  gives bounced light a place to read from, and chapter 11 uses it for edge
  lighting.
- From the **solid** texels: for each air texel, how far's the nearest solid? That
  distance is the SDF.

```slang
// file: shaders/JfaSeed.slang
// Jump flood, first step. Solid texels (or, inverted, air texels) name
// themselves; the rest name nothing.
import engine;

struct JfaSeedParams {
    int invert;
};

ConstantBuffer<JfaSeedParams> params;
Sampler2D<float4> mask;
[format("rg32f")] RWTexture2D<float2> output;

[shader("compute")]
[numthreads(8, 8, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    bool solid = mask.Load(int3(id.xy, 0)).a > 0.5;
    bool seed = params.invert != 0 ? !solid : solid;
    output[id.xy] = seed ? float2(id.xy) + 0.5 : float2(-1e6, -1e6);
}
```

```slang
// file: shaders/JfaStep.slang
// Jump flood, one pass at one step size.
import engine;

struct JfaParams {
    int2 size;
    int step;
};

ConstantBuffer<JfaParams> params;
Sampler2D<float2> seeds;
[format("rg32f")] RWTexture2D<float2> output;

[shader("compute")]
[numthreads(8, 8, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    float2 here = float2(id.xy) + 0.5;
    float2 best = seeds.Load(int3(id.xy, 0)).xy;
    float best_distance = dot(best - here, best - here);
    for (int y = -1; y <= 1; y++) {
        for (int x = -1; x <= 1; x++) {
            int2 at = int2(id.xy) + int2(x, y) * params.step;
            if (any(at < 0) || any(at >= params.size)) { continue; }
            float2 seed = seeds.Load(int3(at, 0)).xy;
            float d = dot(seed - here, seed - here);
            if (d < best_distance) {
                best_distance = d;
                best = seed;
            }
        }
    }
    output[id.xy] = best;
}
```

```slang
// file: shaders/JfaResolve.slang
// Jump flood, last step: nearest seed to distance, in pixels.
import engine;

Sampler2D<float2> seeds;
[format("r32f")] RWTexture2D<float> output;

[shader("compute")]
[numthreads(8, 8, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    float2 here = float2(id.xy) + 0.5;
    float2 seed = seeds.Load(int3(id.xy, 0)).xy;
    output[id.xy] = length(seed - here);
}
```

## What rays hit

A ray that hits a solid should see that solid's light. It emits what it emits, plus
the light falling on it, bounced off by its colour. That light falling on it comes
from *last frame's* cascade 0, which makes the bounce recursive through time: each
frame adds one more bounce, and the picture converges within a few frames.

The texel's own position is inside a solid, where the field is dark, so it reads
from its nearest air, which is what the first flood was for.

```slang
// file: shaders/SceneLight.slang
// What rays see when they hit something: its emission, plus last frame's
// light bounced off it (read at the nearest air, since inside is dark).
import engine;
import rc;

struct SceneLightParams {
    float2 probes;
    float spacing;
    float bounce;
};

ConstantBuffer<SceneLightParams> params;
Sampler2D<float4> emission;
Sampler2D<float4> albedo;
Sampler2D<float2> air;
[format("rgba16f")] RWTexture2D<float4> output;

[shader("compute")]
[numthreads(8, 8, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    float4 e = emission.Load(int3(id.xy, 0));
    float3 radiance = e.rgb;
    if (e.a > 0.5) {
        float2 here = float2(id.xy) + 0.5;
        float2 nearest = air.Load(int3(id.xy, 0)).xy;
        float3 bounced = fluence_at(nearest, params.probes, params.spacing);
        radiance += albedo.Load(int3(id.xy, 0)).rgb * bounced * params.bounce;
    }
    output[id.xy] = float4(radiance, e.a);
}
```

The shared functions for reading cascade 0 are used in several places.

```slang
// file: shaders/rc.slang
// Reading cascade 0, whose atlas holds four tiles of probes, one per direction.
import engine;

[Linear] Sampler2D<float4> cascade0;

static const float TAU = 6.283185307;

// One direction's radiance at `position` (domain pixels): hardware bilinear,
// kept inside its tile so it never blends with the next direction.
float3 cascade_direction(int j, float2 position, float2 probes, float spacing) {
    int2 tile = int2(j & 1, j >> 1);
    float2 c = clamp(position / spacing, float2(0.5, 0.5), probes - 0.5);
    float2 uv = (float2(tile) * probes + c) / (probes * 2.0);
    return cascade0.SampleLevel(uv, 0).rgb;
}

// The mean over all directions: how much light is here at all.
float3 fluence_at(float2 position, float2 probes, float spacing) {
    float3 sum = 0;
    for (int j = 0; j < 4; j++) {
        sum += cascade_direction(j, position, probes, spacing);
    }
    return sum * 0.25;
}

// The radiance a surface with normal `n` receives, normalised so a surface
// facing the camera (n = (0, 0, 1)) gets the mean. Each direction is lifted
// `elevation` out of the plane, so normals pointing at the viewer still see it.
float3 gather_at(float2 position, float3 n, float elevation, float2 probes, float spacing) {
    float ce = cos(elevation);
    float se = sin(elevation);
    float3 sum = 0;
    for (int j = 0; j < 4; j++) {
        float angle = (float(j) + 0.5) * TAU / 4.0;
        float3 l = float3(cos(angle) * ce, sin(angle) * ce, se);
        sum += cascade_direction(j, position, probes, spacing) * max(dot(n, l), 0.0);
    }
    return sum * 0.25 / se;
}
```

`gather_at` is worth a closer look. The light field is 2D, with rays in the plane,
but a surface's normal can point at the viewer, where no ray travels. So it treats
each of the four directions as lifted out of the plane by an `elevation` angle, as
if the light came from slightly in front. It's a fiction that gives good results.
A normal facing the camera sees all four directions equally, the `0.25 / se`
normalization gives it exactly the mean, and a normal facing left sees more of the
left-hand light. The test scene uses an elevation of 0.6 radians.

## The cascade shader

```slang
// file: shaders/Cascade.slang
// One radiance cascade: trace this level's intervals, merge the level above.
// Direction-first atlas: tiles_per_axis^2 tiles, one per direction, each
// holding one texel per probe.
import engine;

struct CascadeParams {
    int2 domain;            // the scene's size in pixels
    int2 probes;            // probes per axis in this cascade
    int tiles_per_axis;     // 2 << level
    int is_top;             // nothing above: use the sky
    float spacing;          // pixels between this level's probes
    float interval_start;   // where this level's rays start
    float interval_end;     // ... and end (the upper level's start)
    float4 sky;
    float water_left;       // the water, in domain pixels
    float water_right;
    float water_level;
    float4 water_extinction;
};

ConstantBuffer<CascadeParams> params;
Sampler2D<float4> scene;
Sampler2D<float> sdf;
Sampler2D<float4> upper;
[format("rgba16f")] RWTexture2D<float4> output;

static const float TAU = 6.283185307;
```

Rays crossing the water should be tinted by it, which is what makes the light change
as it goes below the surface. That could be a ray march, but the water is a
rectangle, so the length of a segment inside it has a closed form:

```slang
// file: shaders/Cascade.slang
// The length of the segment a..b inside the water.
float submerged(float2 a, float2 b) {
    float2 d = b - a;
    float t0 = 0.0, t1 = 1.0;
    if (abs(d.y) < 1e-5) {
        if (a.y <= params.water_level) { return 0.0; }
    } else {
        float t = (params.water_level - a.y) / d.y;
        if (d.y > 0.0) { t0 = max(t0, t); } else { t1 = min(t1, t); }
    }
    if (abs(d.x) < 1e-5) {
        if (a.x <= params.water_left || a.x >= params.water_right) { return 0.0; }
    } else {
        float tl = (params.water_left - a.x) / d.x;
        float tr = (params.water_right - a.x) / d.x;
        t0 = max(t0, min(tl, tr));
        t1 = min(t1, max(tl, tr));
    }
    return max(t1 - t0, 0.0) * length(d);
}
```

Then the trace itself. It marches the distance field, and if the ray gets within a
pixel of something solid, looks at whether that texel really is solid. Rays carry
two results: the radiance they hit, and how much of anything beyond them survives
the water they crossed.

```slang
// file: shaders/Cascade.slang
struct Traced {
    float3 radiance;    // what it hit, attenuated by the water it crossed
    float3 transmit;    // what is left of light coming from beyond
    bool open;          // nothing in the way
};

Traced trace(float2 from, float2 to) {
    Traced r;
    r.radiance = float3(0, 0, 0);
    r.transmit = float3(1, 1, 1);
    r.open = true;
    float2 delta = to - from;
    float span = length(delta);
    if (span < 1e-3) { return r; }
    float2 dir = delta / span;
    float t = 0.0;
    float end = span;
    bool hit = false;
    int2 hit_texel = int2(0, 0);
    for (int i = 0; i < 32 && t < span; i++) {
        float2 p = from + dir * t;
        int2 texel = int2(floor(p));
        if (any(texel < 0) || any(texel >= params.domain)) { break; }
        float d = sdf.Load(int3(texel, 0));
        if (d < 1.0) {
            if (scene.Load(int3(texel, 0)).a > 0.5) {
                hit = true;
                hit_texel = texel;
                end = t;
                break;
            }
            d = 1.0;
        }
        t += d;
    }
    float3 attenuation = exp(-params.water_extinction.rgb * submerged(from, from + dir * end));
    r.transmit = attenuation;
    if (hit) {
        r.radiance = scene.Load(int3(hit_texel, 0)).rgb * attenuation;
        r.open = false;
    }
    return r;
}
```

```slang
// file: shaders/Cascade.slang
// The upper level's radiance at probe q for one lower direction: the mean
// of its four children.
float3 upper_radiance(int2 q, int direction) {
    int upper_tiles = params.tiles_per_axis * 2;
    int2 upper_probes = max(params.probes / 2, int2(1, 1));
    q = clamp(q, int2(0, 0), upper_probes - 1);
    float3 sum = 0;
    for (int child = 0; child < 4; child++) {
        int index = direction * 4 + child;
        int2 tile = int2(index % upper_tiles, index / upper_tiles);
        sum += upper.Load(int3(tile * upper_probes + q, 0)).rgb;
    }
    return sum * 0.25;
}
```

And the main function. The top level is simple: trace, and anything that gets out
sees the sky. `sky * max(0, -dir.y * 0.8 + 0.2)` makes light come mostly from
above (y points down), with a little from everywhere.

```slang
// file: shaders/Cascade.slang
[shader("compute")]
[numthreads(8, 8, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    int2 tile = int2(id.xy) / params.probes;
    int2 probe = int2(id.xy) % params.probes;
    int tiles = params.tiles_per_axis;
    int direction = tile.x + tile.y * tiles;

    float angle = (direction + 0.5) * TAU / float(tiles * tiles);
    float2 dir = float2(cos(angle), sin(angle));
    float2 origin = (float2(probe) + 0.5) * params.spacing;
    float2 start = origin + dir * params.interval_start;

    if (params.is_top != 0) {
        Traced hit = trace(start, origin + dir * params.interval_end);
        float3 sky = params.sky.rgb * max(0.0, -dir.y * 0.8 + 0.2);
        output[id.xy] = float4(hit.radiance + (hit.open ? hit.transmit * sky : float3(0, 0, 0)), 1.0);
        return;
    }

    // The bilinear fix: one ray to each of the four upper probes around this
    // one, so light is never carried across a wall by the interpolation.
    float upper_spacing = params.spacing * 2.0;
    float2 g = origin / upper_spacing - 0.5;
    int2 base = int2(floor(g));
    float2 f = g - float2(base);
    float3 sum = 0;
    for (int k = 0; k < 4; k++) {
        int2 corner = int2(k & 1, k >> 1);
        int2 q = base + corner;
        float2 q_position = (float2(q) + 0.5) * upper_spacing;
        Traced hit = trace(start, q_position + dir * params.interval_end);
        float3 light = hit.open ? upper_radiance(q, direction) * hit.transmit : float3(0, 0, 0);
        float wx = corner.x == 0 ? 1.0 - f.x : f.x;
        float wy = corner.y == 0 ? 1.0 - f.y : f.y;
        sum += (hit.radiance + light) * wx * wy;
    }
    output[id.xy] = float4(sum, 1.0);
}
```

## The bilinear fix

A level has twice the probe spacing of the one below, so a lower probe sits between
four upper ones. The original method traces its ray to the end of the interval, then
bilinearly samples the upper level there.

The problem is that the sample can come from an upper probe on the other side of a
wall, and light leaks through it. Thin walls glow. The fix, developed by the
radiance cascades community, is to trace **one ray to each of the four upper
probes**, to the exact start of the upper interval for that probe. Now if a wall
separates you from one of them, that ray is blocked and its contribution is zero.
Light stops leaking.

It costs four times as many rays and is worth it. Here's what it does on a real
frame (RTX 4070 SUPER / integrated GPU, one jump flood and the five cascades):

| Probe spacing | Fix on | Fix off |
| --- | --- | --- |
| 1 | 0.52 ms / 17.9 ms | 0.26 ms / 8.6 ms |
| 2 (the default) | 0.23 ms / 7.5 ms | 0.13 ms / 3.7 ms |

The default, spacing 2 with the fix, gives up some sharpness at the very smallest
scale, which at this resolution you can't see, and keeps the leak-free result.

## The sun

The sun is infinitely far away and very bright, the worst case for a method based
on intervals, and cheap to do separately. For each air texel, march the SDF towards
the sun, keeping the smallest `softness * d / t` seen along the way. That is Inigo
Quilez's soft-shadow estimate: passing close to something (small `d`) far from the
shaded point (large `t`) gives a penumbra.

```slang
// file: shaders/Sun.slang
// Sun visibility for every air texel of the domain, with a soft penumbra:
// marching the distance field, the closest pass decides how much is blocked.
import engine;

struct SunParams {
    int2 domain;
    float2 direction;       // towards the sun, in the plane, unit length
    float softness;         // larger is sharper
};

ConstantBuffer<SunParams> params;
Sampler2D<float> sdf;
[format("rgba8")] RWTexture2D<float4> output;   // 8 bits is plenty, and it filters everywhere

[shader("compute")]
[numthreads(8, 8, 1)]
void cs_main(uint3 id : SV_DispatchThreadID) {
    float2 from = float2(id.xy) + 0.5;
    float d0 = sdf.Load(int3(id.xy, 0));
    if (d0 < 0.5) {
        output[id.xy] = float4(0, 0, 0, 1);
        return;
    }
    float visible = 1.0;
    float t = 1.0;
    for (int i = 0; i < 32; i++) {
        float2 p = from + params.direction * t;
        int2 texel = int2(floor(p));
        if (any(texel < 0) || any(texel >= params.domain)) { break; }
        float d = sdf.Load(int3(texel, 0));
        if (d < 0.75) {
            visible = 0.0;
            break;
        }
        visible = min(visible, params.softness * d / t);
        t += max(d, 1.0);
    }
    float v = saturate(visible);
    output[id.xy] = float4(v, v, v, 1);
}
```

## The pass

```lilac
// file: src/Waffle/Render/light_field.lilac
using Waffle.Math
using Standard
using Standard.Collections
using Waffle.Shaders
using Waffle.Curves

LightSettings: structure {
    /// How much of last frame's light a surface sends on.
    bounce: Float32
    /// Pixels of penumbra per pixel of distance from the caster, as a divisor.
    sun_softness: Float32

    DEFAULT: LightSettings => LightSettings { bounce = 0.8, sun_softness = 14.0 }
}

/// The world as light sees it, and the light in it: occluders, distance
/// fields, cascades and the sun's visibility.
LightFieldPass: structure {
    settings: LightSettings

    private {
        occluders: ShaderParameters
        skinned: ShaderParameters
        seed: ShaderParameters
        flood: ShaderParameters
        distance: ShaderParameters
        scene_light: ShaderParameters
        cascade: ShaderParameters
        sun: ShaderParameters

        emission: Texture
        albedo: Texture
        air_a: Texture
        air_b: Texture
        solid_a: Texture
        solid_b: Texture
        scene: Texture
        sdf: Texture
        sun_visibility: Texture
        cascades: List[Texture]
    }
```

Cascades are created with `COLOR_TARGET` usage as well as storage, solely so that
cascade 0 can be cleared in a render pass at startup. It's read one frame before
it's first written, and SDL's textures don't start zeroed.

```lilac
// file: src/Waffle/Render/light_field.lilac
    new: function (tools: Tools, settings: LightSettings) pass: LightFieldPass {
        hdr: TextureFormat = .Rgba16Float
        seeds: TextureFormat = .Rg32Float
        pass = LightFieldPass {
            settings = settings
            occluders = tools.shader("Occluder")
            skinned = tools.shader("SkinnedOccluder")
            seed = tools.shader("JfaSeed")
            flood = tools.shader("JfaStep")
            distance = tools.shader("JfaResolve")
            scene_light = tools.shader("SceneLight")
            cascade = tools.shader("Cascade")
            sun = tools.shader("Sun")
            emission = tools.drawn(hdr, DOMAIN_W, DOMAIN_H)
            albedo = tools.drawn(.Rgba8Unorm, DOMAIN_W, DOMAIN_H)
            air_a = tools.target(seeds, DOMAIN_W, DOMAIN_H)
            air_b = tools.target(seeds, DOMAIN_W, DOMAIN_H)
            solid_a = tools.target(seeds, DOMAIN_W, DOMAIN_H)
            solid_b = tools.target(seeds, DOMAIN_W, DOMAIN_H)
            scene = tools.target(hdr, DOMAIN_W, DOMAIN_H)
            sdf = tools.target(.R32Float, DOMAIN_W, DOMAIN_H)
            sun_visibility = tools.target(.Rgba8Unorm, DOMAIN_W, DOMAIN_H)
            cascades = List[Texture].new()
        }
        // Cascade 0 is read one frame before it is first written.
        setup: Recorder = tools.record()
        atlas_w: Int = 2 * DOMAIN_W / SPACING0
        atlas_h: Int = 2 * DOMAIN_H / SPACING0
        usage: SDL.GPU.TextureUsage = SDL.GPU.TextureUsage.SAMPLER.compute_write().color_target()
        i: Int = 0
        loop if i < CASCADES {
            pass.cascades.add(tools.texture(.Flat, hdr, usage, atlas_w, atlas_h, 1))
            i += 1
        }
        setup.render_pass(DrawTargets.new().color(pass.cascades.read(0)))
        setup.finish()
    }
```

The order in `run` carries meaning: the occluders first, then the nearest-air flood,
then what surfaces look like to rays, then the SDF, then the cascades, then the sun.

```lilac
// file: src/Waffle/Render/light_field.lilac
    run: function (self, frame: ref Frame) nothing {
        tools: Tools = frame.tools
        origin: Vector2 = frame.view.domain_origin()
        self.draw_occluders(ref frame, origin)

        // Where each solid texel's nearest air is. The light it shows comes from there.
        air: Texture = self.jump_flood(ref frame, true, self.air_a, self.air_b)

        // What rays see when they hit something: its own light, plus
        // last frame's light bounced off it.
        self.scene_light.set[Vector2]("probes", probes0())
        self.scene_light.set[Float32]("spacing", to_f32(SPACING0))
        self.scene_light.set[Float32]("bounce", self.settings.bounce)
        self.scene_light.texture("emission", self.emission)
        self.scene_light.texture("albedo", self.albedo)
        self.scene_light.texture("air", air)
        self.scene_light.texture("cascade0", self.cascades.read(0))
        self.scene_light.image("output", self.scene)
        frame.dispatch(ref self.scene_light, self.scene.get_width(), self.scene.get_height(), 1)

        // How far each air texel is from anything solid.
        nearest_solid: Texture = self.jump_flood(ref frame, false, self.solid_a, self.solid_b)
        self.distance.texture("seeds", nearest_solid)
        self.distance.image("output", self.sdf)
        frame.dispatch(ref self.distance, self.sdf.get_width(), self.sdf.get_height(), 1)

        self.update_cascades(ref frame, origin)

        flat: Vector2 = Vector2.new(frame.lighting.sun_direction.x, frame.lighting.sun_direction.y)
        self.sun.set[Vector2Int]("domain", Vector2Int.new(to_i32(DOMAIN_W), to_i32(DOMAIN_H)))
        self.sun.set[Vector2]("direction", flat * (1.0 / flat.length()))
        self.sun.set[Float32]("softness", self.settings.sun_softness)
        self.sun.texture("sdf", self.sdf)
        self.sun.image("output", self.sun_visibility)
        frame.dispatch(ref self.sun, self.sun_visibility.get_width(), self.sun_visibility.get_height(), 1)

        frame.board.publish("air", air)
        frame.board.publish("sdf", self.sdf)
        frame.board.publish("cascade0", self.cascades.read(0))
        frame.board.publish("sun", self.sun_visibility)
    }

    private {
```

```lilac
// file: src/Waffle/Render/light_field.lilac
        draw_occluders: function (self, frame: ref Frame, origin: Vector2) nothing {
            self.occluders.set[Vector2]("domain_origin", origin)
            self.occluders.set[Vector2]("domain_size", domain_size())
            self.occluders.buffer[InstanceData]("instances", frame.scene.instances)
            frame.scene.bind_shapes(ref self.occluders)
            targets: DrawTargets = DrawTargets.new().color(self.emission).color(self.albedo)
            frame.draw(ref self.occluders, targets, 6, frame.scene.occluder_count.to_int_wrapping())

            self.skinned.set[Vector2]("domain_origin", origin)
            self.skinned.set[Vector2]("domain_size", domain_size())
            self.skinned.buffer[SkinVertex]("skin", frame.scene.skin)
            self.skinned.buffer[BonePose]("bones", frame.scene.bones)
            frame.scene.bind_shapes(ref self.skinned)
            i: Int = 0
            loop if i < frame.scene.characters.get_count() {
                one: SkinnedDraw = frame.scene.characters.read(i)
                if one.flags.to_bits().intersects(FLAG_OCCLUDER.to_bits()) {
                    self.skinned.set[Uint32]("first_vertex", one.first_vertex)
                    self.skinned.set[Uint32]("first_bone", one.first_bone)
                    self.skinned.set[Uint32]("shape", one.shape)
                    self.skinned.set[Uint32]("material", one.material)
                    self.skinned.set[Vector4]("color", one.color)
                    frame.draw(ref self.skinned, targets, one.vertex_count.to_int_wrapping(), 1)
                }
                i += 1
            }
        }
```

```lilac
// file: src/Waffle/Render/light_field.lilac
        /// A jump flood over the occluders, from air texels if `invert`, else
        /// from solid ones. Says which of `a` and `b` holds the answer.
        jump_flood: function (self, frame: ref Frame, invert: Bool, a: Texture, b: Texture) result: Texture {
            self.seed.set[Int32]("invert", to_i32(if invert then 1 else 0))
            self.seed.texture("mask", self.emission)
            self.seed.image("output", a)
            frame.dispatch(ref self.seed, a.get_width(), a.get_height(), 1)
            from_a: Bool = true
            step: Int = 256
            extra: Bool = true
            loop if step >= 1 {
                self.flood.set[Vector2Int]("size", Vector2Int.new(to_i32(DOMAIN_W), to_i32(DOMAIN_H)))
                self.flood.set[Int32]("step", to_i32(step))
                self.flood.texture("seeds", if from_a then a else b)
                self.flood.image("output", if from_a then b else a)
                frame.dispatch(ref self.flood, a.get_width(), a.get_height(), 1)
                from_a = not from_a
                if step == 1 as Int and extra {
                    extra = false
                } else {
                    step /= 2
                }
            }
            result = if from_a then a else b
        }
```

The interval numbers from the table above come straight out of this loop. Since
`pow2(2 * level)` is `4^level`, the `interval_start` is the formula from the top
of the chapter.

```lilac
// file: src/Waffle/Render/light_field.lilac
        update_cascades: function (self, frame: ref Frame, origin: Vector2) nothing {
            tools: Tools = frame.tools
            water: WaterBody = frame.water
            atlas_w: Int = 2 * DOMAIN_W / SPACING0
            atlas_h: Int = 2 * DOMAIN_H / SPACING0
            self.cascade.set[Vector2Int]("domain", Vector2Int.new(to_i32(DOMAIN_W), to_i32(DOMAIN_H)))
            self.cascade.set[Vector4]("sky", frame.lighting.sky)
            self.cascade.set[Float32]("water_left", water.left - origin.x)
            self.cascade.set[Float32]("water_right", water.right - origin.x)
            self.cascade.set[Float32]("water_level", water.level - origin.y)
            self.cascade.set[Vector4]("water_extinction", water.extinction)
            self.cascade.texture("scene", self.scene)
            self.cascade.texture("sdf", self.sdf)
            level: Int = CASCADES - 1
            loop if level >= 0 {
                spacing: Int = SPACING0 * pow2(level)
                is_top: Bool = level == CASCADES - 1
                self.cascade.set[Vector2Int]("probes", Vector2Int.new(to_i32(DOMAIN_W / spacing), to_i32(DOMAIN_H / spacing)))
                self.cascade.set[Int32]("tiles_per_axis", to_i32(2 * pow2(level)))
                self.cascade.set[Int32]("is_top", to_i32(if is_top then 1 else 0))
                self.cascade.set[Float32]("spacing", to_f32(spacing))
                self.cascade.set[Float32]("interval_start", (to_f32(pow2(2 * level) - 1) / 3.0) * 2.0)
                self.cascade.set[Float32]("interval_end", (to_f32(pow2(2 * (level + 1)) - 1) / 3.0) * 2.0)
                // The top level binds its own output's sibling; nothing reads it.
                self.cascade.texture("upper", if is_top then self.scene else self.cascades.read(level + 1))
                self.cascade.image("output", self.cascades.read(level))
                frame.dispatch(ref self.cascade, atlas_w, atlas_h, 1)
                level -= 1
            }
        }
    }
}
```

## What it costs, and how to pay less

On the integrated GPU this pass is by far the most expensive in the frame:

| Pass | RTX 4070 SUPER | AMD integrated |
| --- | --- | --- |
| Light field | 0.31 ms | 9.91 ms |
| Everything else together | 0.15 ms | about 3.4 ms |

The cost is rays × steps. You have several knobs, and I've measured only the
last two:

1. **Update the upper cascades less often.** Distant light changes slowly, so
   levels 3 and 4 could run on alternate frames.
2. **Shorten the march.** 32 steps is generous for a good SDF. Try 16.
3. **Shrink the domain.** 512×320 is about 1.3 to 1.5 times the view. Each 10% you
   trim from both axes saves 19% of the pixels.
4. **Widen the spacing.** Going from 1 to 2 more than halved the cost, as in the
   table above. Softer contact shadows are the price.
5. **Drop the bilinear fix** on your lowest setting. It halves the cascades, and
   thin walls leak a little.

The Steam Deck, which is the performance target this guide assumes, should land near
2.5 ms for the floods and cascades. That's an estimate from it having roughly three
times the compute of this integrated GPU, and it hasn't been measured.

There's a newer variant, Holographic Radiance Cascades, which removes the remaining
artifacts by construction. Its paper is worth reading, but at this resolution the
artifacts it removes are below what you can see, and the plain method with the
bilinear fix is simpler.

## What will go wrong

**Light crawls when the camera moves.** The domain must move in steps of the top
cascade's spacing, 32 pixels here, so that every probe of every level sits at the
same world position before and after. That's `View.domain_origin`.

**Banding in soft shadows, like rings around a light.** The classic radiance cascades
artifact, caused by the discontinuity between one interval and the next. A smaller
spacing reduces it, and the bilinear fix hides much of it.

**Walls leak.** First check that the bilinear fix is on. If it is, the wall is thinner
than the ray's step: the `d < 1.0` check catches any solid a ray passes within one
texel of, so anything 1 pixel thick or more is fine.

**Light takes a few frames to settle.** That's the recursion through time. In a
game you'll never notice. When capturing a screenshot, run the frame a couple of dozen
times first, as `Demo.capture` does.
