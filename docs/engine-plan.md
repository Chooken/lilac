# Engine plan: shaders, SDL wrappers and an engine without SDL

> Status: done (steps 1 to 5). What comes next is in Waffle's roadmap.

The engine is Waffle (`D:\Repositories\Waffle`, a repository of its own,
which mounts `Standard`, `SDL` and `Slang` from this one). It has started
again, with its own `Math` vectors and a `Gpu` folder over `SDL.C`. The
guide's engine in `docs/graphics-engine/` was the reference it was ported
from, and the guide's pictures are what Waffle's must match. Since step 5
the guide teaches Waffle itself.

The guide's engine works, but three things in it fall short of a
professional engine:

1. **Shaders make you think about bindings.** A shader file holds one stage,
   its entry point must be called `cs_main`, `vs_main` or `fs_main`, and its
   resources must be declared in SDL_GPU's order (`check_declaration_order`
   in `Shaders/Compile/compile.lilac`), because the Metal code is used as
   Slang numbers it.
2. **Names are found by hand.** `hash_name` and a linear scan
   (`Program.next_field`, `next_binding`) look up every uniform, and the
   board, the passes and the sound bank have lookups of their own.
3. **SDL is everywhere.** The engine makes 77 distinct SDL calls and 15
   SDL_mixer calls straight through `SDL.C`, and the game code in the guide
   names `SDL_GPUCommandBuffer`, `SDL_GPUCopyPass` and
   `SDL_GPU_TEXTUREFORMAT_*` itself.

This plan replaces all three in Waffle. It is written to be implemented
later.

## Decided

- **The shader is the only place a shader is described.** One `.slang` file
  is one shader: a compute shader, or a vertex and a fragment shader together.
  Entry points are found by their `[shader("…")]` attributes, whatever they
  are called. Declarations go in any order, in any `import`ed module, as
  global `uniform`s or `ConstantBuffer`s. The engine assigns every binding
  for every backend. A buffer's Lilac structure is checked against the
  shader through the compiler's layout intrinsics (step 3), so nothing in
  Lilac declares a layout either.
- **Lookups by name stay** (the `glUniform` style the guide already uses),
  and every name lookup in the engine goes through
  `Standard.Collections.Map`.
- **Every SDL call goes through a Lilac-flavoured wrapper** in
  `libraries/SDL`, continuing the `SDL.GPU` start: an owned SDL object is a
  `Shared` of a container whose `@on_drop` releases it. Where a design is
  unclear, follow the Rust `sdl3` crate. Slang is wrapped the same way, in
  `libraries/Slang`.
- **Bindgen stays thin.** Its output mirrors C exactly, so SDL's and
  Slang's own documentation apply to it as written, and it imposes no
  style. All the Lilac flavour lives in the hand-written wrappers over it.
- **Game code never sees SDL.** No `using SDL`, and no SDL type in any
  public engine signature.
- **Two layers, two styles.** The SDL wrappers are explicit: a pass is
  begun and ended by hand. Waffle's `Frame` is stateful: it begins, ends
  and submits passes itself, and recording stays on one thread (step 4).
- **Waffle's own code is the base.** Its `Math` types (`Vector2`,
  `Vector2Int`, `Vector2Uint`, … `Vector4Uint`) are the engine's vectors,
  and its `Gpu` folder moves onto `SDL.GPU`.
- **The guide follows Waffle.** When the rest is done, the guide is
  rewritten around Waffle (step 5).

## Standard additions

`Standard` may grow where Waffle needs something a beginner would also
want, when that is simpler or better than working around its absence in
the engine. Every addition:

- is beginner-friendly and Lilac-flavoured, like the rest of `Standard`:
  plain names, `///` docs with an example, failing functions rather than
  sentinel values, and views (scoped structures) for walking;
- has tests in `tests/standard`, Debug and Release;
- names no engine, SDL or Slang concept, since `Standard` knows nothing of
  them;
- is listed in `docs/standard-changes.md`: one entry per change with what
  was added or changed, why the engine needed it, the files, and the
  tests, so it can be reviewed apart from the engine work.

Expected so far:

- **Walking a `Map`.** `map.entries()` returns `MapView[K, V]`, a scoped
  structure over `readonly Map[K, V]` like `List.view`, with `next` giving
  each entry's `readonly K` and `readonly V` in bucket order (not insertion
  order, and documented so). `keys()` and `values()` are the same walk.
  While the view lives the map cannot change, which `E080` and `readonly`
  already enforce.

Others are added to this list, and to `docs/standard-changes.md`, as the
work finds them.

## Step 1: shaders as one file, bindings automatic (L)

### What the author writes

A compute shader:

```slang
// shaders/Fog.slang
import engine;                      // the engine's attributes (below)

[Linear] Sampler2D cascade0;        // any order, anywhere
RWTexture2D<float4> output;
[Default(0.0009)] uniform float density;   // Slang refuses an initializer here (S4)
uniform float phase;
ConstantBuffer<Camera> camera;

[shader("compute")]
[numthreads(8, 8, 1)]
void fog(uint3 id : SV_DispatchThreadID) { … }
```

A graphics shader, both stages in one file:

```slang
// shaders/Sprite.slang
import engine;

ConstantBuffer<Camera> camera;          // read by both stages
StructuredBuffer<Instance> instances;   // read by the vertex stage
[Linear] Sampler2D normals;             // read by the fragment stage
StructuredBuffer<Material> materials;   // read by the fragment stage

struct Varyings {
    float4 clip : SV_Position;
    float2 local : LOCAL;
    uint shape : SHAPE;
};

[shader("vertex")]
Varyings sprite_vertex(uint corner : SV_VertexID, uint instance : SV_InstanceID) { … }

[shader("fragment")]
[Blend("alpha")]
float4 sprite_fragment(Varyings input) : SV_Target { … }
```

An entry point may have any name except Metal's keywords (`vertex`,
`fragment`, `kernel`), which Slang passes through unchanged and Metal
would then refuse. The engine reports one by name.

The varyings are written once and shared, so the two stages cannot
disagree about them. Code shared between shaders is an ordinary Slang
`import`: a module with no `[shader]` entry point is a library, not a
shader.

### What Lilac writes

```lilac
FogPass: structure {
    density: Float32

    private {
        fog: ShaderParameters
        output: Texture
    }

    new: function (engine: ref Engine) FogPass => FogPass {
        density = 0.0009
        fog = ShaderParameters.new(engine.shaders.load("Fog"))
        output = engine.texture(.Rgba16Float, FINAL_W, FINAL_H)
    }

    run: function (self, frame: ref Frame) nothing {
        self.fog.set_float("density", self.density)
        self.fog.texture("cascade0", frame.board.texture("cascade0"))
        self.fog.image("output", self.output)
        frame.dispatch(ref self.fog, self.output.size())
        frame.board.publish("color", self.output)
    }
}
```

