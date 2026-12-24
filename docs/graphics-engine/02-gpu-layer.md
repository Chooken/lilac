# 2. The GPU layer

SDL_GPU is the right base for this engine, and it helps to be clear why.
It gives you compute shaders, storage buffers and storage textures on
Vulkan, Metal and D3D12 from one C API, and it does the barriers for you.
The engine is nearly all compute, so that is exactly the slice of a modern
graphics API it needs. In exchange, some things are missing, and you should
know what they are before you design around them:

| SDL_GPU has no | Which means |
| --- | --- |
| Bindless resources | One atlas and big buffers, not a texture per sprite |
| Timestamp queries | Passes are timed by running them alone (chapter 21) |
| Ray tracing or mesh shaders | Not wanted here: the engine traces its own 2D rays |
| Automatic barriers *inside* a compute pass | One compute pass per dispatch |

That last one shapes the code. SDL synchronizes resources between passes,
not within one, so if one dispatch reads what another wrote, they must be
separate compute passes. The engine simply starts a new compute pass for
every dispatch (chapter 8). Beginning a pass costs almost nothing compared
to the dispatch itself.

There are other rules worth having in one place, because each cost a debugging
session when it was first met:

- Each stage's resources live in fixed descriptor sets, as the next chapter
  shows.
- `first_vertex` and `first_instance` must be 0 if the shader reads
  `SV_VertexID` or `SV_InstanceID`.
- A render pass takes at most 4 colour targets.
- A texture can't be `SAMPLER` and `COMPUTE_STORAGE_READ` at once.
- A texture you blit from needs `SAMPLER` usage, and one you blit to needs
  `COLOR_TARGET`.
- The swapchain can only be acquired on the thread that owns the window.
- Formats every driver guarantees as storage images: RGBA8 UNORM and SNORM,
  RGBA16F, R32F, RG32F, RGBA32F and RGBA8/16 UINT/INT. **R16F and RG16F are
  not on that list**, and R32F is not filterable everywhere. The G-buffer's
  formats below come from these rules.

## Two layers

Waffle talks to SDL through `SDL`'s wrappers, and a game talks to Waffle.
The two are written in different styles on purpose.

The wrappers (`libraries/SDL`, beside the bindings) are explicit, and
close to SDL's own documentation. An SDL object such as `SDL.GPU.Texture`
is a value holding a shared container, whose `@on_drop` releases the SDL
object when the last copy goes, so nothing is released by hand. A call
that can fail fails with an `SDL.Error`. A pass is begun and ended by hand,
and passes, mappings and the command buffer are move-only, so ending one
is `cmd.end_render_pass(pass)` and using it afterwards does not
compile. Submitting is the exception: `cmd.submit()` leaves `cmd` where
it is, since the swapchain texture of every frame borrows it, and using
it after that panics. C's enumerations are `either(CInt)`s with SDL's numbers as tags,
and its flags are structures with a method per flag:
`SDL.GPU.TextureUsage.SAMPLER.compute_write()`.

Waffle is stateful and small. It has its own names for what a game needs
(`Texture`, `Buffer`, `TextureFormat`), and keeps every SDL type in a
`private` block, so a game holds a `Texture` and cannot reach the
`SDL.GPU.Texture` inside it. This chapter writes that bottom layer.

## Vectors

The GPU reads your structures byte by byte, so these have to be laid out the
way Slang lays out `float2`, `float4` and so on. In Lilac that takes no
effort, because a `structure` is the C struct with the same fields in the
same order. There are no surprises from field reordering, and no annotations.

```lilac
// file: src/Waffle/Math/vector2.lilac
using Standard


Vector2: structure {

    x: Float32
    y: Float32

    new: function (x: Float32, y: Float32) Vector2 => Vector2 {
        x = x
        y = y
    }

    zero: function () Vector2 => Vector2 {
        x = 0.0
        y = 0.0
    }

    @add: function (lhs: Vector2, rhs: Vector2) Vector2 => Vector2 {
        x = lhs.x + rhs.x
        y = lhs.y + rhs.y
    }

    @sub: function (lhs: Vector2, rhs: Vector2) Vector2 => Vector2 {
        x = lhs.x - rhs.x
        y = lhs.y - rhs.y
    }

    @mul: function (lhs: Vector2, rhs: Vector2) Vector2 => Vector2 {
        x = lhs.x * rhs.x
        y = lhs.y * rhs.y
    }

    @mul: function (lhs: Vector2, rhs: Float32) Vector2 => Vector2 {
        x = lhs.x * rhs
        y = lhs.y * rhs
    }

    @mul: function (lhs: Float32, rhs: Vector2) Vector2 => Vector2 {
        x = lhs * rhs.x
        y = lhs * rhs.y
    }

    @mul: function (lhs: Vector2, rhs: @fbit32) Vector2 => Vector2 {
        x = lhs.x * rhs
        y = lhs.y * rhs
    }

    @mul: function (lhs: @fbit32, rhs: Vector2) Vector2 => Vector2 {
        x = lhs * rhs.x
        y = lhs * rhs.y
    }

    @div: function (lhs: Vector2, rhs: Vector2) Vector2 => Vector2 {
        x = lhs.x / rhs.x
        y = lhs.y / rhs.y
    }

    @div: function (lhs: Vector2, rhs: Float32) Vector2 => Vector2 {
        x = lhs.x / rhs
        y = lhs.y / rhs
    }

    @div: function (lhs: Float32, rhs: Vector2) Vector2 => Vector2 {
        x = lhs / rhs.x
        y = lhs / rhs.y
    }

    @div: function (lhs: Vector2, rhs: @fbit32) Vector2 => Vector2 {
        x = lhs.x / rhs
        y = lhs.y / rhs
    }

    @div: function (lhs: @fbit32, rhs: Vector2) Vector2 => Vector2 {
        x = lhs / rhs.x
        y = lhs / rhs.y
    }

    dot: function (a: Vector2, b: Vector2) Float32 => a.x * b.x + a.y * b.y
    
    squared_length: function (self: Vector2) Float32 => Vector2.dot(self, self)
    
    length: function (self: Vector2) Float32 => Float32.sqrt(self.squared_length())
}
```

