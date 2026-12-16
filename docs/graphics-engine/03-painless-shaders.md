# 3. Painless shaders

The worst bugs in graphics code are the ones with no error message. You add a
`float` to a shader's parameters, forget to change the structure on the CPU
side, and every value after it is off by four bytes. You bind a buffer to
slot 2 when the shader moved it to slot 3. You forget to set one parameter and
it quietly reads as zero. The picture is just wrong, or black, and nothing
says why.

This engine has 22 shaders, and none of them, and no Lilac code either,
says where anything goes. A shader is one `.slang` file. Its declarations
go in any order and in any module it imports, and the engine works out every
binding for every backend. Lilac sets values by name, in the style of
OpenGL's `glUniform`:

```lilac
fog: ShaderParameters = tools.shader("Fog")
fog.set_float("density", 0.0009)
fog.set_vector2("camera", view.camera)
frame.read(ref fog, "color")
fog.image("output", target)
frame.dispatch(ref fog, width, height, 1)
```

There are no slot numbers, offsets or padding anywhere. If you get something
wrong, the engine tells you what, once:

```text
shader: Fog: has no `densty`; did you mean `density`? It declares: params.camera params.half_view ...
shader: Fog: `density` is a float in the shader, not a float2
shader: Fog: nothing has set `params.phase`
shader: Sprite: `instances`: the shader's field `p2` is `p1` in Lilac; the fields must have the shader's names, in its order
shader: Cascade: `output` is declared with another [format] than this texture has
```

These are found when the program first runs, not when it compiles. That's
the trade you make for not having a code generator, and in practice it costs
nothing: every shader in a frame is used in the first frame, so all these
messages appear within a second of pressing run. In exchange, adding a
parameter means adding one line to the shader and one `set`, and shaders
can be edited while the game is running. A mistake does not stop the game:
the draw or dispatch it spoils is skipped, and the message says why. Under
`lilac test` each one panics instead, so a test cannot pass over one.

All of this rests on Slang's reflection API, which tells you, for a compiled
shader, every parameter's name, type, offset and binding. This chapter turns
a file into code SDL can run. The next one loads it, sets its values and
runs it.

## What a shader looks like

A shader is a file in `shaders/`, and its name is the file's without
`.slang`. Here is the fog, with its body left out:

```slang
// Illustration: the declarations of shaders/Fog.slang.
import engine;
import rc;

struct FogParams {
    float2 camera;
    float density;
    // ...
};

ConstantBuffer<FogParams> params;
Sampler2D<float4> color;
[Linear] Sampler2D<float> sun;
[format("rgba16f")] RWTexture2D<float4> output;

[shader("compute")]
[numthreads(8, 8, 1)]
void fog(uint3 id : SV_DispatchThreadID) {
    // ...
}
```

The rules:

- **A file is one shader:** one `[shader("compute")]` entry point, or one
  `[shader("vertex")]` and one `[shader("fragment")]`. The entry points are
  found by those attributes, whatever they are called, except Metal's
  keywords `vertex`, `fragment` and `kernel`. A module with no entry point
  is a library to `import`, not a shader.
- **Declare values as you like:** a `ConstantBuffer`'s fields, nested
  structures included (`params.camera`), or loose `uniform`s. Each is set by
  its full path, or by its last name alone (`camera`) when only one value
  ends in it. Not as an entry point's `uniform` parameter, though: Slang puts
  those in push constants on Vulkan, which SDL does not use.
- **Use `Sampler2D`, not separate textures and samplers.** SDL_GPU binds them
  as a pair. The sampler is set by the declaration: nearest and clamped
  unless it says `[Linear]`, `[Repeat]` or `[Mirror]`.
- **State the format of every `RWTexture2D`**, as `[format("rgba16f")]`.
  Reflection reads it, and binding a texture of another format is refused.
- **Compute shaders read textures as `Sampler2D`s.** A read-only storage
  texture would need a different access on Metal than Slang writes.
- **No matrices.** Their layout rules differ between backends. Write them
  as `float4` rows, or better, avoid them: this engine has none, because a
  2D engine doesn't need them.
- **Don't pad.** A `float3` followed by a `float` is fine, because each is
  placed at its reflected offset.

The attributes are declared once, in a module every shader imports, so
Slang checks their spelling like any other declaration:

```slang
// file: shaders/engine.slang
// The attributes the engine reads. Every shader imports this.
//
// On a sampled texture (nearest and clamped to the edge without them):
//     [Linear] Sampler2D<float4> light;       filtered
//     [Repeat] / [Mirror]                     wrapping, or mirrored
// On a property:
//     [Default(0.5)] float strength;          used until something sets it
// On a vertex entry point:
//     [Cull("back")], [Topology("triangle_strip")]
// On a fragment entry point:
//     [Blend("alpha")], [DepthTest("less_equal")], [DepthWrite(false)]

[__AttributeUsage(_AttributeTargets.Var)]
public struct LinearAttribute {};

[__AttributeUsage(_AttributeTargets.Var)]
public struct RepeatAttribute {};

[__AttributeUsage(_AttributeTargets.Var)]
public struct MirrorAttribute {};

[__AttributeUsage(_AttributeTargets.Var)]
public struct DefaultAttribute { float value; };

[__AttributeUsage(_AttributeTargets.Function)]
public struct CullAttribute { string mode; };

[__AttributeUsage(_AttributeTargets.Function)]
public struct TopologyAttribute { string topology; };

[__AttributeUsage(_AttributeTargets.Function)]
public struct BlendAttribute { string mode; };

[__AttributeUsage(_AttributeTargets.Function)]
public struct DepthTestAttribute { string test; };

[__AttributeUsage(_AttributeTargets.Function)]
public struct DepthWriteAttribute { bool write; };
```

`[Default(x)]` is how a value gets one. Slang refuses an initializer on a
global `uniform`, and a value nothing sets and nothing defaults is a
mistake the engine reports.

## Talking about shapes

First, a vocabulary for both sides to agree on. A `ValueShape` is "float3" or
"int2", and `shape_of[T]` is the Lilac side of that at compile time. Passing
an unsuitable type to `set` is a compile error, so that part *is* caught by
the compiler.

```lilac
// file: src/Waffle/Shaders/shape.lilac
using Standard
using Waffle.Math

/// Which part of the GPU's work an entry point is.
Stage: either(Uint32) {
    Compute
    Vertex
    Fragment

    /// Its name as the messages say it.
    @format: function (self: readonly Stage, out: ref Formatter) nothing {
        match self {
            .Compute => out.write("compute")
            .Vertex => out.write("vertex")
            .Fragment => out.write("fragment")
        }
    }
}

/// A shader value's scalar type.
ScalarKind: either(Uint32) {
    Float
    Int
    Uint
}

/// What one value is to a shader: a scalar or a vector of 2 to 4. The
/// `set_*` calls check what they are given against it.
ValueShape: structure {
    kind: ScalarKind
    /// 1 for a scalar.
    components: Int

    /// The same shape.
    fits: function (self: readonly ValueShape, other: readonly ValueShape) Bool =>
        self.kind == other.kind and self.components == other.components

    /// Its size in bytes: 4 per component.
    byte_size: function (self: readonly ValueShape) Int => self.components * 4

    /// As Slang writes it: `float`, `uint3`.
    @format: function (self: readonly ValueShape, out: ref Formatter) nothing {
        match self.kind {
            .Float => out.write("float")
            .Int => out.write("int")
            .Uint => out.write("uint")
        }
        if self.components > 1 {
            out.write($"{self.components}")
        }
    }
}

/// The shader's view of the Lilac type `T`: `Float32` is a `float`,
/// `Vector3Uint` a `uint3`. Any other `T` is a compile error.
shape_of[T]: function () shape: ValueShape {
    shape = ValueShape { kind = .Float, components = 1 }
    if @is_same(T, Float32) {
        shape = ValueShape { kind = .Float, components = 1 }
    } else if @is_same(T, Vector2) {
        shape = ValueShape { kind = .Float, components = 2 }
    } else if @is_same(T, Vector3) {
        shape = ValueShape { kind = .Float, components = 3 }
    } else if @is_same(T, Vector4) {
        shape = ValueShape { kind = .Float, components = 4 }
    } else if @is_same(T, Int32) {
        shape = ValueShape { kind = .Int, components = 1 }
    } else if @is_same(T, Vector2Int) {
        shape = ValueShape { kind = .Int, components = 2 }
    } else if @is_same(T, Vector3Int) {
        shape = ValueShape { kind = .Int, components = 3 }
    } else if @is_same(T, Vector4Int) {
        shape = ValueShape { kind = .Int, components = 4 }
    } else if @is_same(T, Uint32) {
        shape = ValueShape { kind = .Uint, components = 1 }
    } else if @is_same(T, Vector2Uint) {
        shape = ValueShape { kind = .Uint, components = 2 }
    } else if @is_same(T, Vector3Uint) {
        shape = ValueShape { kind = .Uint, components = 3 }
    } else if @is_same(T, Vector4Uint) {
        shape = ValueShape { kind = .Uint, components = 4 }
    } else {
        @compile_error("this type has no shader equivalent: use Float32, Int32, Uint32 or a Waffle vector, or `set` a structure whose leaves are those")
    }
}
```

`@is_same` folds at compile time, per instance, and the arms it rules out
are never lowered, so `shape_of[Vector2]` compiles to a single assignment.
`@compile_error` only fires if it's reachable in a live instance, which makes
it the natural "this type isn't allowed" check.

The compiler collects every problem before stopping, because getting one
error per run is a slow way to fix four mistakes.

```lilac
// file: src/Waffle/Shaders/problems.lilac
using Standard
using Standard.Collections
using Standard.Io

/// What went wrong while compiling or loading a shader, all of it; then the
/// caller decides.
Problems: structure {
    items: List[String]

    new: function () Problems => Problems { items = List[String].new() }

    add: function (self, text: Format) nothing {
        self.items.add(String.new(text))
    }

    any: function (self: readonly Problems) Bool => self.items.get_count() > 0

    /// Prints each one to standard error.
    show: function (self: readonly Problems) nothing {
        i: Int = 0
        loop if i < self.items.get_count() {
            print_error_line($"shader error: {self.items.read(i)}")
            i += 1
        }
    }

    /// Every one, a line each.
    text: function (self: readonly Problems) text: String {
        text = String.join(self.items, "\n")
    }
}
```

## What reflection says

A shader's *layout* is what Lilac can set in it. A uniform buffer or a
resource is read by some stages and not others, and has a slot in each that
reads it:

