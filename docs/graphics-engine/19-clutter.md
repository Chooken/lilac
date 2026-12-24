# 19. Procedural clutter

What makes a world feel lived-in is an accumulation of unimportant things: grass at the
foot of a wall, leaves, stones, litter by a bin. Nobody should have to place all of it by
hand, and that's the point of what Rockstar and others have described: a rule-driven
system fills in the fine detail, and artists control the rules rather than each object.

The design here has one hard requirement: **the result must be a pure function of where
it is.** The world is streamed, so a chunk may be generated many times, in any order, or
on any thread. If the grass at a spot depended on which chunk happened to load first,
it would change when you walked away and came back.

## Rules

A rule says what grows, how much, and where it's allowed.

```lilac
// file: src/Waffle/World/clutter.lilac
using Waffle.Math
using Standard
using Standard.Collections
using Standard.Hash
using Standard.Testing
using Waffle.Curves

/// One kind of thing that grows on the ground.
ScatterRule: structure {
    /// What to place: a shape of the props book.
    shape: Uint32
    material: Uint32
    /// One candidate per this much ground, and the chance it is kept.
    spacing: Float32
    chance: Float32
    /// Rise over run past which it does not grow.
    max_slope: Float32
    scale_low: Float32
    scale_high: Float32
    /// Radians it may lean either way, on top of the slope.
    lean: Float32
    z_low: Float32
    z_high: Float32
    /// How far it starts inside the ground.
    sink: Float32
    color_low: Vector4
    color_high: Vector4
}
```

## Randomness from position

Each choice gets its own random generator, seeded by hashing where it is: the chunk, the
curve within that chunk, the rule, and a cell along the curve. `Standard.Hash.Wyhash`
is a good, fast hash in the standard library. Hashing a five-field structure takes a few
nanoseconds.

```lilac
// file: src/Waffle/World/clutter.lilac
/// Every random choice is a function of where it is, so a chunk comes out
/// the same whatever order chunks load in, on any machine.
CellSeed: structure {
    chunk_x: Int32
    chunk_y: Int32
    curve: Int32
    rule: Int32
    cell: Int32
}

random_for: function (world_seed: @bit64, seed: CellSeed) random: Random {
    bytes: UnsafeSlice[Byte] = UnsafeSlice[Byte].new(ref seed as ref unknown as ref Byte, (@size_of(CellSeed) as Uint).to_int_wrapping())
    random = Random.of((Wyhash.hash(world_seed, bytes) as Uint64).to_uint32_wrapping())
}
```

Notice what this rules out: a single generator shared through the whole scatter. There,
adding a rule, or changing a curve in one place, would shift every random number after it,
and the whole world's grass would change. With this scheme, a change stays local.

## Walking the ground

The scatter walks each curve of the ground's outline, and for each rule, each cell along
it:

```lilac
// file: src/Waffle/World/clutter.lilac
/// Fills ground with its undergrowth, from rules.
Clutter: structure {
    seed: @bit64
    rules: List[ScatterRule]
    /// Rectangles nothing grows in: paths, buildings, set pieces.
    keep_clear: List[Rect]

    new: function (seed: @bit64) Clutter => Clutter {
        seed = seed
        rules = List[ScatterRule].new()
        keep_clear = List[Rect].new()
    }

    /// Adds instances over the upward-facing `count` curves from `first` of
    /// `ground`, inside `box`. `props` is the book the rules' shapes are in.
    scatter: function (self: readonly Clutter, props: readonly ShapeBook, key: ChunkKey, box: Rect, ground: readonly List[CurveData], first: Int, count: Int, out: ref List[InstanceData]) nothing {
        c: Int = 0
        loop if c < count {
            curve: CurveData = ground.read(first + c)
            if is_surface(ground, first, count, curve) {
                r: Int = 0
                loop if r < self.rules.get_count() {
                    self.along_curve(props, key, box, curve, c, r, ref out)
                    r += 1
                }
            }
            c += 1
        }
    }

    private {
```