Each operator is written out for each pair of operand types. Lilac's
operators resolve by exact signature, with no conversions, so
`v * 0.5` needs the `@fbit32` overloads: a float literal is an `@fbit32`
until something gives it a type. `v * scale` with a `Float32` takes the
`Float32` ones.

```lilac
// file: src/Waffle/Math/vector4.lilac
using Standard


Vector4: structure {

    x: Float32
    y: Float32
    z: Float32
    w: Float32

    new: function (x: Float32, y: Float32, z: Float32, w: Float32) Vector4 => Vector4 {
        x = x
        y = y
        z = z
        w = w
    }

    zero: function () Vector4 => Vector4 {
        x = 0.0
        y = 0.0
        z = 0.0
        w = 0.0
    }

    @add: function (lhs: Vector4, rhs: Vector4) Vector4 => Vector4 {
        x = lhs.x + rhs.x
        y = lhs.y + rhs.y
        z = lhs.z + rhs.z
        w = lhs.w + rhs.w
    }

    @sub: function (lhs: Vector4, rhs: Vector4) Vector4 => Vector4 {
        x = lhs.x - rhs.x
        y = lhs.y - rhs.y
        z = lhs.z - rhs.z
        w = lhs.w - rhs.w
    }

    @mul: function (lhs: Vector4, rhs: Vector4) Vector4 => Vector4 {
        x = lhs.x * rhs.x
        y = lhs.y * rhs.y
        z = lhs.z * rhs.z
        w = lhs.w * rhs.w
    }

    @mul: function (lhs: Vector4, rhs: Float32) Vector4 => Vector4 {
        x = lhs.x * rhs
        y = lhs.y * rhs
        z = lhs.z * rhs
        w = lhs.w * rhs
    }

    @mul: function (lhs: Float32, rhs: Vector4) Vector4 => Vector4 {
        x = lhs * rhs.x
        y = lhs * rhs.y
        z = lhs * rhs.z
        w = lhs * rhs.w
    }

    @mul: function (lhs: Vector4, rhs: @fbit32) Vector4 => Vector4 {
        x = lhs.x * rhs
        y = lhs.y * rhs
        z = lhs.z * rhs
        w = lhs.w * rhs
    }

    @mul: function (lhs: @fbit32, rhs: Vector4) Vector4 => Vector4 {
        x = lhs * rhs.x
        y = lhs * rhs.y
        z = lhs * rhs.z
        w = lhs * rhs.w
    }

    @div: function (lhs: Vector4, rhs: Vector4) Vector4 => Vector4 {
        x = lhs.x / rhs.x
        y = lhs.y / rhs.y
        z = lhs.z / rhs.z
        w = lhs.w / rhs.w
    }

    @div: function (lhs: Vector4, rhs: Float32) Vector4 => Vector4 {
        x = lhs.x / rhs
        y = lhs.y / rhs
        z = lhs.z / rhs
        w = lhs.w / rhs
    }

    @div: function (lhs: Float32, rhs: Vector4) Vector4 => Vector4 {
        x = lhs / rhs.x
        y = lhs / rhs.y
        z = lhs / rhs.z
        w = lhs / rhs.w
    }

    @div: function (lhs: Vector4, rhs: @fbit32) Vector4 => Vector4 {
        x = lhs.x / rhs
        y = lhs.y / rhs
        z = lhs.z / rhs
        w = lhs.w / rhs
    }

    @div: function (lhs: @fbit32, rhs: Vector4) Vector4 => Vector4 {
        x = lhs / rhs.x
        y = lhs / rhs.y
        z = lhs / rhs.z
        w = lhs / rhs.w
    }

    dot: function (a: Vector4, b: Vector4) Float32 => a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w
    
    squared_length: function (self: Vector4) Float32 => Vector4.dot(self, self)
    
    length: function (self: Vector4) Float32 => Float32.sqrt(self.squared_length())
}
```

There is one trap, and it is on the shader side. A `float3` in a storage
buffer is 12 bytes but aligned to 16 in some layouts, so a `Vector3` plus a
trailing float can read correctly on one backend and not another. The engine
uses `float4` in everything it uploads, and the next chapter's layout check
refuses a mismatch anyway. Constant buffers are different, since
`ShaderParameters` places each value at its reflected offset, and there you
can write `float3` freely.

The other seven vectors are the same, with integer and unsigned components.
They are here because a shader can declare any of them as a uniform, and
the next chapter's `ShaderParameters` has a setter for each.

<details>
<summary>The integer and three-component vectors</summary>

```lilac
// file: src/Waffle/Math/vector3.lilac
using Standard


Vector3: structure {

    x: Float32
    y: Float32
    z: Float32

    new: function (x: Float32, y: Float32, z: Float32) Vector3 => Vector3 {
        x = x
        y = y
        z = z
    }

    zero: function () Vector3 => Vector3 {
        x = 0.0
        y = 0.0
        z = 0.0
    }

    @add: function (lhs: Vector3, rhs: Vector3) Vector3 => Vector3 {
        x = lhs.x + rhs.x
        y = lhs.y + rhs.y
        z = lhs.z + rhs.z
    }

    @sub: function (lhs: Vector3, rhs: Vector3) Vector3 => Vector3 {
        x = lhs.x - rhs.x
        y = lhs.y - rhs.y
        z = lhs.z - rhs.z
    }

    @mul: function (lhs: Vector3, rhs: Vector3) Vector3 => Vector3 {
        x = lhs.x * rhs.x
        y = lhs.y * rhs.y
        z = lhs.z * rhs.z
    }

    @mul: function (lhs: Vector3, rhs: Float32) Vector3 => Vector3 {
        x = lhs.x * rhs
        y = lhs.y * rhs
        z = lhs.z * rhs
    }

    @mul: function (lhs: Float32, rhs: Vector3) Vector3 => Vector3 {
        x = lhs * rhs.x
        y = lhs * rhs.y
        z = lhs * rhs.z
    }

    @mul: function (lhs: Vector3, rhs: @fbit32) Vector3 => Vector3 {
        x = lhs.x * rhs
        y = lhs.y * rhs
        z = lhs.z * rhs
    }

    @mul: function (lhs: @fbit32, rhs: Vector3) Vector3 => Vector3 {
        x = lhs * rhs.x
        y = lhs * rhs.y
        z = lhs * rhs.z
    }

    @div: function (lhs: Vector3, rhs: Vector3) Vector3 => Vector3 {
        x = lhs.x / rhs.x
        y = lhs.y / rhs.y
        z = lhs.z / rhs.z
    }

    @div: function (lhs: Vector3, rhs: Float32) Vector3 => Vector3 {
        x = lhs.x / rhs
        y = lhs.y / rhs
        z = lhs.z / rhs
    }

    @div: function (lhs: Float32, rhs: Vector3) Vector3 => Vector3 {
        x = lhs / rhs.x
        y = lhs / rhs.y
        z = lhs / rhs.z
    }

    @div: function (lhs: Vector3, rhs: @fbit32) Vector3 => Vector3 {
        x = lhs.x / rhs
        y = lhs.y / rhs
        z = lhs.z / rhs
    }

    @div: function (lhs: @fbit32, rhs: Vector3) Vector3 => Vector3 {
        x = lhs / rhs.x
        y = lhs / rhs.y
        z = lhs / rhs.z
    }

    dot: function (a: Vector3, b: Vector3) Float32 => a.x * b.x + a.y * b.y + a.z * b.z
    
    squared_length: function (self: Vector3) Float32 => Vector3.dot(self, self)
    
    length: function (self: Vector3) Float32 => Float32.sqrt(self.squared_length())
}
```

