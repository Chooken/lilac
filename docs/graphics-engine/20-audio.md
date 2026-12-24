# 20. Audio that knows the world

You left audio to me, so here's the reasoning. A realistic sidescroller's sound has
the same job as its light: to make the place feel like a place. The expensive way is a
full acoustic simulation. The cheap way, flat stereo panning, wastes the fact that **the
engine already knows the shape of the world**, because the light field builds a distance
field of it every frame.

So the audio design is modest, and borrows that data:

| Effect | How it's done |
| --- | --- |
| A wall between you and a sound muffles it | March the line from listener to source through the distance field, close a low-pass filter by how much solid it crossed |
| A cave rings | Sample 16 directions, count how many meet something nearby, and feed that into an echo |
| Under the water, everything is muffled | Clamp every filter's cutoff |
| Places have ambience | Looping beds, crossfaded when the region changes |

Voices come from SDL_mixer 3, through the `SDL.Mixer` wrappers in
`libraries/SDL/Mixer` (`Mixer`, `Sound`, `Track`, `Group`), so there's no need
for a mixer of our own. As everywhere in Waffle, a game never sees them: it
names sounds by a string and positions by the world's coordinates.

> **This module has been compiled and its logic unit-tested, but it hasn't yet been run
> against SDL_mixer.** SDL_mixer was not built for the machine this was written on.
> Expect to spend a little time here the first time you link it.

## The sound field

Sound reads a copy of the distance field in main memory. A few frames old is fine for
ears.

```lilac
// file: src/Waffle/Audio/audio.lilac
using Waffle.Math
using Standard
using Standard.C
using Standard.Collections
using Standard.Testing
using Standard.Sync as Sync

/// How sound travels: a copy, in main memory, of the distance field the
/// light already built. A few frames old is fine for ears.
SoundField: structure {
    width: Int
    height: Int
    origin: Vector2
    /// World units from each cell to the nearest solid; 0 inside one.
    distance: List[Float32]

    empty: function () SoundField => SoundField { width = 0, height = 0, origin = Vector2.new(0.0, 0.0), distance = List[Float32].new() }

    /// Takes a copy of the light's distance field: `width` by `height` values
    /// from `first`, read back from the texture the board calls `sdf`.
    read_from: function (self, first: ref Float32, width: Int, height: Int, origin: Vector2) nothing {
        self.width = width
        self.height = height
        self.origin = origin
        self.distance.remove_range(Range.of(0, self.distance.get_count()))
        self.distance.reserve(width * height)
        i: Int = 0
        loop if i < width * height {
            self.distance.add(@ptr_add(ref first as ref unknown, (i * 4).to_uint_wrapping() as @bit_native) as ref Float32)
            i += 1
        }
    }

    /// Whether a world position is inside something; off the field is open.
    is_solid: function (self: readonly SoundField, p: Vector2) solid: Bool {
        solid = false
        x: Int = (p.x - self.origin.x).floor().to_int_truncated()
        y: Int = (p.y - self.origin.y).floor().to_int_truncated()
        if x >= 0 and y >= 0 and x < self.width and y < self.height {
            solid = self.distance.read(y * self.width + x) <= 0.0
        }
    }

    /// How muffled a sound at `b` is at `a`, 0 to 1: every 4 units of solid
    /// the straight line crosses takes away more.
    occlusion: function (self: readonly SoundField, a: Vector2, b: Vector2) amount: Float32 {
        delta: Vector2 = b - a
        length: Float32 = delta.length()
        steps: Int = (length / 4.0).ceil().to_int_truncated().max(1)
        inside: Int = 0
        i: Int = 0
        loop if i <= steps {
            if self.is_solid(a + delta * (to_f32(i) / to_f32(steps))) {
                inside += 1
            }
            i += 1
        }
        amount = 1.0 - Float32.exp(0.0 - to_f32(inside) * 0.12)
    }

    /// How closed in `at` is, 0 to 1: the share of 16 directions that meet
    /// something within 200 units. A cave rings; a plain does not.
    enclosure: function (self: readonly SoundField, at: Vector2) amount: Float32 {
        hits: Int = 0
        d: Int = 0
        loop if d < 16 {
            angle: Float32 = to_f32(d) * 0.392699
            r: Float32 = 8.0
            loop if r < 200.0 {
                if self.is_solid(at + Vector2.new(Float32.cos(angle) * r, Float32.sin(angle) * r)) {
                    hits += 1
                    break
                }
                r += 8.0
            }
            d += 1
        }
        amount = to_f32(hits) / 16.0
    }
}
```