A *cell* is one spacing's worth of distance along the curve. Spacing is meant in world
units, and a quadratic's parameter isn't uniform in distance, so a small table of
accumulated lengths converts between them. The candidate's place within its cell is
random, and that's what stops the result from looking like a row.

```lilac
// file: src/Waffle/World/clutter.lilac
        along_curve: function (self: readonly Clutter, props: readonly ShapeBook, key: ChunkKey, box: Rect, curve: CurveData, curve_index: Int, rule_index: Int, out: ref List[InstanceData]) nothing {
            rule: readonly ScatterRule = ref self.rules.read(rule_index)
            table: ArcTable = ArcTable.of(curve)
            cells: Int = (table.total / rule.spacing).floor().to_int_truncated()
            cell: Int = 0
            loop if cell < cells {
                random: Random = random_for(self.seed, CellSeed {
                    chunk_x = key.x
                    chunk_y = key.y
                    curve = curve_index.to_int32_wrapping()
                    rule = rule_index.to_int32_wrapping()
                    cell = cell.to_int32_wrapping()
                })
                if random.next() < rule.chance {
                    t: Float32 = table.parameter_at((to_f32(cell) + random.next()) * rule.spacing)
                    self.place(props, box, curve, t, rule, ref random, ref out)
                }
                cell += 1
            }
        }
```

## Placing one thing

Each candidate is tested against the rule, then gets a random size, lean and colour.
The instance is rotated to follow the ground's slope, and sunk slightly into it so that
it doesn't float on an uneven surface.

```lilac
// file: src/Waffle/World/clutter.lilac
        place: function (self: readonly Clutter, props: readonly ShapeBook, box: Rect, curve: CurveData, t: Float32, rule: readonly ScatterRule, random: ref Random, out: ref List[InstanceData]) nothing {
            position: Vector2 = point_at(curve, t)
            direction: Vector2 = tangent_at(curve, t)
            if not box.contains(position) or self.is_kept_clear(position) or direction.x.abs() < 0.0001 {
                return
            }
            slope: Float32 = direction.y / direction.x
            if slope.abs() > rule.max_slope {
                return
            }
            size: Float32 = random.between(rule.scale_low, rule.scale_high)
            angle: Float32 = Float32.atan(slope) + random.between(0.0 - rule.lean, rule.lean)
            mix: Float32 = random.next()
            item: InstanceData = props.instance(rule.shape, rule.material, 0, lerp4(rule.color_low, rule.color_high, mix))
            item.axis_x = Vector2.new(Float32.cos(angle) * size, Float32.sin(angle) * size)
            item.axis_y = Vector2.new(0.0 - Float32.sin(angle) * size, Float32.cos(angle) * size)
            item.translate = Vector2.new(position.x, position.y + rule.sink)
            item.z0 = random.between(rule.z_low, rule.z_high)
            out.add(item)
        }

        is_kept_clear: function (self: readonly Clutter, p: Vector2) clear: Bool {
            clear = false
            i: Int = 0
            loop if i < self.keep_clear.get_count() {
                if self.keep_clear.read(i).contains(p) {
                    clear = true
                    return
                }
                i += 1
            }
        }
    }
}
```

`keep_clear` is the artist's control: rectangles nothing grows in, for paths, buildings
and set pieces. In a real game those would come from level data.

Only the *top* of the ground should grow anything, not its sides or its underside. Rather
than rely on winding direction or a surface-normal convention, this asks the question
directly, using the CPU winding test from chapter 5. Is there air just above this point,
and solid just below?