```lilac
// file: src/Waffle/Math/vector2int.lilac
using Standard
Vector2Int: structure {

    x: Int32
    y: Int32

    new: function (x: Int32, y: Int32) Vector2Int => Vector2Int {
        x = x
        y = y
    }

    zero: function () Vector2Int => Vector2Int {
        x = 0
        y = 0
    }

    @add: function (lhs: Vector2Int, rhs: Vector2Int) Vector2Int => Vector2Int {
        x = lhs.x + rhs.x
        y = lhs.y + rhs.y
    }

    @sub: function (lhs: Vector2Int, rhs: Vector2Int) Vector2Int => Vector2Int {
        x = lhs.x - rhs.x
        y = lhs.y - rhs.y
    }

    @mul: function (lhs: Vector2Int, rhs: Vector2Int) Vector2Int => Vector2Int {
        x = lhs.x * rhs.x
        y = lhs.y * rhs.y
    }

    @mul: function (lhs: Vector2Int, rhs: Int32) Vector2Int => Vector2Int {
        x = lhs.x * rhs
        y = lhs.y * rhs
    }

    @mul: function (lhs: Int32, rhs: Vector2Int) Vector2Int => Vector2Int {
        x = lhs * rhs.x
        y = lhs * rhs.y
    }

    @mul: function (lhs: Vector2Int, rhs: @bit32) Vector2Int => Vector2Int {
        x = lhs.x * rhs
        y = lhs.y * rhs
    }

    @mul: function (lhs: @bit32, rhs: Vector2Int) Vector2Int => Vector2Int {
        x = lhs * rhs.x
        y = lhs * rhs.y
    }

    @div: function (lhs: Vector2Int, rhs: Vector2Int) Vector2Int => Vector2Int {
        x = lhs.x / rhs.x
        y = lhs.y / rhs.y
    }

    @div: function (lhs: Vector2Int, rhs: Int32) Vector2Int => Vector2Int {
        x = lhs.x / rhs
        y = lhs.y / rhs
    }

    @div: function (lhs: Int32, rhs: Vector2Int) Vector2Int => Vector2Int {
        x = lhs / rhs.x
        y = lhs / rhs.y
    }

    @div: function (lhs: Vector2Int, rhs: @bit32) Vector2Int => Vector2Int {
        x = lhs.x / rhs
        y = lhs.y / rhs
    }

    @div: function (lhs: @bit32, rhs: Vector2Int) Vector2Int => Vector2Int {
        x = lhs / rhs.x
        y = lhs / rhs.y
    }

    dot: function (a: Vector2Int, b: Vector2Int) Int32 => a.x * b.x + a.y * b.y
    
    squared_length: function (self: Vector2Int) Int32 => Vector2Int.dot(self, self)
    
    length: function (self: Vector2Int) Float32 => Float32.sqrt(self.squared_length().to_float32_rounded())
}
```

```lilac
// file: src/Waffle/Math/vector3int.lilac
using Standard


Vector3Int: structure {

    x: Int32
    y: Int32
    z: Int32

    new: function (x: Int32, y: Int32, z: Int32) Vector3Int => Vector3Int {
        x = x
        y = y
        z = z
    }

    zero: function () Vector3Int => Vector3Int {
        x = 0
        y = 0
        z = 0
    }

    @add: function (lhs: Vector3Int, rhs: Vector3Int) Vector3Int => Vector3Int {
        x = lhs.x + rhs.x
        y = lhs.y + rhs.y
        z = lhs.z + rhs.z
    }

    @sub: function (lhs: Vector3Int, rhs: Vector3Int) Vector3Int => Vector3Int {
        x = lhs.x - rhs.x
        y = lhs.y - rhs.y
        z = lhs.z - rhs.z
    }

    @mul: function (lhs: Vector3Int, rhs: Vector3Int) Vector3Int => Vector3Int {
        x = lhs.x * rhs.x
        y = lhs.y * rhs.y
        z = lhs.z * rhs.z
    }

    @mul: function (lhs: Vector3Int, rhs: Int32) Vector3Int => Vector3Int {
        x = lhs.x * rhs
        y = lhs.y * rhs
        z = lhs.z * rhs
    }

    @mul: function (lhs: Int32, rhs: Vector3Int) Vector3Int => Vector3Int {
        x = lhs * rhs.x
        y = lhs * rhs.y
        z = lhs * rhs.z
    }

    @mul: function (lhs: Vector3Int, rhs: @bit32) Vector3Int => Vector3Int {
        x = lhs.x * rhs
        y = lhs.y * rhs
        z = lhs.z * rhs
    }

    @mul: function (lhs: @bit32, rhs: Vector3Int) Vector3Int => Vector3Int {
        x = lhs * rhs.x
        y = lhs * rhs.y
        z = lhs * rhs.z
    }

    @div: function (lhs: Vector3Int, rhs: Vector3Int) Vector3Int => Vector3Int {
        x = lhs.x / rhs.x
        y = lhs.y / rhs.y
        z = lhs.z / rhs.z
    }

    @div: function (lhs: Vector3Int, rhs: Int32) Vector3Int => Vector3Int {
        x = lhs.x / rhs
        y = lhs.y / rhs
        z = lhs.z / rhs
    }

    @div: function (lhs: Int32, rhs: Vector3Int) Vector3Int => Vector3Int {
        x = lhs / rhs.x
        y = lhs / rhs.y
        z = lhs / rhs.z
    }

    @div: function (lhs: Vector3Int, rhs: @bit32) Vector3Int => Vector3Int {
        x = lhs.x / rhs
        y = lhs.y / rhs
        z = lhs.z / rhs
    }

    @div: function (lhs: @bit32, rhs: Vector3Int) Vector3Int => Vector3Int {
        x = lhs / rhs.x
        y = lhs / rhs.y
        z = lhs / rhs.z
    }

    dot: function (a: Vector3Int, b: Vector3Int) Int32 => a.x * b.x + a.y * b.y + a.z * b.z
    
    squared_length: function (self: Vector3Int) Int32 => Vector3Int.dot(self, self)
    
    length: function (self: Vector3Int) Float32 => Float32.sqrt(self.squared_length().to_float32_rounded())
}
```

