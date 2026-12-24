# 16. The look: from photograph to painting

Physically based light gives you a picture that's *correct*, which isn't the same
as one that's beautiful. Two references for this engine pull in different directions.
The realistic ones want light that behaves like light. *Kyora* is a hand-painted-looking
pixel game with inked outlines and rich, chosen colours. The engine doesn't have to
choose. Everything in this chapter is applied on top of the same light field, and one
`Style` value slides the picture between the two.

| Trait of the painted look | How the engine gets it |
| --- | --- |
| Crisp pixels | `scale = 1`: every edge on the pixel grid |
| Inked outlines | The bake's distance channel, and each material's `outline` |
| Light in clear steps | `Style.bands_per_stop` in the shade pass |
| Shadows that shift hue, not just darken | Each material's `shadow_tint` and `light_tint` |
| Black underground with a lit edge | Edge lighting (chapter 11) and low ambient light |
| Scalloped foliage | `ShapeBook.scallop`, and a big round normal |
| Muted far layers | `stepped = 0`, and fog |
| A warm torch that glows on the walls | The cascades, unchanged |
| Painted clouds | `Style.cloud_bands`, `cloud_layers` and the tints (chapter 12) |
| Little bloom | `Style.bloom = 0.02` |

![The realistic preset](images/above.png)

*`Style.REALISTIC`, at scale 2.*

![The painted preset](images/painted_above.png)

*`Style.PAINTED`, at scale 1, with the painted material table. The geometry and the
light field are the same.*

## Steps of light

Real painters don't smoothly grade light on a surface. They choose a few values.
Quantizing the *light* (not the final colour) in the shade pass does the same.

```slang
level = pow(2.0, round(log2(luma) * bands_per_stop) / bands_per_stop);
```

The levels are spaced by stops, like an exposure scale, so that dark areas get as many
steps as bright ones. At `bands_per_stop = 1.6`, there's a new band for each 1.5×
change in light. The colour of the surface isn't changed, only the light falling on
it, multiplied by `level / luma`. That retains the colour of the light, so a warm
torch still makes warm bands.

Only surfaces with `material.stepped` set take the bands. Far layers don't, because
banding on something that's supposed to be hazy and distant fights the sense of depth.

## Hue shifting

Paint a shadow by just making something darker and it looks dead. Painters shift it
towards cool colours, and shift lit areas towards warm ones. Each material has two
tints:

```slang
float3 tint = lerp(material.shadow_tint.rgb, material.light_tint.rgb, smoothstep(0.05, 1.3, level));
```

The tint is multiplied into the albedo, based on the amount of light. In the test
scene, the foliage goes from (0.16, 0.42, 0.62), a deep blue-green, in shadow to
(1.35, 1.3, 0.55), nearly yellow, in light. That's the rich banded foliage of the
reference, and it's the single most effective control in this chapter. It's per
material, so ground, bark and leaves can each have their own colour script.

## Ink

The bake's blue channel holds the distance in from the edge. An outline is simply: if
this pixel is within the material's outline width of the edge, draw the ink colour
instead. Since the check is in the G-buffer's fragment shader it's per sample at
`scale`, and the width is in final pixels, so it stays the same however big the sprite
is scaled.

The ink's brightness follows the light by a small amount (`saturate(luma * 0.5 + 0.1)`), so
that it recedes in the dark rather than sitting on top of the picture. A black outline
on a black background shouldn't read as a line.

## The materials

Here's the test scene's material table, with both looks in it, and the terrain
functions that come with the scene.

The materials are the game's choice, not the engine's, so they live in the
demo: the game this guide ends with, in its own project beside the engine's.
It mounts the library as `Waffle`, exactly as any game would:

```toml
# file: demo/lilac.toml
# The demo: a game over the `Waffle` library, with no SDL of its own.
# Run it from the folder above, where `shaders/` and `assets/` are.

[project]
name = "waffle-demo"
root = "src"
usings = [
    "Standard"
]

[build]
mode = "debug"
target = "host"
dir = "build"

[libraries]
Standard = "../../Lilac/lib/Standard"
SDL = "../../Lilac/libraries/SDL"
Slang = "../../Lilac/libraries/Slang"
Waffle = "../src/Waffle"

[link]
libc = false
args = [
    "../libs/slang.lib",
    "../libs/SDL3-static.lib",
    "kernel32.lib", "user32.lib", "gdi32.lib", "winmm.lib", "imm32.lib",
    "ole32.lib", "oleaut32.lib", "version.lib", "uuid.lib", "advapi32.lib",
    "setupapi.lib", "shell32.lib",
]
```

The game still mounts `SDL` and `Slang`, because the library's code names
them and a library is compiled with the program that mounts it. The game's
own code names neither.

Until chapter 22 writes the game, its `main` does nothing. A project needs
one for `lilac check` to know where the program starts:

```lilac
// file: demo/src/main.lilac
/// The game, for now: chapter 22 writes it.
main: function () nothing {
}
```

