# 1. Setting up

This chapter gets a window on the screen, filled by the GPU, from a Lilac
project laid out the way the rest of the guide expects. Nothing here is
graphics programming yet. It is the plumbing that decides whether the next
chapters are a pleasure or a fight with the linker.

The engine this guide builds is **Waffle**, and the guide's code is
Waffle's: every line of it, in Waffle's files, under Waffle's names. Waffle
is a library. A game mounts it and never sees SDL, Slang or a command
buffer: chapter 22 builds the demo game that way.

## What you need

- **Lilac**, from its repository. Either a packaged compiler
  (`scripts/package.sh`), or a development build with `LILAC_SYSROOT`
  pointing at a package's `lib/lilac`. Waffle sits beside it, so its
  manifests find Lilac's libraries at `../Lilac`.
- **SDL 3.4**, built as a static library without the C library
  (`SDL_LIBC=OFF`). Waffle links it into the executable, so there is no
  `SDL3.dll` to ship.
- **Slang 2026.21** (`slang-*-windows-x86_64.zip`), for `slang.lib` and its
  DLLs. Only Debug builds need Slang at run time. Release builds read
  shaders that Debug already compiled, as chapter 4 explains.
- A GPU that speaks **Vulkan** (Windows, Linux) or **Metal** (macOS). The
  engine asks SDL for SPIR-V and MSL shaders, so on Windows it runs on
  Vulkan, not D3D12.

If you plan to do real shader work, also install the Vulkan SDK for its
validation layers. They catch binding mistakes that otherwise show up as a
black screen. This guide's measurements were made without them, and the
places that matters are noted.

## The project

Waffle is one folder with two projects in it. The engine's own project
(`lilac.toml`, code in `src/`) holds the library, in `src/Waffle`, and runs
its tests. The demo (`demo/`, from chapter 16) is a game over the library.

```toml
# file: lilac.toml
# Waffle: the engine's own project. `src/Waffle` is the library games
# mount as `Waffle`, and `lilac test` here runs its tests.

[project]
name = "Waffle"
root = "src"
usings = [
    "Standard"
]

[build]
mode = "debug"
target = "host"
dir = "build"

[libraries]
Standard = "../Lilac/lib/Standard"
SDL = "../Lilac/libraries/SDL"
Slang = "../Lilac/libraries/Slang"

[link]
libc = false
# SDL is linked in statically (SDL3-static.lib, built with SDL_LIBC=OFF),
# so there is no SDL3.dll; the system libraries after it are what it
# imports. Slang is a DLL through the import library its release ships,
# and only Debug builds call it.
args = [
    "libs/slang.lib",
    "libs/SDL3-static.lib",
    "kernel32.lib", "user32.lib", "gdi32.lib", "winmm.lib", "imm32.lib",
    "ole32.lib", "oleaut32.lib", "version.lib", "uuid.lib", "advapi32.lib",
    "setupapi.lib", "shell32.lib",
]
```

`usings` gives every file of the project `using Standard`. A library's
files get none, because the project that mounts them has its own, so every
file under `src/Waffle` starts with `using Standard` anyway.

A relative `link.args` entry is relative to the manifest, so both `.lib`
files go in `libs/`.

On Linux, replace `link.args` with `["-lSDL3", "-lslang"]` and add
`libc = true` under `[link]`. A program that links a shared C library like
SDL has to go through the C runtime there. Linux has not been tried with
this project: everything measured in this guide ran on Windows.

## The libraries

`slang.lib` comes from the Slang release's `lib` folder. SDL has to be
built, with Clang and the Windows SDK, from an SDL3 source release. In a
shell that leaves `-GS-` alone (Git Bash: set `MSYS_NO_PATHCONV=1`):