```lilac
// file: src/Waffle/Math/vector4int.lilac
using Standard


Vector4Int: structure {

    x: Int32
    y: Int32
    z: Int32
    w: Int32

    new: function (x: Int32, y: Int32, z: Int32, w: Int32) Vector4Int => Vector4Int {
        x = x
        y = y
        z = z
        w = w
    }

    zero: function () Vector4Int => Vector4Int {
        x = 0
        y = 0
        z = 0
        w = 0
    }

    @add: function (lhs: Vector4Int, rhs: Vector4Int) Vector4Int => Vector4Int {
        x = lhs.x + rhs.x
        y = lhs.y + rhs.y
        z = lhs.z + rhs.z
        w = lhs.w + rhs.w
    }

    @sub: function (lhs: Vector4Int, rhs: Vector4Int) Vector4Int => Vector4Int {
        x = lhs.x - rhs.x
        y = lhs.y - rhs.y
        z = lhs.z - rhs.z
        w = lhs.w - rhs.w
    }

    @mul: function (lhs: Vector4Int, rhs: Vector4Int) Vector4Int => Vector4Int {
        x = lhs.x * rhs.x
        y = lhs.y * rhs.y
        z = lhs.z * rhs.z
        w = lhs.w * rhs.w
    }

    @mul: function (lhs: Vector4Int, rhs: Int32) Vector4Int => Vector4Int {
        x = lhs.x * rhs
        y = lhs.y * rhs
        z = lhs.z * rhs
        w = lhs.w * rhs
    }

    @mul: function (lhs: Int32, rhs: Vector4Int) Vector4Int => Vector4Int {
        x = lhs * rhs.x
        y = lhs * rhs.y
        z = lhs * rhs.z
        w = lhs * rhs.w
    }

    @mul: function (lhs: Vector4Int, rhs: @bit32) Vector4Int => Vector4Int {
        x = lhs.x * rhs
        y = lhs.y * rhs
        z = lhs.z * rhs
        w = lhs.w * rhs
    }

    @mul: function (lhs: @bit32, rhs: Vector4Int) Vector4Int => Vector4Int {
        x = lhs * rhs.x
        y = lhs * rhs.y
        z = lhs * rhs.z
        w = lhs * rhs.w
    }

    @div: function (lhs: Vector4Int, rhs: Vector4Int) Vector4Int => Vector4Int {
        x = lhs.x / rhs.x
        y = lhs.y / rhs.y
        z = lhs.z / rhs.z
        w = lhs.w / rhs.w
    }

    @div: function (lhs: Vector4Int, rhs: Int32) Vector4Int => Vector4Int {
        x = lhs.x / rhs
        y = lhs.y / rhs
        z = lhs.z / rhs
        w = lhs.w / rhs
    }

    @div: function (lhs: Int32, rhs: Vector4Int) Vector4Int => Vector4Int {
        x = lhs / rhs.x
        y = lhs / rhs.y
        z = lhs / rhs.z
        w = lhs / rhs.w
    }

    @div: function (lhs: Vector4Int, rhs: @bit32) Vector4Int => Vector4Int {
        x = lhs.x / rhs
        y = lhs.y / rhs
        z = lhs.z / rhs
        w = lhs.w / rhs
    }

    @div: function (lhs: @bit32, rhs: Vector4Int) Vector4Int => Vector4Int {
        x = lhs / rhs.x
        y = lhs / rhs.y
        z = lhs / rhs.z
        w = lhs / rhs.w
    }

    dot: function (a: Vector4Int, b: Vector4Int) Int32 => a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w
    
    squared_length: function (self: Vector4Int) Int32 => Vector4Int.dot(self, self)
    
    length: function (self: Vector4Int) Float32 => Float32.sqrt(self.squared_length().to_float32_rounded())
}
```