```lilac
// file: src/Waffle/Shaders/layout.lilac
using Standard
using Standard.Collections

/// The slot a resource or uniform buffer has in each stage that reads it.
/// A stage that never reads it has none.
StageSlots: structure {
    compute: Optional[Int]
    vertex: Optional[Int]
    fragment: Optional[Int]

    /// Read by no stage.
    NONE: StageSlots => StageSlots { compute = .None, vertex = .None, fragment = .None }

    /// Its slot in `stage`, if that stage reads it.
    of: function (self: readonly StageSlots, stage: Stage) slot: Optional[Int] {
        slot = .None
        match stage {
            .Compute => slot = self.compute
            .Vertex => slot = self.vertex
            .Fragment => slot = self.fragment
        }
    }

    /// The same, with `slot` in `stage`.
    with: function (self: StageSlots, stage: Stage, slot: Int) slots: StageSlots {
        slots = self
        match stage {
            .Compute => slots.compute = .Some(slot)
            .Vertex => slots.vertex = .Some(slot)
            .Fragment => slots.fragment = .Some(slot)
        }
    }

    /// Whether any stage reads it.
    is_used: function (self: readonly StageSlots) Bool =>
        self.compute.is_some() or self.vertex.is_some() or self.fragment.is_some()
}
```

A `Property` is one value: a loose `uniform` or a field, at an offset in one
of the shader's uniform buffers. Slang gathers the loose `uniform`s into a
buffer of its own, `globalParams`.

```lilac
// file: src/Waffle/Shaders/layout.lilac
/// One value a shader reads from a uniform buffer: a loose `uniform`, or a
/// field of a `ConstantBuffer`, nested ones under dotted paths
/// (`params.camera`, `camera.position`).
Property: structure {
    path: String
    shape: ValueShape
    /// Which of the layout's `buffers` holds it.
    buffer: Int
    /// Its bytes' offset in that buffer.
    offset: Int
    /// 0 for one value, else the length of the array.
    count: Int
    /// The bytes between array elements.
    stride: Int
    /// What `[Default(x)]` gave, for a property nothing sets.
    default: Optional[Float32]

    /// Its last path segment: `position` of `camera.position`.
    short_name: function (self: readonly Property) String => last_segment(self.path)
}

/// A uniform buffer: a `ConstantBuffer`, or `globalParams`, where Slang
/// puts the loose `uniform`s.
UniformBuffer: structure {
    name: String
    size: Int
    /// Where its bytes start in `ShaderParameters`' copy of every buffer.
    start: Int
    slots: StageSlots
}
```

A `Resource` is a texture or a storage buffer, with its class, the four SDL
binds apart. A buffer's element is kept as a list of `Leaf`s, one per
scalar, which is what the next chapter checks a Lilac structure against.

```lilac
// file: src/Waffle/Shaders/layout.lilac
/// How a shader reads a resource. SDL binds each kind in its own slots.
ResourceClass: either(Uint32) {
    /// A `Sampler2D`, `Sampler2DArray` or `Sampler3D`: a texture with its sampler.
    Sampled
    /// A `StructuredBuffer`.
    StorageRead
    /// An `RWTexture2D` (or array, or 3D) that a compute shader writes.
    ImageWrite
    /// An `RWStructuredBuffer`.
    StorageWrite

    /// What a message calls it.
    @format: function (self: readonly ResourceClass, out: ref Formatter) nothing {
        match self {
            .Sampled => out.write("sampled texture")
            .StorageRead => out.write("storage buffer")
            .ImageWrite => out.write("written texture")
            .StorageWrite => out.write("written storage buffer")
        }
    }
}

private {
    /// How a sampled texture is filtered and addressed, from its declaration's
    /// attributes (`[Linear]`, `[Repeat]`, `[Mirror]`): nearest and clamped by
    /// default, which suits pixel art.
    SamplerSettings: structure {
        filter: SDL.GPU.Filter
        address: SDL.GPU.AddressMode

        NEAREST: SamplerSettings => SamplerSettings { filter = .Nearest, address = .ClampToEdge }

        /// A key for the engine's map of samplers.
        hash: function (self: readonly SamplerSettings) @bit64 =>
            Standard.Hash.Wyhash.hash(0x0, UnsafeSlice[Byte].new(ref self as ref unknown as ref Byte, @size_of(SamplerSettings)))
    }
}

/// One scalar of a storage buffer's element, as the shader lays it out: a
/// `float3` is three of them.
Leaf: structure {
    /// The field it belongs to, from the element's top: `axis_x.y`.
    path: String
    offset: Int
    kind: ScalarKind
}

private {
    /// A texture or storage buffer a shader declares.
    Resource: structure {
        name: String
        class: ResourceClass
        /// A texture's shape.
        kind: TextureKind
        /// A written texture's `[format("…")]`.
        format: Optional[SDL.GPU.TextureFormat]
        /// A sampled texture's filtering.
        sampler: SamplerSettings
        /// A buffer's bytes per element, and the element's scalars.
        stride: Int
        leaves: List[Leaf]
        slots: StageSlots
    }
}
```

Every name lookup goes through a `Map`. A property's full path is always a
name, and so is its last segment, unless two properties share it: then the
segment maps to `Ambiguous`, and the message lists the full paths to choose
from. A miss gets a did-you-mean by edit distance, as the compiler's own
messages do.

```lilac
// file: src/Waffle/Shaders/layout.lilac
/// What a name means in a shader.
Name: either {
    Property: Int
    Resource: Int
    /// A last path segment more than one property ends in: only their
    /// full paths name them.
    Ambiguous
}

/// Everything a shader declares that Lilac sets: its properties, its
/// resources, its uniform buffers, and the names they go by.
ShaderLayout: structure {
    properties: List[Property]
    resources: List[Resource]
    buffers: List[UniformBuffer]
    /// Every name a `set_*` or binding call may use: each property's full
    /// path, each last segment that only one property ends in, and each
    /// resource's name.
    names: Map[String, Name]
    /// The bytes of every uniform buffer together.
    uniform_bytes: Int

    /// A layout with nothing in it.
    new: function () ShaderLayout => ShaderLayout {
        properties = List[Property].new()
        resources = List[Resource].new()
        buffers = List[UniformBuffer].new()
        names = Map[String, Name].new()
        uniform_bytes = 0
    }

    /// Fills `names` from the properties and resources, and gives each
    /// buffer its `start`.
    finish: function (self) nothing {
        self.names.clear()
        start: Int = 0
        b: Int = 0
        loop if b < self.buffers.get_count() {
            self.buffers.get(b).start = start
            start += self.buffers.read(b).size
            b += 1
        }
        self.uniform_bytes = start
        i: Int = 0
        loop if i < self.properties.get_count() {
            self.names.add(self.properties.read(i).path, .Property(i))
            i += 1
        }
        i = 0
        loop if i < self.properties.get_count() {
            short: String = self.properties.read(i).short_name()
            if short != self.properties.read(i).path {
                if self.names.contains(short) {
                    self.names.add(short, .Ambiguous)
                } else {
                    self.names.add(short, .Property(i))
                }
            }
            i += 1
        }
        i = 0
        loop if i < self.resources.get_count() {
            self.names.add(self.resources.read(i).name, .Resource(i))
            i += 1
        }
    }

    /// The full paths of the properties whose last segment is `name`.
    paths_ending: function (self: readonly ShaderLayout, name: readonly String) list: String {
        list = String.new("")
        i: Int = 0
        loop if i < self.properties.get_count() {
            if self.properties.read(i).short_name() == name {
                if not list.is_empty() {
                    list.add(", ")
                }
                list.add($"`{self.properties.read(i).path}`")
            }
            i += 1
        }
    }

    /// The declared name closest to `name`, for a did-you-mean.
    closest: function (self: readonly ShaderLayout, name: readonly String) found: String else nothing {
        found = String.new("")
        best: Int = name.get_count() / 2 + 2
        i: Int = 0
        loop if i < self.properties.get_count() {
            consider(self.properties.read(i).path, name, ref found, ref best)
            consider(self.properties.read(i).short_name(), name, ref found, ref best)
            i += 1
        }
        i = 0
        loop if i < self.resources.get_count() {
            consider(self.resources.read(i).name, name, ref found, ref best)
            i += 1
        }
        if found.is_empty() {
            fail
        }
    }

    /// Every name it declares, for a message.
    list_names: function (self: readonly ShaderLayout) list: String {
        list = String.new("")
        i: Int = 0
        loop if i < self.properties.get_count() {
            list.add($" {self.properties.read(i).path}")
            i += 1
        }
        i = 0
        loop if i < self.resources.get_count() {
            list.add($" {self.resources.read(i).name}")
            i += 1
        }
    }
}

private {
    /// The text after the last `.`, or all of it.
    last_segment: function (path: readonly String) segment: String {
        segment = path
        if path.find_last(".") -> range: StringRange {
            segment = path.slice(StringRange.of(range.get_end(), path.end_index()))
        }
    }

    /// Keeps `candidate` when it is closer to `name` than `best`.
    consider: function (candidate: readonly String, name: readonly String, found: ref String, best: ref Int) nothing {
        distance: Int = edit_distance(candidate, name)
        if distance < best {
            best = distance
            found = candidate
        }
    }
}

/// Levenshtein's distance between two names, in bytes: the edits that turn
/// one into the other.
edit_distance: function (a: readonly String, b: readonly String) distance: Int {
    x: StringByteView = a.bytes()
    y: StringByteView = b.bytes()
    row: List[Int] = List[Int].new()
    j: Int = 0
    loop if j <= y.get_count() {
        row.add(j)
        j += 1
    }
    i: Int = 0
    loop if i < x.get_count() {
        previous: Int = row.read(0)
        row.get(0) = i + 1
        j = 0
        loop if j < y.get_count() {
            above: Int = row.read(j + 1)
            cost: Int = if x.get(i) == y.get(j) then 0 else 1
            best: Int = (previous + cost).min(above + 1).min(row.read(j) + 1)
            previous = above
            row.get(j + 1) = best
            j += 1
        }
        i += 1
    }
    distance = row.read(y.get_count())
}
```

A graphics shader's blending, depth and culling come from attributes on its
entry points, which is where Unity's ShaderLab keeps them too. The target
formats are not declared anywhere: the next chapter makes a pipeline the
first time a shader draws into a given set of formats.

