# 4. Loading, setting and running shaders

The last chapter turned a file into code and a layout. This one turns that
into something a pass uses: a library that loads each shader once,
`ShaderParameters` that hold one use's values, the code that records the
work, and two things that make a shader system pleasant over the long run.
In development you want to save a file and see the result without
restarting. And in the shipped game you don't want to carry a 30 MB
compiler, or wait for it.

Both come out of the same design. A `CompiledShader` is plain data, so it
can be produced by compiling or by reading a file, and the rest of the
engine can't tell which happened.

| | Debug build | Release build |
| --- | --- | --- |
| Where shaders come from | Compiled from `shaders/*.slang` at start-up, and cooked into `assets/shaders` | Read from `assets/shaders/*.shader` |
| Needs Slang | Yes | No: it's not even linked |
| Hot reload | Yes | No |
| A broken shader | Runs as the error shader, magenta, until it is fixed | Stops the program |

## One constant decides

```lilac
// file: src/Waffle/Shaders/library.lilac
using Standard
using Standard.Collections
using Standard.Io

/// Debug builds compile shaders themselves and cook them; Release builds
/// read the cooked files, so they ship without Slang.
LIVE_SHADERS: Bool => @builtin.Build.mode == .Debug

/// How the shaders treat mistakes in what Lilac sets: an unknown name, a
/// value of the wrong type, a resource never bound.
ShaderSettings: structure {
    /// Each mistake panics. Otherwise each is reported once per shader
    /// and name, and the frame goes on: a dispatch or draw with an unbound
    /// resource is skipped.
    strict: Bool

    /// Strict under `lilac test`, which names the running test in
    /// `LILAC_TEST`, and lenient otherwise.
    default: function () ShaderSettings => ShaderSettings { strict = running_tests() }
}
```

`LIVE_SHADERS` is a `=>` constant over `@builtin.Build.mode`, and that's enough
to remove Slang from a Release build. Lilac lowers only the live arm of an `if`
on a constant, so the Release program has no call to `compile_shader`, dead
code removal drops the Slang externs, and the linker never adds an import for
`slang.dll`. No conditional compilation and no separate build configuration
were needed. Every arm is still type-checked, so a Release-only path can't rot.

`ShaderSettings` says what a mistake in Lilac's use of a shader does. By
default a game reports each once and carries on, the way Unity does, and a
test panics, because a test that passes over a mistake proves nothing.

## Shaders and the library

The library is handed its device by the engine, which lives at Waffle's
root. A `private` member reaches only its own namespace and those below, so
code in `Waffle.Shaders` cannot see the engine's private fields. The engine
passes the device in a type of the root instead, private too, which a game
cannot name:

```lilac
// file: src/Waffle/tools.lilac
using Standard
using Waffle.Shaders

private {
    /// The device, where code below the engine's root can take it: how
    /// the shader library is handed one.
    GpuDevice: structure {
        device: SDL.GPU.Device
    }
}
```

A `Shader` is one loaded shader, shared: the library and every
`ShaderParameters` of it hold the same `ShaderEntry`. A reload replaces
what the entry holds, and everyone sees the new code at once.

```lilac
// file: src/Waffle/Shaders/library.lilac
/// A file the shader's compile read, and when it last changed.
Dependency: structure {
    path: String
    stamp: Int64
}

private {
    /// One loaded shader: its code, its SDL objects, and the pipelines made for
    /// each set of target formats it has drawn into. The library and every
    /// `ShaderParameters` share it.
    ShaderEntry: structure {
        name: String
        /// Grows with every reload, so parameters notice.
        generation: Int
        /// The code for the device's target; `None` while it has never compiled.
        code: Optional[TargetCode]
        device: SDL.GPU.Device
        compute: Optional[SDL.GPU.ComputePipeline]
        vertex: Optional[SDL.GPU.Shader]
        fragment: Optional[SDL.GPU.Shader]
        pipelines: Map[PipelineKey, SDL.GPU.GraphicsPipeline]
        /// A sampled texture's sampler, by the resource's index.
        samplers: List[Optional[SDL.GPU.Sampler]]
        dependencies: List[Dependency]
        /// The mistakes already reported, so each is reported once.
        reported: Set[String]
        strict: Bool

        /// Reports a mistake in how Lilac uses this shader: once per message,
        /// or a panic when strict.
        report: function (self, message: Format) nothing {
            text: String = String.new($"{self.name}: {message}")
            if self.strict {
                @panic($"{text}")
            }
            if not self.reported.contains(text) {
                print_error_line($"shader: {text}")
                self.reported.add(text)
            }
        }
    }
}

/// A compiled shader and everything reflection said about it, shared by
/// every user. Copying one shares it; `ShaderParameters` holds the values
/// for one dispatch or draw of it.
Shader: structure {
    private {
        entry: Shared[ShaderEntry]
    }

    /// Its name: the file in `shaders/` without `.slang`.
    get_name: function (self: readonly Shader) String => self.entry.read().name

    /// Whether it has ever compiled. A shader that has not runs the
    /// engine's error shader, magenta, until its file is fixed.
    is_broken: function (self: readonly Shader) Bool => self.entry.read().code.is_none()

    /// The shader's code, while it is not broken.
    code: function (self: readonly Shader) code: readonly TargetCode {
        if self.entry.read().code.read() -> found: readonly TargetCode {
            code = ref found
            return
        }
        @panic($"{self.get_name()} is broken and has no code")
    }

    /// What it declares, for the device's target; panics on a broken one.
    layout: function (self: readonly Shader) layout: readonly ShaderLayout {
        if self.entry.read().code.read() -> code: readonly TargetCode {
            layout = ref code.layout
        } else {
            @panic($"{self.get_name()} has never compiled, so it has no layout")
        }
    }
}
```

```lilac
// file: src/Waffle/Shaders/library.lilac
/// Every shader of one device, and how they are loaded: compiled from
/// `shaders/` in Debug (and cooked into `assets/shaders`), read from
/// `assets/shaders` in Release.
ShaderLibrary: structure {
    private {
        device: SDL.GPU.Device
        target: ShaderTarget
        settings: ShaderSettings
        session: Optional[Slang.GlobalSession]
        loaded: List[Shader]
        by_name: Map[String, Int]
        sampler_cache: Map[SamplerSettings, SDL.GPU.Sampler]
        error_compute: Optional[Shader]
        error_graphics: Optional[Shader]
        next_check: Uint64
    }

    /// A library for `device`. Debug builds start Slang here.
    new: function (gpu: readonly GpuDevice, settings: ShaderSettings) library: ShaderLibrary else error: String {
        device: SDL.GPU.Device = gpu.device
        library = ShaderLibrary {
            device = device
            target = ShaderTarget.of_device(device)
            settings = settings
            session = .None
            loaded = List[Shader].new()
            by_name = Map[String, Int].new()
            sampler_cache = Map[SamplerSettings, SDL.GPU.Sampler].new()
            error_compute = .None
            error_graphics = .None
            next_check = 0
        }
        if LIVE_SHADERS {
            session: Slang.GlobalSession = Slang.GlobalSession.new() else -> failed: Slang.CompileError {
                error = String.new($"starting Slang: {failed.message}")
                fail
            }
            library.session = .Some(session)
            compute: Shader = library.load_text(String.new("<error compute>"), String.new(ERROR_COMPUTE))
            graphics: Shader = library.load_text(String.new("<error graphics>"), String.new(ERROR_GRAPHICS))
            library.error_compute = .Some(compute)
            library.error_graphics = .Some(graphics)
        }
    }

    /// The shader `shaders/<name>.slang`, loaded once: later calls give
    /// the same one. In Debug a shader that does not compile still loads,
    /// as the error shader, and compiles again when its file changes.
    load: function (self, name: readonly String) shader: Shader {
        if self.by_name.read(name) -> index: readonly Int {
            shader = self.loaded.read(index)
            return
        }
        entry: ShaderEntry = self.new_entry(name)
        problems: Problems = Problems.new()
        compiled: CompiledShader = self.compile_or_read(name, .None, ref problems)
        if not problems.any() {
            install(ref entry, self.target, compiled, ref self.sampler_cache, ref problems)
        }
        if problems.any() {
            problems.show()
            if not LIVE_SHADERS {
                @panic($"{name} cannot be loaded")
            }
            print_error_line($"{name} runs as the error shader until it compiles")
            if entry.dependencies.get_count() == 0 as Int {
                path: String = String.new($"shaders/{name}.slang")
                entry.dependencies.add(Dependency { path = path, stamp = stamp_of(path) })
            }
        }
        shader = Shader { entry = Shared[ShaderEntry].new(entry) }
        self.by_name.add(name, self.loaded.get_count())
        self.loaded.add(shader)
    }

    /// The error shader drawn or dispatched in place of a broken one.
    error_shader: function (self: readonly ShaderLibrary, compute: Bool) shader: Optional[Shader] {
        shader = if compute then self.error_compute else self.error_graphics
    }
```

A shader that doesn't compile still loads in Debug. It runs as the error
shader, a dispatch that writes magenta or a draw that covers its targets in
it, so a typo never ends the session, and it compiles again as soon as its
file changes.

## Reloading

Once per 300 ms, a Debug build looks at modification times. This polls the
disk, and it does so because it's simpler than a file-watching library and
costs a few `stat` calls a frame. Slang lists every file a compile read,
imported modules included, so an edit to a module recompiles exactly the
shaders that import it.