```lilac
// file: src/Waffle/Math/vector2uint.lilac
using Standard
Vector2Uint: structure {

    x: Uint32
    y: Uint32

    new: function (x: Uint32, y: Uint32) Vector2Uint => Vector2Uint {
        x = x
        y = y
    }

    zero: function () Vector2Uint => Vector2Uint {
        x = 0
        y = 0
    }

    @add: function (lhs: Vector2Uint, rhs: Vector2Uint) Vector2Uint => Vector2Uint {
        x = lhs.x + rhs.x
        y = lhs.y + rhs.y
    }

    @sub: function (lhs: Vector2Uint, rhs: Vector2Uint) Vector2Uint => Vector2Uint {
        x = lhs.x - rhs.x
        y = lhs.y - rhs.y
    }

    @mul: function (lhs: Vector2Uint, rhs: Vector2Uint) Vector2Uint => Vector2Uint {
        x = lhs.x * rhs.x
        y = lhs.y * rhs.y
    }

    @mul: function (lhs: Vector2Uint, rhs: Uint32) Vector2Uint => Vector2Uint {
        x = lhs.x * rhs
        y = lhs.y * rhs
    }

    @mul: function (lhs: Uint32, rhs: Vector2Uint) Vector2Uint => Vector2Uint {
        x = lhs * rhs.x
        y = lhs * rhs.y
    }

    @mul: function (lhs: Vector2Uint, rhs: @bit32) Vector2Uint => Vector2Uint {
        x = lhs.x * rhs
        y = lhs.y * rhs
    }

    @mul: function (lhs: @bit32, rhs: Vector2Uint) Vector2Uint => Vector2Uint {
        x = lhs * rhs.x
        y = lhs * rhs.y
    }

    @div: function (lhs: Vector2Uint, rhs: Vector2Uint) Vector2Uint => Vector2Uint {
        x = lhs.x / rhs.x
        y = lhs.y / rhs.y
    }

    @div: function (lhs: Vector2Uint, rhs: Uint32) Vector2Uint => Vector2Uint {
        x = lhs.x / rhs
        y = lhs.y / rhs
    }

    @div: function (lhs: Uint32, rhs: Vector2Uint) Vector2Uint => Vector2Uint {
        x = lhs / rhs.x
        y = lhs / rhs.y
    }

    @div: function (lhs: Vector2Uint, rhs: @bit32) Vector2Uint => Vector2Uint {
        x = lhs.x / rhs
        y = lhs.y / rhs
    }

    @div: function (lhs: @bit32, rhs: Vector2Uint) Vector2Uint => Vector2Uint {
        x = lhs / rhs.x
        y = lhs / rhs.y
    }

    dot: function (a: Vector2Uint, b: Vector2Uint) Uint32 => a.x * b.x + a.y * b.y
    
    squared_length: function (self: Vector2Uint) Uint32 => Vector2Uint.dot(self, self)
    
    length: function (self: Vector2Uint) Float32 => Float32.sqrt(self.squared_length().to_float32_rounded())
}
```

```lilac
// file: src/Waffle/Math/vector3uint.lilac
using Standard


Vector3Uint: structure {

    x: Uint32
    y: Uint32
    z: Uint32

    new: function (x: Uint32, y: Uint32, z: Uint32) Vector3Uint => Vector3Uint {
        x = x
        y = y
        z = z
    }

    zero: function () Vector3Uint => Vector3Uint {
        x = 0
        y = 0
        z = 0
    }

    @add: function (lhs: Vector3Uint, rhs: Vector3Uint) Vector3Uint => Vector3Uint {
        x = lhs.x + rhs.x
        y = lhs.y + rhs.y
        z = lhs.z + rhs.z
    }

    @sub: function (lhs: Vector3Uint, rhs: Vector3Uint) Vector3Uint => Vector3Uint {
        x = lhs.x - rhs.x
        y = lhs.y - rhs.y
        z = lhs.z - rhs.z
    }

    @mul: function (lhs: Vector3Uint, rhs: Vector3Uint) Vector3Uint => Vector3Uint {
        x = lhs.x * rhs.x
        y = lhs.y * rhs.y
        z = lhs.z * rhs.z
    }

    @mul: function (lhs: Vector3Uint, rhs: Uint32) Vector3Uint => Vector3Uint {
        x = lhs.x * rhs
        y = lhs.y * rhs
        z = lhs.z * rhs
    }

    @mul: function (lhs: Uint32, rhs: Vector3Uint) Vector3Uint => Vector3Uint {
        x = lhs * rhs.x
        y = lhs * rhs.y
        z = lhs * rhs.z
    }

    @mul: function (lhs: Vector3Uint, rhs: @bit32) Vector3Uint => Vector3Uint {
        x = lhs.x * rhs
        y = lhs.y * rhs
        z = lhs.z * rhs
    }

    @mul: function (lhs: @bit32, rhs: Vector3Uint) Vector3Uint => Vector3Uint {
        x = lhs * rhs.x
        y = lhs * rhs.y
        z = lhs * rhs.z
    }

    @div: function (lhs: Vector3Uint, rhs: Vector3Uint) Vector3Uint => Vector3Uint {
        x = lhs.x / rhs.x
        y = lhs.y / rhs.y
        z = lhs.z / rhs.z
    }

    @div: function (lhs: Vector3Uint, rhs: Uint32) Vector3Uint => Vector3Uint {
        x = lhs.x / rhs
        y = lhs.y / rhs
        z = lhs.z / rhs
    }

    @div: function (lhs: Uint32, rhs: Vector3Uint) Vector3Uint => Vector3Uint {
        x = lhs / rhs.x
        y = lhs / rhs.y
        z = lhs / rhs.z
    }

    @div: function (lhs: Vector3Uint, rhs: @bit32) Vector3Uint => Vector3Uint {
        x = lhs.x / rhs
        y = lhs.y / rhs
        z = lhs.z / rhs
    }

    @div: function (lhs: @bit32, rhs: Vector3Uint) Vector3Uint => Vector3Uint {
        x = lhs / rhs.x
        y = lhs / rhs.y
        z = lhs / rhs.z
    }

    dot: function (a: Vector3Uint, b: Vector3Uint) Uint32 => a.x * b.x + a.y * b.y + a.z * b.z
    
    squared_length: function (self: Vector3Uint) Uint32 => Vector3Uint.dot(self, self)
    
    length: function (self: Vector3Uint) Float32 => Float32.sqrt(self.squared_length().to_float32_rounded())
}
```