```lilac
// file: src/Waffle/Shaders/state.lilac
using Standard
using Standard.Collections

/// How a graphics shader's colors meet what its targets hold, from the
/// fragment entry's `[Blend("…")]`.
BlendMode: either(Uint32) {
    /// Replaces it, as without the attribute.
    Opaque
    /// Over it, by the new color's alpha.
    Alpha
    /// Added to it.
    Additive
    /// Over it, with the new color already multiplied by its alpha.
    Premultiplied

    private {
        /// SDL's blend state, `None` for opaque.
        blend_state: function (self: BlendMode) state: Optional[SDL.GPU.BlendState] {
            state = .None
            match self {
                .Opaque => {}
                .Alpha => state = .Some(SDL.GPU.BlendState.ALPHA)
                .Additive => state = .Some(SDL.GPU.BlendState.ADDITIVE)
                .Premultiplied => state = .Some(SDL.GPU.BlendState.PREMULTIPLIED)
            }
        }
    }
}

private {
    /// A graphics shader's fixed state, from its entry points' attributes. A
    /// draw into a depth target tests and writes depth unless the fragment
    /// entry says otherwise.
    GraphicsState: structure {
        blend: BlendMode
        depth_test: SDL.GPU.CompareOp
        depth_write: Bool
        cull: SDL.GPU.CullMode
        topology: SDL.GPU.PrimitiveType

        /// Without attributes: opaque, depth tested `less` and written,
        /// nothing culled, triangle lists.
        DEFAULT: GraphicsState => GraphicsState {
            blend = .Opaque
            depth_test = .Less
            depth_write = true
            cull = .None
            topology = .TriangleList
        }
    }
}

/// The attributes a vertex or fragment entry may carry, read into `state`.
/// `problems` hears about a value it does not know.
read_state_attribute: function (state: ref GraphicsState, stage: Stage, name: readonly String, value: readonly String, problems: ref Problems, shader: readonly String) nothing {
    if name == "Blend" {
        expect_stage(stage, .Fragment, name, ref problems, shader)
        if value == "opaque" {
            state.blend = .Opaque
        } else if value == "alpha" {
            state.blend = .Alpha
        } else if value == "additive" {
            state.blend = .Additive
        } else if value == "premultiplied" {
            state.blend = .Premultiplied
        } else {
            problems.add($"{shader}: [Blend(\"{value}\")]: the modes are opaque, alpha, additive and premultiplied")
        }
    } else if name == "DepthTest" {
        expect_stage(stage, .Fragment, name, ref problems, shader)
        if value == "never" {
            state.depth_test = .Never
        } else if value == "less" {
            state.depth_test = .Less
        } else if value == "equal" {
            state.depth_test = .Equal
        } else if value == "less_equal" {
            state.depth_test = .LessOrEqual
        } else if value == "greater" {
            state.depth_test = .Greater
        } else if value == "not_equal" {
            state.depth_test = .NotEqual
        } else if value == "greater_equal" {
            state.depth_test = .GreaterOrEqual
        } else if value == "always" {
            state.depth_test = .Always
        } else {
            problems.add($"{shader}: [DepthTest(\"{value}\")]: the tests are never, less, equal, less_equal, greater, not_equal, greater_equal and always")
        }
    } else if name == "Cull" {
        expect_stage(stage, .Vertex, name, ref problems, shader)
        if value == "none" {
            state.cull = .None
        } else if value == "back" {
            state.cull = .Back
        } else if value == "front" {
            state.cull = .Front
        } else {
            problems.add($"{shader}: [Cull(\"{value}\")]: the modes are none, back and front")
        }
    } else if name == "Topology" {
        expect_stage(stage, .Vertex, name, ref problems, shader)
        if value == "triangle_list" {
            state.topology = .TriangleList
        } else if value == "triangle_strip" {
            state.topology = .TriangleStrip
        } else if value == "line_list" {
            state.topology = .LineList
        } else if value == "line_strip" {
            state.topology = .LineStrip
        } else if value == "point_list" {
            state.topology = .PointList
        } else {
            problems.add($"{shader}: [Topology(\"{value}\")]: the topologies are triangle_list, triangle_strip, line_list, line_strip and point_list")
        }
    }
}

private {
    expect_stage: function (stage: Stage, wanted: Stage, name: readonly String, problems: ref Problems, shader: readonly String) nothing {
        if stage != wanted {
            problems.add($"{shader}: [{name}] belongs on the {wanted} entry point, not the {stage} one")
        }
    }
}
```

## What a compile produces

Every shader is compiled for both of the engine's targets, SPIR-V and
Metal, so the cooked files of chapter 4 run on either. Each entry point's
code comes with the counts SDL must be told when it makes the shader.

```lilac
// file: src/Waffle/Shaders/target.lilac
using Standard
using Standard.Collections

/// What a shader is compiled to: SPIR-V for Vulkan, Metal Shading
/// Language for Apple's GPUs. Every shader is compiled for both, so the
/// cooked files run on either.
ShaderTarget: either(Uint32) {
    Spirv
    Metal

    private {
        /// The SDL shader format of this target's code.
        format: function (self: ShaderTarget) SDL.GPU.ShaderFormat =>
            if self == .Metal then SDL.GPU.ShaderFormat.MSL else SDL.GPU.ShaderFormat.SPIRV
    }

    private {
        /// What Slang compiles to.
        slang_target: function (self: ShaderTarget) Slang.CompileTarget =>
            if self == .Metal then Slang.CompileTarget.Metal else Slang.CompileTarget.Spirv
    }

    /// Slang's profile. SPIR-V 1.4 and later list every global a stage
    /// reads in its `OpEntryPoint`, which says what each stage binds.
    profile: function (self: ShaderTarget) @byte_buffer => if self == .Metal then "metal" else "spirv_1_5"

    private {
        /// The target a device runs: Metal where it takes MSL, else SPIR-V.
        of_device: function (device: readonly SDL.GPU.Device) ShaderTarget =>
            if device.shader_formats().contains(SDL.GPU.ShaderFormat.MSL) then ShaderTarget.Metal else ShaderTarget.Spirv
    }

    @format: function (self: readonly ShaderTarget, out: ref Formatter) nothing {
        match self {
            .Spirv => out.write("SPIR-V")
            .Metal => out.write("Metal")
        }
    }
}

/// One entry point's code for one target, and the counts SDL is told.
StageCode: structure {
    stage: Stage
    /// The name SDL is given: SPIR-V's is always `main`.
    entry: String
    code: List[Byte]
    /// Sampled textures.
    samplers: Int
    /// Read-only storage buffers.
    storage_buffers: Int
    /// A compute shader's written textures.
    images: Int
    /// A compute shader's written storage buffers.
    writes: Int
    uniform_buffers: Int
    /// A compute shader's thread group size.
    threads: ThreadCount
}

/// A compute shader's threads per group, per axis.
ThreadCount: structure {
    x: Int
    y: Int
    z: Int

    /// The group of one thread, which a graphics stage has.
    ONE: ThreadCount => ThreadCount { x = 1, y = 1, z = 1 }

    /// The groups that cover `size` threads along each axis.
    groups_for: function (self: readonly ThreadCount, width: Int, height: Int, depth: Int) groups: ThreadCount {
        groups = ThreadCount {
            x = (width + self.x - 1) / self.x
            y = (height + self.y - 1) / self.y
            z = (depth + self.z - 1) / self.z
        }
    }
}

/// A shader compiled for one target: its stages' code, its layout and its
/// graphics state.
TargetCode: structure {
    target: ShaderTarget
    stages: List[StageCode]
    layout: ShaderLayout
    state: GraphicsState

    /// Whether it is a compute shader (one stage) or a graphics one (two).
    is_compute: function (self: readonly TargetCode) Bool => self.stages.read(0).stage == .Compute
}

/// One file's compile: the shader for every target, and the files the
/// compile read, which hot reload watches.
CompiledShader: structure {
    name: String
    targets: List[TargetCode]
    dependencies: List[String]

    /// The code for `target`; panics when it was not compiled for it.
    for_target: function (self: readonly CompiledShader, target: ShaderTarget) code: readonly TargetCode {
        i: Int = 0
        loop if i < self.targets.get_count() {
            if self.targets.read(i).target == target {
                code = ref self.targets.read(i)
                return
            }
            i += 1
        }
        @panic($"{self.name} has no {target} code: cook the shaders again")
    }
}
```

## Asking Slang

`Slang`'s wrappers (`libraries/Slang`) are the only Slang this engine
names. A `CompileRequest` is move-only, and its reflection is a set of
scoped structures that borrow it, so a reflection outliving its request
does not compile.

```lilac
// file: src/Waffle/Shaders/compile.lilac
using Standard
using Standard.Collections
using Standard.Io

// Compiling a shader (Debug builds only; Release reads the cooked files):
//
// 1. Compile `shaders/<name>.slang` once per target, naming no entry point:
//    Slang finds the `[shader("…")]` ones.
// 2. Reflect: every property (loose `uniform`s and `ConstantBuffer` fields,
//    nested ones under dotted paths), every resource, their attributes.
// 3. Read from each stage's own code what that stage binds: SPIR-V's
//    `OpEntryPoint` interface, MSL's entry signature.
// 4. Give each stage's bindings SDL's slots, class by class in reflection
//    order, and rewrite the code to match. The author never thinks about
//    bindings, and declarations go in any order.

/// What one of Slang's binding numbers belongs to.
Owner: either {
    Buffer: Int
    Resource: Int
}

/// Where Slang put one uniform buffer or resource: SPIR-V's set and
/// binding, and Metal's numbers per kind.
SlangPlace: structure {
    owner: Owner
    set: Int
    binding: Int
    texture: Optional[Int]
    sampler: Optional[Int]
    buffer: Optional[Int]
}

/// An entry point Slang found.
EntryInfo: structure {
    index: Int
    stage: Stage
    name: String
    threads: ThreadCount
}

/// How many of each kind of slot one stage binds.
SlotCounts: structure {
    uniforms: Int
    samplers: Int
    storage_buffers: Int
    images: Int
    writes: Int
}
```

A compile names no entry point. Slang finds the `[shader]` ones itself, and
gives each one's code. The SPIR-V compile is also the one whose warnings
are shown and whose dependency list is kept, since every target reads the
same files.