```lilac
// file: src/Waffle/Shaders/library.lilac
    /// Debug builds, every 300 ms: recompiles each shader whose files
    /// changed. One that fails to compile keeps running as it was, and says
    /// why; one that compiles is cooked again.
    reload_changed: function (self) nothing {
        if LIVE_SHADERS {
            now: Uint64 = SDL.Time.ticks()
            if now < self.next_check {
                return
            }
            self.next_check = now + 300
            i: Int = 0
            loop if i < self.loaded.get_count() {
                shader: ref Shader = ref self.loaded.get(i)
                entry: ref ShaderEntry = ref shader.entry.value()
                if changed(entry.dependencies) {
                    problems: Problems = Problems.new()
                    compiled: CompiledShader = self.compile_or_read(entry.name, .None, ref problems)
                    fresh: ShaderEntry = self.new_entry(entry.name)
                    if not problems.any() {
                        install(ref fresh, self.target, compiled, ref self.sampler_cache, ref problems)
                    }
                    if problems.any() {
                        problems.show()
                        // Keep watching: the next edit tries again.
                        entry.dependencies = stamped(entry.dependencies)
                    } else {
                        fresh.generation = entry.generation + 1
                        entry = @move(fresh)
                        print_error_line($"reloaded {entry.name}")
                    }
                }
                i += 1
            }
        }
    }

    private {
        /// The device the shaders run on.
        get_device: function (self: readonly ShaderLibrary) readonly SDL.GPU.Device => ref self.device
    }

    /// The target the device runs.
    get_target: function (self: readonly ShaderLibrary) ShaderTarget => self.target
```

If a recompile fails, the library prints why and **keeps the running
version**. You fix it and save again. A compile that succeeds is cooked
again at once, so the cooked files are never older than the shaders.

```lilac
// file: src/Waffle/Shaders/library.lilac
    private {
        new_entry: function (self: readonly ShaderLibrary, name: readonly String) entry: ShaderEntry {
            entry = ShaderEntry {
                name = name
                generation = 0
                code = .None
                device = self.device
                compute = .None
                vertex = .None
                fragment = .None
                pipelines = Map[PipelineKey, SDL.GPU.GraphicsPipeline].new()
                samplers = List[Optional[SDL.GPU.Sampler]].new()
                dependencies = List[Dependency].new()
                reported = Set[String].new()
                strict = self.settings.strict
            }
        }

        /// A shader compiled from `text`, for the engine's own shaders.
        load_text: function (self, name: String, text: String) shader: Shader {
            entry: ShaderEntry = self.new_entry(name)
            problems: Problems = Problems.new()
            compiled: CompiledShader = self.compile_or_read(name, .Some(text), ref problems)
            if not problems.any() {
                install(ref entry, self.target, compiled, ref self.sampler_cache, ref problems)
            }
            if problems.any() {
                problems.show()
                @panic($"the engine's {name} shader does not compile")
            }
            shader = Shader { entry = Shared[ShaderEntry].new(entry) }
        }

        /// Debug: compiles the shader and cooks it. Release: reads the
        /// cooked file.
        compile_or_read: function (self, name: readonly String, text: Optional[String], problems: ref Problems) compiled: CompiledShader {
            compiled = CompiledShader { name = name, targets = List[TargetCode].new(), dependencies = List[String].new() }
            if LIVE_SHADERS {
                if self.session.read() -> session: readonly Slang.GlobalSession {
                    compiled = compile_shader(session, name, text, ref problems)
                    if not problems.any() and text.is_none() {
                        cook_to_disk(compiled, ref problems)
                    }
                }
            } else {
                bytes: List[Byte] = read_bytes($"assets/shaders/{name}.shader") else -> error: Standard.Io.Error {
                    problems.add($"{name}: cannot read assets/shaders/{name}.shader: {error}; build in Debug once to cook it")
                    return
                }
                cooked: CompiledShader = read_cooked(bytes) else -> problem: String {
                    problems.add($"{name}: assets/shaders/{name}.shader: {problem}")
                    return
                }
                compiled = cooked
            }
        }
    }
}
```

## Making the SDL objects

SDL wants to know how many of each kind of resource a stage has, and that's
exactly what the slot plan counted. Filling these in by hand is the classic
place for a mismatch, and here there's no hand involved.

```lilac
// file: src/Waffle/Shaders/library.lilac
private {
    /// Makes `entry`'s SDL objects from `compiled`'s code for `target`.
    install: function (entry: ref ShaderEntry, target: ShaderTarget, compiled: readonly CompiledShader, samplers: lent Map[SamplerSettings, SDL.GPU.Sampler], problems: ref Problems) nothing {
        code: readonly TargetCode = ref compiled.for_target(target)
        format: SDL.GPU.ShaderFormat = target.format()
        if code.is_compute() {
            stage: readonly StageCode = ref code.stages.read(0)
            info: SDL.GPU.ComputePipelineCreateInfo = SDL.GPU.ComputePipelineCreateInfo.new(stage.code.get_unsafe_slice(), stage.entry, format)
            counted: SDL.GPU.ComputePipelineCreateInfo = info.with_samplers(stage.samplers).with_readonly_storage_buffers(stage.storage_buffers).with_readwrite_storage_textures(stage.images).with_readwrite_storage_buffers(stage.writes).with_uniform_buffers(stage.uniform_buffers)
            pipeline: SDL.GPU.ComputePipeline = SDL.GPU.ComputePipeline.new(entry.device, counted.with_thread_count(stage.threads.x, stage.threads.y, stage.threads.z)) else -> error: SDL.Error {
                problems.add($"{compiled.name}: SDL refused the compute pipeline: {error}")
                return
            }
            entry.compute = .Some(pipeline)
        } else {
            vertex: SDL.GPU.Shader = make_stage(entry.device, code.stages.read(0), format, compiled.name, ref problems) else {
                return
            }
            fragment: SDL.GPU.Shader = make_stage(entry.device, code.stages.read(1), format, compiled.name, ref problems) else {
                return
            }
            entry.vertex = .Some(vertex)
            entry.fragment = .Some(fragment)
        }
        entry.samplers = List[Optional[SDL.GPU.Sampler]].new()
        r: Int = 0
        loop if r < code.layout.resources.get_count() {
            resource: readonly Resource = ref code.layout.resources.read(r)
            if resource.class == .Sampled {
                sampler: SDL.GPU.Sampler = sampler_for(entry.device, ref samplers, resource.sampler) else -> error: SDL.Error {
                    problems.add($"{compiled.name}: SDL refused the sampler of `{resource.name}`: {error}")
                    return
                }
                entry.samplers.add(.Some(sampler))
            } else {
                entry.samplers.add(.None)
            }
            r += 1
        }
        entry.code = .Some(code)
        entry.dependencies = List[Dependency].new()
        d: Int = 0
        loop if d < compiled.dependencies.get_count() {
            path: String = compiled.dependencies.read(d)
            entry.dependencies.add(Dependency { path = path, stamp = stamp_of(path) })
            d += 1
        }
    }
}
```

The samplers come from a `Map` keyed by their settings, so the whole engine
has a handful of them however many textures it binds.

```lilac
// file: src/Waffle/Shaders/library.lilac
private {
    ERROR_COMPUTE: @byte_buffer => "RWTexture2D<float4> output;\n[shader(\"compute\")]\n[numthreads(8, 8, 1)]\nvoid error_compute(uint3 id : SV_DispatchThreadID) { output[id.xy] = float4(1.0, 0.0, 1.0, 1.0); }\n"

    ERROR_GRAPHICS: @byte_buffer => "struct Corner { float4 clip : SV_Position; };\n[shader(\"vertex\")]\nCorner error_vertex(uint vertex : SV_VertexID) { Corner o; float2 at = float2((vertex << 1) & 2, vertex & 2); o.clip = float4(at * 2.0 - 1.0, 0.5, 1.0); return o; }\n[shader(\"fragment\")]\nfloat4 error_fragment(Corner input) : SV_Target { return float4(1.0, 0.0, 1.0, 1.0); }\n"

    make_stage: function (device: SDL.GPU.Device, stage: readonly StageCode, format: SDL.GPU.ShaderFormat, name: readonly String, problems: ref Problems) shader: SDL.GPU.Shader else nothing {
        kind: SDL.GPU.ShaderStage = if stage.stage == .Vertex then SDL.GPU.ShaderStage.Vertex else SDL.GPU.ShaderStage.Fragment
        info: SDL.GPU.ShaderCreateInfo = SDL.GPU.ShaderCreateInfo.new(stage.code.get_unsafe_slice(), stage.entry, format, kind)
        counted: SDL.GPU.ShaderCreateInfo = info.with_samplers(stage.samplers).with_storage_buffers(stage.storage_buffers).with_uniform_buffers(stage.uniform_buffers)
        made: SDL.GPU.Shader = SDL.GPU.Shader.new(device, counted) else -> error: SDL.Error {
            problems.add($"{name}: SDL refused the {stage.stage} shader: {error}")
            fail
        }
        shader = made
    }

    /// The sampler for `settings`, made the first time any shader asks.
    sampler_for: function (device: SDL.GPU.Device, cache: lent Map[SamplerSettings, SDL.GPU.Sampler], settings: SamplerSettings) sampler: SDL.GPU.Sampler else error: SDL.Error {
        if cache.read(settings) -> found: readonly SDL.GPU.Sampler {
            sampler = found
            return
        }
        info: SDL.GPU.SamplerCreateInfo = SDL.GPU.SamplerCreateInfo.new().with_filter(settings.filter).with_address_mode(settings.address)
        made: SDL.GPU.Sampler = SDL.GPU.Sampler.new(device, info) else -> failed: SDL.Error {
            error = failed
            fail
        }
        cache.add(settings, made)
        sampler = made
    }

    /// Writes a compile to `assets/shaders/<name>.shader`, for Release.
    cook_to_disk: function (compiled: readonly CompiledShader, problems: ref Problems) nothing {
        SDL.Filesystem.create_directory("assets/shaders") else -> error: SDL.Error {
            problems.add($"{compiled.name}: cannot make assets/shaders: {error}")
            return
        }
        cooked: ByteWriter = cook_shader(compiled)
        path: String = $"assets/shaders/{compiled.name}.shader"
        file: Standard.Io.File = Standard.Io.File.create(path) else -> error: Standard.Io.Error {
            problems.add($"{compiled.name}: cannot write {path}: {error}")
            return
        }
        file.write_bytes(cooked.bytes.get_unsafe_slice()) else -> error: Standard.Io.Error {
            problems.add($"{compiled.name}: cannot write {path}: {error}")
            return
        }
    }

    read_bytes: function (path: Format) bytes: List[Byte] else error: Standard.Io.Error {
        file: Standard.Io.File = Standard.Io.File.open(path) else -> failed: Standard.Io.Error {
            error = failed
            fail
        }
        bytes = List[Byte].new()
        file.reader().read_all(ref bytes) else -> failed: Standard.Io.Error {
            error = failed
            fail
        }
    }

    /// When a file last changed; 0 when it cannot be read.
    stamp_of: function (path: readonly String) stamp: Int64 {
        stamp = 0
        if SDL.Filesystem.path_info(path) -> info: SDL.Filesystem.PathInfo {
            stamp = info.modify_time
        }
    }

    /// Whether any of the files changed since they were stamped.
    changed: function (dependencies: readonly List[Dependency]) found: Bool {
        found = false
        d: Int = 0
        loop if d < dependencies.get_count() {
            if stamp_of(dependencies.read(d).path) != dependencies.read(d).stamp {
                found = true
                return
            }
            d += 1
        }
    }

    /// The same files, stamped again.
    stamped: function (dependencies: readonly List[Dependency]) fresh: List[Dependency] {
        fresh = List[Dependency].new()
        d: Int = 0
        loop if d < dependencies.get_count() {
            fresh.add(Dependency { path = dependencies.read(d).path, stamp = stamp_of(dependencies.read(d).path) })
            d += 1
        }
    }

    running_tests: function () found: Bool {
        buffer: @array(@bit8, 8) = @array(@bit8, 8) {}
        found = Standard.Os.environment_variable("LILAC_TEST", ref @array_at(ref buffer, 0x0), 0x8).is_some()
    }
}
```