```lilac
// file: src/Waffle/Math/vector4uint.lilac
using Standard


Vector4Uint: structure {

    x: Uint32
    y: Uint32
    z: Uint32
    w: Uint32

    new: function (x: Uint32, y: Uint32, z: Uint32, w: Uint32) Vector4Uint => Vector4Uint {
        x = x
        y = y
        z = z
        w = w
    }

    zero: function () Vector4Uint => Vector4Uint {
        x = 0
        y = 0
        z = 0
        w = 0
    }

    @add: function (lhs: Vector4Uint, rhs: Vector4Uint) Vector4Uint => Vector4Uint {
        x = lhs.x + rhs.x
        y = lhs.y + rhs.y
        z = lhs.z + rhs.z
        w = lhs.w + rhs.w
    }

    @sub: function (lhs: Vector4Uint, rhs: Vector4Uint) Vector4Uint => Vector4Uint {
        x = lhs.x - rhs.x
        y = lhs.y - rhs.y
        z = lhs.z - rhs.z
        w = lhs.w - rhs.w
    }

    @mul: function (lhs: Vector4Uint, rhs: Vector4Uint) Vector4Uint => Vector4Uint {
        x = lhs.x * rhs.x
        y = lhs.y * rhs.y
        z = lhs.z * rhs.z
        w = lhs.w * rhs.w
    }

    @mul: function (lhs: Vector4Uint, rhs: Uint32) Vector4Uint => Vector4Uint {
        x = lhs.x * rhs
        y = lhs.y * rhs
        z = lhs.z * rhs
        w = lhs.w * rhs
    }

    @mul: function (lhs: Uint32, rhs: Vector4Uint) Vector4Uint => Vector4Uint {
        x = lhs * rhs.x
        y = lhs * rhs.y
        z = lhs * rhs.z
        w = lhs * rhs.w
    }

    @mul: function (lhs: Vector4Uint, rhs: @bit32) Vector4Uint => Vector4Uint {
        x = lhs.x * rhs
        y = lhs.y * rhs
        z = lhs.z * rhs
        w = lhs.w * rhs
    }

    @mul: function (lhs: @bit32, rhs: Vector4Uint) Vector4Uint => Vector4Uint {
        x = lhs * rhs.x
        y = lhs * rhs.y
        z = lhs * rhs.z
        w = lhs * rhs.w
    }

    @div: function (lhs: Vector4Uint, rhs: Vector4Uint) Vector4Uint => Vector4Uint {
        x = lhs.x / rhs.x
        y = lhs.y / rhs.y
        z = lhs.z / rhs.z
        w = lhs.w / rhs.w
    }

    @div: function (lhs: Vector4Uint, rhs: Uint32) Vector4Uint => Vector4Uint {
        x = lhs.x / rhs
        y = lhs.y / rhs
        z = lhs.z / rhs
        w = lhs.w / rhs
    }

    @div: function (lhs: Uint32, rhs: Vector4Uint) Vector4Uint => Vector4Uint {
        x = lhs / rhs.x
        y = lhs / rhs.y
        z = lhs / rhs.z
        w = lhs / rhs.w
    }

    @div: function (lhs: Vector4Uint, rhs: @bit32) Vector4Uint => Vector4Uint {
        x = lhs.x / rhs
        y = lhs.y / rhs
        z = lhs.z / rhs
        w = lhs.w / rhs
    }

    @div: function (lhs: @bit32, rhs: Vector4Uint) Vector4Uint => Vector4Uint {
        x = lhs / rhs.x
        y = lhs / rhs.y
        z = lhs / rhs.z
        w = lhs / rhs.w
    }

    dot: function (a: Vector4Uint, b: Vector4Uint) Uint32 => a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w
    
    squared_length: function (self: Vector4Uint) Uint32 => Vector4Uint.dot(self, self)
    
    length: function (self: Vector4Uint) Float32 => Float32.sqrt(self.squared_length().to_float32_rounded())
}
```

</details>

The shaders and SDL take 32-bit numbers, and Lilac converts between number
types only where the result is exact. These three say what the engine
means every time it hands an `Int` over:

```lilac
// file: src/Waffle/Math/convert.lilac
using Standard
/// `value` as the 32-bit integers SDL and the shaders take, wrapping.
to_u32: function (value: Int) Uint32 => value.to_uint32_wrapping()

to_i32: function (value: Int) Int32 => value.to_int32_wrapping()

/// `value` as the nearest `Float32`.
to_f32: function (value: Int) Float32 => value.to_float32_rounded()
```

## Textures

A texture's format is the engine's own either. The names follow WebGPU's,
since SDL's (`R16G16B16A16_FLOAT`) are a mouthful, and the tags are SDL's
numbers, so turning one into the other is `@from_tag` and costs nothing.

```lilac
// file: src/Waffle/texture_format.lilac
using Standard
using Standard.C

/// How a texture's texels are stored: the formats the engine draws and
/// computes with. The names follow WebGPU's; the tags are SDL_GPU's own
/// numbers, which only the engine reads.
TextureFormat: either(CInt) {
    /// One 8-bit channel, 0 to 1.
    R8Unorm = 2
    /// Red, green, blue and alpha, 8 bits each, 0 to 1: pictures.
    Rgba8Unorm = 4
    /// The same, stored blue first.
    Bgra8Unorm = 12
    /// One half-precision float.
    R16Float = 27
    /// Two half-precision floats: normals.
    Rg16Float = 28
    /// Four half-precision floats: light, before it is tone mapped.
    Rgba16Float = 29
    /// One float.
    R32Float = 30
    /// Two floats: positions.
    Rg32Float = 31
    /// Four floats.
    Rgba32Float = 32
    /// One 32-bit unsigned integer.
    R32Uint = 40
    /// Depth, 16 bits.
    Depth16Unorm = 58
    /// Depth, 24 bits.
    Depth24Unorm = 59
    /// Depth, a float.
    Depth32Float = 60

    /// Bytes per texel.
    bytes_per_texel: function (self: TextureFormat) bytes: Int {
        bytes = 4
        match self {
            .R8Unorm {
                bytes = 1
            }
            .R16Float {
                bytes = 2
            }
            .Depth16Unorm {
                bytes = 2
            }
            .Rg32Float {
                bytes = 8
            }
            .Rgba16Float {
                bytes = 8
            }
            .Rgba32Float {
                bytes = 16
            }
        }
    }
}

private {
    /// SDL's format for `format`.
    gpu_format: function (format: TextureFormat) SDL.GPU.TextureFormat => @from_tag(SDL.GPU.TextureFormat, @tag(format))

    /// The engine's name for SDL's `format`; panics for one the engine
    /// does not make.
    engine_format: function (format: SDL.GPU.TextureFormat) TextureFormat => @from_tag(TextureFormat, @tag(format))
}
```