```lilac
// file: src/Waffle/Shaders/compile.lilac
private {
    /// Compiles `shaders/<name>.slang`, or `text` when it is given, for every
    /// target. `problems` says what went wrong; the result means nothing when
    /// it has any.
    compile_shader: function (session: readonly Slang.GlobalSession, name: readonly String, text: Optional[String], problems: ref Problems) shader: CompiledShader {
        shader = CompiledShader { name = name, targets = List[TargetCode].new(), dependencies = List[String].new() }
        spirv: TargetCode = compile_target(session, name, text, .Spirv, ref shader.dependencies, ref problems) else {
            return
        }
        shader.targets.add(spirv)
        metal: TargetCode = compile_target(session, name, text, .Metal, ref shader.dependencies, ref problems) else {
            return
        }
        shader.targets.add(metal)
    }
}

private {
    /// Compiles `shaders/<name>.slang`, or `text`, for one target.
    compile_target: function (
        session: readonly Slang.GlobalSession,
        name: readonly String,
        text: readonly Optional[String],
        target: ShaderTarget,
        dependencies: ref List[String],
        problems: ref Problems
    ) code: TargetCode else nothing {
        base: Slang.CompileInfo = Slang.CompileInfo.new(target.slang_target(), target.profile()).with_search_path("shaders")
        info: Slang.CompileInfo = base.with_source_file($"shaders/{name}.slang")
        if text.read() -> source: readonly String {
            info = base.with_source_text($"{name}.slang", source)
        }
        request: Slang.CompileRequest = Slang.CompileRequest.compile(session, info) else -> error: Slang.CompileError {
            problems.add($"{name} did not compile:\n{error.message}")
            fail
        }
        if target == .Spirv {
            // The same warnings come from every target: show them once.
            warnings: String = request.diagnostics()
            if not warnings.is_empty() {
                print_error($"{warnings}")
            }
            dependencies = request.dependencies()
        }
        reflection: Slang.Reflection = request.reflection()
        state: GraphicsState = GraphicsState.DEFAULT
        entries: List[EntryInfo] = read_entries(reflection, name, ref state, ref problems) else {
            fail
        }
        layout: ShaderLayout = ShaderLayout.new()
        places: List[SlangPlace] = List[SlangPlace].new()
        read_parameters(reflection, target, ref layout, ref places, ref problems, name)
        if problems.any() {
            fail
        }
        stages: List[StageCode] = List[StageCode].new()
        e: Int = 0
        loop if e < entries.get_count() {
            one: StageCode = stage_code(request, entries.read(e), target, ref layout, places, ref problems, name) else {
                fail
            }
            stages.add(one)
            e += 1
        }
        layout.finish()
        code = TargetCode { target = target, stages = stages, layout = layout, state = state }
    }
}
```

The entry points come first. Anything but one compute entry, or one vertex
and one fragment, is an error that names what was found, and a vertex or
fragment entry's attributes fill in the graphics state.

```lilac
// file: src/Waffle/Shaders/compile.lilac
private {

    /// The entry points, vertex before fragment, and the graphics state
    /// their attributes give. One compute entry, or one vertex and one
    /// fragment entry; anything else fails, naming what was found.
    read_entries: function (reflection: Slang.Reflection, shader: readonly String, state: ref GraphicsState, problems: ref Problems) entries: List[EntryInfo] else nothing {
        entries = List[EntryInfo].new()
        found: String = String.new("")
        computes: Int = 0
        vertices: Int = 0
        fragments: Int = 0
        i: Int = 0
        loop if i < reflection.entry_point_count() {
            point: Slang.EntryPoint = reflection.entry_point(i)
            name: String = point.name()
            if not found.is_empty() {
                found.add(", ")
            }
            found.add($"`{name}` ({slang_stage_name(point.stage())})")
            if name == "vertex" or name == "fragment" or name == "kernel" {
                problems.add($"{shader}: an entry point may not be called `{name}`, a Metal keyword: rename it")
            }
            check_entry_parameters(point, shader, ref problems)
            stage: Stage = .Compute
            known: Bool = true
            match point.stage() {
                .Compute => {
                    stage = .Compute
                    computes += 1
                }
                .Vertex => {
                    stage = .Vertex
                    vertices += 1
                }
                .Fragment => {
                    stage = .Fragment
                    fragments += 1
                }
            } else {
                known = false
            }
            if not known {
                problems.add($"{shader}: `{name}` is a kind of shader the engine does not run; it runs compute, vertex and fragment shaders")
            } else {
                size: Slang.ThreadGroupSize = point.thread_group_size()
                one: EntryInfo = EntryInfo { index = i, stage = stage, name = name, threads = ThreadCount { x = size.x, y = size.y, z = size.z } }
                if stage == .Fragment {
                    entries.add(one)
                } else {
                    entries.insert(0, one)
                }
                if stage != .Compute {
                    read_attributes(point, stage, ref state, ref problems, shader)
                }
            }
            i += 1
        }
        is_compute: Bool = computes == 1 and vertices == 0 and fragments == 0
        is_graphics: Bool = computes == 0 and vertices == 1 and fragments == 1
        if not is_compute and not is_graphics {
            if found.is_empty() {
                found = String.new("none")
            }
            problems.add($"{shader}: a shader is one [shader(\"compute\")] entry point, or one [shader(\"vertex\")] and one [shader(\"fragment\")]; found {found}")
        }
        if problems.any() {
            fail
        }
    }

    slang_stage_name: function (stage: Slang.Stage) name: @byte_buffer {
        name = "another kind"
        match stage {
            .Compute => name = "compute"
            .Vertex => name = "vertex"
            .Fragment => name = "fragment"
        }
    }

    /// An entry point's `uniform` parameter lands in push constants on
    /// Vulkan, which SDL does not use.
    check_entry_parameters: function (point: Slang.EntryPoint, shader: readonly String, problems: ref Problems) nothing {
        j: Int = 0
        loop if j < point.parameter_count() {
            parameter: Slang.VariableLayout = point.parameter(j)
            if parameter.type_layout().category() == .Uniform {
                problems.add($"{shader}: `{point.name()}` takes `{parameter.variable().name()}` as a uniform parameter; declare it as a global `uniform` instead")
            }
            j += 1
        }
    }

    read_attributes: function (point: Slang.EntryPoint, stage: Stage, state: ref GraphicsState, problems: ref Problems, shader: readonly String) nothing {
        a: Int = 0
        loop if a < point.attribute_count() {
            attribute: Slang.UserAttribute = point.attribute(a)
            name: String = attribute.name()
            if name == "DepthWrite" {
                if stage != .Fragment {
                    problems.add($"{shader}: [DepthWrite] belongs on the fragment entry point")
                }
                value: Int = attribute.argument_int(0) else {
                    problems.add($"{shader}: [DepthWrite] takes true or false")
                    a += 1
                    continue
                }
                state.depth_write = value != 0
            } else if attribute.argument_count() > 0 {
                value: String = attribute.argument_string(0) else {
                    a += 1
                    continue
                }
                read_state_attribute(ref state, stage, name, value, ref problems, shader)
            }
            a += 1
        }
    }
```

Then every global parameter. A `ConstantBuffer` is a uniform buffer whose
fields are properties, under dotted names. A loose `uniform` is a property
of `globalParams`. A resource is classified by its shape and access.

```lilac
// file: src/Waffle/Shaders/compile.lilac
    /// Every global parameter: uniform buffers with their properties, and
    /// resources, each with Slang's place for it.
    read_parameters: function (
        reflection: Slang.Reflection,
        target: ShaderTarget,
        layout: ref ShaderLayout,
        places: ref List[SlangPlace],
        problems: ref Problems,
        shader: readonly String
    ) nothing {
        if reflection.global_uniform_size() > 0 {
            // Slang gathers the loose `uniform`s into one buffer of its own.
            layout.buffers.add(UniformBuffer { name = String.new("globalParams"), size = reflection.global_uniform_size(), start = 0, slots = StageSlots.NONE })
            binding: Int = reflection.global_uniform_binding()
            places.add(SlangPlace {
                owner = .Buffer(0)
                set = 0
                binding = binding
                texture = .None
                sampler = .None
                buffer = if target == .Metal then .Some(binding) else .None
            })
        }
        p: Int = 0
        loop if p < reflection.parameter_count() {
            parameter: Slang.VariableLayout = reflection.parameter(p)
            variable: Slang.Variable = parameter.variable()
            name: String = variable.name()
            type_layout: Slang.TypeLayout = parameter.type_layout()
            kind: Slang.TypeKind = type_layout.kind()
            if kind == .ConstantBuffer {
                element: Slang.TypeLayout = type_layout.element_type_layout()
                index: Int = layout.buffers.get_count()
                layout.buffers.add(UniformBuffer { name = name, size = element.size(.Uniform), start = 0, slots = StageSlots.NONE })
                add_fields(element, $"{name}.", 0, index, ref layout.properties, ref problems, shader)
                places.add(place_of(parameter, target, .Buffer(index)))
            } else if kind == .Resource {
                if read_resource(parameter, name, ref problems, shader) -> resource: Resource {
                    index: Int = layout.resources.get_count()
                    is_image: Bool = resource.class == .ImageWrite
                    layout.resources.add(resource)
                    places.add(place_of_resource(parameter, target, index, is_image))
                }
            } else if kind == .Scalar or kind == .Vector or kind == .Structure or kind == .Array or kind == .Matrix {
                // A loose `uniform`, in the global buffer at `globalParams`.
                add_value(type_layout, variable, name, parameter.offset(.Uniform), 0, ref layout.properties, ref problems, shader)
            } else if kind == .SamplerState {
                problems.add($"{shader}: `{name}` is a sampler alone; SDL binds a texture and its sampler together, so declare a Sampler2D and filter it with [Linear]")
            } else {
                problems.add($"{shader}: `{name}` cannot be bound: declare ConstantBuffers, uniforms, Sampler2Ds, StructuredBuffers, RWTexture2Ds and RWStructuredBuffers")
            }
            p += 1
        }
    }

    /// The properties under a structure, its fields' paths after `prefix`.
    add_fields: function (layout: Slang.TypeLayout, prefix: readonly String, base: Int, buffer: Int, properties: ref List[Property], problems: ref Problems, shader: readonly String) nothing {
        i: Int = 0
        loop if i < layout.field_count() {
            field: Slang.VariableLayout = layout.field(i)
            variable: Slang.Variable = field.variable()
            add_value(field.type_layout(), variable, $"{prefix}{variable.name()}", base + field.offset(.Uniform), buffer, ref properties, ref problems, shader)
            i += 1
        }
    }

    /// The property at `path`, or each of a structure's fields.
    add_value: function (
        layout: Slang.TypeLayout,
        variable: Slang.Variable,
        path: String,
        offset: Int,
        buffer: Int,
        properties: ref List[Property],
        problems: ref Problems,
        shader: readonly String
    ) nothing {
        type: Slang.Type = layout.type()
        kind: Slang.TypeKind = type.kind()
        if kind == .Structure {
            add_fields(layout, $"{path}.", offset, buffer, ref properties, ref problems, shader)
        } else if kind == .Scalar or kind == .Vector {
            properties.add(Property {
                path = path
                shape = value_shape(type, path, ref problems, shader)
                buffer = buffer
                offset = offset
                count = 0
                stride = 0
                default = default_of(variable)
            })
        } else if kind == .Array {
            element: Slang.TypeLayout = layout.element_type_layout()
            element_kind: Slang.TypeKind = element.type().kind()
            if element_kind == .Scalar or element_kind == .Vector {
                properties.add(Property {
                    path = path
                    shape = value_shape(element.type(), path, ref problems, shader)
                    buffer = buffer
                    offset = offset
                    count = type.element_count()
                    stride = layout.element_stride(.Uniform)
                    default = default_of(variable)
                })
            } else {
                problems.add($"{shader}: `{path}`: an array of structures belongs in a StructuredBuffer")
            }
        } else {
            problems.add($"{shader}: `{path}`: Lilac cannot set this type; write matrices as float4 rows")
        }
    }

    value_shape: function (type: Slang.Type, path: readonly String, problems: ref Problems, shader: readonly String) shape: ValueShape {
        scalar: Slang.ScalarType = type.scalar_type()
        components: Int = 1
        if type.kind() == .Vector {
            components = type.element_count()
            scalar = type.element_type().scalar_type()
        }
        shape = ValueShape { kind = .Float, components = components }
        if scalar == .Int32 {
            shape.kind = .Int
        } else if scalar == .Uint32 {
            shape.kind = .Uint
        } else if scalar != .Float32 {
            problems.add($"{shader}: `{path}`: only 32-bit float, int and uint values can be set from Lilac")
        }
    }

    /// The `[Default(x)]` of a declaration.
    default_of: function (variable: Slang.Variable) value: Optional[Float32] {
        value = .None
        if variable.find_attribute("Default") -> attribute: Slang.UserAttribute {
            if attribute.argument_float(0) -> number: Float32 {
                value = .Some(number)
            }
        }
    }
```