## Setting values

`ShaderParameters` is one use of a shader: the values and bindings for one
dispatch or draw. A pass that runs one shader twice with different values
keeps two. (Unity calls these a shader and a material. This engine already
uses "material" for surfaces, hence the name.)

```lilac
// file: src/Waffle/Shaders/parameters.lilac
using Standard
using Standard.Collections
using Waffle.Math

private {
    /// What is bound to one of a shader's resources.
    Bound: either {
        Nothing
        Texture: BoundTexture
        Buffer: SDL.GPU.Buffer
    }
}

private {
    /// A bound texture, and the layer a compute shader writes of a layered one.
    BoundTexture: structure {
        texture: SDL.GPU.Texture
        layer: Int
    }
}

/// One use of a `Shader`: the values and bindings for its dispatches or
/// draws, set by name as `glUniform` sets them. A value stays set until it
/// is changed. A pass that runs one shader twice with different values
/// keeps two.
///
/// ```
/// fog: ShaderParameters = ShaderParameters.new(ref library, "Fog")
/// fog.set_float("density", 0.0009)
/// fog.texture("color", color)
/// fog.image("output", output)
/// fog.dispatch(ref cmd, output.get_width(), output.get_height(), 1)
/// ```
///
/// A mistake (an unknown name, a value of the wrong type, a resource never
/// bound) is reported once per shader and name, and a dispatch or draw it
/// spoils is skipped; with `ShaderSettings.strict` it panics.
ShaderParameters: structure {
    private {
        shader: Shader
        /// What runs in its place while it is broken.
        error_compute: Optional[Shader]
        error_graphics: Optional[Shader]
        /// The layout these values are laid out for: the shader's, until it
        /// reloads.
        layout: ShaderLayout
        generation: Int
        uniforms: List[Byte]
        is_set: List[Bool]
        bound: List[Bound]
        /// The Lilac element type each buffer was last checked against.
        checked: List[@bit_native]
        /// Textures bound to be written while the shader is broken: the
        /// error shader paints them magenta.
        loose_images: List[SDL.GPU.Texture]
        /// Every property has a value and every resource a binding.
        ready: Bool
    }

    /// Values for `library`'s shader `name`, loading it the first time.
    new: function (library: ref ShaderLibrary, name: readonly String) parameters: ShaderParameters {
        parameters = ShaderParameters {
            shader = library.load(name)
            error_compute = library.error_shader(true)
            error_graphics = library.error_shader(false)
            layout = ShaderLayout.new()
            generation = -1
            uniforms = List[Byte].new()
            is_set = List[Bool].new()
            bound = List[Bound].new()
            checked = List[@bit_native].new()
            loose_images = List[SDL.GPU.Texture].new()
            ready = false
        }
        parameters.refresh()
    }

    /// The shader these are for.
    get_shader: function (self: readonly ShaderParameters) readonly Shader => ref self.shader
```

Values are kept between frames, which is the behaviour of `glUniform`, and
most passes only set what changes. The common shapes have a setter each,
one per `Math` type, as Unity's `SetFloat` and `SetVector` are. Lilac never
infers a generic method's arguments, so `set_float("density", d)` is
shorter than `set[Float32]("density", d)`, which works too.

```lilac
// file: src/Waffle/Shaders/parameters.lilac
    set_float: function (self, name: String, value: Float32) nothing {
        self.write[Float32](name, value, false, 0)
    }

    set_int: function (self, name: String, value: Int32) nothing {
        self.write[Int32](name, value, false, 0)
    }

    set_uint: function (self, name: String, value: Uint32) nothing {
        self.write[Uint32](name, value, false, 0)
    }

    set_vector2: function (self, name: String, value: Vector2) nothing {
        self.write[Vector2](name, value, false, 0)
    }

    set_vector3: function (self, name: String, value: Vector3) nothing {
        self.write[Vector3](name, value, false, 0)
    }

    set_vector4: function (self, name: String, value: Vector4) nothing {
        self.write[Vector4](name, value, false, 0)
    }

    set_vector2_int: function (self, name: String, value: Vector2Int) nothing {
        self.write[Vector2Int](name, value, false, 0)
    }

    set_vector3_int: function (self, name: String, value: Vector3Int) nothing {
        self.write[Vector3Int](name, value, false, 0)
    }

    set_vector4_int: function (self, name: String, value: Vector4Int) nothing {
        self.write[Vector4Int](name, value, false, 0)
    }

    set_vector2_uint: function (self, name: String, value: Vector2Uint) nothing {
        self.write[Vector2Uint](name, value, false, 0)
    }

    set_vector3_uint: function (self, name: String, value: Vector3Uint) nothing {
        self.write[Vector3Uint](name, value, false, 0)
    }

    set_vector4_uint: function (self, name: String, value: Vector4Uint) nothing {
        self.write[Vector4Uint](name, value, false, 0)
    }

    /// Sets a property of any of the shapes above.
    set[T]: function (self, name: String, value: T) nothing {
        self.write[T](name, value, false, 0)
    }

    /// Sets element `index` of an array property.
    set_at[T]: function (self, name: String, index: Int, value: T) nothing {
        self.write[T](name, value, true, index)
    }
```

Textures take no sampler, since the declaration chose it. A texture's kind
must match the declaration, a written texture's format too, and a buffer's
element type is checked against the shader the first time that type is
bound to that name.

```lilac
// file: src/Waffle/Shaders/parameters.lilac
    /// Binds `texture` to a `Sampler2D` (or array, or 3D). The sampler
    /// comes from the declaration's attributes.
    texture: function (self, name: String, texture: readonly Texture) nothing {
        self.refresh()
        if self.shader.is_broken() {
            return
        }
        r: Int = self.find_resource(name, .Sampled) else {
            return
        }
        resource: readonly Resource = ref self.layout.resources.read(r)
        if resource.kind != texture.get_kind() {
            self.report($"`{name}` is declared {kind_text(resource.kind)}, and this texture is {kind_text(texture.get_kind())}")
            return
        }
        self.bound.get(r) = .Texture(BoundTexture { texture = texture.gpu(), layer = 0 })
    }

    /// Binds a texture a compute shader writes (an `RWTexture2D`).
    image: function (self, name: String, texture: readonly Texture) nothing {
        self.image_layer(name, texture, 0)
    }

    /// Binds one layer of a layered texture a compute shader writes.
    image_layer: function (self, name: String, texture: readonly Texture, layer: Int) nothing {
        self.refresh()
        if self.shader.is_broken() {
            self.loose_images.add(texture.gpu())
            return
        }
        r: Int = self.find_resource(name, .ImageWrite) else {
            return
        }
        resource: readonly Resource = ref self.layout.resources.read(r)
        if resource.format.read() -> format: readonly SDL.GPU.TextureFormat {
            if format != gpu_format(texture.get_format()) {
                self.report($"`{name}` is declared with another [format] than this texture has")
                return
            }
        }
        self.bound.get(r) = .Texture(BoundTexture { texture = texture.gpu(), layer = layer })
    }

    /// Binds a `StructuredBuffer<E>` or `RWStructuredBuffer<E>`. The first
    /// time, `T` is checked against `E`, scalar by scalar.
    buffer[T]: function (self, name: String, buffer: readonly Buffer[T]) nothing {
        self.refresh()
        if self.shader.is_broken() {
            return
        }
        r: Int = self.find_buffer(name) else {
            return
        }
        type: @bit_native = @ptr_to_address(ref type_marker[T] as ref unknown)
        if self.checked.read(r) != type {
            check_buffer_layout[T](self.layout.resources.read(r)) else -> problem: String {
                self.report($"{problem}")
                return
            }
            self.checked.get(r) = type
        }
        self.bound.get(r) = .Buffer(buffer.gpu())
    }
```

## Recording

Nothing above touches the GPU. The work is recorded into a command buffer
by a `Recorder`, which is the only code in Waffle that begins or ends a
pass. Each request opens the SDL pass it needs: a dispatch gets a compute
pass of its own, draws on the same targets share a render pass, and copies
share a copy pass. Chapter 8's `Frame` records through one, and so does
the work the engine does once at start-up.

First what a draw draws into. A `DrawTargets` lists color textures, in the
order of the fragment shader's outputs, and a depth texture or none:

```lilac
// file: src/Waffle/draw_targets.lilac
using Standard
using Standard.Collections

/// What a draw draws into: color textures, in the order the shader's
/// outputs are, and a depth texture or none. Draws on the same targets
/// share one render pass. The first pass on a target in a frame clears it
/// (colors to transparent, depth to the far plane); later ones keep what
/// is there.
///
/// ```
/// targets: DrawTargets = DrawTargets.new().color(self.albedo).color(self.normal).depth(self.depth)
/// frame.draw(ref self.sprites, targets, 6, count)
/// ```
DrawTargets: structure {

    private {
        colors: List[Texture]
        depth_texture: Optional[Texture]
    }

    /// No targets yet.
    new: function () DrawTargets => DrawTargets { colors = List[Texture].new(), depth_texture = .None }

    /// The same, drawing to `texture` as the next color output.
    color: function (self: DrawTargets, texture: Texture) targets: DrawTargets {
        targets = self
        targets.colors.add(texture)
    }

    /// The same, testing and writing depth in `texture`.
    depth: function (self: DrawTargets, texture: Texture) targets: DrawTargets {
        targets = self
        targets.depth_texture = .Some(texture)
    }

    /// How many color outputs.
    get_color_count: function (self: readonly DrawTargets) Int => self.colors.get_count()

    /// The format of color output `index`.
    color_format: function (self: readonly DrawTargets, index: Int) TextureFormat => self.colors.read(index).get_format()

    /// The depth texture's format, or none.
    depth_format: function (self: readonly DrawTargets) format: Optional[TextureFormat] {
        format = .None
        if self.depth_texture.read() -> texture: readonly Texture {
            format = .Some(texture.get_format())
        }
    }

    private {
        /// Each texture's identity, colors then depth.
        addresses: function (self: readonly DrawTargets) addresses: List[@bit_native] {
            addresses = List[@bit_native].new()
            i: Int = 0
            loop if i < self.colors.get_count() {
                addresses.add(self.colors.read(i).address())
                i += 1
            }
            if self.depth_texture.read() -> texture: readonly Texture {
                addresses.add(texture.address())
            }
        }
    }
}
```

```lilac
// file: src/Waffle/recorder.lilac
using Standard
using Standard.Collections

private {
    /// The pass a `Recorder` has open.
    OpenPass: either {
        Copy: SDL.GPU.CopyPass
        Render: OpenRender
    }

    /// An open render pass, and the targets it was begun on.
    OpenRender: structure {
        pass: SDL.GPU.RenderPass
        targets: List[@bit_native]
    }

    /// One command buffer recorded statefully: each request opens the SDL
    /// pass it needs, ending the one before when it differs, so nothing
    /// above it begins or ends a pass. It is the only code in Waffle that
    /// does. `Frame` records through one; so does work done once at
    /// start-up (`Tools.record`).
    ///
    /// A dispatch always has a compute pass of its own: SDL orders no
    /// writes inside one, and a dispatch often reads what the one before
    /// it wrote. Draws on the same targets share a render pass, and
    /// copies share a copy pass.
    ///
    /// Dropping one ends what is open and submits.
    Recorder: structure {
        cmd: Optional[SDL.GPU.CommandBuffer]
        open: Optional[OpenPass]
        /// The render targets begun since `start_frame`: a later pass on
        /// one loads it instead of clearing it.
        begun: List[@bit_native]
        /// SDL passes begun since `start_frame`.
        passes: Int

        new: function (device: readonly SDL.GPU.Device) recorder: Recorder {
            cmd: SDL.GPU.CommandBuffer = device.acquire_command_buffer() else -> error: SDL.Error {
                @panic($"acquiring a command buffer: {error}")
            }
            recorder = Recorder { cmd = .Some(@move(cmd)), open = .None, begun = List[@bit_native].new(), passes = 0 }
        }

        /// The command buffer, for what needs no pass of its own (uniform
        /// pushes). Panics once submitted.
        commands: function (self) cmd: ref SDL.GPU.CommandBuffer {
            if self.cmd.get_ref() -> found: ref SDL.GPU.CommandBuffer {
                cmd = ref found
                return
            }
            @panic("a frame was used after it was submitted")
        }

        /// The command buffer with no pass open, for blits and the
        /// swapchain.
        outside: function (self) cmd: ref SDL.GPU.CommandBuffer {
            self.close()
            cmd = ref self.commands()
        }

        /// A new frame begins on the same command buffer: its first pass on
        /// each target clears it again.
        start_frame: function (self) nothing {
            self.close()
            self.begun.remove_range(Range.of(0, self.begun.get_count()))
            self.passes = 0
        }

        /// The open copy pass, beginning one when another pass is open.
        copy_pass: function (self) pass: ref SDL.GPU.CopyPass {
            if not self.is_copying() {
                self.close()
                begun: SDL.GPU.CopyPass = self.commands().begin_copy_pass()
                self.passes += 1
                self.open = .Some(OpenPass.Copy(begun))
            }
            if self.open.get_ref() -> open: ref OpenPass {
                match open {
                    .Copy -> copy: ref SDL.GPU.CopyPass {
                        pass = ref copy
                        return
                    }
                }
            }
            @panic("a copy pass was begun and is not open")
        }

        /// A compute pass writing `targets`, after ending what is open.
        /// Give it back with `end_compute`.
        compute_pass: function (self, targets: readonly SDL.GPU.ComputeTargets) pass: SDL.GPU.ComputePass {
            self.close()
            pass = self.commands().begin_compute_pass(targets)
            self.passes += 1
        }

        end_compute: function (self, pass: SDL.GPU.ComputePass) nothing {
            self.commands().end_compute_pass(pass)
        }

        /// The open render pass on `targets`, beginning one when none is.
        /// The first pass on a target since `start_frame` clears it
        /// (colors to transparent, depth to 1); every later one loads it.
        render_pass: function (self, targets: readonly DrawTargets) pass: ref SDL.GPU.RenderPass {
            if not self.is_rendering_to(targets) {
                self.close()
                listed: SDL.GPU.RenderTargets = SDL.GPU.RenderTargets.new()
                i: Int = 0
                loop if i < targets.colors.get_count() {
                    texture: readonly Texture = ref targets.colors.read(i)
                    color: SDL.GPU.ColorTarget = SDL.GPU.ColorTarget.new(texture.gpu())
                    listed = listed.with_color(if self.was_begun(texture) then color else color.cleared(SDL.GPU.Color.TRANSPARENT))
                    i += 1
                }
                if targets.depth_texture.read() -> texture: readonly Texture {
                    depth: SDL.GPU.DepthTarget = SDL.GPU.DepthTarget.new(texture.gpu())
                    listed = listed.with_depth(if self.was_begun(texture) then depth.with_load(.Load) else depth)
                }
                begun: SDL.GPU.RenderPass = self.commands().begin_render_pass(listed)
                self.passes += 1
                self.open = .Some(OpenPass.Render(OpenRender { pass = begun, targets = targets.addresses() }))
                addresses: List[@bit_native] = targets.addresses()
                self.begun.add_view(addresses.view())
            }
            if self.open.get_ref() -> open: ref OpenPass {
                match open {
                    .Render -> render: ref OpenRender {
                        pass = ref render.pass
                        return
                    }
                }
            }
            @panic("a render pass was begun and is not open")
        }

        /// Ends the open pass, if any.
        close: function (self) nothing {
            taken: Optional[OpenPass] = self.open.take()
            if taken.get() -> open: OpenPass {
                match open {
                    .Copy -> copy: SDL.GPU.CopyPass {
                        self.commands().end_copy_pass(copy)
                    }
                    .Render -> render: OpenRender {
                        self.commands().end_render_pass(render.pass)
                    }
                }
            }
        }

        /// Ends what is open and submits; with `fence`, gives the fence of
        /// the work. Nothing can be recorded after it.
        submit_now: function (self, fence: Bool) done: Optional[SDL.GPU.Fence] {
            done = .None
            self.close()
            taken: Optional[SDL.GPU.CommandBuffer] = self.cmd.take()
            cmd: SDL.GPU.CommandBuffer = taken.get() else {
                @panic("a frame was submitted twice")
            }
            if fence {
                made: SDL.GPU.Fence = cmd.submit_with_fence() else -> error: SDL.Error {
                    @panic($"submitting: {error}")
                }
                done = .Some(made)
            } else {
                cmd.submit() else -> error: SDL.Error {
                    @panic($"submitting: {error}")
                }
            }
        }

        /// Submits and waits for the GPU to finish the work.
        finish: function (self) nothing {
            fence: Optional[SDL.GPU.Fence] = self.submit_now(true)
            if fence.read() -> done: readonly SDL.GPU.Fence {
                wait_for(done)
            }
        }

        is_submitted: function (self: readonly Recorder) Bool => self.cmd.is_none()

        @on_drop: function (self) nothing {
            if self.cmd.is_some() {
                self.submit_now(false)
            }
        }

        is_copying: function (self: readonly Recorder) copying: Bool {
            copying = false
            if self.open.read() -> open: readonly OpenPass {
                match open {
                    .Copy {
                        copying = true
                    }
                }
            }
        }

        is_rendering_to: function (self: readonly Recorder, targets: readonly DrawTargets) same: Bool {
            same = false
            if self.open.read() -> open: readonly OpenPass {
                match open {
                    .Render -> render: readonly OpenRender {
                        same = same_addresses(render.targets, targets.addresses())
                    }
                }
            }
        }

        was_begun: function (self: readonly Recorder, texture: readonly Texture) found: Bool {
            found = false
            address: @bit_native = texture.address()
            i: Int = 0
            loop if i < self.begun.get_count() {
                if self.begun.read(i) == address {
                    found = true
                    return
                }
                i += 1
            }
        }
    }

    same_addresses: function (a: readonly List[@bit_native], b: readonly List[@bit_native]) same: Bool {
        same = a.get_count() == b.get_count()
        i: Int = 0
        loop if same and i < a.get_count() {
            same = a.read(i) == b.read(i)
            i += 1
        }
    }
}
```

The `Recorder`'s fields are plain, not `private`, and the structure itself
is in a top-level `private` block, so all of Waffle uses it and a game
cannot name it. `ShaderParameters.record_dispatch` and `record_draw` are
public, and take one. A game sees the methods and cannot call them: it
has no recorder to give, and it dispatches through a `Frame` instead.

```lilac
// file: src/Waffle/Shaders/parameters.lilac
    /// Runs a compute shader in a pass of its own over `width` by `height`
    /// by `depth` threads. Dependent dispatches need their own passes.
    record_dispatch: function (self, recorder: lent Recorder, width: Int, height: Int, depth: Int) nothing {
        self.refresh()
        if self.shader.is_broken() {
            self.paint_error(ref recorder)
            return
        }
        if not self.shader.code().is_compute() {
            self.report("is a graphics shader: draw it")
            return
        }
        if not self.check_ready() {
            return
        }
        stage: StageCode = self.shader.code().stages.read(0)
        self.push_uniforms(ref recorder.commands(), .Compute)
        targets: SDL.GPU.ComputeTargets = SDL.GPU.ComputeTargets.new()
        slot: Int = 0
        loop if slot < stage.images {
            r: Int = self.resource_at(.ImageWrite, .Compute, slot)
            match self.bound.read(r) {
                .Texture -> bound: readonly BoundTexture => targets = targets.with_texture_layer(bound.texture, 0, bound.layer, false)
            }
            slot += 1
        }
        slot = 0
        loop if slot < stage.writes {
            r: Int = self.resource_at(.StorageWrite, .Compute, slot)
            match self.bound.read(r) {
                .Buffer -> bound: readonly SDL.GPU.Buffer => targets = targets.with_buffer(bound)
            }
            slot += 1
        }
        pass: SDL.GPU.ComputePass = recorder.compute_pass(targets)
        if self.shader.entry.read().compute.read() -> pipeline: readonly SDL.GPU.ComputePipeline {
            pass.bind_compute_pipeline(pipeline)
        }
        r: Int = 0
        loop if r < self.layout.resources.get_count() {
            if self.layout.resources.read(r).slots.of(.Compute).read() -> at: readonly Int {
                self.bind_compute(ref pass, r, at)
            }
            r += 1
        }
        groups: ThreadCount = stage.threads.groups_for(width, height, depth)
        pass.dispatch(groups.x, groups.y, groups.z)
        recorder.end_compute(@move(pass))
    }

    /// Draws `vertices` vertices of `instances` instances in `pass`, whose
    /// targets have the formats `key` names.
    record_draw: function (self, recorder: lent Recorder, targets: readonly DrawTargets, vertices: Int, instances: Int) nothing {
        self.refresh()
        key: PipelineKey = PipelineKey.for_targets(targets)
        if self.shader.is_broken() {
            self.draw_error(ref recorder.render_pass(targets), key)
            return
        }
        if self.shader.code().is_compute() {
            self.report("is a compute shader: dispatch it")
            return
        }
        if not self.check_ready() {
            return
        }
        pipeline: SDL.GPU.GraphicsPipeline = pipeline_for(ref self.shader.entry.value(), key) else -> error: SDL.Error {
            self.report($"SDL refused its pipeline: {error}")
            return
        }
        pass: ref SDL.GPU.RenderPass = ref recorder.render_pass(targets)
        pass.bind_graphics_pipeline(pipeline)
        self.bind_graphics_stage(ref recorder.commands(), ref pass, .Vertex)
        self.bind_graphics_stage(ref recorder.commands(), ref pass, .Fragment)
        pass.draw(vertices, instances, 0, 0)
    }
```

The thread-group size comes from reflection, so callers speak in texels and
a shader can change `numthreads` freely.

## Pipelines

A graphics pipeline fixes the formats of the targets it draws into, which
the shader never states. So a shader makes one the first time it draws into
a set of formats, and keeps it in a `Map` keyed by them.

```lilac
// file: src/Waffle/Shaders/pipelines.lilac
using Standard
using Standard.Collections

private {
    /// The formats a draw writes: its color targets' in order, and its depth
    /// target's. A graphics shader makes one pipeline per key, the first time
    /// it draws into those formats.
    PipelineKey: structure {
        private {
            /// The color formats' SDL numbers; only `color_count` are used.
            colors: @array(Int32, 8)
            color_count: Int32
            /// The depth format's SDL number, 0 (SDL's "invalid") for none.
            depth: Int32
        }

        /// No targets yet.
        new: function () PipelineKey => PipelineKey { colors = @array(Int32, 8) {}, color_count = 0, depth = 0 }

        /// The same, with one more color target, the fragment shader's next output.
        with_color: function (self: PipelineKey, format: SDL.GPU.TextureFormat) key: PipelineKey {
            key = self
            if key.color_count == 8 as Int32 {
                @panic("a draw writes at most 8 color targets")
            }
            @array_at(ref key.colors, (key.color_count as Int) as @bit_native) = @tag(format)
            key.color_count += 1
        }

        /// The same, with a depth target.
        with_depth: function (self: PipelineKey, format: SDL.GPU.TextureFormat) key: PipelineKey {
            key = self
            key.depth = @tag(format)
        }

        /// The key of a draw into `targets`.
        for_targets: function (targets: readonly DrawTargets) key: PipelineKey {
            key = PipelineKey.new()
            i: Int = 0
            loop if i < targets.get_color_count() {
                key = key.with_color(gpu_format(targets.color_format(i)))
                i += 1
            }
            if targets.depth_format().read() -> format: readonly TextureFormat {
                key = key.with_depth(gpu_format(format))
            }
        }

        get_color_count: function (self: readonly PipelineKey) Int => self.color_count as Int

        /// Color target `index`'s format.
        color: function (self: readonly PipelineKey, index: Int) SDL.GPU.TextureFormat =>
            @from_tag(SDL.GPU.TextureFormat, @array_at(ref self.colors, index as @bit_native))

        /// The depth target's format, if there is one.
        depth_format: function (self: readonly PipelineKey) format: Optional[SDL.GPU.TextureFormat] {
            format = .None
            if self.depth != 0 as Int32 {
                format = .Some(@from_tag(SDL.GPU.TextureFormat, self.depth))
            }
        }

        hash: function (self: readonly PipelineKey) @bit64 =>
            Standard.Hash.Wyhash.hash(0x0, UnsafeSlice[Byte].new(ref self as ref unknown as ref Byte, @size_of(PipelineKey)))
    }
}

private {
    /// `entry`'s pipeline for `key`, made the first time.
    pipeline_for: function (entry: ref ShaderEntry, key: readonly PipelineKey) pipeline: SDL.GPU.GraphicsPipeline else error: SDL.Error {
        if entry.pipelines.read(key) -> found: readonly SDL.GPU.GraphicsPipeline {
            pipeline = found
            return
        }
        state: GraphicsState = GraphicsState.DEFAULT
        if entry.code.read() -> code: readonly TargetCode {
            state = code.state
        }
        vertex: SDL.GPU.Shader = entry.vertex.get() else {
            error = SDL.Error.new($"{entry.name} is not a graphics shader")
            fail
        }
        fragment: SDL.GPU.Shader = entry.fragment.get() else {
            error = SDL.Error.new($"{entry.name} is not a graphics shader")
            fail
        }
        info: SDL.GPU.GraphicsPipelineCreateInfo = SDL.GPU.GraphicsPipelineCreateInfo.new(vertex, fragment)
        blend: Optional[SDL.GPU.BlendState] = state.blend.blend_state()
        i: Int = 0
        loop if i < key.get_color_count() {
            target: SDL.GPU.ColorTargetDescription = SDL.GPU.ColorTargetDescription.new(key.color(i))
            if blend.read() -> state_of: readonly SDL.GPU.BlendState {
                target = target.with_blend(state_of)
            }
            info = info.with_color_target(target)
            i += 1
        }
        if key.depth_format().read() -> format: readonly SDL.GPU.TextureFormat {
            info = info.with_depth(format, state.depth_test, state.depth_write)
        }
        info = info.with_primitive_type(state.topology).with_culling(state.cull, .CounterClockwise)
        // Depths past the near and far planes are clamped, not clipped.
        info.depth_clip = false
        made: SDL.GPU.GraphicsPipeline = SDL.GPU.GraphicsPipeline.new(entry.device, info) else -> failed: SDL.Error {
            error = failed
            fail
        }
        entry.pipelines.add(key, made)
        pipeline = made
    }
}
```

## How values are written

The private half finds names and writes bytes. Each value is written at the
offset reflection gave, so the shader's packing rules (std140, std430,
Metal's) never reach Lilac. `write` is where the shape is compared with the
shader's, which is why the messages can be so specific.

```lilac
// file: src/Waffle/Shaders/parameters.lilac
    private {

        write[T]: function (self, name: String, value: T, indexed: Bool, index: Int) nothing {
            self.refresh()
            if self.shader.is_broken() {
                return
            }
            wanted: ValueShape = shape_of[T]()
            found: Name = self.find(name) else {
                return
            }
            match found {
                .Property -> p: Int => {
                    property: Property = self.layout.properties.read(p)
                    if not property.shape.fits(wanted) {
                        self.report($"`{name}` is a {property.shape} in the shader, not a {wanted}")
                        return
                    }
                    if indexed != (property.count > 0) {
                        if indexed {
                            self.report($"`{name}` is not an array: use set")
                        } else {
                            self.report($"`{name}` is an array: use set_at")
                        }
                        return
                    }
                    if indexed and (index < 0 or index >= property.count) {
                        self.report($"`{name}` has {property.count} elements, and index {index} is outside them")
                        return
                    }
                    at: Int = self.layout.buffers.read(property.buffer).start + property.offset + index * property.stride
                    @memcpy(ref self.uniforms.get(at) as ref unknown, ref value as ref unknown, @size_of(T))
                    self.is_set.get(p) = true
                }
                .Resource => self.report($"`{name}` is a resource: bind it with texture, image or buffer")
                .Ambiguous => self.report($"`{name}` could be {self.layout.paths_ending(name)}: use the full path")
            }
        }

        /// What `name` means, or a report with a did-you-mean.
        find: function (self, name: readonly String) found: Name else nothing {
            if self.layout.names.read(name) -> known: readonly Name {
                found = known
                return
            }
            if self.layout.closest(name) -> near: String {
                self.report($"has no `{name}`; did you mean `{near}`? It declares:{self.layout.list_names()}")
            } else {
                self.report($"has no `{name}`; it declares:{self.layout.list_names()}")
            }
            fail
        }

        find_resource: function (self, name: readonly String, class: ResourceClass) index: Int else nothing {
            found: Name = self.find(name) else {
                fail
            }
            index = 0
            match found {
                .Resource -> r: Int => {
                    if self.layout.resources.read(r).class != class {
                        self.report($"`{name}` is a {self.layout.resources.read(r).class}, not a {class}")
                        fail
                    }
                    index = r
                }
            } else {
                self.report($"`{name}` is a property, not a {class}: set it with set_*")
                fail
            }
        }

        find_buffer: function (self, name: readonly String) index: Int else nothing {
            found: Name = self.find(name) else {
                fail
            }
            index = 0
            match found {
                .Resource -> r: Int => {
                    class: ResourceClass = self.layout.resources.read(r).class
                    if class != .StorageRead and class != .StorageWrite {
                        self.report($"`{name}` is a {class}, not a storage buffer")
                        fail
                    }
                    index = r
                }
            } else {
                self.report($"`{name}` is a property, not a storage buffer: set it with set_*")
                fail
            }
        }

        report: function (self, message: Format) nothing {
            self.shader.entry.value().report(message)
        }
```

After a reload, the parameters notice the new layout at their next use, by
the entry's generation number, and move their values and bindings across by
name. A value whose shape changed starts unset, and a name that is gone is
reported. `check_ready` runs its loops until everything is set and bound,
and then a single flag makes it free.

```lilac
// file: src/Waffle/Shaders/parameters.lilac
        /// Takes up the shader's newest layout, the first time and after a
        /// reload, moving every value and binding across by name.
        refresh: function (self) nothing {
            generation: Int = self.shader.entry.read().generation
            if generation == self.generation {
                return
            }
            self.generation = generation
            if self.shader.is_broken() {
                return
            }
            fresh: ShaderLayout = self.shader.code().layout
            uniforms: List[Byte] = List[Byte].new()
            i: Int = 0
            loop if i < fresh.uniform_bytes {
                uniforms.add(0)
                i += 1
            }
            is_set: List[Bool] = List[Bool].new()
            p: Int = 0
            loop if p < fresh.properties.get_count() {
                is_set.add(false)
                old: Int = property_named(self.layout, fresh.properties.read(p).path) else {
                    p += 1
                    continue
                }
                was: readonly Property = ref self.layout.properties.read(old)
                now: readonly Property = ref fresh.properties.read(p)
                if was.shape.fits(now.shape) and was.count == now.count {
                    elements: Int = now.count.max(1)
                    e: Int = 0
                    loop if e < elements {
                        from: Int = self.layout.buffers.read(was.buffer).start + was.offset + e * was.stride
                        to: Int = fresh.buffers.read(now.buffer).start + now.offset + e * now.stride
                        @memcpy(ref uniforms.get(to) as ref unknown, ref self.uniforms.get(from) as ref unknown, now.shape.byte_size() as @bit_native)
                        e += 1
                    }
                    is_set.get(p) = self.is_set.read(old)
                }
                p += 1
            }
            bound: List[Bound] = List[Bound].new()
            checked: List[@bit_native] = List[@bit_native].new()
            r: Int = 0
            loop if r < fresh.resources.get_count() {
                bound.add(.Nothing)
                checked.add(0x0)
                old: Int = resource_named(self.layout, fresh.resources.read(r).name) else {
                    r += 1
                    continue
                }
                if self.layout.resources.read(old).class == fresh.resources.read(r).class {
                    bound.get(r) = self.bound.read(old)
                }
                r += 1
            }
            p = 0
            loop if p < self.layout.properties.get_count() {
                if not fresh.names.contains(self.layout.properties.read(p).path) {
                    self.report($"after the reload, `{self.layout.properties.read(p).path}` is gone")
                }
                p += 1
            }
            r = 0
            loop if r < self.layout.resources.get_count() {
                if not fresh.names.contains(self.layout.resources.read(r).name) {
                    self.report($"after the reload, `{self.layout.resources.read(r).name}` is gone")
                }
                r += 1
            }
            self.layout = fresh
            self.uniforms = uniforms
            self.is_set = is_set
            self.bound = bound
            self.checked = checked
            self.ready = false
        }

        /// Whether every property has a value (an unset one takes its
        /// `[Default(x)]`) and every resource the shader reads is bound.
        check_ready: function (self) ready: Bool {
            ready = true
            if self.ready {
                return
            }
            p: Int = 0
            loop if p < self.layout.properties.get_count() {
                if not self.is_set.read(p) {
                    property: Property = self.layout.properties.read(p)
                    if property.default.read() -> value: readonly Float32 {
                        self.write_default(property, value)
                        self.is_set.get(p) = true
                    } else {
                        self.report($"nothing has set `{property.path}`")
                        ready = false
                    }
                }
                p += 1
            }
            r: Int = 0
            loop if r < self.layout.resources.get_count() {
                if self.layout.resources.read(r).slots.is_used() and self.bound.read(r) == .Nothing {
                    self.report($"nothing has bound `{self.layout.resources.read(r).name}`")
                    ready = false
                }
                r += 1
            }
            self.ready = ready
        }

        write_default: function (self, property: readonly Property, value: Float32) nothing {
            elements: Int = property.count.max(1)
            e: Int = 0
            loop if e < elements {
                c: Int = 0
                loop if c < property.shape.components {
                    at: Int = self.layout.buffers.read(property.buffer).start + property.offset + e * property.stride + c * 4
                    match property.shape.kind {
                        .Float => {
                            bits: Float32 = value
                            @memcpy(ref self.uniforms.get(at) as ref unknown, ref bits as ref unknown, 0x4)
                        }
                        .Int => {
                            whole: Int32 = value.to_int_truncated().to_int32_wrapping()
                            @memcpy(ref self.uniforms.get(at) as ref unknown, ref whole as ref unknown, 0x4)
                        }
                        .Uint => {
                            whole: Uint32 = value.to_int_truncated().to_uint32_wrapping()
                            @memcpy(ref self.uniforms.get(at) as ref unknown, ref whole as ref unknown, 0x4)
                        }
                    }
                    c += 1
                }
                e += 1
            }
        }
```

```lilac
// file: src/Waffle/Shaders/parameters.lilac
        /// The resource of `class` at `slot` in `stage`.
        resource_at: function (self: readonly ShaderParameters, class: ResourceClass, stage: Stage, slot: Int) index: Int {
            index = 0
            loop if index < self.layout.resources.get_count() {
                resource: readonly Resource = ref self.layout.resources.read(index)
                if resource.class == class {
                    if resource.slots.of(stage).read() -> at: readonly Int {
                        if at == slot {
                            return
                        }
                    }
                }
                index += 1
            }
            @panic($"{self.shader.get_name()}: no {class} at {stage} slot {slot}: an engine error")
        }

        push_uniforms: function (self, cmd: lent SDL.GPU.CommandBuffer, stage: Stage) nothing {
            b: Int = 0
            loop if b < self.layout.buffers.get_count() {
                buffer: readonly UniformBuffer = ref self.layout.buffers.read(b)
                if buffer.slots.of(stage).read() -> slot: readonly Int {
                    bytes: UnsafeSlice[Byte] = self.uniforms.get_unsafe_slice().slice(Range.of(buffer.start, buffer.start + buffer.size))
                    match stage {
                        .Compute => cmd.push_compute_uniform_bytes(slot, bytes)
                        .Vertex => cmd.push_vertex_uniform_bytes(slot, bytes)
                        .Fragment => cmd.push_fragment_uniform_bytes(slot, bytes)
                    }
                }
                b += 1
            }
        }

        bind_compute: function (self, pass: ref SDL.GPU.ComputePass, r: Int, slot: Int) nothing {
            class: ResourceClass = self.layout.resources.read(r).class
            if class == .Sampled {
                match self.bound.read(r) {
                    .Texture -> bound: readonly BoundTexture => {
                        if self.shader.entry.read().samplers.read(r).read() -> sampler: readonly SDL.GPU.Sampler {
                            pass.bind_sampler(slot, bound.texture, sampler)
                        }
                    }
                }
            } else if class == .StorageRead {
                match self.bound.read(r) {
                    .Buffer -> bound: readonly SDL.GPU.Buffer => pass.bind_storage_buffer(slot, bound)
                }
            }
        }

        bind_graphics_stage: function (self, cmd: lent SDL.GPU.CommandBuffer, pass: lent SDL.GPU.RenderPass, stage: Stage) nothing {
            self.push_uniforms(ref cmd, stage)
            r: Int = 0
            loop if r < self.layout.resources.get_count() {
                if self.layout.resources.read(r).slots.of(stage).read() -> slot: readonly Int {
                    class: ResourceClass = self.layout.resources.read(r).class
                    if class == .Sampled {
                        match self.bound.read(r) {
                            .Texture -> bound: readonly BoundTexture => {
                                if self.shader.entry.read().samplers.read(r).read() -> sampler: readonly SDL.GPU.Sampler {
                                    if stage == .Vertex {
                                        pass.bind_vertex_sampler(slot, bound.texture, sampler)
                                    } else {
                                        pass.bind_fragment_sampler(slot, bound.texture, sampler)
                                    }
                                }
                            }
                        }
                    } else if class == .StorageRead {
                        match self.bound.read(r) {
                            .Buffer -> bound: readonly SDL.GPU.Buffer => {
                                if stage == .Vertex {
                                    pass.bind_vertex_storage_buffer(slot, bound)
                                } else {
                                    pass.bind_fragment_storage_buffer(slot, bound)
                                }
                            }
                        }
                    }
                }
                r += 1
            }
        }
```

```lilac
// file: src/Waffle/Shaders/parameters.lilac
        /// A broken compute shader paints what it would have written magenta.
        paint_error: function (self, recorder: lent Recorder) nothing {
            error: Shader = self.error_compute.get() else {
                return
            }
            if error.entry.read().compute.read() -> pipeline: readonly SDL.GPU.ComputePipeline {
                threads: ThreadCount = error.code().stages.read(0).threads
                i: Int = 0
                loop if i < self.loose_images.get_count() {
                    texture: readonly SDL.GPU.Texture = ref self.loose_images.read(i)
                    targets: SDL.GPU.ComputeTargets = SDL.GPU.ComputeTargets.new().with_texture(texture)
                    pass: SDL.GPU.ComputePass = recorder.compute_pass(targets)
                    pass.bind_compute_pipeline(pipeline)
                    groups: ThreadCount = threads.groups_for(texture.get_width(), texture.get_height(), 1)
                    pass.dispatch(groups.x, groups.y, groups.z)
                    recorder.end_compute(@move(pass))
                    i += 1
                }
            }
            self.loose_images.remove_range(Range.of(0, self.loose_images.get_count()))
        }

        /// A broken graphics shader draws magenta over its targets.
        draw_error: function (self, pass: lent SDL.GPU.RenderPass, key: readonly PipelineKey) nothing {
            error: Shader = self.error_graphics.get() else {
                return
            }
            pipeline: SDL.GPU.GraphicsPipeline = pipeline_for(ref error.entry.value(), key) else {
                return
            }
            pass.bind_graphics_pipeline(pipeline)
            pass.draw(3, 1, 0, 0)
        }
    }
}
```

## Storage buffers: no layout to write

A uniform buffer is laid out by `ShaderParameters`, byte by byte. A storage
buffer is different. It holds thousands of elements, written by Lilac as a
`List` of a structure, so the structure has to match what the shader
declares. How do we check that without a code generator, or a hand-written
description of every structure?

The compiler can say how it laid a type out. `@layout_count(T)` is how many
scalars `T` holds, and `@layout_path`, `@layout_offset`, `@layout_size` and
`@layout_scalar` describe each one: `p1.y`, at byte 12, 4 bytes, a
`@fbit32`. Reflection gave the shader's side as `Leaf`s. So the check walks
both lists together:

```lilac
// file: src/Waffle/Shaders/parameters.lilac
/// Checks that `T` is laid out as `resource`'s elements are, scalar by
/// scalar; fails saying where they differ and how to fix it.
check_buffer_layout[T]: function (resource: readonly Resource) nothing else problem: String {
    name: readonly String = ref resource.name
    size: Int = @size_of(T) as Int
    if size != resource.stride {
        problem = String.new($"`{name}` has {resource.stride}-byte elements in the shader, and this Lilac type is {size} bytes")
        fail
    }
    count: Int = @layout_count(T) as Int
    if count != resource.leaves.get_count() {
        problem = String.new($"`{name}`'s elements have {resource.leaves.get_count()} scalars in the shader and {count} in Lilac")
        fail
    }
    i: Int = 0
    loop if i < count {
        at: @bit_native = i as @bit_native
        leaf: readonly Leaf = ref resource.leaves.read(i)
        lilac_path: String = String.new(@layout_path(T, at))
        lilac_field: String = first_segment(lilac_path)
        shader_field: String = first_segment(leaf.path)
        if not shader_field.is_empty() and lilac_field != shader_field {
            problem = String.new($"`{name}`: the shader's field `{shader_field}` is `{lilac_field}` in Lilac; the fields must have the shader's names, in its order")
            fail
        }
        offset: Int = @layout_offset(T, at) as Int
        if offset != leaf.offset {
            problem = String.new($"`{name}` element `{leaf.path}` is at byte {leaf.offset} in the shader and byte {offset} in Lilac (`{lilac_path}`): the shader aligns a float3 to 16 bytes, so use a Vector4, or add a Float32 of padding before `{lilac_field}`")
            fail
        }
        scalar: String = String.new(@layout_scalar(T, at))
        wanted: @byte_buffer = if leaf.kind == .Float then "@fbit32" else "@bit32"
        if scalar != wanted or (@layout_size(T, at) as Int) != 4 as Int {
            problem = String.new($"`{name}` element `{leaf.path}` is a 32-bit {if leaf.kind == .Float then "float" else "integer"} in the shader and `{scalar}` in Lilac (`{lilac_path}`)")
            fail
        }
        i += 1
    }
}