`gpu_format` is `private`, and a top-level `private` item reaches the
namespace it is in and every namespace below. All of Waffle can use it,
and a game cannot.

```lilac
// file: src/Waffle/texture_kind.lilac
using Standard
/// The shape of a `Texture`.
TextureKind: either(Uint32) {
    /// One flat image.
    Flat
    /// Flat layers of one size.
    Layers
    /// A three-dimensional image.
    Volume

    private {
        /// SDL's texture type for this shape.
        texture_type: function (self: TextureKind) type: SDL.GPU.TextureType {
            type = .Flat
            match self {
                .Layers => type = .Layers
                .Volume => type = .Volume
                .Flat => {}
            }
        }
    }
}
```

```lilac
// file: src/Waffle/texture.lilac
using Standard

/// An image on the GPU: flat, layered or a volume. Copying one shares the
/// GPU texture, which is released with the last copy. `Tools` makes them.
Texture: structure {

    private {
        texture: SDL.GPU.Texture
        kind: TextureKind

        /// A `width` by `height` texture; `depth` is its layers (`.Layers`)
        /// or depth (`.Volume`), and 1 for `.Flat`.
        new: function (
            device: SDL.GPU.Device,
            kind: TextureKind,
            format: TextureFormat,
            usage: SDL.GPU.TextureUsage,
            width: Int,
            height: Int,
            depth: Int
        ) texture: Texture else error: SDL.Error {
            flat: SDL.GPU.TextureCreateInfo = SDL.GPU.TextureCreateInfo.new(gpu_format(format), usage, width, height)
            info: SDL.GPU.TextureCreateInfo = flat.with_type(kind.texture_type()).with_layers(depth)
            made: SDL.GPU.Texture = SDL.GPU.Texture.new(device, info) else -> failed: SDL.Error {
                error = failed
                fail
            }
            texture = Texture { texture = made, kind = kind }
        }

        /// The whole texture, as a copy names it.
        region: function (self: readonly Texture) region: SDL.GPU.TextureRegion {
            region = self.texture.region()
        }

        /// One layer of a `.Layers` texture.
        region_of_layer: function (self: readonly Texture, layer: Int) region: SDL.GPU.TextureRegion {
            region = self.texture.layer_region(layer)
        }

        /// The `SDL.GPU.Texture` under it.
        gpu: function (self: readonly Texture) readonly SDL.GPU.Texture => ref self.texture

        /// Its identity: the same for every copy.
        address: function (self: readonly Texture) @bit_native => @ptr_to_address(ref self.texture.raw() as ref unknown)
    }

    /// Its shape.
    get_kind: function (self: readonly Texture) TextureKind => self.kind

    /// How its texels are stored.
    get_format: function (self: readonly Texture) TextureFormat => engine_format(self.texture.get_format())

    get_width: function (self: readonly Texture) Int => self.texture.get_width()

    get_height: function (self: readonly Texture) Int => self.texture.get_height()

    /// Its layers or depth; 1 when flat.
    get_depth: function (self: readonly Texture) Int => self.texture.get_layers()
}
```

A `Texture` is two words: the shared `SDL.GPU.Texture` and its kind. Copy
one, and both copies name the same GPU texture, which is released with the
last of them. The engine hands textures around freely (the next chapters
publish them on a board, bind them to shaders, keep them in passes) and
never thinks about who frees them.

`address` gives the GPU texture's identity, the same for every copy. The
frame uses it to tell whether two draws go to the same targets.

## Buffers

`Buffer[T]` is a GPU buffer and a count, and the `T` costs nothing at run
time. All it does is remember what is in the buffer, so that binding it to
a shader can check the element type against what the shader declared,
which is a large part of why this layer exists.

```lilac
// file: src/Waffle/buffer.lilac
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
```

Chapter 8 adds the method a game writes a buffer with, once there is a
frame to write it in.

## Getting bytes to the GPU

The GPU can't read your memory directly. You write into a *transfer buffer*,
then a copy pass moves it to its destination. `Uploader` wraps one transfer
buffer that's refilled per frame.