`Shader` is the compiled program and everything reflection said about it,
shared by every user. `ShaderParameters` is one use of it: the values and
bindings for one dispatch or draw. A pass that runs one shader twice with
different values keeps two. (Unity calls these a shader and a material; this
engine already uses "material" for surfaces, hence the name.)

`set_float`, `set_int`, `set_uint`, `set_vector2` … `set_vector4_uint`
are the common shapes, one per Waffle `Math` type, as Unity's `SetFloat`
and `SetVector` are; `set[T]` takes anything else, structures included
(step 3). Lilac never infers a generic method's arguments, so the
named forms keep the everyday calls short.

### Compiling a file

1. **Compile once for each target.** One Slang request per target (SPIR-V
   and MSL), with no entry point named: Slang finds the `[shader]` ones
   (spike S1). The entry points must be one compute entry, or one vertex and
   one fragment entry; anything else is an error naming what was found.
2. **Reflect once.** From the program's layout:
   - *Properties*: every uniform value, from the implicit global constant
     buffer (loose `uniform`s) and every `ConstantBuffer`, with nested
     structure fields under dotted names (`camera.position`).
   - *Resources*: every texture, sampler pair and buffer, with its class
     (sampled texture, read-only storage texture, read-only storage buffer,
     read-write storage texture, read-write storage buffer, uniform buffer),
     texture shape and format, and a buffer's element layout.
   - *Attributes* on variables and on entry point functions
     (`spReflectionVariable_FindUserAttributeByName`,
     `spReflectionEntryPoint_getFunction` with
     `spReflectionFunction_FindUserAttributeByName`).
   - The thread group size (`spReflectionEntryPoint_getComputeThreadGroupSize`).
3. **Find what each stage uses.** Reflection describes the program; a stage's
   code holds only what that stage reads. Each stage's resources are read from
   its own code: the variables in its SPIR-V `OpEntryPoint` interface list
   (SPIR-V 1.4 and later list every global the stage uses), the bound
   parameters in its MSL entry signature (spike S2). Loose `uniform`s are one
   buffer, `globalParams`, which every stage reading any of them binds whole.
4. **Plan the slots, per stage, by SDL's rules.** Within a class, resources
   keep reflection's order, which the author never has to think about.

   | Stage | SPIR-V (set: what) | MSL |
   | --- | --- | --- |
   | Compute | 0: sampled textures, read-only storage textures, read-only storage buffers. 1: read-write storage textures, read-write storage buffers. 2: uniform buffers | `[[texture]]`: sampled, read-only storage, read-write storage textures. `[[buffer]]`: uniform, read-only storage, read-write storage buffers |
   | Vertex | 0: sampled textures, storage textures, storage buffers. 1: uniform buffers | `[[texture]]`: sampled then storage textures. `[[sampler]]`: matching the sampled textures. `[[buffer]]`: uniform then storage buffers |
   | Fragment | 2: as the vertex stage's set 0. 3: uniform buffers | As the vertex stage |

   (`SDL_CreateGPUComputePipeline` and `SDL_CreateGPUShader` in
   `libraries/SDL/include/SDL3/SDL_gpu.h`.)
5. **Make the code match the plan.** SPIR-V: rewrite each variable's
   `DescriptorSet` and `Binding` decorations, as `patch_spirv` already does.
   MSL: Slang writes every binding into the entry function's signature, one
   parameter each:

   ```text
   [[kernel]] void fog(…, texture2d<float, access::sample> cascade0_texture_1 [[texture(1)]],
       sampler cascade0_sampler_1 [[sampler(1)]], FogParams_0 constant* params_1 [[buffer(0)]], …)
   ```

   Renumber the `[[texture(n)]]`, `[[sampler(n)]]` and `[[buffer(n)]]`
   attributes of that signature with one map per kind, from Slang's number to
   the plan's, all in one pass so that no number is changed twice. Then
   check the result: every attribute in the signature was mapped exactly
   once, and the numbers in each kind run 0, 1, 2…. Anything else is an
   internal error naming the shader, never a silent mismatch. This is what
   removes the declaration-order rule.
6. **Create the SDL shaders or pipeline** with the counts from the plan.
   The entry point's name differs per target: SPIR-V always calls it
   `main`, and MSL keeps the function's name unless Slang renamed it (`main`
   becomes `main_0`), so the MSL name is read from the `[[kernel]]`,
   `[[vertex]]` or `[[fragment]]` function in the output.
7. **Cook.** Debug writes the result to `assets/shaders/<name>.shader` after
   every successful compile (hot reloads included): both targets' rewritten
   code, the slot plan, the properties, resources and attributes, and the
   dependency list. Release reads only cooked files and never links Slang, as
   now. Since Debug rewrites the cooked file whenever it compiles, the
   guide's "remember to cook" step disappears.

A shader whose first compile fails gets the engine's error shader (a magenta
draw, or a compute dispatch that writes magenta) and is compiled again when
its file changes, so a typo never ends the session.

### Bindings across two stages

In a graphics file, a resource or uniform buffer both stages read has a slot
in each. For `Sprite.slang` above:

| Name | Vertex: SPIR-V / MSL | Fragment: SPIR-V / MSL |
| --- | --- | --- |
| `camera` | set 1 binding 0 / `buffer(0)` | set 3 binding 0 / `buffer(0)` |
| `instances` | set 0 binding 0 / `buffer(1)` | not used |
| `normals` | not used | set 2 binding 0 / `texture(0)`, `sampler(0)` |
| `materials` | not used | set 2 binding 1 / `buffer(1)` |

`ShaderParameters` keeps one value per name: `set_vector2("camera.position", p)`
is written once, and the bytes are pushed to the vertex and the fragment
uniform slot at each draw. Binding `instances` binds it to the vertex stage
only. One declaration is one name, so the stages cannot disagree.

Step 1's tests include a graphics shader in which every class of
resource is used by one stage, by the other, and by both, checked on SPIR-V by
reading the patched decorations back, and on MSL by reading the renumbered
signature back.

### Names and `Map`

Yes, `Map` replaces the hand-rolled hashing:

- `ShaderLayout` (one per compiled shader) keeps `properties:
  List[Property]`, `resources: List[Resource]` and `names: Map[String,
  Name]`, where `Name` is an `either` of `Property(Int)`, `Resource(Int)` and
  `Ambiguous`. The error messages and hot reload need every name, so `Map`
  gains a way to walk its entries (Standard additions, below). The lists
  stay only where order matters: reflection's order decides the slots.