/// A function per type, whose address names the type.
type_marker[T]: function () nothing {}

private {
    /// The text before the first `.` or `[`.
    first_segment: function (path: readonly String) segment: String {
        segment = String.new("")
        view: StringByteView = path.bytes()
        loop if view.next() -> byte: Byte {
            if byte == 46 as Byte or byte == 91 as Byte {
                return
            }
            segment.add_bytes_lossy(UnsafeSlice[Byte].new(ref byte, 1))
        }
    }

    property_named: function (layout: readonly ShaderLayout, path: readonly String) index: Int else nothing {
        index = 0
        loop if index < layout.properties.get_count() {
            if layout.properties.read(index).path == path {
                return
            }
            index += 1
        }
        fail
    }

    resource_named: function (layout: readonly ShaderLayout, name: readonly String) index: Int else nothing {
        index = 0
        loop if index < layout.resources.get_count() {
            if layout.resources.read(index).name == name {
                return
            }
            index += 1
        }
        fail
    }

    kind_text: function (kind: TextureKind) @byte_buffer => if kind == .Volume then "3D" else if kind == .Layers then "layered" else "flat"
}
```

A Lilac structure is the C struct with its fields in order, and Slang's
`StructuredBuffer` packs the same way, with one exception the message
names: a `float3` is aligned to 16 bytes. `type_marker[T]` gives each type
an identity, the address of a function per instance, so each buffer is
checked once per Lilac type, not per bind.

## Cooked files

The format is as boring as possible: little-endian 32-bit words, and
length-prefixed bytes.

```lilac
// file: src/Waffle/Shaders/cook.lilac
using Standard
using Standard.Collections