```lilac
// file: src/Waffle/World/clutter.lilac
lerp4: function (a: Vector4, b: Vector4, t: Float32) Vector4 =>
    Vector4.new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.z + (b.z - a.z) * t, a.w + (b.w - a.w) * t)

tangent_at: function (c: CurveData, t: Float32) Vector2 => (c.p1 - c.p0) * (2.0 * (1.0 - t)) + (c.p2 - c.p1) * (2.0 * t)

/// Air just above the curve's middle, and solid just below it: ground.
is_surface: function (curves: readonly List[CurveData], first: Int, count: Int, curve: CurveData) surface: Bool {
    middle: Vector2 = point_at(curve, 0.5)
    surface = winding_at(curves, first, count, middle - Vector2.new(0.0, 1.5)) == 0
        and winding_at(curves, first, count, middle + Vector2.new(0.0, 1.5)) != 0
}
```

```lilac
// file: src/Waffle/World/clutter.lilac
ARC_SAMPLES: Int => 8

/// Distance along a curve, so that spacing means world units.
ArcTable: structure {
    lengths: @array(Float32, 9)
    total: Float32

    of: function (c: CurveData) table: ArcTable {
        table = ArcTable { lengths = @array(Float32, 9) {}, total = 0.0 }
        previous: Vector2 = c.p0
        i: Int = 1
        loop if i <= ARC_SAMPLES {
            here: Vector2 = point_at(c, to_f32(i) / to_f32(ARC_SAMPLES))
            table.total += (here - previous).length()
            @array_at(ref table.lengths, i.to_uint_wrapping() as @bit_native) = table.total
            previous = here
            i += 1
        }
    }

    /// The parameter `distance` along the curve, by straight-line steps.
    parameter_at: function (self, distance: Float32) t: Float32 {
        i: Int = 1
        loop if i < ARC_SAMPLES and @array_at(ref self.lengths, i.to_uint_wrapping() as @bit_native) < distance {
            i += 1
        }
        low: Float32 = @array_at(ref self.lengths, (i - 1).to_uint_wrapping() as @bit_native)
        high: Float32 = @array_at(ref self.lengths, i.to_uint_wrapping() as @bit_native)
        fraction: Float32 = if high > low then ((distance - low) / (high - low)).clamp(0.0, 1.0) else 0.0
        t = (to_f32(i - 1) + fraction) / to_f32(ARC_SAMPLES)
    }
}
```

## Tests

These pin down the properties that matter: the same result in any order, the placement
actually being on the ground, and the keep-clear zones and the undersides being
respected.