- A property's full path (`camera.position`) is always a key. Its last
  segment alone (`position`) is a key too, unless two properties share it,
  in which case it maps to `Ambiguous` and the message lists both paths.
  Loose `uniform`s have no path, so their name is their only key.
- `String` has the `hash` and `==` a key needs (`hash` is
  `canonical_hash`, which takes the byte path for ASCII). `Map.get` takes
  its key by value, so each lookup builds a `String` from the literal, which
  stays inline (no allocation) up to 22 bytes. Every name in the guide's
  shaders fits.
- The board's textures, the renderer's pass names and the sound bank use
  `Map[String, …]` as well, and `hash_name`, `hash_string`, `check_hashes`
  and `note_hash` go.
- No property ids (Unity's `Shader.PropertyToID`) until profiling asks for
  them. The guide measured 65 lookups at 4.3 µs a frame in Release;
  a measurement in Waffle decides.
- A miss is reported with a did-you-mean from the property list, by edit
  distance, as the compiler's own messages do.

### `ShaderParameters`

- It holds a CPU copy of each uniform buffer's bytes, the bound resources,
  and which properties have been set. Each value is written at the offset
  reflection gave, so the shader's packing rules (std140, std430, Metal's)
  never reach Lilac.
- A type check per call: `Float32` is a `float`, `Vector2`…`Vector4` are
  `float2`…`float4`, `Int32`/`Uint32` and `Vector2Int`…`Vector4Uint`
  likewise. Matrices come later, with Slang's matrix layout fixed
  explicitly.
- `texture(name, texture)` takes no sampler: the sampler comes from the
  declaration's attributes (`[Linear]`, `[Repeat]`, `[Mirror]`; nearest and
  clamped by default, which suits pixel art). The engine keeps one SDL
  sampler per distinct setting, in a `Map`.
- An unset property takes its `[Default(x)]`. A property with no default that was
  never set is reported at the first dispatch, as the guide does now.
- **Mistakes are reported once and the frame goes on**, as in Unity: an
  unknown name, a wrong type or a missing resource prints one message per
  shader and name, and a dispatch or draw with an unbound resource is
  skipped. With `ShaderSettings.strict` (the default under `lilac test`)
  each one panics instead.
- After a hot reload the parameters notice the new layout at their next
  bind (a generation number) and move their values across by name, saying
  which names disappeared.

### Graphics state in the shader

Unity keeps blending and depth state in the shader file (ShaderLab). Here
they are attributes on the entry functions:

| Attribute | On | Meaning |
| --- | --- | --- |
| `[Blend("opaque")]`, `"alpha"`, `"additive"`, `"premultiplied"` | fragment | Color blending |
| `[DepthTest("less")]` … `[DepthTest("always")]` | fragment | Depth comparison |
| `[DepthWrite(false)]` | fragment | Depth writes |
| `[Cull("none")]`, `"back"`, `"front"` | vertex | Culling |
| `[Topology("triangle_strip")]` … | vertex | Primitive type |

Target formats are not declared anywhere: a pipeline is built the first time
the shader draws into a set of target formats and kept in a `Map[PipelineKey,
GraphicsPipeline]` per shader (`PipelineKey`'s `hash` is
`Hash.Wyhash` over its bytes). Vertex input stays vertex pulling (storage
buffers and `SV_VertexID`), as the guide does it; `[[stage_in]]` vertex
buffers, laid out from reflection, can come later.

The attributes are declared in `shaders/engine.slang`, which the author
imports. Slang checks them like any other declaration, so a misspelled
attribute is a Slang error with a line number. `[Range(low, high)]` is
reserved there for a future debug panel that edits properties live.

### Hot reload

Slang lists every file a compile read (`spGetDependencyFileCount`,
`spGetDependencyFilePath`), so an edit to an imported module recompiles
exactly the shaders that use it; the guide's "newest include" check goes. A
failed recompile keeps the running version and prints Slang's messages.

### Spikes first

Each of these is an assumption the design rests on, to check with a small
program before building:

- **S1.** A compile request with no entry point named finds `[shader]`
  entry points, and `spGetEntryPointCode` gives each one's code. If not,
  entry points keep fixed names (`compute`, `vertex`, `fragment`), and the
  rest of this step stands.
- **S2.** Each entry point's SPIR-V holds only the globals that stage uses,
  and each one's MSL signature lists only those. If not, read reachability
  from Slang's metadata instead.
- **S3.** For MSL, the binding numbers reflection gives (or the signature
  alone) identify each parameter uniquely per kind. Checked by reading
  Slang's output, since Metal itself cannot be run here.
- **S4.** Reflection gives a global `uniform`'s initializer (the deprecated
  `spReflectionVariable_GetDefaultValueFloat` exists in the bindings). If
  not, `[Default(x)]` is the way.
- **S5.** User attributes on variables and entry functions reach
  reflection through the C API (they need the global session). If not,
  samplers and pipeline state are set from Lilac
  (`ShaderParameters.sampler(name, Sampler.LINEAR)`, a `GraphicsState` per
  shader), which loses only the convenience of one place.
- **S6.** What Slang emits for a read-only storage texture that SDL accepts
  as one. Until it is known, compute shaders read textures as `Sampler2D`,
  as the guide's do.
- **S7.** Global entry-point `uniform` parameters: Slang puts them in push
  constants on Vulkan, which SDL does not use. Refuse them with a message
  pointing at global `uniform`s, unless an option moves them into a buffer.

### Spike results

Run on 2026-11-13 with Slang 2026.21, by the program in
[`docs/engine-spikes`](engine-spikes/README.md), which can be run again
after an upgrade. Metal output was read, not run.