// A cooked shader (`assets/shaders/<name>.shader`) is one file's compile
// for every target: each stage's rewritten code, the slot plan, the
// properties, resources and attributes, and the files the compile read.
// Debug builds write one after every successful compile; Release builds
// read only these, so they ship without Slang.

/// Change when the format below changes: old files then fail to load.
COOKED_VERSION: Uint32 => 2

/// Little-endian, like every target this engine has.
ByteWriter: structure {
    bytes: List[Byte]

    new: function () ByteWriter => ByteWriter { bytes = List[Byte].new() }

    u32: function (self, value: Uint32) nothing {
        bits: Bits32 = value.to_bits()
        self.bytes.add(bits.intersection(0xFF as Bits32).to_uint32().to_uint8_wrapping())
        self.bytes.add(bits.shift_right(8).intersection(0xFF as Bits32).to_uint32().to_uint8_wrapping())
        self.bytes.add(bits.shift_right(16).intersection(0xFF as Bits32).to_uint32().to_uint8_wrapping())
        self.bytes.add(bits.shift_right(24).to_uint32().to_uint8_wrapping())
    }

    int: function (self, value: Int) nothing {
        self.u32(value.to_uint32_wrapping())
    }

    flag: function (self, value: Bool) nothing {
        self.u32(if value then 1 as Uint32 else 0 as Uint32)
    }

    float: function (self, value: Float32) nothing {
        self.u32(value.to_bits())
    }

    maybe: function (self, value: Optional[Int]) nothing {
        if value.read() -> found: readonly Int {
            self.flag(true)
            self.int(found)
        } else {
            self.flag(false)
        }
    }

    text: function (self, value: readonly String) nothing {
        view: StringByteView = value.bytes()
        self.int(view.get_count())
        loop if view.next() -> byte: Byte {
            self.bytes.add(byte)
        }
    }

    blob: function (self, data: readonly List[Byte]) nothing {
        self.int(data.get_count())
        self.bytes.add_slice(data.get_unsafe_slice())
    }
}