```lilac
// file: src/Waffle/Shaders/compile.lilac
    read_resource: function (parameter: Slang.VariableLayout, name: readonly String, problems: ref Problems, shader: readonly String) resource: Resource else nothing {
        layout: Slang.TypeLayout = parameter.type_layout()
        type: Slang.Type = layout.type()
        shape: Slang.ResourceShape = type.resource_shape()
        writes: Bool = type.resource_access() == .ReadWrite
        resource = Resource {
            name = name
            class = .Sampled
            kind = .Flat
            format = .None
            sampler = SamplerSettings.NEAREST
            stride = 0
            leaves = List[Leaf].new()
            slots = StageSlots.NONE
        }
        if shape == .StructuredBuffer {
            resource.class = if writes then .StorageWrite else .StorageRead
            element: Slang.TypeLayout = layout.element_type_layout()
            resource.stride = element.stride(.Uniform)
            add_leaves(element, String.new(""), 0, ref resource.leaves, ref problems, shader, name)
        } else if shape == .Texture2D or shape == .Texture3D {
            if shape == .Texture3D {
                resource.kind = .Volume
            } else if type.is_array_resource() {
                resource.kind = .Layers
            }
            if writes {
                resource.class = .ImageWrite
                resource.format = texture_format_of(parameter.image_format(), name, ref problems, shader)
            } else if type.is_combined() {
                resource.class = .Sampled
                resource.sampler = sampler_of(parameter.variable())
            } else {
                problems.add($"{shader}: `{name}`: SDL binds a texture and its sampler together, so declare it as a Sampler2D")
                fail
            }
        } else {
            problems.add($"{shader}: `{name}`: only 2D, 2D array and 3D textures and structured buffers are supported")
            fail
        }
    }

    /// The scalars of a buffer's element, `prefix` naming where they are.
    add_leaves: function (layout: Slang.TypeLayout, prefix: String, base: Int, leaves: ref List[Leaf], problems: ref Problems, shader: readonly String, buffer: readonly String) nothing {
        type: Slang.Type = layout.type()
        kind: Slang.TypeKind = type.kind()
        if kind == .Structure {
            i: Int = 0
            loop if i < layout.field_count() {
                field: Slang.VariableLayout = layout.field(i)
                path: String = if prefix.is_empty() then field.variable().name() else $"{prefix}.{field.variable().name()}"
                add_leaves(field.type_layout(), path, base + field.offset(.Uniform), ref leaves, ref problems, shader, buffer)
                i += 1
            }
        } else if kind == .Scalar {
            leaves.add(Leaf { path = prefix, offset = base, kind = scalar_kind(type.scalar_type(), buffer, ref problems, shader) })
        } else if kind == .Vector {
            scalar: ScalarKind = scalar_kind(type.element_type().scalar_type(), buffer, ref problems, shader)
            c: Int = 0
            loop if c < type.element_count() {
                leaves.add(Leaf { path = $"{prefix}[{c}]", offset = base + c * 4, kind = scalar })
                c += 1
            }
        } else if kind == .Array {
            element: Slang.TypeLayout = layout.element_type_layout()
            stride: Int = layout.element_stride(.Uniform)
            e: Int = 0
            loop if e < type.element_count() {
                add_leaves(element, $"{prefix}[{e}]", base + e * stride, ref leaves, ref problems, shader, buffer)
                e += 1
            }
        } else {
            problems.add($"{shader}: `{buffer}`: its element holds `{prefix}`, which Lilac cannot lay out; write matrices as float4 rows")
        }
    }

    scalar_kind: function (scalar: Slang.ScalarType, buffer: readonly String, problems: ref Problems, shader: readonly String) kind: ScalarKind {
        kind = .Float
        if scalar == .Int32 {
            kind = .Int
        } else if scalar == .Uint32 {
            kind = .Uint
        } else if scalar != .Float32 {
            problems.add($"{shader}: `{buffer}`: only 32-bit float, int and uint fields can be read from Lilac")
        }
    }

    /// The SDL format of a written texture's `[format("…")]`.
    /// A written texture's format; none for one that states none, which
    /// takes any (only the engine's own error shader does).
    texture_format_of: function (format: Slang.ImageFormat, name: readonly String, problems: ref Problems, shader: readonly String) sdl: Optional[SDL.GPU.TextureFormat] {
        sdl = .None
        match format {
            .Unknown => sdl = .None
            .Rgba16f => sdl = .Some(.Rgba16Float)
            .Rgba32f => sdl = .Some(.Rgba32Float)
            .Rg32f => sdl = .Some(.Rg32Float)
            .R32f => sdl = .Some(.R32Float)
            .Rgba8 => sdl = .Some(.Rgba8Unorm)
        } else {
            problems.add($"{shader}: `{name}`: SDL's storage formats are rgba8, rgba16f, r32f, rg32f and rgba32f")
        }
    }

    /// A sampled texture's filtering, from `[Linear]`, `[Repeat]` and `[Mirror]`.
    sampler_of: function (variable: Slang.Variable) settings: SamplerSettings {
        settings = SamplerSettings.NEAREST
        if variable.find_attribute("Linear") -> found: Slang.UserAttribute {
            settings.filter = .Linear
        }
        if variable.find_attribute("Repeat") -> found: Slang.UserAttribute {
            settings.address = .Repeat
        }
        if variable.find_attribute("Mirror") -> found: Slang.UserAttribute {
            settings.address = .MirrorRepeat
        }
    }
```

Each parameter also has a *place*: where Slang put it. On SPIR-V that is a
descriptor set and binding. On Metal it is a number per kind of binding
(texture, sampler, buffer), and a written texture counts as a texture and a
written buffer as a buffer, since Metal has no separate kind for them.

```lilac
// file: src/Waffle/Shaders/compile.lilac
    place_of: function (parameter: Slang.VariableLayout, target: ShaderTarget, owner: Owner) place: SlangPlace {
        place = SlangPlace {
            owner = owner
            set = parameter.binding_space()
            binding = parameter.binding_index()
            texture = .None
            sampler = .None
            buffer = .None
        }
        if target == .Metal {
            layout: Slang.TypeLayout = parameter.type_layout()
            i: Int = 0
            loop if i < layout.category_count() {
                category: Slang.ParameterCategory = layout.category_at(i)
                if category == .ShaderResource {
                    place.texture = .Some(parameter.offset(category))
                } else if category == .SamplerState {
                    place.sampler = .Some(parameter.offset(category))
                } else if category == .ConstantBuffer {
                    place.buffer = .Some(parameter.offset(category))
                }
                i += 1
            }
        }
    }

    place_of_resource: function (parameter: Slang.VariableLayout, target: ShaderTarget, index: Int, is_image: Bool) place: SlangPlace {
        place = place_of(parameter, target, .Resource(index))
        if target == .Metal {
            // Metal has no unordered-access kind: a written texture is a
            // texture and a written buffer a buffer.
            layout: Slang.TypeLayout = parameter.type_layout()
            i: Int = 0
            loop if i < layout.category_count() {
                category: Slang.ParameterCategory = layout.category_at(i)
                if category == .UnorderedAccess {
                    if is_image {
                        place.texture = .Some(parameter.offset(category))
                    } else {
                        place.buffer = .Some(parameter.offset(category))
                    }
                }
                i += 1
            }
        }
    }
```

## Where SDL_GPU wants things

Here's the awkward part. SDL_GPU doesn't let you choose descriptor sets or
numbers. Each kind of resource has a fixed home in each stage:

| Stage | SPIR-V (set: what) | MSL |
| --- | --- | --- |
| Compute | 0: sampled textures, then read-only storage buffers. 1: written textures, then written buffers. 2: uniform buffers | `[[texture]]`: sampled, then written textures. `[[buffer]]`: uniform, read-only storage, then written buffers |
| Vertex | 0: sampled textures, then storage buffers. 1: uniform buffers | `[[texture]]` and `[[sampler]]`: the sampled textures. `[[buffer]]`: uniform then storage buffers |
| Fragment | 2: as the vertex stage's set 0. 3: uniform buffers | As the vertex stage |

Slang, meanwhile, numbers parameters in declaration order. The usual fix is
to write `[[vk::binding(3, 2)]]` on every parameter of every shader, and
it's precisely the kind of hand-kept number this chapter is trying to get rid
of. The alternative is cheap once you have reflection: you know what each
parameter is, so you know where it has to go. So compile, then rewrite the
numbers in the code.

A stage binds only what it uses, so first find that out from the stage's
own code. In SPIR-V 1.4 and later, an entry point's `OpEntryPoint`
instruction lists every global the stage uses. In MSL, Slang writes every
binding into the entry function's signature. Then plan the slots, class by
class in reflection's order, and give each binding its new number.