| Spike | Result | What changes |
| --- | --- | --- |
| S1 | **Holds.** A request with no entry point named finds every `[shader]` function, with its name, stage and thread group size, and `spGetEntryPointCode(request, i)` gives each one's code. | SPIR-V names every entry point `main`; MSL keeps the function's name but renames `main` to `main_0`, and passes `vertex` through, a Metal keyword. Step 6 reads the MSL name from the output, and Metal's keywords are refused as names. |
| S2 | **Holds.** Each stage's SPIR-V holds only the globals it uses, and its `OpEntryPoint` lists them; each MSL signature lists the same set. An unused texture is absent from both. | Step 3 reads the interface list. |
| S3 | **Holds.** In MSL, each kind's numbers are unique: `[[buffer]]` numbers constant and storage buffers together, a sampled texture's `[[texture]]` and `[[sampler]]` share one number, and the loose uniforms' buffer is `[[buffer(0)]]`. Numbers left by unused resources leave gaps (`texture(0)`, `(1)`, `(3)`). | None: the renumbering in step 5 closes the gaps. |
| S4 | **Fails.** `uniform float density = 0.0009;` is Slang error E31224 ("global const variable with initializer must be declared static"). | Defaults are `[Default(x)]`, whose float argument reaches reflection. The examples above say so. |
| S5 | **Holds.** Attributes on variables and on entry functions reach reflection with their arguments (strings and floats), and both `FindUserAttributeByName` calls find them through the global session. | None. |
| S6 | **Not usable as is.** A `RWTexture2D` that is only read is a storage image in SPIR-V (no `NonWritable`), which SDL's read-only slot accepts on Vulkan, but `access::read_write` in MSL, which a texture created for storage reads only cannot be bound to on Metal. | The fallback stands: compute shaders read textures as `Sampler2D`. Later, a `[ReadOnly]` attribute could class such a texture read-only, decorate it `NonWritable` and rewrite its MSL access to `access::read`. |
| S7 | **As expected.** An entry-point `uniform` is a `PushConstant` block in SPIR-V, and an `EntryPointParams` at `[[buffer(0)]]` in MSL. | Refused, with a message pointing at global `uniform`s. |

One fact for step 2: a texture both read and written in one compute
shader needs `COMPUTE_STORAGE_SIMULTANEOUS_READ_WRITE` (`SDL_gpu.h`), so
SDL's read-write class means "written" unless the texture was made with
that flag. `TextureUsage` in step 2 documents it.

## Step 2: Lilac-flavoured SDL (L)

### Conventions

From `libraries/SDL/GPU` as started, and from the `sdl3` crate:

- **Folders are namespaces.** `libraries/SDL/*.lilac` is `SDL` (the
  context, `Error`, `Properties`); `SDL/GPU` is `SDL.GPU`; then `SDL.Video`,
  `SDL.Events`, `SDL.Filesystem`, `SDL.Time` and `SDL.Surface`. The mixer's
  wrapper goes beside its bindings, `libraries/SDL/Mixer/*.lilac`, as
  `SDL.Mixer` over `SDL.Mixer.C`. Bindgen writes only into the `C` folders,
  so regenerating never touches the wrappers. One public type per file.
- **Owned objects.** `XContainer` holds the raw `ref C.SDL_X` and releases
  it in `@on_drop`; `X` holds `Shared[XContainer]`. Copying an `X` shares
  it; the last copy releases it. Containers go in a top-level `private { }`
  and the `container` field in the type's `private { }`, so only `SDL`'s own
  code reaches the raw handle. `raw()` stays public as the escape hatch the
  Rust crate also has, documented as such.
- **Resources keep their device alive.** A `Buffer`'s container holds a
  `Device` (a strong `Shared`), not `Weak[DeviceContainer]`. A release
  always has its device, the device is destroyed only after its last
  resource, and nothing can form a cycle, because a device never holds its
  resources. The `sdl3` crate's resources hold a `WeakDevice`; with one, a
  resource that outlives its device has nothing left to release itself
  through. `Weak` is for a link back to an owner, which this API does not
  have so far.
- **The context.** `Sdl` (`SDL_Init`, `SDL_Quit` on the last drop) and its
  subsystems (`Video`, `Events`, `Audio`: `SDL_InitSubSystem` and
  `SDL_QuitSubSystem`), each a `Shared`, so a `Window` keeps `Video` alive
  and SDL quits only after everything is gone.
- **Failure** is `else error: Error`, where `Error` holds
  `SDL_GetError`'s text (and has an `@format`), in place of `else nothing`.
- **Creation infos** are structures with the required fields in `new` and
  `with_*` `=>` methods for the rest, as `BufferCreateInfo` started. This is
  the Lilac form of the crate's builders.
- **Flags** are a structure over the C flags with constants (`BufferUsage.VERTEX`)
  and `union`, `contains` and the chained forms (`.vertex()`).
- **Enumerations** are hand-written `either`s over the C enumeration's own
  type (`either(CInt)` for `SDL_GPUTextureFormat`, which bindgen writes as
  `alias CInt` with `=>` constants), with SDL's numbers as their tag
  numbers. Conversion is then `@tag` one way and `@from_tag` the other.
  Variant names follow WebGPU's (`TextureFormat.Rgba8Unorm`,
  `Rgba16Float`, `Depth32Float`). A tag number must be a literal, so
  `libraries/SDL/tests` pins every variant to its C constant
  (`@tag(TextureFormat.Rgba8Unorm) == C.SDL_GPU_TEXTUREFORMAT_R8G8B8A8_UNORM`).
  A wrapper may list only the values it supports, as WebGPU does.
