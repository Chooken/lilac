# A realistic 2D engine in Lilac

This guide builds Waffle, a complete rendering engine for low-resolution (384×216)
realistic sidescrollers, in Lilac, on SDL3. Waffle is a library: a game mounts it and
never sees SDL, Slang or a command buffer. The aim is to take what 3D renderers have learned
about light and apply it to a 2D world drawn from curves.

> **This guide is frozen.** It teaches Waffle as it was on 2026-12-21: the
> 384×216 lit side-view engine, complete and checked. Waffle has moved on
> since, towards any resolution, more than one look and an editor (see
> Waffle's `docs/roadmap.md`), and the guide no longer changes with it.

![The realistic style](images/above.png)

*The test scene in the realistic style: curves, radiance cascades, volumetric clouds and
fog, a reflective pond. The art is programmer art, so judge the light.*

![The painted style](images/painted_above.png)

*The same scene, same engine, with `Style.PAINTED` and one G-buffer sample per pixel.*

## The verdict

You asked whether this is feasible and a good idea, and told me not to spare your
feelings. **It's feasible, and it's a good idea, with one serious warning.**

The renderer isn't the risk. It's all here, it works, and every effect you asked for
runs together in **under half a millisecond on an RTX 4070 SUPER and about 13 ms on a
small integrated GPU.** The resolution is the reason. At 83,000 pixels, techniques that
are heroic at 4K are comfortable, and 2D makes radiance cascades, the expensive part,
especially cheap.

**The risk is authoring.** A curve-based engine moves the difficulty from the renderer to
the people making the art. Every shape needs an outline, a normal style, a material, a
colour and a depth. Today the only route in is Inkscape and the code in chapter 17. A
real game will need better tools, and building them will take longer than the renderer
did. Allow 12 to 24 months or more for one person to reach a small finished game (that's
an estimate), and read [chapter 23](23-roadmap.md) before starting.

A few of your ideas were better done another way, and I changed them:

| You suggested | What the guide does instead | Why |
| --- | --- | --- |
| Screen-space reflections | An exact search down one pixel column | A horizontal mirror in a pinhole camera has a closed form, with no noise or ghosts |
| Parallaxing individual curve points | Tilted facets, and depth per mesh vertex | Moving curves breaks their acceleration structure |
| Skeletal animation of curves | A proxy mesh is skinned, and the curves stay still | Same reason, and it costs nothing extra |
| Slug's anti-aliased coverage | A hard inside test at 2× (or 1×), then resolved | A G-buffer can't average normals and materials |
| Separate subsurface scattering | The edge fade and a flipped-normal gather | The same look for almost nothing |

## What you get

| You asked for | Status | Chapter |
| --- | --- | --- |
| Painless shaders from reflection | Done: one file per shader, bindings worked out for every backend, `glUniform`-style `set_float("name", value)`, hot reload, and Release builds without Slang | [3](03-painless-shaders.md), [4](04-shader-library.md) |
| Curve rendering (Slug) | Done | [5](05-curves.md) |
| Customizable, baked normals | Done | [6](06-normals.md) |
| Skeletal animation | Done | [7](07-skinning.md) |
| Deferred renderer, modular passes | Done: each pass is an object, and the frame is a list | [8](08-frame-objects.md), [9](09-g-buffer.md) |
| Radiance cascade GI | Done, 5 cascades with the bilinear fix | [10](10-radiance-cascades.md) |
| Edge lighting and subsurface scattering | Done | [11](11-shading.md) |
| Volumetric clouds, posterized | Done | [12](12-sky-clouds-fog.md) |
| Volumetric fog and light shafts from the GI data | Done | [12](12-sky-clouds-fog.md) |
| Parallax, seeing a wall's side, distance fog | Done, from one pinhole camera | [13](13-parallax.md) |
| Water: reflections, GI, half-underwater, a waterline | Done | [14](14-water.md) |
| The look of *Kyora*, and anything between that and realism | Done, as one `Style` value | [16](16-the-look.md) |
| SVG import | Done, not yet tried on a real Inkscape file | [17](17-svg.md) |
| Open world, no loading screens | Done, tested by flying across a generated world | [18](18-open-world.md) |
| Procedural clutter | Done | [19](19-clutter.md) |
| Audio | Written and unit-tested, **never yet run against SDL_mixer** | [20](20-audio.md) |

![Half above, half below](images/painted_waterline.png)

*A camera at the surface. The same water code runs above, at and below it, so there's no
special case for this.*

## How the engine is put together

The library is the namespace `Waffle`, with a namespace below it for each layer.

```text
Waffle           textures, buffers, the frame, input, the one object a game holds
Waffle.Math      vectors
Waffle.Shaders   Slang, reflection, slot plans, ShaderParameters, hot reload, cooked files
Waffle.Curves    the shape book, skinning, SVG
Waffle.Render    one file per pass, and the Renderer that lists them
Waffle.World     chunks, streaming, clutter
Waffle.Audio     voices, filtered by the world's distance field
```

Every SDL and Slang type is behind a `private` block, so the game in chapter 22 names
neither, and a script checks that the library's public declarations never do.

The game calls the engine, and the engine never calls the game. Passes are independent
objects, which talk through a board of named textures, so any of them can be removed,
replaced or added to without touching the engine.

```text
g-buffer -> light field -> sky -> clouds -> shade -> fog -> water -> post -> window
            (occluders, two jump floods, bounced light, 5 cascades, the sun)
```

## What it costs

Release builds, whole frame, as measured on the guide's first version of the engine.
Waffle renders the same pictures, byte for byte, with the same passes, and has not been
timed on the integrated GPU itself:

| | RTX 4070 SUPER | AMD integrated |
| --- | --- | --- |
| Realistic, scale 2 | 0.43 to 0.47 ms | 12.4 to 13.3 ms |
| Painted, scale 1 | 0.42 to 0.47 ms | 11.5 to 12.3 ms |
| Flying through streamed chunks, painted, mean | 0.41 to 0.55 ms | 10.7 to 12.6 ms |

The integrated GPU is the small Radeon in a desktop processor. Its exact model wasn't
identified. The light field is about three quarters of the frame there, and chapter 10
lists how to reduce it.

I assumed a Steam Deck as the target. It should have around three times this GPU's
compute, but that's an estimate, and nothing in this guide was measured on one.

The Release executable is one file, with SDL linked in, that imports only Windows' own
libraries.

## Decisions I made for you

You offered to answer questions, and I went ahead on these assumptions instead. Each is
easy to change.

| Assumption | Where it matters |
| --- | --- |
| G-buffer at 2× for realistic, 1× for painted | `Tools.scale` |
| Water is a slab in a continuous pinhole camera, one body per frame | Chapter 14 |
| Terrain is static and per chunk, moving things are separate | Chapter 18 |
| SVG from Inkscape to start, and a rig format of your own | Chapters 7, 17 |
| Windows and Linux through SPIR-V on Vulkan, macOS through MSL | Chapter 1 |
| The Steam Deck is the performance target | Chapter 10 |
| Scroll speed is `D / (D + z)`, from one camera, with no per-layer factors | Chapter 13 |
| SDL_mixer for voices, and the SDF for occlusion | Chapter 20 |

## What has not been verified

Be aware of these before you rely on them:

- **MSL has never run on Metal**, and D3D12 isn't used at all. Windows Vulkan is the only
  backend that's been executed.
- **Vulkan validation layers weren't available**, so there may be API misuse that happens
  to work on these two drivers.
- **Audio has never run against SDL_mixer**, only its logic under test.
- **SVG import hasn't seen a real Inkscape file.** Its parsing is tested on hand-written
  input.
- **The open-world flight was headless and fed by a generator**, not cooked files from disk.
- **There's no low-detail fallback** for a chunk that's late.
- The windowed mode ran for about 1,500 frames in five seconds in Release with no
  errors, and Escape quits it, but its output wasn't inspected by eye. The pictures in this guide come from the headless path, which uses the same
  frame.
- Holographic Radiance Cascades were considered from the paper's abstract only.

## Reading the guide

All of the engine's code is here, every line, interleaved with the explanation of why it
is that way. You can [extract](01-setup.md#how-the-guides-code-stays-honest) it instead
of typing it. The projects as of the end of every chapter pass `lilac check`, and the
finished one builds, passes 30 tests and renders the pictures shown here, which is how
this guide was checked.

**Foundations**

1. [Setting up](01-setup.md)
2. [The GPU layer](02-gpu-layer.md)
3. [Painless shaders](03-painless-shaders.md)
4. [Loading, setting and running shaders](04-shader-library.md)

**Shapes**

5. [Curves instead of sprites](05-curves.md)
6. [Normals you can direct](06-normals.md)
7. [Skeletal animation without moving a curve](07-skinning.md)

**The frame**

8. [The frame as a list of objects](08-frame-objects.md)
9. [The G-buffer](09-g-buffer.md)
10. [Radiance cascades](10-radiance-cascades.md)
11. [Shading: edges, sun and light through leaves](11-shading.md)
12. [Sky, clouds and fog](12-sky-clouds-fog.md)
13. [Parallax as a first-class citizen](13-parallax.md)
14. [Water](14-water.md)
15. [From light to pixels, and the engine object](15-post-and-present.md)
16. [The look: from photograph to painting](16-the-look.md)

**The world**

17. [Getting art in: SVG](17-svg.md)
18. [An open world with no loading screens](18-open-world.md)
19. [Procedural clutter](19-clutter.md)
20. [Audio that knows the world](20-audio.md)

**Bringing it together**

21. [Measuring and debugging](21-debugging.md)
22. [A game](22-engine-and-game.md)
23. [Where to go from here](23-roadmap.md)

[Appendix: sources and credit](appendix-sources.md)