```lilac
// file: src/Waffle/Shaders/compile.lilac
    /// One entry point's code, its bindings moved to SDL's slots.
    stage_code: function (
        request: readonly Slang.CompileRequest,
        entry: readonly EntryInfo,
        target: ShaderTarget,
        layout: ref ShaderLayout,
        places: readonly List[SlangPlace],
        problems: ref Problems,
        shader: readonly String
    ) result: StageCode else nothing {
        code: List[Byte] = request.entry_point_code(entry.index) else -> error: Slang.CompileError {
            problems.add($"{shader}: {error.message}")
            fail
        }
        where: String = $"{shader}: the {entry.stage} entry point `{entry.name}`"
        entry_name: String = String.new("main")
        counts: SlotCounts = SlotCounts { uniforms = 0, samplers = 0, storage_buffers = 0, images = 0, writes = 0 }
        if target == .Spirv {
            words: List[Uint32] = spirv_words(code)
            found: List[SpirvBinding] = spirv_bindings(words) else -> problem: String {
                problems.add($"{where}: {problem}")
                fail
            }
            owners: List[Int] = List[Int].new()
            used: List[Bool] = unused(places.get_count())
            b: Int = 0
            loop if b < found.get_count() {
                at: Int = spirv_place(places, found.read(b)) else {
                    problems.add($"{where}: binds set {found.read(b).set} binding {found.read(b).binding}, which no declaration has: an engine error")
                    fail
                }
                owners.add(at)
                used.get(at) = true
                b += 1
            }
            counts = plan_slots(entry.stage, ref layout, places, used)
            taken: List[Int] = List[Int].new()
            b = 0
            loop if b < found.get_count() {
                set: Int = 0
                binding: Int = 0
                spirv_slot(entry.stage, layout, places.read(owners.read(b)), counts, ref set, ref binding)
                key: Int = set * 65536 + binding
                if contains(taken, key) {
                    problems.add($"{where}: two bindings both landed at set {set} binding {binding}: an engine error")
                    fail
                }
                taken.add(key)
                patch_spirv_binding(ref words, found.read(b), set, binding)
                b += 1
            }
            code = spirv_bytes(words)
        } else {
            msl: MslEntry = msl_entry(code, entry.stage) else -> problem: String {
                problems.add($"{where}: {problem}")
                fail
            }
            entry_name = msl.name
            owners: List[Int] = List[Int].new()
            used: List[Bool] = unused(places.get_count())
            b: Int = 0
            loop if b < msl.bindings.get_count() {
                one: readonly MslBinding = ref msl.bindings.read(b)
                at: Int = metal_place(places, one) else {
                    problems.add($"{where}: binds [[{one.kind}({one.number})]], which no declaration has: an engine error")
                    fail
                }
                owners.add(at)
                used.get(at) = true
                b += 1
            }
            counts = plan_slots(entry.stage, ref layout, places, used)
            numbers: List[Int] = List[Int].new()
            b = 0
            loop if b < msl.bindings.get_count() {
                one: readonly MslBinding = ref msl.bindings.read(b)
                number: Int = metal_slot(one.kind, entry.stage, layout, places.read(owners.read(b)), counts) else {
                    problems.add($"{where}: [[{one.kind}({one.number})]] binds a declaration of another kind: an engine error")
                    fail
                }
                numbers.add(number)
                b += 1
            }
            check_metal_numbers(msl.bindings, numbers, where, ref problems)
            if problems.any() {
                fail
            }
            code = renumber_msl(code, msl.bindings, numbers)
        }
        result = StageCode {
            stage = entry.stage
            entry = entry_name
            code = code
            samplers = counts.samplers
            storage_buffers = counts.storage_buffers
            images = counts.images
            writes = counts.writes
            uniform_buffers = counts.uniforms
            threads = if entry.stage == .Compute then entry.threads else ThreadCount.ONE
        }
    }

    unused: function (count: Int) flags: List[Bool] {
        flags = List[Bool].new()
        i: Int = 0
        loop if i < count {
            flags.add(false)
            i += 1
        }
    }

    contains: function (list: readonly List[Int], value: Int) found: Bool {
        found = false
        i: Int = 0
        loop if i < list.get_count() {
            if list.read(i) == value {
                found = true
                return
            }
            i += 1
        }
    }

    spirv_place: function (places: readonly List[SlangPlace], found: readonly SpirvBinding) index: Int else nothing {
        index = 0
        loop if index < places.get_count() {
            if places.read(index).set == found.set and places.read(index).binding == found.binding {
                return
            }
            index += 1
        }
        fail
    }

    metal_place: function (places: readonly List[SlangPlace], found: readonly MslBinding) index: Int else nothing {
        index = 0
        loop if index < places.get_count() {
            place: readonly SlangPlace = ref places.read(index)
            number: Optional[Int] = .None
            match found.kind {
                .Texture => number = place.texture
                .Sampler => number = place.sampler
                .Buffer => number = place.buffer
            }
            if number.read() -> n: readonly Int {
                if n == found.number {
                    return
                }
            }
            index += 1
        }
        fail
    }
```

`plan_slots` is where the table above becomes code. A resource that both
stages of a graphics shader read gets a slot in each, so the vertex stage
may bind `camera` at set 1 and the fragment stage at set 3, and
`ShaderParameters` pushes the same bytes to both.

```lilac
// file: src/Waffle/Shaders/compile.lilac
    /// Gives every uniform buffer and resource `stage` binds its slot, class
    /// by class, in reflection's order (the loose `uniform`s' buffer first).
    plan_slots: function (stage: Stage, layout: ref ShaderLayout, places: readonly List[SlangPlace], used: readonly List[Bool]) counts: SlotCounts {
        counts = SlotCounts { uniforms = 0, samplers = 0, storage_buffers = 0, images = 0, writes = 0 }
        b: Int = 0
        loop if b < layout.buffers.get_count() {
            if owner_used(places, used, .Buffer(b)) {
                slots: StageSlots = layout.buffers.read(b).slots
                layout.buffers.get(b).slots = slots.with(stage, counts.uniforms)
                counts.uniforms += 1
            }
            b += 1
        }
        r: Int = 0
        loop if r < layout.resources.get_count() {
            if owner_used(places, used, .Resource(r)) {
                resource: ref Resource = ref layout.resources.get(r)
                slot: Int = 0
                match resource.class {
                    .Sampled => {
                        slot = counts.samplers
                        counts.samplers += 1
                    }
                    .StorageRead => {
                        slot = counts.storage_buffers
                        counts.storage_buffers += 1
                    }
                    .ImageWrite => {
                        slot = counts.images
                        counts.images += 1
                    }
                    .StorageWrite => {
                        slot = counts.writes
                        counts.writes += 1
                    }
                }
                slots: StageSlots = resource.slots
                resource.slots = slots.with(stage, slot)
            }
            r += 1
        }
    }

    owner_used: function (places: readonly List[SlangPlace], used: readonly List[Bool], owner: Owner) found: Bool {
        found = false
        i: Int = 0
        loop if i < places.get_count() {
            if used.read(i) and places.read(i).owner == owner {
                found = true
                return
            }
            i += 1
        }
    }

    /// SDL's SPIR-V set and binding for `place` in `stage`.
    spirv_slot: function (stage: Stage, layout: readonly ShaderLayout, place: readonly SlangPlace, counts: SlotCounts, set: ref Int, binding: ref Int) nothing {
        uniform_set: Int = 2
        resource_set: Int = 0
        match stage {
            .Compute => {
                uniform_set = 2
                resource_set = 0
            }
            .Vertex => {
                uniform_set = 1
                resource_set = 0
            }
            .Fragment => {
                uniform_set = 3
                resource_set = 2
            }
        }
        match place.owner {
            .Buffer -> b: Int => {
                set = uniform_set
                binding = slot_in(layout.buffers.read(b).slots, stage)
            }
            .Resource -> r: Int => {
                resource: readonly Resource = ref layout.resources.read(r)
                slot: Int = slot_in(resource.slots, stage)
                match resource.class {
                    .Sampled => {
                        set = resource_set
                        binding = slot
                    }
                    .StorageRead => {
                        set = resource_set
                        binding = counts.samplers + slot
                    }
                    .ImageWrite => {
                        set = 1
                        binding = slot
                    }
                    .StorageWrite => {
                        set = 1
                        binding = counts.images + slot
                    }
                }
            }
        }
    }

    /// SDL's Metal number for a binding of `kind` to `place` in `stage`.
    metal_slot: function (kind: MslKind, stage: Stage, layout: readonly ShaderLayout, place: readonly SlangPlace, counts: SlotCounts) number: Int else nothing {
        number = 0
        match place.owner {
            .Buffer -> b: Int => {
                if kind != .Buffer {
                    fail
                }
                number = slot_in(layout.buffers.read(b).slots, stage)
            }
            .Resource -> r: Int => {
                resource: readonly Resource = ref layout.resources.read(r)
                slot: Int = slot_in(resource.slots, stage)
                match resource.class {
                    .Sampled => {
                        if kind == .Buffer {
                            fail
                        }
                        number = slot
                    }
                    .ImageWrite => {
                        if kind != .Texture {
                            fail
                        }
                        number = counts.samplers + slot
                    }
                    .StorageRead => {
                        if kind != .Buffer {
                            fail
                        }
                        number = counts.uniforms + slot
                    }
                    .StorageWrite => {
                        if kind != .Buffer {
                            fail
                        }
                        number = counts.uniforms + counts.storage_buffers + slot
                    }
                }
            }
        }
    }

    slot_in: function (slots: readonly StageSlots, stage: Stage) slot: Int {
        slot = 0
        if slots.of(stage).read() -> found: readonly Int {
            slot = found
        }
    }

    /// Each kind's new numbers must run 0, 1, 2… with none twice: anything
    /// else would bind the wrong thing, so it is an engine error.
    check_metal_numbers: function (bindings: readonly List[MslBinding], numbers: readonly List[Int], where: readonly String, problems: ref Problems) nothing {
        check_kind(bindings, numbers, .Texture, where, ref problems)
        check_kind(bindings, numbers, .Sampler, where, ref problems)
        check_kind(bindings, numbers, .Buffer, where, ref problems)
    }

    check_kind: function (bindings: readonly List[MslBinding], numbers: readonly List[Int], kind: MslKind, where: readonly String, problems: ref Problems) nothing {
        seen: List[Int] = List[Int].new()
        b: Int = 0
        loop if b < bindings.get_count() {
            if bindings.read(b).kind == kind {
                if contains(seen, numbers.read(b)) {
                    problems.add($"{where}: two [[{kind}]] bindings both became {numbers.read(b)}: an engine error")
                }
                seen.add(numbers.read(b))
            }
            b += 1
        }
        n: Int = 0
        loop if n < seen.get_count() {
            if not contains(seen, n) {
                problems.add($"{where}: the [[{kind}]] numbers skip {n}: an engine error")
            }
            n += 1
        }
    }
}
```

`check_metal_numbers` is a belt with the braces. Every attribute in the
signature must have been mapped exactly once, and each kind's numbers must
run 0, 1, 2. Anything else would bind the wrong texture without a word, so
it is an internal error naming the shader.

## Patching SPIR-V

A SPIR-V module is a flat list of words: a five-word header, then
instructions, each starting with a word that holds its length in the high
16 bits and its opcode in the low 16. A resource's set and binding are
single words in `OpDecorate` instructions, so rewriting them is writing two
words per binding.