```lilac
// file: src/Waffle/World/clutter.lilac
flat_ground: function (x: Float32) Float32 => 100.0

test_rule: function (shape: Uint32) ScatterRule => ScatterRule {
    shape = shape
    material = 3
    spacing = 4.0
    chance = 1.0
    max_slope = 0.8
    scale_low = 1.0
    scale_high = 1.0
    lean = 0.1
    z_low = -5.0
    z_high = 5.0
    sink = 1.0
    color_low = Vector4.new(0.0, 0.0, 0.0, 1.0)
    color_high = Vector4.new(1.0, 1.0, 1.0, 1.0)
}

/// A book with one prop in it, for the rules to name.
prop_book: function () book: ShapeBook {
    book = ShapeBook.new()
    first: Int = book.mark()
    book.rectangle(Vector2.new(0.0, 0.0), Vector2.new(1.0, 1.0))
    book.finish(first, 4, 1.0, NormalStyle { profile = .Round, radius = 1.0, strength = 1.0, noise_scale = 1.0, noise_strength = 0.0 })
}

test "clutter is the same whatever order it is asked for in" {
    props: ShapeBook = prop_book()
    ground: ShapeBook = ShapeBook.new()
    ground.ridge(-100.0, 700.0, 16.0, 300.0, ref flat_ground)
    count: Int = ground.mark()
    clutter: Clutter = Clutter.new(0x1234)
    clutter.rules.add(test_rule(0))
    a: ChunkKey = ChunkKey { x = 0, y = 0 }
    b: ChunkKey = ChunkKey { x = 1, y = 0 }

    first_a: List[InstanceData] = List[InstanceData].new()
    clutter.scatter(props, a, a.box(), ground.curves, 0, count, ref first_a)
    first_b: List[InstanceData] = List[InstanceData].new()
    clutter.scatter(props, b, b.box(), ground.curves, 0, count, ref first_b)
    again_b: List[InstanceData] = List[InstanceData].new()
    clutter.scatter(props, b, b.box(), ground.curves, 0, count, ref again_b)
    again_a: List[InstanceData] = List[InstanceData].new()
    clutter.scatter(props, a, a.box(), ground.curves, 0, count, ref again_a)

    expect(first_a.get_count() > 50)
    expect_equal[Int](first_a.get_count(), again_a.get_count())
    expect_equal[Int](first_b.get_count(), again_b.get_count())
    i: Int = 0
    loop if i < first_a.get_count() {
        expect_equal[Float32](first_a.read(i).translate.x, again_a.read(i).translate.x)
        expect_equal[Float32](first_a.read(i).z0, again_a.read(i).z0)
        i += 1
    }
}

test "clutter stays in its box, on the ground, out of cleared places" {
    props: ShapeBook = prop_book()
    ground: ShapeBook = ShapeBook.new()
    ground.ridge(-100.0, 700.0, 16.0, 300.0, ref flat_ground)
    count: Int = ground.mark()
    clutter: Clutter = Clutter.new(0x99)
    clutter.rules.add(test_rule(0))
    clutter.keep_clear.add(Rect { low = Vector2.new(100.0, 0.0), high = Vector2.new(200.0, 200.0) })
    key: ChunkKey = ChunkKey { x = 0, y = 0 }
    out: List[InstanceData] = List[InstanceData].new()
    clutter.scatter(props, key, key.box(), ground.curves, 0, count, ref out)
    i: Int = 0
    loop if i < out.get_count() {
        x: Float32 = out.read(i).translate.x
        expect(x >= 0.0 and x <= CHUNK_SIZE)
        expect(x < 100.0 or x > 200.0)
        expect((out.read(i).translate.y - 101.0).abs() < 0.5)
        i += 1
    }
}

test "the sides and underside of the ground grow nothing" {
    props: ShapeBook = prop_book()
    ground: ShapeBook = ShapeBook.new()
    ground.rectangle(Vector2.new(10.0, 100.0), Vector2.new(100.0, 400.0))
    count: Int = ground.mark()
    clutter: Clutter = Clutter.new(0x77)
    clutter.rules.add(test_rule(0))
    key: ChunkKey = ChunkKey { x = 0, y = 0 }
    out: List[InstanceData] = List[InstanceData].new()
    clutter.scatter(props, key, key.box(), ground.curves, 0, count, ref out)
    expect(out.get_count() > 10)
    i: Int = 0
    loop if i < out.get_count() {
        expect((out.read(i).translate.y - 101.0).abs() < 0.5)
        i += 1
    }
}
```

## Scaling this up

Everything here runs on the CPU, on the worker that's loading the chunk. It's the right
place for 2D clutter, where a chunk has a few hundred items. The work is included in the
chunk's load and costs the main thread nothing.

A larger system might want these additions:

**Rule priority and masks.** Have rules look at something other than the ground: distance
from water, whether it's under a roof, and the biome. Pass a small `Surroundings` value to
`place`.

**Clusters.** Natural things grow in groups. Add a low-frequency noise (seeded in world
space) that modulates `chance`, so density varies in patches instead of being uniform.

**Interaction.** Grass that bends as a character passes could be a small vertex-shader
displacement, driven by a list of nearby characters.

**Town trash.** Same machinery, different rules: tight spacing at the foot of a wall, a
small chance of a bin, and a rule tied to a building's footprint rather than the ground's
curve.

GPU-based placement, as used for vast 3D forests, solves a problem this engine doesn't
have. A chunk of grass is a few hundred instances per 480 pixels, a job the CPU finishes
in microseconds.
