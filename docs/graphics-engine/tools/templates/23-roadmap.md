# 23. Where to go from here

You now have a renderer. You don't yet have a game, and this chapter is about the
distance between the two. It's blunt, because you asked for it to be.

## What's still missing

A game needs a lot that isn't graphics, and this guide doesn't build any of it:

| Missing | Size of the job |
| --- | --- |
| Collision and physics | Moderate. The curves or the SDF make a good collision world |
| Entities and gameplay code | Whatever your game needs |
| A level editor | **Large.** See below |
| Rigging and animation tools | **Large**, or import from existing tools |
| Text and UI | Small: `coverage()` is there, you need a font loader and layout |
| Particles | Small: they're instances, or a compute-driven buffer |
| Cooking the world to files | Small: `ChunkFiles.save` exists, but needs a tool to drive it |
| Save games | Depends on how much of the world changes |
| Input, menus, settings | Routine |

## The art pipeline is the project

Performance turned out not to be the problem. Every effect you asked for runs together in
about 13 ms on a low-end integrated GPU. Rendering isn't where a project like this dies.

What's hard is what a person has to do to make one screen of content. To make this engine
look like its reference images you need outlines, normal styles, materials, colours and
depth, for every object, all consistent with one another. The test scene in this guide
looks the way it does because it's programmer art, and the distance from there to Kyora
is entirely in authoring: years of an art team's taste and iteration.

Before anything else, I would prove the pipeline. Make **one complete screen**: real art,
real materials, a real character with a rig, in the final style. Pay attention to how
long it takes and what you hated doing. That tells you more about whether this is a viable
game than anything in this guide. Then build tools for the parts you hated.

Consider a compromise that loses little: **bitmap albedo painted on curve outlines.** The
curves still give you the silhouettes, normals, distances and animation, and the fill
comes from a texture. It gives artists a familiar tool for the interior detail, and
it's a modest change, as an instance only needs an extra UV lookup in the fragment shader.

## An order to build in

If I were doing this alone, I'd go in this order:

1. **Prove the look and the pipeline** on one screen.
2. **Build the editor** you turned out to need, for placing shapes and setting materials
   and depths. Have it write the same chunk files.
3. **Character rig and animation.** Start with one character.
4. **The game's core loop,** on one screen, with placeholder levels. It should be fun
   before there's any more art.
5. **Streaming with cooked files**, for real level sizes.
6. **Content.** Which will be most of the schedule.

A rough estimate for one experienced person: **12 to 24 months or more** to a finished
small game, most of it after the renderer works. That's a guess, not a measurement. The
renderer and tools are the part you can estimate, and the content is the part you can't.

## If you have to cut

In order, cheapest loss first:

1. **Volumetric clouds.** A couple of painted, parallaxing cloud layers would look fine,
   and could even suit the painted style better. It saves 1 ms on a low-end GPU.
2. **The bilinear fix on low settings.** Halves the cascade cost, and you accept some
   leaking through thin walls.
3. **Fog to 8 slices.** I'd expect the shafts to survive it, but try it first.
4. **Skinning.** A game can be built with rigid parts on a hierarchy. It's a style.
5. **Audio occlusion.** Plain panning still works.

Do not cut, in my judgment: **the radiance cascades or edge lighting.** Those are the look.
Without them, it's just an ordinary 2D renderer with a very complicated sprite system.

## What I'd never build here

These all sound like they belong in a modern renderer. For this engine, each one is a
mistake:

- **General screen-space reflections.** The horizontal mirror has an exact solution one
  column at a time.
- **Froxel volumetric fog.** The light is already known in 2D at every point of the plane.
- **Screen-space subsurface scattering kernels.** The edge fade and the flipped-normal
  gather give the same impression at this size for almost nothing.
- **Moving curve control points** for skinning or parallax. Move a proxy mesh, or tilt a
  facet.
- **Slug's fractional coverage in the G-buffer.** It mixes things you can't average.
- **Temporal anti-aliasing, or any denoiser.** There's nothing here that's noisy, and at
  this resolution they would just blur the pixels you paid for.
- **Holographic Radiance Cascades,** unless you find a visible artifact the plain method
  has. At this resolution I didn't.

## Platforms

| Platform | Status |
| --- | --- |
| Windows, Vulkan | Everything in this guide was measured here |
| Linux, Vulkan | The same SPIR-V and SDL3 as a shared library. Untried |
| macOS, Metal | Slang's MSL is produced and cooked but **has never been run** |
| Steam Deck | The target. Vulkan under Linux. Its numbers here are estimates |
| Windows, D3D12 | Not used: the engine doesn't request DXIL or DXBC shaders |
| Consoles | SDL_GPU's console backends are under NDA and are outside this guide |

If macOS matters, try it early. The declaration-order rule in chapter 3 is what makes MSL
bindings line up, and it's the kind of assumption that wants testing on the real thing.

## Language notes

Building this was also a test of Lilac for a project of this size. A few items came up
that you may want to look at:

- **`List[ref X]`** isn't allowed: a generic argument can't be a reference, so a list of
  references holds a structure such as `CPointer`.
- **`@size_of` being `@bit_native`** means a conversion at nearly every use. The
  `byte_size` helper hides it.
- **Literals with a type on the other side** are the most frequent small friction, as in
  `x == 0`, and `v * (0.5 as Float32)`.

None of these got in the way of anything that mattered. By-value methods, explicit
ownership, C layouts by default, reflection tests like `@is_same`, a generic function's
address as a destructor, and `@compile_error` all suited the job very well, and the interface pattern (an address
and some function references) was simple and more than sufficient for a modular renderer.