```bash
cmake -S SDL3-3.4.18 -B sdl-build -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_COMPILER=clang-cl -DCMAKE_CXX_COMPILER=clang-cl -DCMAKE_LINKER=lld-link -DCMAKE_AR=llvm-lib -DCMAKE_RC_COMPILER=llvm-rc -DCMAKE_MT=llvm-mt "-DCMAKE_C_FLAGS=-GS- -Gs1048576" "-DCMAKE_CXX_FLAGS=-GS- -Gs1048576 -EHsc" -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded -DSDL_STATIC=ON -DSDL_SHARED=OFF -DSDL_LIBC=OFF -DSDL_TESTS=OFF -DSDL_TEST_LIBRARY=OFF -DSDL_EXAMPLES=OFF
```

```bash
cmake --build sdl-build && cp sdl-build/SDL3-static.lib libs/
```

`-GS-` keeps the compiler from calling the C runtime's stack-cookie check.
A native Lilac program has no C runtime: it defines `memcpy`, `memset` and
the few other symbols SDL leaves to the program itself, weakly, so SDL's
own win.

At run time, a Debug executable needs Slang's DLLs next to it:

| File | Size | Needed |
| --- | --- | --- |
| `slang.dll` | 160 KB | Debug |
| `slang-compiler.dll` | 26.7 MB | Debug |
| `slang-glslang.dll` | 6.3 MB | Debug |
| `slang-glsl-module.dll` | 1.5 MB | Debug |
| `slang-llvm.dll` | 84.4 MB | only if a target needs LLVM: not here |
| `slang-rt.dll` | 312 KB | Debug |
| `gfx.dll` | 1.2 MB | no: it is Slang's own graphics layer |

Copying the whole `bin` folder of the Slang release is the easy way, and
nothing in that folder ever reaches a player. The Release executable is
one file that imports only Windows' own libraries.

## First light

Before any engine exists, prove that the toolchain, the device and the
window all work. This is the whole program, and chapter 22 replaces it.

It is written over `SDL`'s wrappers, the Lilac-flavoured layer over SDL's
C functions. An SDL object is a value that releases itself when its last
copy is dropped, and a call that can fail fails with an `SDL.Error`, which
prints as SDL's own message. The rest of the engine calls SDL only this
way, and only inside Waffle.

```lilac
// file: src/main.lilac
using Standard.Io

/// A window, filled by the GPU with one colour, for two seconds.
main: function () nothing {
    sdl: SDL.Sdl = SDL.Sdl.start() else -> error: SDL.Error {
        print_error_line($"starting SDL: {error}")
        return
    }
    video: SDL.VideoSystem = sdl.video() else -> error: SDL.Error {
        print_error_line($"starting SDL's video: {error}")
        return
    }
    events: SDL.EventSystem = sdl.events() else -> error: SDL.Error {
        print_error_line($"starting SDL's events: {error}")
        return
    }

    // Saying which shader formats we can supply is how a backend is chosen.
    formats: SDL.GPU.ShaderFormat = SDL.GPU.ShaderFormat.SPIRV.msl()
    device: SDL.GPU.Device = SDL.GPU.Device.new(SDL.GPU.DeviceCreateInfo.new(formats)) else -> error: SDL.Error {
        print_error_line($"no GPU device: {error}")
        return
    }
    print_line($"driver: {device.driver()}")

    window: SDL.Video.Window = SDL.Video.Window.new(video, SDL.Video.WindowSettings.new("First light", 1536, 864)) else -> error: SDL.Error {
        print_error_line($"opening the window: {error}")
        return
    }
    claimed: SDL.GPU.ClaimedWindow = SDL.GPU.ClaimedWindow.new(device, window) else -> error: SDL.Error {
        print_error_line($"no window for this device: {error}")
        return
    }

    // One texel, cleared to purple by a render pass, then stretched over
    // the window.
    info: SDL.GPU.TextureCreateInfo = SDL.GPU.TextureCreateInfo.new(.Rgba8Unorm, SDL.GPU.TextureUsage.SAMPLER.color_target(), 1, 1)
    colour: SDL.GPU.Texture = SDL.GPU.Texture.new(device, info) else -> error: SDL.Error {
        print_error_line($"making a texture: {error}")
        return
    }

    pump: SDL.Events.EventPump = SDL.Events.EventPump.new(events)
    start: Uint64 = SDL.Time.ticks()
    frames: Int = 0
    loop if SDL.Time.ticks() - start < 2000 {
        loop if pump.poll() -> event: SDL.Events.Event {}

        cmd: SDL.GPU.CommandBuffer = device.acquire_command_buffer() else -> error: SDL.Error {
            print_error_line($"no command buffer: {error}")
            return
        }
        purple: SDL.GPU.ColorTarget = SDL.GPU.ColorTarget.new(colour).cleared(SDL.GPU.Color.new(0.35, 0.20, 0.55, 1.0))
        pass: SDL.GPU.RenderPass = cmd.begin_render_pass(SDL.GPU.RenderTargets.new().with_color(purple))
        cmd.end_render_pass(pass)
        screen: SDL.GPU.SwapchainTexture = cmd.acquire_swapchain_texture(claimed) else -> error: SDL.Error {
            print_error_line($"acquiring the swapchain: {error}")
            return
        }
        if screen.is_available() {
            cmd.blit(SDL.GPU.Blit.new(colour.blit_region(), screen.blit_region()))
        }
        cmd.submit() else -> error: SDL.Error {
            print_error_line($"submitting: {error}")
            return
        }
        frames += 1
    }
    print_line($"{frames} frames")
}
```