/// Reads what `ByteWriter` wrote; fails when the bytes end early.
ByteReader: structure {
    bytes: List[Byte]
    at: Int

    u32: function (self) value: Uint32 else nothing {
        if self.at + 4 > self.bytes.get_count() {
            fail
        }
        value = (self.bytes.read(self.at) as Uint32)
            + (self.bytes.read(self.at + 1) as Uint32) * 256
            + (self.bytes.read(self.at + 2) as Uint32) * 65536
            + (self.bytes.read(self.at + 3) as Uint32) * 16777216
        self.at += 4
    }

    int: function (self) value: Int else nothing {
        raw: Uint32 = self.u32() else {
            fail
        }
        value = raw.to_int32_wrapping() as Int
    }

    flag: function (self) value: Bool else nothing {
        raw: Uint32 = self.u32() else {
            fail
        }
        value = raw != 0 as Uint32
    }

    float: function (self) value: Float32 else nothing {
        raw: Uint32 = self.u32() else {
            fail
        }
        value = Float32.from_bits(raw)
    }

    maybe: function (self) value: Optional[Int] else nothing {
        value = .None
        present: Bool = self.flag() else {
            fail
        }
        if present {
            found: Int = self.int() else {
                fail
            }
            value = .Some(found)
        }
    }

    text: function (self) value: String else nothing {
        count: Int = self.int() else {
            fail
        }
        if count < 0 or self.at + count > self.bytes.get_count() {
            fail
        }
        made: String = String.from_bytes(self.bytes.view_range(Range.of(self.at, self.at + count)).unsafe_slice()) else {
            fail
        }
        value = made
        self.at += count
    }

    blob: function (self) value: List[Byte] else nothing {
        count: Int = self.int() else {
            fail
        }
        if count < 0 or self.at + count > self.bytes.get_count() {
            fail
        }
        value = List[Byte].new()
        value.add_view(self.bytes.view_range(Range.of(self.at, self.at + count)))
        self.at += count
    }
}
```

```lilac
// file: src/Waffle/Shaders/cook.lilac
/// A compiled shader as one file's bytes.
cook_shader: function (shader: readonly CompiledShader) out: ByteWriter {
    out = ByteWriter.new()
    out.u32(COOKED_VERSION)
    out.text(shader.name)
    out.int(shader.dependencies.get_count())
    d: Int = 0
    loop if d < shader.dependencies.get_count() {
        out.text(shader.dependencies.read(d))
        d += 1
    }
    out.int(shader.targets.get_count())
    t: Int = 0
    loop if t < shader.targets.get_count() {
        write_target(ref out, shader.targets.read(t))
        t += 1
    }
}