## Filters on the audio thread

A one-pole low-pass is the simplest filter there is: each output moves part of the way
from the last output to the new input. The fraction is `1 - exp(-2π * cutoff / rate)`.

The audio thread is a hard real-time context. The callback can't allocate, can't take a
lock, and can't panic, or the sound will glitch. The game thread communicates with it
through an atomic integer, the fraction times 65536, because atomics are integers.

`filter_voice` is an ordinary Lilac function. `SDL.Mixer`'s `set_filter` takes it as
a function value (`ref filter_voice`) with a pointer to the voice's filter, and calls it
from the audio thread through one `export`ed trampoline of its own, the C function
pointer SDL_mixer wants.

```lilac
// file: src/Waffle/Audio/audio.lilac
/// The share of the difference a one-pole low-pass closes each sample, as
/// 1/65536ths, so that it crosses threads in an atomic.
one_pole: function (cutoff_hz: Float32, rate: Float32) step: Int =>
    ((1.0 - Float32.exp(0.0 - cutoff_hz * 6.283185 / rate)) * 65536.0).to_int_truncated()

/// A voice's low-pass. `step` is set by the game; the rest belongs to the
/// audio thread.
VoiceFilter: structure {
    step: Sync.AtomicInt
    left: Float32
    right: Float32
}

/// Runs on the audio thread: no allocating, no locks, nothing that can
/// panic. SDL_mixer calls it with interleaved floats.
filter_voice: function (state: ref unknown, samples: UnsafeSlice[Float32], channels: Int) nothing {
    filter: ref VoiceFilter = state as ref VoiceFilter
    amount: Float32 = to_f32(filter.step.get()) / 65536.0
    total: Int = samples.get_count()
    i: Int = 0
    loop if i < total {
        sample: ref Float32 = ref samples.get(i)
        if channels >= 2 and i % 2 == 1 {
            filter.right += (sample - filter.right) * amount
            sample = filter.right
        } else {
            filter.left += (sample - filter.left) * amount
            sample = filter.left
        }
        i += 1
    }
}
```

## The echo

One feedback delay of about a quarter of a second is the cheapest reverb there is. It
runs once, on the mix of all the sound effects.

```lilac
// file: src/Waffle/Audio/audio.lilac
ECHO_FRAMES: Int => 11025

/// One feedback delay on the sound-effects bus: the cheap reverb a cave
/// needs. `level` is set by the game from the listener's enclosure.
Echo: structure {
    level: Sync.AtomicInt
    write_at: Int
    left: @array(Float32, 11025)
    right: @array(Float32, 11025)

    /// No echo yet: the delay lines hold silence, which is 0.0.
    new: function () Echo => Echo {
        level = Sync.AtomicInt.new(0)
        write_at = 0
        left = @array(Float32, 11025) {}
        right = @array(Float32, 11025) {}
    }

    /// Mixes the delayed signal in and feeds the result back, over
    /// interleaved stereo samples.
    run: function (self, samples: UnsafeSlice[Float32]) nothing {
        amount: Float32 = to_f32(self.level.get()) / 65536.0
        i: Int = 0
        loop if i + 1 < samples.get_count() {
            l: ref Float32 = ref samples.get(i)
            r: ref Float32 = ref samples.get(i + 1)
            at: @bit_native = self.write_at.to_uint_wrapping() as @bit_native
            old_l: Float32 = @array_at(ref self.left, at)
            old_r: Float32 = @array_at(ref self.right, at)
            @array_at(ref self.left, at) = l + old_l * 0.55
            @array_at(ref self.right, at) = r + old_r * 0.55
            l = l + old_l * amount
            r = r + old_r * amount
            self.write_at = (self.write_at + 1) % ECHO_FRAMES
            i += 2
        }
    }
}

echo_group: function (state: ref unknown, samples: UnsafeSlice[Float32], channels: Int) nothing {
    if channels == 2 {
        echo: ref Echo = state as ref Echo
        echo.run(samples)
    }
}
```

## Voices and the engine

32 voices are created once and reused round-robin. They must never move, because the
audio thread holds pointers to their filters. That's why `reserve` is called before the
loop that fills the list: a `List` that grew would move its elements.