Nothing is released by hand. The device, the window and SDL itself go when
`main` returns, in the reverse of the order they were made, so SDL quits
last.

Build it and run it:

```bash
lilac build
```

```bash
cp slang*.dll build/debug/ && build/debug/Waffle
```

You should see a purple window for two seconds and two lines of output. The
first names the driver, which should be `vulkan` on Windows. If the device
cannot be made, SDL's error says why, and it is nearly always an
out-of-date graphics driver.

## How the code is arranged

In Lilac a folder is one namespace, and the files in it merge. Waffle uses
that directly. The library is the namespace `Waffle`, with a namespace
below it for each layer:

| Folder | What it holds |
| --- | --- |
| `src/Waffle` | What a game uses: textures, buffers, the frame, input, the engine object |
| `src/Waffle/Math` | Vectors |
| `src/Waffle/Shaders` | Slang compilation, reflection, slot plans, `ShaderParameters`, hot reload, cooked shaders |
| `src/Waffle/Curves` | The curve book, skinning, SVG import |
| `src/Waffle/Render` | The passes, one file each, and what holds them together |
| `src/Waffle/World` | Chunks, background loading, procedural clutter |
| `src/Waffle/Audio` | Sound through SDL_mixer, filtered by the same distance field as the light |
| `demo/src` | The game: for this guide, a test scene and two demos |
| `shaders/` | Slang source |

A game composes these. The game calls the engine and the engine never calls
the game, so the only way code flows upward is through two small interfaces
you will meet later: a type is a *pass* by having a `run`, and a type is a
*chunk source* by having a `load`.

Which names a game may use is decided by `private`. A member in a type's
`private { … }` block is reached from the type's own namespace and the
namespaces below it, and a top-level `private { … }` item likewise. So
`Waffle`'s private code reaches into every layer, and a game, outside
`Waffle`, reaches none of it. Every SDL and Slang type the engine holds is
behind such a block, and `tools/check_public.py` fails if a public
declaration names one.

## How the guide's code stays honest

Every code block that starts with a `// file:` line is a piece of a real
file. Taken in order across the chapters, those pieces are the whole engine:
every line of it, with nothing left for you to fill in. The script
[`extract.py`](extract.py) writes them out:

```bash
python docs/graphics-engine/extract.py ../Waffle
```

Give it a chapter number as a second argument to stop at the end of that
chapter. The guide was checked this way: the projects as of the end of
every chapter pass `lilac check`, and the finished ones build, pass their
tests and render the pictures shown here.

A few files are shown twice: once early, smaller, so that a chapter
compiles before what the full file needs exists, and once in full, marked
"replaces the earlier file". The blocks without a `// file:` line are
illustrations and are not part of the project.

So you can read this guide two ways. You can type it in, chapter by chapter,
compiling as you go. Or you can extract it, run it, and use the chapters to
understand what you are looking at. The second way is faster, and the first
is how you end up able to change it.