/// Reads a cooked shader back; fails when the file is cut short or comes
/// from another version of the engine.
read_cooked: function (bytes: List[Byte]) shader: CompiledShader else problem: String {
    input: ByteReader = ByteReader { bytes = bytes, at = 0 }
    version: Uint32 = input.u32() else {
        problem = String.new("it is empty")
        fail
    }
    if version != COOKED_VERSION {
        problem = String.new("it is from another version of the engine: cook the shaders again")
        fail
    }
    read: CompiledShader = read_shader(ref input) else {
        problem = String.new("it ends early: cook the shaders again")
        fail
    }
    shader = read
}

private {
    write_slots: function (out: ref ByteWriter, slots: readonly StageSlots) nothing {
        out.maybe(slots.compute)
        out.maybe(slots.vertex)
        out.maybe(slots.fragment)
    }

    read_slots: function (input: ref ByteReader) slots: StageSlots else nothing {
        compute: Optional[Int] = input.maybe() else {
            fail
        }
        vertex: Optional[Int] = input.maybe() else {
            fail
        }
        fragment: Optional[Int] = input.maybe() else {
            fail
        }
        slots = StageSlots { compute = compute, vertex = vertex, fragment = fragment }
    }

    write_target: function (out: ref ByteWriter, code: readonly TargetCode) nothing {
        out.u32(@tag(code.target))
        out.u32(@tag(code.state.blend))
        out.int(@tag(code.state.depth_test) as Int)
        out.flag(code.state.depth_write)
        out.int(@tag(code.state.cull) as Int)
        out.int(@tag(code.state.topology) as Int)
        out.int(code.stages.get_count())
        s: Int = 0
        loop if s < code.stages.get_count() {
            stage: readonly StageCode = ref code.stages.read(s)
            out.u32(@tag(stage.stage))
            out.text(stage.entry)
            out.blob(stage.code)
            out.int(stage.samplers)
            out.int(stage.storage_buffers)
            out.int(stage.images)
            out.int(stage.writes)
            out.int(stage.uniform_buffers)
            out.int(stage.threads.x)
            out.int(stage.threads.y)
            out.int(stage.threads.z)
            s += 1
        }
        layout: readonly ShaderLayout = ref code.layout
        out.int(layout.buffers.get_count())
        b: Int = 0
        loop if b < layout.buffers.get_count() {
            buffer: readonly UniformBuffer = ref layout.buffers.read(b)
            out.text(buffer.name)
            out.int(buffer.size)
            write_slots(ref out, buffer.slots)
            b += 1
        }
        out.int(layout.properties.get_count())
        p: Int = 0
        loop if p < layout.properties.get_count() {
            property: readonly Property = ref layout.properties.read(p)
            out.text(property.path)
            out.u32(@tag(property.shape.kind))
            out.int(property.shape.components)
            out.int(property.buffer)
            out.int(property.offset)
            out.int(property.count)
            out.int(property.stride)
            if property.default.read() -> value: readonly Float32 {
                out.flag(true)
                out.float(value)
            } else {
                out.flag(false)
            }
            p += 1
        }
        out.int(layout.resources.get_count())
        r: Int = 0
        loop if r < layout.resources.get_count() {
            resource: readonly Resource = ref layout.resources.read(r)
            out.text(resource.name)
            out.u32(@tag(resource.class))
            out.u32(@tag(resource.kind))
            if resource.format.read() -> format: readonly SDL.GPU.TextureFormat {
                out.flag(true)
                out.int(@tag(format) as Int)
            } else {
                out.flag(false)
            }
            out.int(@tag(resource.sampler.filter) as Int)
            out.int(@tag(resource.sampler.address) as Int)
            out.int(resource.stride)
            out.int(resource.leaves.get_count())
            l: Int = 0
            loop if l < resource.leaves.get_count() {
                leaf: readonly Leaf = ref resource.leaves.read(l)
                out.text(leaf.path)
                out.int(leaf.offset)
                out.u32(@tag(leaf.kind))
                l += 1
            }
            write_slots(ref out, resource.slots)
            r += 1
        }
    }

    read_shader: function (input: ref ByteReader) shader: CompiledShader else nothing {
        name: String = input.text() else {
            fail
        }
        shader = CompiledShader { name = name, targets = List[TargetCode].new(), dependencies = List[String].new() }
        dependencies: Int = input.int() else {
            fail
        }
        loop if dependencies > 0 {
            path: String = input.text() else {
                fail
            }
            shader.dependencies.add(path)
            dependencies -= 1
        }
        targets: Int = input.int() else {
            fail
        }
        loop if targets > 0 {
            code: TargetCode = read_target(ref input) else {
                fail
            }
            shader.targets.add(code)
            targets -= 1
        }
    }

    read_target: function (input: ref ByteReader) code: TargetCode else nothing {
        target: Uint32 = input.u32() else {
            fail
        }
        blend: Uint32 = input.u32() else {
            fail
        }
        depth_test: Int = input.int() else {
            fail
        }
        depth_write: Bool = input.flag() else {
            fail
        }
        cull: Int = input.int() else {
            fail
        }
        topology: Int = input.int() else {
            fail
        }
        code = TargetCode {
            target = @from_tag(ShaderTarget, target)
            stages = List[StageCode].new()
            layout = ShaderLayout.new()
            state = GraphicsState {
                blend = @from_tag(BlendMode, blend)
                depth_test = @from_tag(SDL.GPU.CompareOp, depth_test.to_int32_wrapping())
                depth_write = depth_write
                cull = @from_tag(SDL.GPU.CullMode, cull.to_int32_wrapping())
                topology = @from_tag(SDL.GPU.PrimitiveType, topology.to_int32_wrapping())
            }
        }
        stages: Int = input.int() else {
            fail
        }
        loop if stages > 0 {
            stage: Uint32 = input.u32() else {
                fail
            }
            entry: String = input.text() else {
                fail
            }
            bytes: List[Byte] = input.blob() else {
                fail
            }
            samplers: Int = input.int() else {
                fail
            }
            storage_buffers: Int = input.int() else {
                fail
            }
            images: Int = input.int() else {
                fail
            }
            writes: Int = input.int() else {
                fail
            }
            uniform_buffers: Int = input.int() else {
                fail
            }
            x: Int = input.int() else {
                fail
            }
            y: Int = input.int() else {
                fail
            }
            z: Int = input.int() else {
                fail
            }
            code.stages.add(StageCode {
                stage = @from_tag(Stage, stage)
                entry = entry
                code = bytes
                samplers = samplers
                storage_buffers = storage_buffers
                images = images
                writes = writes
                uniform_buffers = uniform_buffers
                threads = ThreadCount { x = x, y = y, z = z }
            })
            stages -= 1
        }
        buffers: Int = input.int() else {
            fail
        }
        loop if buffers > 0 {
            name: String = input.text() else {
                fail
            }
            size: Int = input.int() else {
                fail
            }
            slots: StageSlots = read_slots(ref input) else {
                fail
            }
            code.layout.buffers.add(UniformBuffer { name = name, size = size, start = 0, slots = slots })
            buffers -= 1
        }
        properties: Int = input.int() else {
            fail
        }
        loop if properties > 0 {
            path: String = input.text() else {
                fail
            }
            kind: Uint32 = input.u32() else {
                fail
            }
            components: Int = input.int() else {
                fail
            }
            buffer: Int = input.int() else {
                fail
            }
            offset: Int = input.int() else {
                fail
            }
            count: Int = input.int() else {
                fail
            }
            stride: Int = input.int() else {
                fail
            }
            has_default: Bool = input.flag() else {
                fail
            }
            default: Optional[Float32] = .None
            if has_default {
                value: Float32 = input.float() else {
                    fail
                }
                default = .Some(value)
            }
            code.layout.properties.add(Property {
                path = path
                shape = ValueShape { kind = @from_tag(ScalarKind, kind), components = components }
                buffer = buffer
                offset = offset
                count = count
                stride = stride
                default = default
            })
            properties -= 1
        }
        resources: Int = input.int() else {
            fail
        }
        loop if resources > 0 {
            name: String = input.text() else {
                fail
            }
            class: Uint32 = input.u32() else {
                fail
            }
            kind: Uint32 = input.u32() else {
                fail
            }
            has_format: Bool = input.flag() else {
                fail
            }
            format: Optional[SDL.GPU.TextureFormat] = .None
            if has_format {
                value: Int = input.int() else {
                    fail
                }
                format = .Some(@from_tag(SDL.GPU.TextureFormat, value.to_int32_wrapping()))
            }
            filter: Int = input.int() else {
                fail
            }
            address: Int = input.int() else {
                fail
            }
            stride: Int = input.int() else {
                fail
            }
            leaves: List[Leaf] = List[Leaf].new()
            leaf_count: Int = input.int() else {
                fail
            }
            loop if leaf_count > 0 {
                path: String = input.text() else {
                    fail
                }
                offset: Int = input.int() else {
                    fail
                }
                leaf_kind: Uint32 = input.u32() else {
                    fail
                }
                leaves.add(Leaf { path = path, offset = offset, kind = @from_tag(ScalarKind, leaf_kind) })
                leaf_count -= 1
            }
            slots: StageSlots = read_slots(ref input) else {
                fail
            }
            code.layout.resources.add(Resource {
                name = name
                class = @from_tag(ResourceClass, class)
                kind = @from_tag(TextureKind, kind)
                format = format
                sampler = SamplerSettings {
                    filter = @from_tag(SDL.GPU.Filter, filter.to_int32_wrapping())
                    address = @from_tag(SDL.GPU.AddressMode, address.to_int32_wrapping())
                }
                stride = stride
                leaves = leaves
                slots = slots
            })
            resources -= 1
        }
        code.layout.finish()
    }
}
```

Bump `COOKED_VERSION` whenever the format changes, so that an old file gives a
clear error instead of nonsense.

A cooked shader carries both targets' code and its full layout, so a
Release build still has every name, and every check in this chapter still
runs. The by-name API is exactly the same code. The pictures from Release
and Debug builds come out **byte-identical**, so there's no second code
path to go wrong.

## Try it

The engine calls `reload_changed` every frame (chapter 15). With a game
running in Debug, edit a shader's maths and save. In under a second the
console prints `reloaded Fog` and the picture changes. Then break the shader
with a typo, save again, and notice that the picture stays as it was while
the console shows Slang's error.