```lilac
// file: demo/src/scene.lilac
using Waffle.Math
using Standard
using Standard.Collections
using Waffle
using Waffle.Shaders
using Waffle.Curves
using Waffle.Render

smoothstep: function (low: Float32, high: Float32, x: Float32) value: Float32 {
    t: Float32 = ((x - low) / (high - low)).clamp(0.0, 1.0)
    value = t * t * (3.0 - 2.0 * t)
}

/// The ground: rolling, with a pond dug into it.
terrain_y: function (x: Float32) y: Float32 {
    base: Float32 = 60.0 + 18.0 * Float32.sin(0.031 * x) + 6.0 * Float32.sin(0.13 * x)
    bank: Float32 = smoothstep(-40.0, 0.0, x) * (1.0 - smoothstep(280.0, 320.0, x))
    level: Float32 = base + (62.0 - base) * bank
    dip: Float32 = smoothstep(20.0, 60.0, x) * (1.0 - smoothstep(220.0, 260.0, x))
    y = level + (190.0 - level) * dip
}

far_hills_y: function (x: Float32) Float32 => 40.0 * Float32.sin(0.0071 * x) + 18.0 * Float32.sin(0.019 * x + 1.3) - 20.0
middle_hills_y: function (x: Float32) Float32 => 24.0 + 26.0 * Float32.sin(0.013 * x + 2.0) + 9.0 * Float32.sin(0.041 * x)
near_bushes_y: function (x: Float32) Float32 => 96.0 + 12.0 * Float32.sin(0.05 * x) + 7.0 * Float32.sin(0.17 * x + 1.0)
```

```lilac
// file: demo/src/scene.lilac
MATERIAL_SOIL: Uint32 => 0
MATERIAL_STONE: Uint32 => 1
MATERIAL_LAMP: Uint32 => 2
MATERIAL_LEAF: Uint32 => 3
MATERIAL_DISTANT: Uint32 => 4
MATERIAL_BARK: Uint32 => 5
MATERIAL_FOLIAGE: Uint32 => 6

/// One table entry; `painted` adds the tints and the outlines.
material: function (stepped: Float32, translucency: Float32, edge: Float32, emission: Float32, painted: Bool, shadow: Vector4, light: Vector4, outline: Vector4) MaterialData => MaterialData {
    stepped = stepped
    translucency = translucency
    edge = edge
    emission = emission
    shadow_tint = if painted then shadow else white()
    light_tint = if painted then light else white()
    outline = if painted then outline else Vector4.new(0.0, 0.0, 0.0, 0.0)
}

white: function () Vector4 => Vector4.new(1.0, 1.0, 1.0, 1.0)

material_table: function (painted: Bool) table: List[MaterialData] {
    ink: Vector4 = Vector4.new(0.09, 0.05, 0.08, 1.0)
    none: Vector4 = Vector4.new(0.0, 0.0, 0.0, 0.0)
    cool: Vector4 = Vector4.new(0.55, 0.60, 0.95, 1.0)
    warm: Vector4 = Vector4.new(1.25, 1.15, 0.85, 1.0)
    table = List[MaterialData].new()
    table.add(material(1.0, 0.0, 1.0, 0.0, painted, cool, warm, ink))   // soil
    table.add(material(1.0, 0.0, 1.0, 0.0, painted, cool, warm, ink))   // stone
    table.add(material(0.0, 0.0, 0.0, 7.0, painted, white(), white(), none))   // lamp
    table.add(material(1.0, 0.9, 0.0, 0.0, painted, Vector4.new(0.30, 0.55, 0.65, 1.0), Vector4.new(1.3, 1.25, 0.7, 1.0), none))   // blade of grass
    table.add(material(0.0, 0.0, 0.0, 0.0, painted, Vector4.new(0.8, 0.8, 1.0, 1.0), white(), none))   // distant layers
    table.add(material(1.0, 0.0, 0.0, 0.0, painted, Vector4.new(0.50, 0.42, 0.75, 1.0), Vector4.new(1.3, 1.15, 0.8, 1.0), ink))   // bark
    table.add(material(1.0, 0.4, 0.0, 0.0, painted, Vector4.new(0.16, 0.42, 0.62, 1.0), Vector4.new(1.35, 1.3, 0.55, 1.0), ink))   // foliage
}

rgb: function (r: Float32, g: Float32, b: Float32) Vector4 => Vector4.new(r, g, b, 1.0)

/// One clump of leaves, `size` times the book's, at `at`.
leaf_clump: function (book: readonly ShapeBook, shape: Uint32, at: Vector2, size: Float32, z: Float32, color: Vector4) item: InstanceData {
    item = book.instance(shape, MATERIAL_FOLIAGE, 0, color)
    item.axis_x = Vector2.new(size, 0.0)
    item.axis_y = Vector2.new(0.0, size)
    item.translate = at
    item.z0 = z
}
```

The `painted` flag replaces the tints and outlines with neutral ones for the
realistic style. A shipped game would have one table, or one per area.

## Two presets

`Style` (chapter 8) has two constants, and each is one line to select:

| Field | `REALISTIC` | `PAINTED` |
| --- | --- | --- |
| `bands_per_stop` | 0 (smooth) | 1.6 |
| `saturation` | 1.0 | 1.35 |
| `exposure` | 0.9 | 1.0 |
| `bloom` | 0.05 | 0.02 |
| `cloud_bands` | 0 | 2.5 |
| `cloud_layers` | 0 | 3 |

Combine that with `scale`: 2 for realistic, 1 for painted.

## A palette in practice

Some working advice for tuning a painted look with this system:

1. **Set the albedos first, with bands off.** Make the picture work in flat light.
2. **Turn on bands at about 1.5 per stop.** Fewer gives a posterized, graphic look,
   and above about 3 per stop they stop reading as bands at all.
3. **Set `shadow_tint` next, one material at a time**, deliberately pushing the shadows
   toward a colour. Blue and violet are classic.
4. **Then `light_tint`**, more subtly. Values above 1 are fine.
5. **Add outlines last, and only to what needs separation.** The test scene inks soil,
   stone, bark and foliage, and leaves grass and distant layers alone.

And a caution. The light field gives you a lot of light levels and colours mixing in
any scene. A hand-painted game has a strict palette, in part because an artist chose
every colour. If you want that strictness, add a final pass that snaps the picture to a
small palette, using a 3D lookup texture. It's a good first custom pass, since
it's just another object in the list, and chapter 22 shows you how to add one.
