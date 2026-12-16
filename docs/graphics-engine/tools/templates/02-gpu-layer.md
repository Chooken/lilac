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

<<< src/Waffle/Math/vector2.lilac >>>

Each operator is written out for each pair of operand types. Lilac's
operators resolve by exact signature, with no conversions, so
`v * 0.5` needs the `@fbit32` overloads: a float literal is an `@fbit32`
until something gives it a type. `v * scale` with a `Float32` takes the
`Float32` ones.

<<< src/Waffle/Math/vector4.lilac >>>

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

<<< src/Waffle/Math/vector3.lilac >>>

<<< src/Waffle/Math/vector2int.lilac >>>

<<< src/Waffle/Math/vector3int.lilac >>>

<<< src/Waffle/Math/vector4int.lilac >>>

<<< src/Waffle/Math/vector2uint.lilac >>>

<<< src/Waffle/Math/vector3uint.lilac >>>

<<< src/Waffle/Math/vector4uint.lilac >>>

</details>

The shaders and SDL take 32-bit numbers, and Lilac converts between number
types only where the result is exact. These three say what the engine
means every time it hands an `Int` over:

<<< src/Waffle/Math/convert.lilac >>>

## Textures

A texture's format is the engine's own either. The names follow WebGPU's,
since SDL's (`R16G16B16A16_FLOAT`) are a mouthful, and the tags are SDL's
numbers, so turning one into the other is `@from_tag` and costs nothing.

<<< src/Waffle/texture_format.lilac >>>

`gpu_format` is `private`, and a top-level `private` item reaches the
namespace it is in and every namespace below. All of Waffle can use it,
and a game cannot.

<<< src/Waffle/texture_kind.lilac >>>

<<< src/Waffle/texture.lilac >>>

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

<<< src/Waffle/uploader.lilac >>>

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

<<< src/Waffle/downloader.lilac >>>

<<< src/Waffle/fence.lilac >>>

`wait_for` is for start-up work, tests and screenshots. A running game should
never wait on the GPU mid-frame.

## Where this leaves you

The project now has a typed foundation, but it can't run a shader. The next
two chapters fix that, and they are the part of this engine that pays for
itself on the first day. Every bug that a typed buffer and a reflected layout
prevents would have been a black screen with no error message.