```lilac
// file: src/Waffle/Shaders/spirv.lilac
using Standard
using Standard.Collections

// SPIR-V is a list of 32-bit words: a five-word header, then instructions,
// each starting with a word holding its length (high 16 bits) and opcode
// (low 16 bits).

OP_ENTRY_POINT: Int => 15
OP_DECORATE: Int => 71
DECORATION_BINDING: Int => 33
DECORATION_DESCRIPTOR_SET: Int => 34

/// A resource variable one stage's SPIR-V binds: its id, Slang's set and
/// binding, and the words that hold them.
SpirvBinding: structure {
    id: Int
    set: Int
    binding: Int
    set_word: Int
    binding_word: Int
}

/// The code's bytes as little-endian words.
spirv_words: function (code: readonly List[Byte]) words: List[Uint32] {
    words = List[Uint32].new()
    i: Int = 0
    loop if i + 3 < code.get_count() {
        value: Uint32 = (code.read(i) as Uint32)
            + (code.read(i + 1) as Uint32) * 256
            + (code.read(i + 2) as Uint32) * 65536
            + (code.read(i + 3) as Uint32) * 16777216
        words.add(value)
        i += 4
    }
}

/// The words as bytes again.
spirv_bytes: function (words: readonly List[Uint32]) code: List[Byte] {
    code = List[Byte].new()
    i: Int = 0
    loop if i < words.get_count() {
        bits: Bits32 = words.read(i).to_bits()
        code.add(bits.intersection(0xFF as Bits32).to_uint32().to_uint8_wrapping())
        code.add(bits.shift_right(8).intersection(0xFF as Bits32).to_uint32().to_uint8_wrapping())
        code.add(bits.shift_right(16).intersection(0xFF as Bits32).to_uint32().to_uint8_wrapping())
        code.add(bits.shift_right(24).to_uint32().to_uint8_wrapping())
        i += 1
    }
}

/// Every variable the entry point's interface lists that has a descriptor
/// set and a binding: what this stage binds. SPIR-V 1.4 and later list every
/// global an entry point uses, not only its inputs and outputs.
spirv_bindings: function (words: readonly List[Uint32]) bindings: List[SpirvBinding] else problem: String {
    bindings = List[SpirvBinding].new()
    interface: List[Int] = List[Int].new()
    sets: List[SpirvBinding] = List[SpirvBinding].new()
    entries: Int = 0
    i: Int = 5
    loop if i < words.get_count() {
        first: Bits32 = words.read(i).to_bits()
        opcode: Int = first.intersection(0xFFFF as Bits32).to_uint32().to_int_wrapping()
        length: Int = first.shift_right(16).to_uint32().to_int_wrapping()
        if length == 0 or i + length > words.get_count() {
            problem = String.new("the SPIR-V is cut short")
            fail
        }
        if opcode == OP_ENTRY_POINT {
            entries += 1
            // The execution model, the function, then the name: a string
            // of bytes, zero-terminated, padded to whole words.
            at: Int = i + 3
            loop if at < i + length {
                ends: Bool = has_zero_byte(words.read(at))
                at += 1
                if ends {
                    break
                }
            }
            loop if at < i + length {
                interface.add(words.read(at).to_int_wrapping())
                at += 1
            }
        } else if opcode == OP_DECORATE and length >= 4 {
            id: Int = words.read(i + 1).to_int_wrapping()
            decoration: Int = words.read(i + 2).to_int_wrapping()
            if decoration == DECORATION_BINDING or decoration == DECORATION_DESCRIPTOR_SET {
                at: Int = find_or_add(ref sets, id)
                one: ref SpirvBinding = ref sets.get(at)
                if decoration == DECORATION_BINDING {
                    one.binding = words.read(i + 3).to_int_wrapping()
                    one.binding_word = i + 3
                } else {
                    one.set = words.read(i + 3).to_int_wrapping()
                    one.set_word = i + 3
                }
            }
        }
        i += length
    }
    if entries != 1 {
        problem = String.new($"the SPIR-V has {entries} entry points, not one")
        fail
    }
    s: Int = 0
    loop if s < sets.get_count() {
        one: readonly SpirvBinding = ref sets.read(s)
        if one.set_word >= 0 and one.binding_word >= 0 and contains_id(interface, one.id) {
            bindings.add(one)
        }
        s += 1
    }
}

/// Writes `set` and `binding` over the numbers Slang gave `found`.
patch_spirv_binding: function (words: ref List[Uint32], found: readonly SpirvBinding, set: Int, binding: Int) nothing {
    words.get(found.set_word) = set.to_uint32_wrapping()
    words.get(found.binding_word) = binding.to_uint32_wrapping()
}

private {
    has_zero_byte: function (word: Uint32) found: Bool {
        bits: Bits32 = word.to_bits()
        found = bits.intersection(0xFF as Bits32) == Bits32.ZERO
            or bits.intersection(0xFF00 as Bits32) == Bits32.ZERO
            or bits.intersection(0xFF0000 as Bits32) == Bits32.ZERO
            or bits.intersection(0xFF000000 as Bits32) == Bits32.ZERO
    }

    find_or_add: function (found: ref List[SpirvBinding], id: Int) index: Int {
        index = 0
        loop if index < found.get_count() {
            if found.read(index).id == id {
                return
            }
            index += 1
        }
        found.add(SpirvBinding { id = id, set = 0, binding = 0, set_word = -1, binding_word = -1 })
    }

    contains_id: function (ids: readonly List[Int], id: Int) found: Bool {
        found = false
        i: Int = 0
        loop if i < ids.get_count() {
            if ids.read(i) == id {
                found = true
                return
            }
            i += 1
        }
    }
}
```

## Renumbering Metal

Slang's Metal output is text, and each binding is one parameter of the
entry function, such as `texture2d<float, access::sample> color_texture_1
[[texture(1)]]`. Renumbering is finding that function's signature, reading
each `[[kind(n)]]`, and writing all the new numbers in one pass, so that
no number is changed twice.

```lilac
// file: src/Waffle/Shaders/msl.lilac
using Standard
using Standard.Collections

// Slang writes every binding of an MSL entry point into the entry
// function's signature, one parameter each:
//
//     [[kernel]] void fog(uint3 id_0 [[thread_position_in_grid]],
//         texture2d<float, access::sample> cascade0_texture_1 [[texture(1)]],
//         sampler cascade0_sampler_1 [[sampler(1)]], …)
//
// so binding a stage's resources where SDL expects them means renumbering
// the `[[texture(n)]]`, `[[sampler(n)]]` and `[[buffer(n)]]` attributes of
// that signature, all in one pass.

/// The three kinds of MSL binding attribute, numbered apart.
MslKind: either(Uint32) {
    Texture
    Sampler
    Buffer

    @format: function (self: readonly MslKind, out: ref Formatter) nothing {
        match self {
            .Texture => out.write("texture")
            .Sampler => out.write("sampler")
            .Buffer => out.write("buffer")
        }
    }
}

/// One binding attribute in the entry signature: its kind, Slang's number,
/// and where the number's digits are.
MslBinding: structure {
    kind: MslKind
    number: Int
    start: Int
    end: Int
}

/// An MSL entry function: its name and its signature's bindings.
MslEntry: structure {
    name: String
    bindings: List[MslBinding]
}

/// Finds the entry function of `stage` in `code` (`[[kernel]]`,
/// `[[vertex]]` or `[[fragment]]`) and reads its bindings.
msl_entry: function (code: readonly List[Byte], stage: Stage) entry: MslEntry else problem: String {
    marker: String = String.new(match_marker(stage))
    at: Int = find_line_start(code, marker) else {
        problem = String.new($"the MSL has no `{marker}` function")
        fail
    }
    open: Int = at + marker.bytes().get_count()
    loop if open < code.get_count() and code.read(open) != OPEN_PAREN {
        open += 1
    }
    if open >= code.get_count() {
        problem = String.new($"the `{marker}` function has no parameter list")
        fail
    }
    // The name is the identifier just before the `(`.
    name_end: Int = open
    loop if name_end > at and is_space(code.read(name_end - 1)) {
        name_end -= 1
    }
    name_start: Int = name_end
    loop if name_start > at and is_identifier(code.read(name_start - 1)) {
        name_start -= 1
    }
    name: String = text_of(code, name_start, name_end)
    // The matching `)`: the attributes' own parentheses nest inside.
    close: Int = open
    depth: Int = 0
    loop if close < code.get_count() {
        byte: Byte = code.read(close)
        if byte == OPEN_PAREN {
            depth += 1
        } else if byte == CLOSE_PAREN {
            depth -= 1
            if depth == 0 {
                break
            }
        }
        close += 1
    }
    if close >= code.get_count() {
        problem = String.new($"the `{marker}` function's parameter list never ends")
        fail
    }
    bindings: List[MslBinding] = List[MslBinding].new()
    texture: String = String.new("[[texture(")
    sampler: String = String.new("[[sampler(")
    buffer: String = String.new("[[buffer(")
    i: Int = open
    loop if i < close {
        if matches_at(code, i, texture) {
            read_number(code, i + texture.bytes().get_count(), .Texture, ref bindings)
        } else if matches_at(code, i, sampler) {
            read_number(code, i + sampler.bytes().get_count(), .Sampler, ref bindings)
        } else if matches_at(code, i, buffer) {
            read_number(code, i + buffer.bytes().get_count(), .Buffer, ref bindings)
        }
        i += 1
    }
    entry = MslEntry { name = name, bindings = bindings }
}

/// `code` with each binding's number replaced by `numbers`' entry of the
/// same index, all at once, so no number is changed twice.
renumber_msl: function (code: readonly List[Byte], bindings: readonly List[MslBinding], numbers: readonly List[Int]) result: List[Byte] {
    result = List[Byte].new()
    at: Int = 0
    b: Int = 0
    loop if b < bindings.get_count() {
        one: readonly MslBinding = ref bindings.read(b)
        loop if at < one.start {
            result.add(code.read(at))
            at += 1
        }
        digits: String = $"{numbers.read(b)}"
        view: StringByteView = digits.bytes()
        loop if view.next() -> byte: Byte {
            result.add(byte)
        }
        at = one.end
        b += 1
    }
    loop if at < code.get_count() {
        result.add(code.read(at))
        at += 1
    }
}

private {
    OPEN_PAREN: Byte => 40
    CLOSE_PAREN: Byte => 41
    NEWLINE: Byte => 10

    match_marker: function (stage: Stage) marker: @byte_buffer {
        marker = "[[kernel]]"
        match stage {
            .Compute => marker = "[[kernel]]"
            .Vertex => marker = "[[vertex]]"
            .Fragment => marker = "[[fragment]]"
        }
    }

    /// Where `text` first starts a line of `code`.
    find_line_start: function (code: readonly List[Byte], text: readonly String) at: Int else nothing {
        at = 0
        loop if at < code.get_count() {
            if (at == 0 or code.read(at - 1) == NEWLINE) and matches_at(code, at, text) {
                return
            }
            at += 1
        }
        fail
    }

    matches_at: function (code: readonly List[Byte], at: Int, text: readonly String) found: Bool {
        view: StringByteView = text.bytes()
        found = at + view.get_count() <= code.get_count()
        i: Int = 0
        loop if found and i < view.get_count() {
            found = code.read(at + i) == view.get(i)
            i += 1
        }
    }

    /// Reads the digits at `at`, up to the `)`, as one binding.
    read_number: function (code: readonly List[Byte], at: Int, kind: MslKind, bindings: ref List[MslBinding]) nothing {
        end: Int = at
        number: Int = 0
        loop if end < code.get_count() and is_digit(code.read(end)) {
            number = number * 10 + (code.read(end) as Int) - 48
            end += 1
        }
        if end > at {
            bindings.add(MslBinding { kind = kind, number = number, start = at, end = end })
        }
    }

    text_of: function (code: readonly List[Byte], start: Int, end: Int) text: String {
        bytes: List[Byte] = List[Byte].new()
        i: Int = start
        loop if i < end {
            bytes.add(code.read(i))
            i += 1
        }
        text = String.from_bytes_lossy(bytes.get_unsafe_slice())
    }

    is_digit: function (byte: Byte) Bool => byte >= 48 and byte <= 57

    is_space: function (byte: Byte) Bool => byte == 32 or byte == 9 or byte == 10 or byte == 13

    is_identifier: function (byte: Byte) Bool =>
        is_digit(byte) or (byte >= 65 and byte <= 90) or (byte >= 97 and byte <= 122) or byte == 95
}
```