- **Passes are explicit and move-only.** This layer is SDL as it is: it
  begins and ends nothing on its own (the engine's `Frame`, step 4, is the
  stateful layer). `cmd.begin_render_pass(…)`, `begin_compute_pass(…)` and
  `begin_copy_pass()` return a `RenderPass`, `ComputePass` or `CopyPass`
  holding SDL's pass handle, and `cmd.end_render_pass(pass)` and its
  siblings take the pass by value, end it and `@discard` it, as the
  crate's `end_render_pass(pass)` does. No `@move` is needed: each call on
  the pass lends it (the bare `self` is `lent`), so it is borrowed only
  for that call and moves on its last use. The same holds for
  `transfer.unmap(mapping)`.
  - Each pass type has an `@on_drop` that only panics ("a render pass was
    dropped without being ended"). It never calls SDL or follows a
    reference, so it is harmless whenever it runs, and having it makes the
    pass move-only: using a pass after ending it is a compile error
    (`E063`).
  - A pass holds no `ref` to its `CommandBuffer`, which is itself a value
    that moves. The command buffer remembers its open pass instead:
    beginning another, submitting, or ending a pass that came from another
    command buffer panics in Debug.
  - Passes are ordinary structures, not scoped ones, so the engine can keep
    the open pass in a field. A scoped value can be neither stored in a
    field nor put in an `Optional`.
- **Mappings** work the same way: `transfer.map(cycle)` returns a move-only
  `Mapping` (its bytes and a typed `write[T](offset, values)`),
  `transfer.unmap(mapping)` ends it, and its `@on_drop` only panics.
  A `Mapping` kept in a field (Waffle's `Uploader`) is an
  `Optional[Mapping]`, moved out with `Optional.take()`.
- **The swapchain texture is scoped.** `cmd.acquire_swapchain_texture(window)`
  returns a scoped structure borrowing the command buffer, with no
  `@on_drop`. SDL owns the texture until the submit; a blit to it through
  the submitted command buffer panics.
- **A command buffer is move-only** (an `@on_drop` and no `@on_copy`, as
  `Box`). Dropping one unsubmitted cancels it. `submit`,
  `submit_with_fence` and `cancel` take a bare (lent) `self` and mark it
  done; any later use panics, in every build, since SDL may already be
  reusing the handle. They took it by value at first, but the swapchain
  texture borrows the command buffer for the rest of its scope, so nearly
  every frame had to write `@move(cmd).submit()`. Waffle's
  `Frame.submit`/`finish` and `Recorder.finish` work the same way.
- **Binding is one slot per call** (`pass.bind_fragment_sampler(slot,
  texture, sampler)`), with SDL's count of 1, and takes `readonly`
  wrappers, so a draw allocates nothing and touches no reference count.
  What SDL takes as a list when a pass begins (`RenderTargets`,
  `ComputeTargets`) is a scoped builder holding the C structures in
  `@array`s of SDL's limits, on the stack; it borrows the textures and
  buffers it names.
- **No zeroed values.** Every C structure is built with every field
  written. Something absent is an `Optional`, or C's own "none" (a null
  pointer, `SDL_GPU_TEXTUREFORMAT_INVALID`) where the C API means that.
  The only zeroed memory is a fixed-capacity `@array`'s, which the language
  zeroes, and only the counted elements are passed.
- **A field and a method cannot share a name**, so accessors of private
  fields are `get_size()`, `get_usage()` and so on, as in `Standard`.
- **Callbacks** cross into C through one `export` trampoline per kind in the
  wrapper, which converts the C arguments and calls a Lilac function value.
  The mixer's track filter becomes `ref function (state: ref unknown,
  samples: UnsafeSlice[Float32], channels: Int) nothing` and never shows
  `SDL_AudioSpec` or `CFloat` to the engine.
- **Threads.** Copies of wrappers may be made and dropped on any thread
  (`Shared` is atomic). SDL calls stay on the thread that owns the device or
  window, as SDL requires, and the documentation says so.

### What the started files needed

All fixed in step 2 (the originals' fixes, as built):

- `BufferUsage.vertex()` and its siblings used `intersection`, which clears
  everything from an empty set. They need `union`.
- `Buffer.get_weak` calls itself. It should be `self.container.new_weak()`,
  or go once resources hold their `Device`.
- `BufferContainer.@on_drop` is empty, so every buffer leaks. It should call
  `SDL_ReleaseGPUBuffer` with its device.
- `Device.new_with_properties` never checks for a null device and never
  calls `SDL_DestroyProperties`. It should fail with an `Error`, and a
  `Properties` wrapper should destroy itself.
- `BufferCreateInfo.to_c` converts the size with `to_uint32_wrapping`, so a
  size past 4 GB wraps silently. Use the failing `to_uint32()` and fail
  the creation.
- `BufferRegion` holds a `Weak`, which costs two atomic operations per
  region. As a scoped structure it can hold `buffer: readonly Buffer`
  instead.

### The wrappers, from the calls the engine makes

| Namespace | Types | Covers |
| --- | --- | --- |
| `SDL` | `Sdl`, `Video`, `Events`, `Audio`, `Error`, `Properties` | `SDL_Init`, `SDL_InitSubSystem`, `SDL_Quit`, `SDL_GetError`, the property calls, `SDL_free` |
| `SDL.GPU` | `Device` | device creation and destruction, `SDL_GetGPUDeviceDriver`, `SDL_GetGPUShaderFormats`, `SDL_GPUTextureSupportsFormat`, `SDL_WaitForGPUIdle`, claiming and releasing a window |
| | `Buffer`, `Texture`, `Sampler`, `TransferBuffer`, `Shader`, `ComputePipeline`, `GraphicsPipeline`, `Fence` | creation, release, map and unmap, waiting on fences |
| | `CommandBuffer`, `SwapchainTexture` | acquire, submit (with or without a fence), cancel, uniform pushes, blits, the swapchain |
| | `CopyPass`, `ComputePass`, `RenderPass` | uploads, downloads, binding, dispatch, draw |
| `SDL.Video` | `Window`, `WindowSettings` | creating and destroying windows |
| `SDL.Events` | `EventPump`, `Event` and its payloads | `SDL_PollEvent`; `Event` is an `either` built from the tagless `SDL_Event` by its `type` |
| `SDL.Filesystem` | `PathInfo`, functions | `SDL_GetPathInfo`, `SDL_GlobDirectory`, `SDL_CreateDirectory`, `SDL_LoadFile`, `SDL_SaveFile` |
| `SDL.Time` | functions | the performance counter and frequency, `SDL_GetTicks` |
| `SDL.Surface` | `Surface` | `SDL_CreateSurfaceFrom`, `SDL_SaveBMP`, `SDL_DestroySurface` |
| `SDL.Mixer` | `Mixer`, `Track`, `Group`, `Sound` | the 15 SDL_mixer calls, callbacks included |

That is every one of the 77 SDL and 15 SDL_mixer calls the guide's engine
makes. New features add their wrappers as they come, by the same
conventions.

### Slang, the same way

`libraries/Slang/*.lilac` is `Slang` over `Slang.C`, by the conventions
above. The shader compiler (step 1) is its first user, so the first cover
is the 39 Slang calls the guide's compiler makes, plus the ones step 1
adds:

| Types | Covers |
| --- | --- |
| `GlobalSession` | `spCreateSession`, `spDestroySession`. Made once and shared |
| `CompileRequest` | `spCreateCompileRequest` to `spCompile`, `spDestroyCompileRequest`. A creation info, `CompileInfo.new(target, profile)` with `with_source_file`, `with_source_text`, `with_search_path`; `compile()` fails with a `CompileError` holding Slang's diagnostics (`spGetDiagnosticOutput`) |
| `EntryPoint`, `Stage` | `spReflection_getEntryPointCount`, `…ByIndex`, the entry point's name, stage, thread group size and code (`spGetEntryPointCode`, copied into a list of bytes) |
| `Reflection`, `Variable`, `VariableLayout`, `Type`, `TypeLayout`, `UserAttribute` | the `spReflection*` calls, with Slang's kinds as `either`s |
| functions | `spGetDependencyFileCount` and `spGetDependencyFilePath`, as a list of paths |

Slang's reflection pointers live as long as their compile request, so the
reflection types are scoped structures holding `readonly CompileRequest`.
None can be stored, and `E080` rejects using one after its request has
moved. The shader compiler copies what it needs into its own `ShaderLayout`,
which it does already.

### Tests

- `libraries/SDL/tests` (a project of its own already) gets tests needing no
  GPU: flags and their C values, every enumeration's tags against the C
  constants, creation infos' conversions, and `Event` built from hand-made
  `SDL_Event`s.
- A GPU smoke program, `examples/gpu`, run by hand, creates one of
  everything, runs a compute pass and a render pass, and reads the result
  back.

## Step 3: buffer layouts without `describe` (S, in the compiler)

Uniform values never need a Lilac layout: each is written at its reflected
offset. A storage buffer of Lilac structures does, since its bytes go up as
they are. Today a structure ties itself to the shader with a `describe`
method, one line per field, which is exactly the bookkeeping this plan is
removing.

### The intrinsics

A type's layout, flattened to its scalar leaves, as constants:

| Intrinsic | Folds to |
| --- | --- |
| `@layout_count(T)` | the number of leaves |
| `@layout_path(T, i)` | leaf `i`'s field path, a `@byte_buffer` (`"axis_y.y.data"`) |
| `@layout_offset(T, i)` | its offset in bytes from the start of `T` |
| `@layout_size(T, i)` | its size in bytes |
| `@layout_scalar(T, i)` | its type as written, a `@byte_buffer` (`"@fbit32"`, `"@bit32"`) |

- **Leaves.** The walk goes into structures (private fields too, since
  they take bytes) and arrays (one leaf per element, `"colors[2].x.data"`).
  It stops at the builtin scalars. An `either`, a tagless `either` or a
  `ref` is one leaf, named by its type, which no shader type matches, so
  the engine reports it. The compiler knows only its own scalars, so no
  `Standard` type is special.
- **How it folds.** As `@test_count` and `@test_name(i)` do
  (`lilac-typeck/src/testing.rs`): the count is an integer literal, and the
  others are a `match` on the index over every leaf, trapping past the
  last. In a template, an answer that depends on a parameter is
  `HirExprKind::Unanswered`, as the reflection tests' are. Typeck already
  has every concrete type's layout (`Checker::sizes`), so nothing after
  typeck changes.
- **Size.** Five entries in the intrinsic table, a walk over a laid-out
  type, the folding (about the size of `testing.rs`), `SPEC.md` and the
  intrinsic docs, and a `tests/language` program checking the answers
  for nested structures, arrays, private fields and the C padding rules. A
  few hundred lines in `lilac-hir` and `lilac-typeck`.
- **Scope.** `docs/reflection-plan.md` leaves out iterating over fields
  (`@fields(T)`), which hands back types. These hand back only numbers and
  text, so they add no type-level iteration. That plan's "Not in this plan"
  line is updated to point here.

### What the engine does with them

`ShaderParameters.buffer[T]` and `set[T]` flatten the shader's element type
the same way (a `float3` is three `float` leaves) and compare the two lists
once per shader, binding and type. Leaves pair up in order; a pair whose
offset or scalar differs is a mismatch, reported with the field and the fix:

```text
Sprite.slang: `instances` element `Instance.axis_y` is at byte 16 in the shader and
byte 12 in Lilac: the shader aligns a float3 to 16 bytes. Use a Vector4, or add a
Float32 of padding after `axis_x`.
```

The first path segment names the field in the message. A Lilac structure
whose top-level field names differ from the shader's is reported too, which
catches two same-sized fields written in a different order.

Repacking mismatched layouts on upload is left out on purpose: it would
hide a per-upload cost, and Unity and Unreal require a matching layout too.

## Step 4: an engine with no SDL in its API (L)

### Keeping SDL out

Waffle's `src` becomes a library that games mount as `Waffle` (its
`main.lilac` moves to the demo). Lilac's visibility rule does the rest. A
file sees its own and its ancestors' items whatever their visibility
(`compute_visible` in `lilac-resolve`), while an importer sees only public
ones. So a top-level `private { }` item in `Waffle` reaches `Waffle.Gpu`
and every other namespace below it, and nothing outside. Every type and
function that mentions SDL is private at Waffle's root (or deeper), public
types keep their wrappers in `private { }` fields, and the game cannot
name them even if it tried. Two checks keep it that way:

- The demo, the open-world flight and the guide's examples go into
  `Waffle/demo`, a project of its own (its own `lilac.toml`, so the
  library's load skips it) that mounts `Waffle` and has no `using SDL`.
  It must build.
- A small script in Waffle fails when a public declaration mentions `SDL`
  or `Slang`.

### `Frame` records statefully

Neither the game nor the passes begin or end anything. `Frame` owns the
frame's `CommandBuffer` and at most one open SDL pass (`open:
Optional[OpenPass]`, an `either` of the three), and each request opens
what it needs:

- `frame.dispatch(…)` needs a compute pass whose read-write targets are the
  shader's bound images and storage buffers, since SDL binds those when a
  compute pass begins. The open one is kept when they match; otherwise it
  is ended and a new one begun.
- `frame.draw(…)` needs a render pass on the bound color and depth
  targets, and is kept open the same way.
- `Buffer.write(frame, …)` and `frame.read_back(…)` need a copy pass. They
  run where they are written, so a draw sees exactly the data written
  before it.
- `frame.submit()` and the end of the frame end whatever is open, then
  submit. `Frame`'s `@on_drop` does the same, so a frame never leaves a
  pass open.

Three details are the engine's to get right:

- **A resumed render target loads.** A render pass ended early (for an
  upload, say) and begun again on the same targets must load what is
  there, not clear it. `Frame` remembers which targets it has begun this
  frame. The first pass on a target clears it when the draw asks for a
  clear, and every later pass loads.
- **The swapchain is acquired late.** It is acquired at present, as late
  as possible, since `SDL_WaitAndAcquireGPUSwapchainTexture` can block.
  The frame renders into the engine's own final texture and blits it
  there, as the guide does now.
- **Hidden passes cost, but little.** Each implicit split is a real pass:
  on Apple and mobile GPUs, tile memory is stored and loaded again. At
  384×216 that is about 650 KB per `Rgba16Float` target each way, tens of
  microseconds against a frame of about 13 ms on a low-end GPU. The debug
  overlay counts passes per frame, and the guide's frame keeps its uploads
  at the start, where they split nothing.

### Recording stays on one thread

A list of passes that the engine reorders and hands to a render thread
was weighed and left out:

- **There is little to gain.** Recording is small (the guide measured 65
  by-name calls at 4.3 µs in Release), and SDL already overlaps the CPU's
  next frame with the GPU's current one (frames in flight). A render thread
  would overlap recording with game logic, and recording is the small part.
- **Reordering has nothing to work on.** A render graph pays for itself
  through barrier placement, aliasing of short-lived memory, merged
  subpasses and async compute. SDL_GPU places barriers itself and has no
  subpasses, separate queues or memory aliasing, and at 384×216 every
  target is under 1 MB. The renderer's pass list already runs in a fixed,
  chosen order, and the board lets passes be left out.
- **It would cost.** A recorded list replayed later reports a mistake at
  the replay, away from the line that made it, and panics' stack traces
  point there too. SDL also ties a command buffer to the thread that
  acquired it, and the swapchain to the thread that created the window,
  which on macOS must be the main one. A render thread would then need a
  second command buffer and a hand-off on the main thread just to present.
- **The door stays open.** Only `Frame` touches SDL, so `Frame` could
  later record into a list and replay it, on this thread or another,
  without changing a pass or a line of game code. Revisit when the debug
  overlay shows recording above about 1 ms on the low-end machine. Worker
  threads are better spent first on what is heavy on the CPU: generating
  and streaming the world.

### What replaces the SDL the game used

| The game used | It gets |
| --- | --- |
| `ref SDL_GPUCommandBuffer` from `engine.begin()` | `Frame` (it exists already), now owning the frame's command buffer privately |
| `SDL_BeginGPUCopyPass` and `Uploader` for bone poses | `Buffer[T].write(frame, values)`, staging internally |
| `Readback[T]` with a copy pass | `frame.read_back(texture)`, a `Readback` with `is_ready()` and `wait()` |
| `SDL_GPU_TEXTUREFORMAT_*` | `TextureFormat`, the engine's own short list |
| `ref SDL_GPUSampler` at each `texture` call | the shader's sampler attributes |
| `SDL_GetGPUDeviceDriver` | `engine.driver()` |
| `save_bmp` | `Picture.save(path)` |
| `CString.literal("…\x00")` titles | `String` |
| `SDL_Event` (inside `Engine`) | `Input`, below |
| SDL_mixer types (inside `AudioEngine`) | unchanged public API, over `SDL.Mixer` |

`Engine`, `Renderer`, passes, `Board`, `World` and `AudioEngine` keep
their shapes; their SDL-facing parts move behind `private`.

### Input

A game needs it and the engine has none. `Input` is rebuilt from
`SDL.Events` each frame: keys (by position, so layouts do not matter), mouse
position and buttons, gamepads (buttons and sticks, added and removed), and
`was_pressed`, `is_down`, `was_released` for each. Named actions with
rebinding can follow.

## Step 5: the guide is rewritten around Waffle (M)

Once Waffle has everything above, the guide teaches Waffle: its code is
Waffle's, with Waffle's names and layout. Chapters 2 (the GPU layer becomes the wrappers' use), 3 and 4 (shaders,
rewritten around this plan), 8 (`Frame`, `ShaderParameters`), 20 (the mixer
wrapper) and 22 (game code with no SDL) change, and the others take the new
calls. The guide is rebuilt from marked sources and checked the way it was
built: every chapter's project passes `lilac check`, and the finished one
passes its tests and renders the same pictures.

## Order

0. **Keep what exists.** Done: the guide's prototype with its section
   markers, its reference pictures (as PNGs), the chapter templates and the
   tools are in `docs/graphics-engine/tools/` (its README says how to
   rebuild and check the guide), and spikes S1 to S7 have run (Spike
   results, above).
1. **Step 3**, in this repository. Done: the five `@layout_*`
   intrinsics (`lilac-typeck/src/leaves.rs`, `E083` past 65,536 leaves,
   `tests/language/src/layout_leaves`).
2. **Step 2's GPU wrappers and the Slang wrappers.** Done:
   - `SDL.Error` and `SDL.Properties` (`libraries/SDL`), `SDL.GPU`
     (`libraries/SDL/GPU`: the objects, passes, mappings, creation infos,
     18 enumerations and 4 flag sets) and `Slang` (`libraries/Slang`: the
     session, `CompileInfo`, the move-only `CompileRequest` and the scoped
     reflection types, 8 enumerations).
   - Tests with no GPU: `libraries/SDL/tests/src/GPU` (enumerations, flags,
     conversions) and `libraries/Slang/tests/src/Wrappers`.
   - `examples/gpu` compiles a Slang file and runs a compute pass, a render
     pass, a blit and a download on the device, in Debug and Release.
   - `Standard` gained `Optional.take` (`docs/standard-changes.md`).
   - Waffle's `Gpu` folder (`Texture`, `StorageBuffer`, `Uploader`,
     `Downloader`, `Fence`) is over `SDL.GPU`; its `zeroed` and
     `sdl_byte_size` helpers are gone.
   - Left for step 4, with the video wrappers: the swapchain and claiming
     a window, and the `Sdl` context (`examples/gpu` and Waffle's `main`
     still call `SDL_Init` and make the window through `SDL.C`). Left for
     when the engine needs them: vertex and index buffers, viewports and
     scissors, indirect draws, and texture-to-texture and buffer-to-buffer
     copies.
3. **Step 1 in Waffle**, porting the guide's engine onto the wrappers. Done:
   - Waffle's `src/Shaders` is the shader system: `compile.lilac` (one Slang
     request per target, reflection, the slot plan, SPIR-V patching and MSL
     renumbering), `cook.lilac`, `library.lilac` (live compiles and reloads
     in Debug, cooked files in Release), `parameters.lilac`
     (`ShaderParameters`: names, values, bindings, the layout check through
     `@layout_*`, reload migration, the magenta error shaders) and
     `pipelines.lilac` (a pipeline per `PipelineKey`).
   - `shaders/` is 18 compute and 4 graphics files, each one shader, over
     the modules `engine` (the attributes), `rc`, `skin`, `material`,
     `curves`, `sprite_vertex`, `gbuffer_fragment` and `occluder_fragment`.
     Samplers come from `[Linear]`, `[Repeat]` and `[Mirror]`.
   - The engine (`Render`, `Engine`, `Curves`, `World`, `Audio`, the scene
     and the open world) is the prototype's on `SDL.GPU`, with no zeroed
     values, no `describe` blocks and no hand releases.
   - Tests: `src/Shaders/shader_tests.lilac` compiles every shader for both
     targets and checks the two-stage slots, SPIR-V bindings and MSL
     numbers; the prototype's tests pass (25 in all).
   - All 15 pictures match the guide's references pixel for pixel in Debug
     and in Release, which reads only `assets/shaders`. The open world flies
     800 frames with no hole in view.
   - Not yet run by hand: a live reload in the window, and the presenter
     (it still claims the window and acquires the swapchain through
     `SDL.C`, left for step 4).
   - `Standard`'s `Map.clear` compiles again (`docs/standard-changes.md`).
4. **The rest of step 2** (video, events, filesystem, time, surfaces,
   mixer), then **step 4**. Done:
   - `libraries/SDL`: `Sdl` and its subsystems, named `VideoSystem`,
     `EventSystem`, `AudioSystem` and `GamepadSystem` (a type `Video`
     beside the namespace `SDL.Video` would hide the namespace);
     `SDL.Video` (`Window`, `WindowSettings`), `SDL.GPU.ClaimedWindow`
     and the scoped `SwapchainTexture` (`BlitRegion` now holds the
     texture's handle, so it can name either kind); `SDL.Events`
     (`Event`, `EventPump`, `Gamepad`, and `Scancode`, `GamepadButton`
     and `GamepadAxis` generated from the C constants); `SDL.Filesystem`,
     `SDL.Time`, `SDL.Surface`; and `SDL.Mixer` (`Mixer`, `Sound`,
     `Track`, `Group`), whose filters are `MixFilter` function values run
     through one `export` trampoline per kind. Tag tests are in
     `libraries/SDL/tests/src/Events` and `Surface`.
   - `Standard`: `CPointer.is_null` takes a readonly pointer
     (`docs/standard-changes.md`).
   - Waffle's library is `src/Waffle` (the folder games mount as
     `Waffle`, so `src` stays a project that runs its tests); the demo,
     the scene and the open world are the project `demo/`, which mounts
     it, names no SDL and builds. Run it from Waffle's folder, where
     `shaders/` and `assets/` are.
   - Visibility does the rest, as planned, with one consequence: a
     private member reaches only its own namespace and those below, so
     the types other namespaces reach through (`Frame`, its `Recorder`,
     `Texture`, `Buffer`, `Tools`, `Engine`, the presenter) live at
     Waffle's root, and `Shaders`, `Render`, `World` and `Audio` sit
     below it. `ShaderParameters.record_dispatch` and `record_draw` are
     public but take the root's private `Recorder`, which a game cannot
     name; the shader library gets its device the same way
     (`GpuDevice`). `tools/check_public.py` fails on any public
     declaration, or `using`, that mentions `SDL` or `Slang`.
   - `Frame` owns the frame's command buffer through `Recorder`
     (`recorder.lilac`), the only code that begins or ends a pass. A
     change from the plan: **every dispatch has a compute pass of its
     own**, since SDL orders no writes between dispatches in one pass
     and the light field's dispatches read what the one before wrote.
     Draws on the same `DrawTargets` share a render pass; the first pass
     on a target since `Renderer.render` began clears it, later ones
     load. `engine.begin(ref scene)` gives the frame,
     `Buffer[T].write(ref frame, values)` stages through the engine's
     uploader, `frame.read_back(texture)` gives a `Readback`
     (`is_ready`, `wait` to a `Picture`, which `save`s a BMP),
     `frame.pass_count()` counts SDL passes, and dropping a frame
     submits it. The engine has its own `TextureFormat`, `Key`,
     `MouseButton`, `GamepadButton` and `GamepadAxis`, with SDL's
     numbers as tags.
   - `Input` (`engine.input()`): keys by place, the mouse, and up to 8
     gamepads (opened as they are added), each with `is_down`,
     `was_pressed` and `was_released`; tested in
     `src/Waffle/input_tests.lilac`. `AudioEngine.start(engine)` opens
     sound through the engine.
   - All 15 pictures still match in Debug and Release, the window runs
     (Escape quits), the open world flies 800 frames with no hole in
     view, and Waffle's tests pass (30).
5. **Step 5.** Done:
   - `docs/graphics-engine/tools/engine` is Waffle: the library, the
     engine's own project, the demo and the shaders, with the guide's
     section markers, which Waffle's files carry too (the two are changed
     together). The prototype is gone from there; the guide's history
     still extracts it.
   - Every chapter is Waffle's code under Waffle's names and layout. The
     tools (`mkguide.py`, `checkguide.py`) read `src/`, `demo/src/` and
     `shaders/`, check the demo as a second project from the chapter that
     writes its manifest, and point the guide's manifests (Waffle's, with
     Lilac at `../Lilac`) at this repository. `--partial`, `--from` and
     `--to` let chapters be checked while they are written.
   - Rewritten: 1 (the project, static SDL, first light over the
     wrappers), 2 (the two layers, vectors, textures, buffers, uploads),
     3 (one file per shader: rules, reflection, the slot plan, SPIR-V
     patching, MSL renumbering, the tests), 4 (now "Loading, setting and
     running shaders": the library, `ShaderParameters`, `Recorder` and
     `DrawTargets`, pipelines, the `@layout_*` buffer check, cooking,
     reloads), 8 (`Tools`, `Buffer.write`, the stateful `Frame`,
     readbacks) and 22 (now "A game": the demo, no SDL,
     `check_public.py`, shipping one executable). The others take the new
     names, paths and calls.
   - A change from the plan: the engine object and `Input` are taught in
     chapter 15, beside the window, since `AudioEngine.start` (chapter 20)
     takes the engine. The demo's manifest and a placeholder `main` come
     in chapter 16, with its first file; chapter 22 replaces the `main`.
     Two files are shown early and again in full ("replaces the earlier
     file"): `buffer.lilac` (chapter 2, without `write`; chapter 8) and
     the first-light `src/main.lilac` (chapter 1; chapter 22).
   - The guide's code is the engine's, file for file (103 files); the
     projects at the end of every chapter pass `lilac check`.

Each stage ends with this repository's gates (for steps 2 and 3) and
Waffle's tests passing.

## Risks

- **Metal stays unrun.** The MSL renumbering is checked by reading Slang's
  output, which is as far as this machine can go. D3D12 is still unused;
  its register rules match the SPIR-V table, so a later port can reuse the
  slot plan through Slang's HLSL output or SDL_shadercross.
- **Slang's C API is the deprecated one.** Every reflection and output call
  this plan names is in `slang-deprecated.h`
  (`libraries/Slang/C/slang-deprecated.lilac`), as the prototype's calls
  already are. The current API is COM interfaces, which `lilac-bindgen`
  binds only as opaque types. Spikes S1, S2 and S5 test the parts this plan
  leans on. If Slang removes the C API, the shader compiler moves behind a
  small C shim over the COM one.
- **Pass mistakes on the SDL layer are caught at run time.** Forgetting to
  end a pass, or beginning a second one, is a Debug panic, not a compile
  error. Only `SDL.GPU`'s direct users can make these mistakes: games go
  through `Frame`, which cannot make them.

Not needed by this plan, but found while checking it: `E080` checks a
stale scoped local's reads, not its drop. A scoped local holding `ref
counter` compiles when `counter` is moved out after it, and its `@on_drop`
then runs through the dangling `ref` at the end of the scope. Nothing in
`Standard` or this plan has such a hook. The fix belongs in the ownership
pass: the drop counts as a use.

## Open questions

None. Every earlier question has been answered and its answer is part of the plan.