```lilac
// file: src/Waffle/uploader.lilac
using Standard
private {
    /// Bytes on their way to the GPU: one upload transfer buffer, refilled
    /// each frame. `begin` maps it, `add` writes into it and says where, `end`
    /// unmaps it, and the `to_*` calls queue copies in a copy pass.
    ///
    /// ```
    /// uploader.begin() else -> error: SDL.Error { ... }
    /// offset: Int = uploader.add[BonePose](poses)
    /// uploader.end()
    /// uploader.to_buffer[BonePose](ref copy, offset, bones)
    /// ```
    Uploader: structure {

        private {
            transfer: SDL.GPU.TransferBuffer
            /// The open mapping, between `begin` and `end`.
            mapping: Optional[SDL.GPU.Mapping]
            used: Int
        }

        /// An uploader of up to `capacity` bytes a frame.
        new: function (device: SDL.GPU.Device, capacity: Int) uploader: Uploader else error: SDL.Error {
            made: SDL.GPU.TransferBuffer = SDL.GPU.TransferBuffer.new(device, .Upload, capacity) else -> failed: SDL.Error {
                error = failed
                fail
            }
            uploader = Uploader { transfer = made, mapping = .None, used = 0 }
        }

        /// Starts a frame's uploads. Cycling hands back fresh memory when the
        /// GPU still reads the last frame's.
        begin: function (self) nothing else error: SDL.Error {
            if self.mapping.is_some() {
                @panic("Uploader.begin while already begun: call end first")
            }
            mapped: SDL.GPU.Mapping = self.transfer.map(true) else -> failed: SDL.Error {
                error = failed
                fail
            }
            self.mapping = .Some(mapped)
            self.used = 0
        }

        /// Maps it again within a frame, keeping what is staged so far: the
        /// copies queued from it have not run yet.
        begin_more: function (self) nothing else error: SDL.Error {
            if self.mapping.is_some() {
                @panic("Uploader.begin_more while already begun: call end first")
            }
            mapped: SDL.GPU.Mapping = self.transfer.map(false) else -> failed: SDL.Error {
                error = failed
                fail
            }
            self.mapping = .Some(mapped)
        }

        /// Room for `bytes` more, and where it starts.
        reserve: function (self, bytes: Int) offset: Int {
            offset = self.used
            if self.used + bytes > self.transfer.get_size() {
                @panic($"an upload of {bytes} bytes is past the capacity: {self.used} of {self.transfer.get_size()} used")
            }
            self.used += bytes
        }

        /// Copies `items` in and says where they went.
        add[T]: function (self, items: UnsafeSlice[T]) offset: Int {
            offset = self.reserve(@size_of(T) * items.get_count())
            mapping: ref SDL.GPU.Mapping = self.mapping.get_ref() else {
                @panic("Uploader.add before begin")
            }
            mapping.write_slice[T](offset, items)
        }

        /// Ends the writes; a copy pass may now read them.
        end: function (self) nothing {
            open: Optional[SDL.GPU.Mapping] = self.mapping.take()
            mapping: SDL.GPU.Mapping = open.get() else {
                @panic("Uploader.end before begin")
            }
            self.transfer.unmap(mapping)
        }

        /// Queues the items written at `offset` for the whole of `target`.
        to_buffer[T]: function (self: readonly Uploader, copy: ref SDL.GPU.CopyPass, offset: Int, target: readonly Buffer[T]) nothing {
            copy.upload_to_buffer(self.transfer, offset, target.region(), false)
        }

        /// Queues the items written at `offset` for `range` of `target`.
        to_buffer_range[T]: function (self: readonly Uploader, copy: lent SDL.GPU.CopyPass, offset: Int, target: readonly Buffer[T], range: Range) nothing {
            copy.upload_to_buffer(self.transfer, offset, target.region_range(range), false)
        }

        /// Queues pixels written at `offset`, tightly packed, for `target`.
        to_texture: function (self: readonly Uploader, copy: ref SDL.GPU.CopyPass, offset: Int, target: readonly Texture) nothing {
            copy.upload_to_texture(self.transfer, offset, target.region(), false)
        }
    }
}
```

`begin` passes `cycle = true` to the map call. That is SDL's answer to "the
GPU may still be reading last frame's upload". If the buffer is in flight,
SDL quietly hands you a different piece of memory, and you never need a ring
buffer of your own. The same trick with `cycle` applies to any resource you
rewrite every frame. `begin_more` maps it again without cycling, for a
second batch of writes in the same frame: the copies queued from the first
batch have not run yet, so its bytes must stay.

The `to_*` calls pass `false` for their own cycle argument. The GPU carries
out a command buffer's work in order, so overwriting the destination in
place is safe, and everything recorded after the copy sees the new data.

`add[T]` takes an `UnsafeSlice[T]`, the address and count a `List` gives
with `get_unsafe_slice()`. The type parameter means the byte size can't be
wrong. The mapping is a move-only `SDL.GPU.Mapping`, kept in an `Optional`
between `begin` and `end`, so writing before `begin` or twice ending is a
panic that says so, not a write to memory SDL has taken back.

## Getting bytes back

Tests and screenshots need the reverse trip. The data is only valid after
the submission's fence signals.

```lilac
// file: src/Waffle/downloader.lilac
using Standard
private {
    /// `count` `T`s on their way back from the GPU: one download transfer
    /// buffer. Queue a copy into it, submit with a fence, wait, then map it
    /// and read the items.
    ///
    /// ```
    /// downloader.from_buffer(ref copy, results)
    /// ...
    /// mapping: SDL.GPU.Mapping = downloader.map() else -> error: SDL.Error { ... }
    /// first: Float32 = downloader.items(mapping).read(0)
    /// downloader.unmap(mapping)
    /// ```
    Downloader[T]: structure {

        private {
            transfer: SDL.GPU.TransferBuffer
            count: Int
        }

        new: function (device: SDL.GPU.Device, count: Int) downloader: Downloader[T] else error: SDL.Error {
            made: SDL.GPU.TransferBuffer = SDL.GPU.TransferBuffer.new(device, .Download, @size_of(T) * count) else -> failed: SDL.Error {
                error = failed
                fail
            }
            downloader = Downloader[T] { transfer = made, count = count }
        }

        /// Queues a copy of `source`, which must hold the same `T`.
        from_buffer: function (self: readonly Downloader[T], copy: ref SDL.GPU.CopyPass, source: readonly Buffer[T]) nothing {
            copy.download_from_buffer(source.region(), self.transfer, 0)
        }

        /// Queues a copy of `source`'s texels. `T` must be its texel type.
        from_texture: function (self: readonly Downloader[T], copy: lent SDL.GPU.CopyPass, source: readonly Texture) nothing {
            copy.download_from_texture(source.region(), self.transfer, 0)
        }

        /// Maps the items, once the fence of the copy's submission has
        /// signalled. End it with `unmap`.
        map: function (self: readonly Downloader[T]) mapping: SDL.GPU.Mapping else error: SDL.Error {
            mapped: SDL.GPU.Mapping = self.transfer.map(false) else -> failed: SDL.Error {
                error = failed
                fail
            }
            mapping = mapped
        }

        /// The items in `mapping`.
        items: function (self: readonly Downloader[T], mapping: readonly SDL.GPU.Mapping) UnsafeSlice[T] => mapping.slice[T](0, self.count)

        unmap: function (self: readonly Downloader[T], mapping: SDL.GPU.Mapping) nothing {
            self.transfer.unmap(mapping)
        }
    }
}
```

```lilac
// file: src/Waffle/fence.lilac
using Standard
private {
    /// Waits for `fence`, the end of a submission's work; panics when SDL
    /// cannot. The fence is released when its last copy is dropped.
    wait_for: function (fence: readonly SDL.GPU.Fence) nothing {
        fence.wait() else -> error: SDL.Error {
            @panic($"waiting for a fence: {error}")
        }
    }
}
```

`wait_for` is for start-up work, tests and screenshots. A running game should
never wait on the GPU mid-frame.

## Where this leaves you

The project now has a typed foundation, but it can't run a shader. The next
two chapters fix that, and they are the part of this engine that pays for
itself on the first day. Every bug that a typed buffer and a reflected layout
prevents would have been a black screen with no error message.