```lilac
// file: src/Waffle/Audio/audio.lilac
VOICES: Int => 32

private {
    /// One sound playing in the world.
    Voice: structure {
        track: SDL.Mixer.Track
        position: Vector2
        gain: Float32
        filter: VoiceFilter
    }
}

private {
    BankEntry: structure {
        name: String
        sound: SDL.Mixer.Sound
    }
}

private {
    /// A looping sound for a place: wind on the hills, drips in a cave.
    Bed: structure {
        name: String
        track: SDL.Mixer.Track
        gain: Float32
        target: Float32
    }
}
```

```lilac
// file: src/Waffle/Audio/audio.lilac
/// Everything the game hears. Sounds are named, positions are world
/// positions, and the world's own shape decides how they sound.
AudioEngine: structure {
    private {
        mixer: SDL.Mixer.Mixer
        effects: SDL.Mixer.Group
        voices: List[Voice]
        bank: List[BankEntry]
        beds: List[Bed]
        echo: unsafe ref Echo
        rate: Float32
        next_voice: Int
        listener: Vector2
        underwater: Bool
    }
```

```lilac
// file: src/Waffle/Audio/audio.lilac
    /// Opens the default device. The voices never move again, because the
    /// audio thread holds their filters' addresses.
    start: function (game: readonly Engine) engine: AudioEngine {
        audio: SDL.AudioSystem = game.sdl.audio() else -> error: SDL.Error {
            @panic($"starting SDL's audio: {error}")
        }
        mixer: SDL.Mixer.Mixer = SDL.Mixer.Mixer.open(audio) else -> error: SDL.Error {
            @panic($"opening the audio device: {error}")
        }
        effects: SDL.Mixer.Group = SDL.Mixer.Group.new(mixer) else -> error: SDL.Error {
            @panic($"making the effects bus: {error}")
        }
        engine = AudioEngine {
            mixer = mixer
            effects = effects
            voices = List[Voice].new()
            bank = List[BankEntry].new()
            beds = List[Bed].new()
            echo = ref Standard.Heap.get_default_allocator().unsafe_create[Echo](Echo.new())
            rate = 48000.0
            next_voice = 0
            listener = Vector2.new(0.0, 0.0)
            underwater = false
        }
        if mixer.sample_rate() -> rate: Int {
            engine.rate = to_f32(rate)
        }
        engine.voices.reserve(VOICES)
        i: Int = 0
        loop if i < VOICES {
            track: SDL.Mixer.Track = SDL.Mixer.Track.new(mixer) else -> error: SDL.Error {
                @panic($"making a voice: {error}")
            }
            track.set_group(engine.effects) else -> error: SDL.Error {
                @panic($"putting a voice on the effects bus: {error}")
            }
            engine.voices.add(Voice {
                track = track
                position = Vector2.new(0.0, 0.0)
                gain = 0.0
                filter = VoiceFilter { step = Sync.AtomicInt.new(65536), left = 0.0, right = 0.0 }
            })
            voice: ref Voice = ref engine.voices.get(i)
            voice.track.set_filter(ref filter_voice, ref voice.filter as ref unknown) else -> error: SDL.Error {
                @panic($"filtering a voice: {error}")
            }
            i += 1
        }
        engine.effects.set_filter(ref echo_group, ref engine.echo as ref unknown) else -> error: SDL.Error {
            @panic($"adding the echo: {error}")
        }
    }
```

`play_at` takes a name, a world position and a gain. It's the only call most of the game
needs.

```lilac
// file: src/Waffle/Audio/audio.lilac
    /// Loads a sound under `name`.
    load: function (self, name: @byte_buffer, path: readonly String) nothing {
        sound: SDL.Mixer.Sound = SDL.Mixer.Sound.load(self.mixer, path) else -> error: SDL.Error {
            @panic($"loading the sound `{name}` from {path}: {error}")
        }
        self.bank.add(BankEntry { name = String.new(name), sound = sound })
    }

    /// Plays a loaded sound once, at a world position.
    play_at: function (self, name: @byte_buffer, position: Vector2, gain: Float32) nothing {
        voice: ref Voice = ref self.voices.get(self.next_voice)
        self.next_voice = (self.next_voice + 1) % VOICES
        voice.track.set_sound(self.sound_named(name)) else -> error: SDL.Error {
            @panic($"setting the sound `{name}`: {error}")
        }
        voice.position = position
        voice.gain = gain
        self.aim(ref voice, SoundField.empty())
        voice.track.play(0) else -> error: SDL.Error {
            @panic($"playing the sound `{name}`: {error}")
        }
    }

    /// Starts a looping bed, silent until `set_bed` turns it up.
    add_bed: function (self, name: @byte_buffer) nothing {
        track: SDL.Mixer.Track = SDL.Mixer.Track.new(self.mixer) else -> error: SDL.Error {
            @panic($"making the bed `{name}`: {error}")
        }
        track.set_sound(self.sound_named(name)) else -> error: SDL.Error {
            @panic($"setting the bed `{name}`: {error}")
        }
        set_gain(track, 0.0)
        track.play(-1) else -> error: SDL.Error {
            @panic($"playing the bed `{name}`: {error}")
        }
        self.beds.add(Bed { name = String.new(name), track = track, gain = 0.0, target = 0.0 })
    }

    /// Fades to the bed called `name`, and every other bed out.
    set_bed: function (self, name: @byte_buffer) nothing {
        i: Int = 0
        loop if i < self.beds.get_count() {
            self.beds.get(i).target = if self.beds.read(i).name == name then 1.0 else 0.0
            i += 1
        }
    }
```