Metal itself never ran on the machine this engine was written on. The
renumbering is checked by reading Slang's output back, which the tests do.

## Testing it

A shader compiles without a device, so its tests need no GPU. The first
test compiles every shader the finished engine has. Until the later
chapters add them it fails, once for each shader not yet written, which
makes it a to-do list. The second compiles a graphics shader in which every
kind of resource is used by one stage, by the other, and by both, then
reads the patched SPIR-V decorations and the renumbered Metal signature
back.

```lilac
// file: src/Waffle/Shaders/shader_tests.lilac
using Standard
using Standard.Collections
using Standard.Testing

private {
    /// Every shader the engine loads.
    shader_names: function () names: List[String] {
        names = List[String].new()
        names.add("BakeNormals")
        names.add("BloomDown")
        names.add("BloomUp")
        names.add("Cascade")
        names.add("CloudNoise")
        names.add("Clouds")
        names.add("Fog")
        names.add("JfaResolve")
        names.add("JfaSeed")
        names.add("JfaStep")
        names.add("Resolve")
        names.add("SceneLight")
        names.add("Shade")
        names.add("Sky")
        names.add("Sun")
        names.add("Tonemap")
        names.add("Vignette")
        names.add("Water")
        names.add("Sprite")
        names.add("Skinned")
        names.add("Occluder")
        names.add("SkinnedOccluder")
    }
}

test "every shader compiles for both targets" {
    session: Slang.GlobalSession = Slang.GlobalSession.new() else -> failed: Slang.CompileError {
        expect_with(false, $"Slang did not start: {failed}")
        return
    }
    names: List[String] = shader_names()
    i: Int = 0
    loop if i < names.get_count() {
        problems: Problems = Problems.new()
        shader: CompiledShader = compile_shader(session, names.read(i), .None, ref problems)
        expect_with(not problems.any(), $"{names.read(i)}: {problems.text()}")
        expect_with(shader.targets.get_count() == 2, $"{names.read(i)} compiled for {shader.targets.get_count()} targets")
        i += 1
    }
}

private {
    /// A graphics shader whose resources are used by the vertex stage only,
    /// the fragment stage only, and both.
    TWO_STAGES: @byte_buffer => "import engine;\nstruct Params { float4 tint; };\nConstantBuffer<Params> params;\nSampler2D<float4> vertex_texture;\nSampler2D<float4> fragment_texture;\nSampler2D<float4> shared_texture;\nStructuredBuffer<float4> vertex_only;\nStructuredBuffer<float4> fragment_only;\nStructuredBuffer<float4> both;\nstruct VsOut { float4 clip : SV_Position; float4 color : TEXCOORD0; };\n[shader(\"vertex\")]\nVsOut vs_main(uint id : SV_VertexID) {\n    VsOut o;\n    o.clip = vertex_only[id] + both[id] + vertex_texture.SampleLevel(float2(0, 0), 0) + shared_texture.SampleLevel(float2(0, 0), 0) + params.tint;\n    o.color = float4(0, 0, 0, 0);\n    return o;\n}\n[shader(\"fragment\")]\nfloat4 fs_main(VsOut input) : SV_Target0 {\n    return input.color + fragment_only[0] + both[1] + fragment_texture.Sample(float2(0, 0)) + shared_texture.Sample(float2(0, 0)) + params.tint;\n}\n"

    /// The name SPIR-V gives `id` (`OpName`), or nothing.
    spirv_name: function (words: readonly List[Uint32], id: Int) name: String {
        name = String.new("")
        i: Int = 5
        loop if i < words.get_count() {
            first: Bits32 = words.read(i).to_bits()
            count: Int = first.shift_right(16).to_uint32().to_int_wrapping()
            opcode: Int = first.intersection(0xFFFF as Bits32).to_uint32().to_int_wrapping()
            if count == 0 {
                return
            }
            if opcode == 5 and words.read(i + 1).to_int_wrapping() == id {
                w: Int = i + 2
                loop if w < i + count {
                    bits: Bits32 = words.read(w).to_bits()
                    b: Int = 0
                    loop if b < 4 {
                        byte: Byte = bits.shift_right(b * 8).intersection(0xFF as Bits32).to_uint32().to_uint8_wrapping()
                        if byte == 0 {
                            return
                        }
                        name.add_bytes_lossy(UnsafeSlice[Byte].new(ref byte, 1))
                        b += 1
                    }
                    w += 1
                }
                return
            }
            i += count
        }
    }

    /// Every binding of a stage's SPIR-V as `name set.binding`, in the
    /// order the code lists them.
    spirv_places: function (code: readonly List[Byte]) text: String {
        text = String.new("")
        words: List[Uint32] = spirv_words(code)
        bindings: List[SpirvBinding] = spirv_bindings(words) else -> problem: String {
            text.add(problem)
            return
        }
        i: Int = 0
        loop if i < bindings.get_count() {
            found: readonly SpirvBinding = ref bindings.read(i)
            text.add($" {spirv_name(words, found.id)} {found.set}.{found.binding}")
            i += 1
        }
    }

    /// Every binding of a stage's MSL as `name kind(number)`, in the order
    /// of its signature.
    msl_places: function (code: readonly List[Byte], stage: Stage) text: String {
        text = String.new("")
        entry: MslEntry = msl_entry(code, stage) else -> problem: String {
            text.add(problem)
            return
        }
        i: Int = 0
        loop if i < entry.bindings.get_count() {
            found: readonly MslBinding = ref entry.bindings.read(i)
            text.add($" {msl_name(code, found.start)} {found.kind}({found.number})")
            i += 1
        }
    }

    /// The parameter name before the `[[` that the digits at `at` are in.
    msl_name: function (code: readonly List[Byte], at: Int) name: String {
        name = String.new("")
        j: Int = at - 1
        loop if j > 0 and code.read(j) != 91 {
            j -= 1
        }
        j -= 2
        loop if j > 0 and code.read(j) == 32 {
            j -= 1
        }
        end: Int = j + 1
        loop if j > 0 and is_name_byte(code.read(j)) {
            j -= 1
        }
        k: Int = j + 1
        loop if k < end {
            byte: Byte = code.read(k)
            name.add_bytes_lossy(UnsafeSlice[Byte].new(ref byte, 1))
            k += 1
        }
    }

    is_name_byte: function (byte: Byte) Bool =>
        (byte >= 48 and byte <= 57) or (byte >= 65 and byte <= 90) or (byte >= 97 and byte <= 122) or byte == 95

    slot_text: function (slots: readonly StageSlots) text: String {
        text = String.new("")
        if slots.of(.Vertex).read() -> at: readonly Int {
            text.add($"v{at}")
        }
        if slots.of(.Fragment).read() -> at: readonly Int {
            text.add($"f{at}")
        }
    }
}

test "a resource gets a slot in each stage that uses it" {
    session: Slang.GlobalSession = Slang.GlobalSession.new() else -> failed: Slang.CompileError {
        expect_with(false, $"Slang did not start: {failed}")
        return
    }
    problems: Problems = Problems.new()
    shader: CompiledShader = compile_shader(session, String.new("TwoStages"), .Some(String.new(TWO_STAGES)), ref problems)
    expect_with(not problems.any(), $"{problems.text()}")
    if shader.targets.get_count() != 2 {
        return
    }
    spirv: readonly TargetCode = ref shader.for_target(.Spirv)
    layout: readonly ShaderLayout = ref spirv.layout
    slots: String = String.new("")
    i: Int = 0
    loop if i < layout.resources.get_count() {
        slots.add($" {layout.resources.read(i).name}:{slot_text(layout.resources.read(i).slots)}")
        i += 1
    }
    i = 0
    loop if i < layout.buffers.get_count() {
        slots.add($" {layout.buffers.read(i).name}:{slot_text(layout.buffers.read(i).slots)}")
        i += 1
    }
    expect_text(slots, " vertex_texture:v0 fragment_texture:f0 shared_texture:v1f1 vertex_only:v0 fragment_only:f0 both:v1f1 params:v0f0")
    expect_equal[Int](spirv.stages.read(0).samplers, 2)
    expect_equal[Int](spirv.stages.read(0).storage_buffers, 2)
    expect_equal[Int](spirv.stages.read(1).samplers, 2)
    expect_equal[Int](spirv.stages.read(1).storage_buffers, 2)
    expect_text(spirv_places(spirv.stages.read(0).code), " vertex_only 0.2 both 0.3 vertex_texture 0.0 shared_texture 0.1 params 1.0")
    expect_text(spirv_places(spirv.stages.read(1).code), " fragment_only 2.2 both 2.3 fragment_texture 2.0 shared_texture 2.1 params 3.0")
    metal: readonly TargetCode = ref shader.for_target(.Metal)
    expect_text(msl_places(metal.stages.read(0).code, .Vertex), " vertex_only_1 buffer(1) both_1 buffer(2) vertex_texture_texture_1 texture(0) vertex_texture_sampler_1 sampler(0) shared_texture_texture_1 texture(1) shared_texture_sampler_1 sampler(1) params_1 buffer(0)")
    expect_text(msl_places(metal.stages.read(1).code, .Fragment), " fragment_only_1 buffer(1) both_1 buffer(2) fragment_texture_texture_1 texture(0) fragment_texture_sampler_1 sampler(0) shared_texture_texture_1 texture(1) shared_texture_sampler_1 sampler(1) params_1 buffer(0)")
}
```

Run them with `lilac test --filter=Shaders`.