Once a frame, every playing voice is re-aimed, so a sound changes as the player walks
behind something.

```lilac
// file: src/Waffle/Audio/audio.lilac
    /// Once a frame: moves the ears and re-aims every voice.
    update: function (self, listener: Vector2, underwater: Bool, field: readonly SoundField, seconds: Float32) nothing {
        self.listener = listener
        self.underwater = underwater
        i: Int = 0
        loop if i < self.voices.get_count() {
            voice: ref Voice = ref self.voices.get(i)
            if voice.track.is_playing() {
                self.aim(ref voice, field)
            }
            i += 1
        }
        self.echo.level.set((field.enclosure(listener) * 0.5 * 65536.0).to_int_truncated())
        i = 0
        loop if i < self.beds.get_count() {
            bed: ref Bed = ref self.beds.get(i)
            bed.gain += (bed.target - bed.gain) * (seconds * 1.5).min(1.0)
            set_gain(bed.track, bed.gain)
            i += 1
        }
    }

    @on_drop: function (self) nothing {
        // The bus stops reading the echo before it goes.
        self.effects.clear_filter()
        Standard.Heap.get_default_allocator().unsafe_destroy[Echo](ref self.echo)
    }

    private {
        sound_named: function (self: readonly AudioEngine, name: @byte_buffer) sound: SDL.Mixer.Sound {
            i: Int = 0
            loop if i < self.bank.get_count() {
                if self.bank.read(i).name == name {
                    sound = self.bank.read(i).sound
                    return
                }
                i += 1
            }
            @panic($"no sound is loaded as `{name}`")
        }
```

```lilac
// file: src/Waffle/Audio/audio.lilac
        /// Sets a voice's gain, pan and filter from where it is and what is
        /// in the way.
        aim: function (self: readonly AudioEngine, voice: ref Voice, field: readonly SoundField) nothing {
            delta: Vector2 = voice.position - self.listener
            falloff: Float32 = 1.0 / (1.0 + delta.length() / 120.0)
            occlusion: Float32 = field.occlusion(self.listener, voice.position)
            cutoff: Float32 = cutoff_for(occlusion, self.underwater)
            voice.filter.step.set(one_pole(cutoff, self.rate))
            set_gain(voice.track, voice.gain * falloff * (1.0 - occlusion * 0.6))
            pan: Float32 = (delta.x / 300.0).clamp(-1.0, 1.0) * 0.5 + 0.5
            voice.track.set_stereo(Float32.cos(pan * 1.5707963), Float32.sin(pan * 1.5707963)) else -> error: SDL.Error {
                @panic($"panning a voice: {error}")
            }
        }
    }
}

private {
    /// Sets a track's gain; SDL_mixer refuses one only for a broken track.
    set_gain: function (track: readonly SDL.Mixer.Track, gain: Float32) nothing {
        track.set_gain(gain) else -> error: SDL.Error {
            @panic($"setting a gain: {error}")
        }
    }
}
```

```lilac
// file: src/Waffle/Audio/audio.lilac
/// Walls close the filter down; so does being under water.
cutoff_for: function (occlusion: Float32, underwater: Bool) cutoff: Float32 {
    cutoff = 18000.0 + (500.0 - 18000.0) * occlusion
    if underwater {
        cutoff = cutoff.min(900.0)
    }
}
```

## Tests

The filter maths and the geometry can be tested without any audio device. These cover
what's most likely to go wrong silently.

```lilac
// file: src/Waffle/Audio/audio.lilac
wall_field: function () field: SoundField {
    field = SoundField.empty()
    field.width = 100
    field.height = 10
    y: Int = 0
    loop if y < 10 {
        x: Int = 0
        loop if x < 100 {
            field.distance.add(if x >= 40 and x < 60 then 0.0 else 8.0)
            x += 1
        }
        y += 1
    }
}

test "a wall in the way muffles a sound and clear air does not" {
    field: SoundField = wall_field()
    expect_equal[Float32](field.occlusion(Vector2.new(5.0, 5.0), Vector2.new(35.0, 5.0)), 0.0)
    through: Float32 = field.occlusion(Vector2.new(5.0, 5.0), Vector2.new(95.0, 5.0))
    expect(through > 0.3 and through < 1.0)
}

test "a field read from memory knows where its solids are" {
    values: List[Float32] = List[Float32].new()
    values.add(5.0)
    values.add(0.0)
    values.add(5.0)
    values.add(5.0)
    field: SoundField = SoundField.empty()
    field.read_from(ref values.get(0), 2, 2, Vector2.new(100.0, 200.0))
    expect(field.is_solid(Vector2.new(101.5, 200.5)))
    expect(not field.is_solid(Vector2.new(100.5, 200.5)))
    expect(not field.is_solid(Vector2.new(0.0, 0.0)))
}

test "being under water closes the filter whatever the walls" {
    expect(cutoff_for(0.0, false) > 15000.0)
    expect(cutoff_for(1.0, false) < 1000.0)
    expect(cutoff_for(0.0, true) <= 900.0)
}

test "the low-pass step shrinks as the cutoff falls" {
    expect(one_pole(500.0, 48000.0) < one_pole(5000.0, 48000.0))
    expect(one_pole(20000.0, 48000.0) < 65536)
    expect(one_pole(500.0, 48000.0) > 0)
}

test "the echo comes back a delay later, quieter" {
    echo: ref Echo = ref Standard.Heap.get_default_allocator().unsafe_create[Echo](Echo.new())
    echo.level.set(32768)
    buffer: List[Float32] = List[Float32].new()
    i: Int = 0
    loop if i < 2 * (ECHO_FRAMES + 2) {
        buffer.add(if i < 2 then 1.0 else 0.0)
        i += 1
    }
    echo.run(buffer.get_unsafe_slice())
    expect_equal[Float32](buffer.read(0), 1.0)
    expect_equal[Float32](buffer.read(2), 0.0)
    expect((buffer.read(2 * ECHO_FRAMES) - 0.5).abs() < 0.001)
    Standard.Heap.get_default_allocator().unsafe_destroy[Echo](ref echo)
}
```

## Wiring it in

Build SDL_mixer as a static library the way chapter 1 builds SDL, and add it
to `link.args` after `SDL3-static.lib`. Nothing here is linked until the game
calls it, because dead-code removal drops an unused `AudioEngine` and the SDL
calls under it.

`AudioEngine.start(engine)` opens the default device through the engine's
SDL, so a game makes one after its `Engine`, and drops it before.

The sound field is filled from the distance field the light pass publishes. Queue a
readback every few frames, and when it's done, hand it over. Don't wait for it: keep the
`Readback` and read it once `is_ready` says its copy has finished. Early in a frame, before
the passes run, the board still holds the last frame's field:

```lilac
frame: Frame = engine.begin(ref scene)
if pending.is_none() {
    pending = .Some(frame.read_back(engine.renderer.published("sdf")))
    pending_origin = last_view.domain_origin()
}
engine.show(@move(frame), camera, time, lighting, water)

// Frames later, without waiting:
if pending.read() -> back: readonly Readback {
    if back.is_ready() {
        picture: Picture = back.wait()
        field.read_from(ref picture.pixels.get(0) as ref unknown as ref Float32, picture.width, picture.height, pending_origin)
        pending = .None
    }
}
audio.update(listener, is_underwater, field, seconds)
```

A `Picture`'s texels are 4 bytes each, and the field's are `Float32`s, so the cast
through `ref unknown` reads them as what they are.

Note that the `origin` passed has to be the domain origin of the frame the copy was made
in, and not the current one.

A last thought on music, which is outside the engine: a sidescroller's music reacts best
to where you are and what's happening. `set_bed` already crossfades looping tracks, and
a music system is the same thing with longer, tempo-synced loops.
