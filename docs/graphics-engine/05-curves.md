# 5. Curves instead of sprites

A picture of 384×216 has only 82,944 pixels, so why draw it with analytic
curves at all? Not for sharpness. Nobody will see a difference between a
curve and a good bitmap at that size when both sit still.

The reason is that this engine borrows its thinking from 3D rendering, where
you store geometry and derive the picture. An outline gives you, for free:

- A silhouette that stays clean under rotation, scaling and skeletal
  bending, where a bitmap would need redrawing or a rotation filter that
  destroys the look.
- A signed distance to the edge, which the normals (chapter 6), the ink
  outlines (chapter 16) and the light's occlusion (chapter 10) all use.
- A shape that costs kilobytes on disk, so a whole open world streams easily
  (chapter 18).

The cost is honest and you should weigh it now. **Curves shift the hardest
work to your art pipeline.** Bitmaps can be drawn in any paint program, while
this engine needs vector outlines plus a material and detail layer on top.
Chapter 17 imports SVG from Inkscape, which gets you started. For a full game
you'll want better tools, and that, not the renderer, is the biggest risk of
the whole project.

## The Slug method

Eric Lengyel's Slug renders a filled quadratic outline directly in a fragment
shader, with no preprocessing into triangles or distance textures. The patent
was dedicated to the public domain in March 2026, and the reference shaders are
MIT and Apache-2.0 licensed. Its README asks for credit in distributed software,
so the appendix has one to copy.

The idea starts simple. To find out whether a point is inside an outline, shoot
a ray from it and sum the crossings, +1 for curves crossing one way and -1 for
the other. A non-zero sum means inside.

Doing that with floating point is notoriously fragile. A ray that passes exactly
through the joint of two curves can count both, or neither, and you get a
sparkling line across your shape. Slug's contribution is a small table that
makes this exact.

Shift the curve so that the pixel is at the origin, and look at the *signs* of
its three control points' y values. Those three bits say everything about which
of the quadratic's two roots actually cross y = 0 in the direction that counts,
without computing anything. Eight cases, two bits each, all packed into one
constant:

```slang
uint shift = (y1 < 0.0 ? 1u : 0u) | (y2 < 0.0 ? 2u : 0u) | (y3 < 0.0 ? 4u : 0u);
uint code = (0x2E74u >> shift) & 0x0101u;
```

The root-finding only runs when the table says a crossing exists. And a sign
test can't disagree with itself across two adjoining curves, since the shared
endpoint has the same sign in both. Cracks become impossible.

The second idea is **bands**, for speed. A glyph or a shape might have hundreds
of curves, and testing all of them per pixel is too slow. So split the shape into
horizontal strips. Each strip lists only the curves that touch it, and a pixel
reads just its strip. The lists are sorted by each curve's maximum x, descending,
so the loop can stop at the first curve that lies entirely behind the pixel.

## What's in the buffers

SDL_GPU has no bindless textures or buffers, so there can't be one buffer per
shape. Instead all the curves of every loaded shape go into one big buffer, and
an instance chooses its shape by index. Nothing is rebound between sprites, so the
whole scene is a single instanced draw call.

```lilac
// file: src/Waffle/Curves/book.lilac
using Waffle.Math
using Standard
using Standard.Collections
using Waffle.Shaders

/// One quadratic Bezier, the shader's `Curve`. Every curve of every loaded
/// shape lives in one buffer: SDL_GPU has no bindless, so nothing is rebound
/// between sprites.
CurveData: structure {
    p0: Vector2
    p1: Vector2
    p2: Vector2
}

/// A run of `ShapeBook.refs`: the curves one horizontal or vertical band meets.
BandData: structure {
    first: Uint32
    count: Uint32
}

/// One cooked outline: its bands, and where its normals are in the atlas.
ShapeData: structure {
    origin: Vector2
    band_scale: Vector2
    first_h: Uint32
    first_v: Uint32
    count_h: Uint32
    count_v: Uint32
    atlas_origin: Vector2
    atlas_scale: Vector2
}

/// How a surface takes light. Indexed by `InstanceData.material`.
MaterialData: structure {
    /// 1: this surface takes the style's stepped light; far layers do not.
    stepped: Float32
    translucency: Float32
    edge: Float32
    emission: Float32
    /// Multiplies the colour where the light is low, and where it is high.
    shadow_tint: Vector4
    light_tint: Vector4
    /// rgb; w is the width in final pixels, 0 for none.
    outline: Vector4
}

/// One drawn shape. A matrix without a projective part, plus a plane for z:
/// a flat sprite has `z_per_x = z_per_y = 0`, and a wall's side has
/// `axis_x = (0, 0), z_per_x = 1`.
InstanceData: structure {
    axis_x: Vector2
    axis_y: Vector2
    translate: Vector2
    bounds_min: Vector2
    bounds_max: Vector2
    z0: Float32
    z_per_x: Float32
    z_per_y: Float32
    shape: Uint32
    material: Uint32
    flags: Uint32
    color: Vector4
}

/// `InstanceData.flags`: this instance stops light.
FLAG_OCCLUDER: Uint32 => 1
```

Nothing here describes a layout. Each structure is checked against the
shader's `struct` of the same name, field by field and scalar by scalar,
the first time it is bound (chapter 4), so the fields must have the
shader's names, in its order. `MaterialData` puts its three `Vector4`s
last, where a `float4` needs no padding before it.

`InstanceData` is the one to think about. It's an affine transform (two axes
and a translation) plus a plane for z (`z0`, `z_per_x`, `z_per_y`). A flat sprite
has both slopes at zero. A sprite with a slope is a *facet*, a quad tilted in
depth, and chapter 13 builds walls with visible sides from exactly that.

The other half of a shape is how its surface looks:

```lilac
// file: src/Waffle/Curves/book.lilac
/// The height profile a shape's normals are derived from, by distance from
/// its edge. The tag is the number `BakeNormals.comp` switches on.
Profile: either(Int32) {
    Round
    Chisel
    Bevel
    Ridge
}

/// How one shape's normals look. This is the artist's whole control surface.
NormalStyle: structure {
    profile: Profile
    /// How far in from the edge the profile reaches, in local units.
    radius: Float32
    strength: Float32
    /// Detail noise: features per local unit, and how much they tilt.
    noise_scale: Float32
    noise_strength: Float32
}

/// One rectangle of the normal atlas, waiting to be baked.
BakeJob: structure {
    atlas_x: Int
    atlas_y: Int
    width: Int
    height: Int
    local_min: Vector2
    local_per_texel: Float32
    first_curve: Uint32
    curve_count: Uint32
    style: NormalStyle
}

ATLAS_W: Int => 2048
ATLAS_H: Int => 1024

to_u32_index: function (value: Int) Uint32 => value.to_uint32_wrapping()

component: function (v: Vector2, axis: Int) Float32 => if axis == 0 then v.x else v.y

curve_max: function (c: readonly CurveData, axis: Int) Float32 =>
    component(c.p0, axis).max(component(c.p1, axis)).max(component(c.p2, axis))

curve_min: function (c: readonly CurveData, axis: Int) Float32 =>
    component(c.p0, axis).min(component(c.p1, axis)).min(component(c.p2, axis))

point_on: function (center: Vector2, radius: Float32, angle: Float32) Vector2 =>
    Vector2.new(center.x + radius * Float32.cos(angle), center.y + radius * Float32.sin(angle))
```

The next chapter is all about `NormalStyle`. For now it's parameters.

## The book

`ShapeBook` is the CPU's copy of all that, plus the bookkeeping to create it.
You add outlines to it, then `finish` each one.

```lilac
// file: src/Waffle/Curves/book.lilac
/// Every loaded outline, cooked for the shaders.
ShapeBook: structure {
    shapes: List[ShapeData]
    bands: List[BandData]
    refs: List[Uint32]
    curves: List[CurveData]
    jobs: List[BakeJob]
    shelf_x: Int
    shelf_y: Int
    shelf_height: Int
    /// The atlas this book's coordinates are fractions of.
    atlas_w: Int
    atlas_h: Int
    /// The part of it this book may fill.
    room_w: Int
    room_h: Int

    /// A book that has the whole default atlas to itself.
    new: function () ShapeBook => ShapeBook.in_atlas(ATLAS_W, ATLAS_H, ATLAS_W, ATLAS_H)

    /// A book filling only a `room_w` by `room_h` corner of a bigger atlas.
    in_atlas: function (atlas_w: Int, atlas_h: Int, room_w: Int, room_h: Int) ShapeBook => ShapeBook {
        shapes = List[ShapeData].new()
        bands = List[BandData].new()
        refs = List[Uint32].new()
        curves = List[CurveData].new()
        jobs = List[BakeJob].new()
        shelf_x = 0
        shelf_y = 0
        shelf_height = 0
        atlas_w = atlas_w
        atlas_h = atlas_h
        room_w = room_w
        room_h = room_h
    }
```

A shape is built by adding curves between a `mark` and a `finish`. Everything
is a quadratic. Straight lines are quadratics too, with the control point at the
midpoint, so the shader has only one case.

The winding direction matters. A hole is a contour wound the opposite way, and
that's why `circle` takes a direction.

```lilac
// file: src/Waffle/Curves/book.lilac
    /// Where the next outline's curves start: pass this to `finish`.
    mark: function (self) Int => self.curves.get_count()

    quad: function (self, a: Vector2, control: Vector2, b: Vector2) nothing {
        self.curves.add(CurveData { p0 = a, p1 = control, p2 = b })
    }

    line: function (self, a: Vector2, b: Vector2) nothing {
        self.quad(a, (a + b) * (0.5 as Float32), b)
    }

    rectangle: function (self, low: Vector2, high: Vector2) nothing {
        self.line(low, Vector2.new(high.x, low.y))
        self.line(Vector2.new(high.x, low.y), high)
        self.line(high, Vector2.new(low.x, high.y))
        self.line(Vector2.new(low.x, high.y), low)
    }

    /// A circle as eight quadratics; `direction` -1 winds it the other way.
    circle: function (self, center: Vector2, radius: Float32, direction: Float32) nothing {
        step: Float32 = direction * 0.785398163
        control: Float32 = radius / Float32.cos((step * 0.5).abs())
        i: Int = 0
        loop if i < 8 {
            a: Float32 = i.to_float32_rounded() * step
            self.quad(point_on(center, radius, a), point_on(center, control, a + step * 0.5), point_on(center, radius, a + step))
            i += 1
        }
    }

    /// A blob with a scalloped edge: leaves, bushes, smoke.
    scallop: function (self, center: Vector2, radius: Float32, bumps: Int, depth: Float32) nothing {
        step: Float32 = 6.283185307 / to_f32(bumps)
        i: Int = 0
        loop if i < bumps {
            a: Float32 = to_f32(i) * step
            self.quad(point_on(center, radius, a), point_on(center, radius * (1.0 + depth), a + step * 0.5), point_on(center, radius, a + step))
            i += 1
        }
    }

    /// A smooth ridge line down to `bottom`, sampled every `step`: a quadratic
    /// B-spline, so each sample is a control point and the joins are smooth.
    ridge: function (self, left: Float32, right: Float32, step: Float32, bottom: Float32, height: ref function (Float32) Float32) nothing {
        first: Vector2 = Vector2.new(left, height(left))
        here: Vector2 = first
        start: Vector2 = first
        x: Float32 = left + step
        loop if x < right {
            next: Vector2 = Vector2.new(x, height(x))
            mid: Vector2 = (here + next) * (0.5 as Float32)
            self.quad(start, here, mid)
            start = mid
            here = next
            x += step
        }
        last: Vector2 = Vector2.new(right, height(right))
        self.quad(start, here, last)
        self.line(last, Vector2.new(right, bottom))
        self.line(Vector2.new(right, bottom), Vector2.new(left, bottom))
        self.line(Vector2.new(left, bottom), first)
    }
```

`ridge` is how the terrain gets its top surface. It treats the height samples as
the control points of a quadratic B-spline, so the curve passes through the
midpoints between samples and its joins are smooth, without any extra work. The
outline then closes around the bottom.

## Cooking a shape

`finish` does the two jobs a loaded shape needs. It builds the bands, and reserves
a rectangle of the normal atlas.

```lilac
// file: src/Waffle/Curves/book.lilac
    /// Cooks the outline added since `first_curve`: bands for the shader, and
    /// a place in the atlas for `style` to be baked into.
    finish: function (self, first_curve: Int, band_count: Int, texels_per_unit: Float32, style: NormalStyle) index: Uint32 {
        count: Int = self.curves.get_count() - first_curve
        low_x: Float32 = 1000000.0
        low_y: Float32 = 1000000.0
        high_x: Float32 = -1000000.0
        high_y: Float32 = -1000000.0
        i: Int = 0
        loop if i < count {
            c: readonly CurveData = ref self.curves.read(first_curve + i)
            low_x = low_x.min(curve_min(c, 0))
            low_y = low_y.min(curve_min(c, 1))
            high_x = high_x.max(curve_max(c, 0))
            high_y = high_y.max(curve_max(c, 1))
            i += 1
        }
        index = self.finish_within(first_curve, band_count, texels_per_unit, style, Vector2.new(low_x, low_y), Vector2.new(high_x, high_y))
    }

    /// `finish`, for an outline cut to a rectangle: the shape covers exactly
    /// `low` to `high`, which may be more than its curves reach.
    finish_within: function (self, first_curve: Int, band_count: Int, texels_per_unit: Float32, style: NormalStyle, low_corner: Vector2, high_corner: Vector2) index: Uint32 {
        count: Int = self.curves.get_count() - first_curve
        low_x: Float32 = low_corner.x
        low_y: Float32 = low_corner.y
        high_x: Float32 = high_corner.x
        high_y: Float32 = high_corner.y
        bands: Float32 = band_count.to_float32_rounded()
        scale_x: Float32 = bands / (high_x - low_x)
        scale_y: Float32 = bands / (high_y - low_y)
        first_h: Uint32 = to_u32_index(self.bands.get_count())
        b: Int = 0
        loop if b < band_count {
            low: Float32 = low_y + b.to_float32_rounded() / scale_y
            self.add_band(first_curve, count, 1, 0, low, low + 1.0 / scale_y)
            b += 1
        }
        first_v: Uint32 = to_u32_index(self.bands.get_count())
        b = 0
        loop if b < band_count {
            low: Float32 = low_x + b.to_float32_rounded() / scale_x
            self.add_band(first_curve, count, 0, 1, low, low + 1.0 / scale_x)
            b += 1
        }

        // One texel of padding keeps the filter inside the shape's rectangle.
        pad: Int = 2
        width: Int = ((high_x - low_x) * texels_per_unit).ceil().to_int_truncated() + pad * 2
        height: Int = ((high_y - low_y) * texels_per_unit).ceil().to_int_truncated() + pad * 2
        if self.shelf_x + width > self.room_w {
            self.shelf_x = 0
            self.shelf_y += self.shelf_height
            self.shelf_height = 0
        }
        if self.shelf_y + height > self.room_h {
            @panic("the normal atlas is full")
        }
        atlas_x: Int = self.shelf_x
        atlas_y: Int = self.shelf_y
        self.shelf_x += width
        self.shelf_height = self.shelf_height.max(height)

        local_per_texel: Float32 = 1.0 / texels_per_unit
        padding: Float32 = pad.to_float32_rounded() * local_per_texel
        self.jobs.add(BakeJob {
            atlas_x = atlas_x
            atlas_y = atlas_y
            width = width
            height = height
            local_min = Vector2.new(low_x - padding, low_y - padding)
            local_per_texel = local_per_texel
            first_curve = to_u32_index(first_curve)
            curve_count = to_u32_index(count)
            style = style
        })

        index = to_u32_index(self.shapes.get_count())
        self.shapes.add(ShapeData {
            origin = Vector2.new(low_x, low_y)
            band_scale = Vector2.new(scale_x, scale_y)
            first_h = first_h
            first_v = first_v
            count_h = to_u32_index(band_count)
            count_v = to_u32_index(band_count)
            atlas_origin = Vector2.new(
                (atlas_x + pad).to_float32_rounded() / self.atlas_w.to_float32_rounded(),
                (atlas_y + pad).to_float32_rounded() / self.atlas_h.to_float32_rounded()
            )
            atlas_scale = Vector2.new(texels_per_unit / self.atlas_w.to_float32_rounded(), texels_per_unit / self.atlas_h.to_float32_rounded())
        })
    }
```

`finish_within` exists because of streaming. A chunk's terrain piece is cut to a
rectangle in chapter 18, and the shape must cover exactly that rectangle even
if its curves don't reach the edges.

The atlas is a simple shelf packer, left to right and then start a new row,
and two texels of padding around each shape keep the linear filter from reaching
into a neighbour. Shapes never leave once placed, so nothing fancier is needed.
The chunks in chapter 18 get their atlas space differently.

```lilac
// file: src/Waffle/Curves/book.lilac
    /// Bakes the last finished shape from other curves than it draws: an
    /// outline cut to a chunk still knows where the ground goes past the cut.
    bake_from: function (self, first_curve: Int, count: Int) nothing {
        job: ref BakeJob = ref self.jobs.get(self.jobs.get_count() - 1)
        job.first_curve = to_u32_index(first_curve)
        job.curve_count = to_u32_index(count)
    }

    /// An instance covering all of `shape`, unmoved, flat at z = 0.
    instance: function (self: readonly ShapeBook, shape: Uint32, material: Uint32, flags: Uint32, color: Vector4) item: InstanceData {
        data: readonly ShapeData = ref self.shapes.read((shape as Uint).to_int_wrapping())
        item = InstanceData {
            axis_x = Vector2.new(1.0, 0.0)
            axis_y = Vector2.new(0.0, 1.0)
            translate = Vector2.new(0.0, 0.0)
            bounds_min = data.origin
            bounds_max = Vector2.new(
                data.origin.x + (data.count_v as Uint).to_float32_rounded() / data.band_scale.x,
                data.origin.y + (data.count_h as Uint).to_float32_rounded() / data.band_scale.y
            )
            z0 = 0.0
            z_per_x = 0.0
            z_per_y = 0.0
            shape = shape
            material = material
            flags = flags
            color = color
        }
    }
```

`bake_from` is the second concession to streaming, explained where it's used.

The band construction is at the end, as the structure's private part.

```lilac
// file: src/Waffle/Curves/book.lilac
    private {
        /// One band: the curves whose extent along `across` touches
        /// [low, high], furthest along `along` first so the shader stops early.
        add_band: function (self, first_curve: Int, curve_count: Int, across: Int, along: Int, low: Float32, high: Float32) nothing {
            first: Uint32 = to_u32_index(self.refs.get_count())
            start: Int = self.refs.get_count()
            i: Int = 0
            loop if i < curve_count {
                index: Int = first_curve + i
                c: readonly CurveData = ref self.curves.read(index)
                flat: Bool = curve_min(c, across) == curve_max(c, across)
                if not flat and curve_max(c, across) >= low - 0.001 and curve_min(c, across) <= high + 0.001 {
                    self.refs.add(to_u32_index(index))
                }
                i += 1
            }
            // Insertion sort: bands hold a handful of curves.
            a: Int = start + 1
            loop if a < self.refs.get_count() {
                b: Int = a
                loop if b > start {
                    right: Int = self.refs.read(b).to_int_wrapping()
                    left: Int = self.refs.read(b - 1).to_int_wrapping()
                    if curve_max(self.curves.read(right), along) <= curve_max(self.curves.read(left), along) {
                        break
                    }
                    held: Uint32 = self.refs.read(b)
                    self.refs.get(b) = self.refs.read(b - 1)
                    self.refs.get(b - 1) = held
                    b -= 1
                }
                a += 1
            }
            self.bands.add(BandData { first = first, count = to_u32_index(self.refs.get_count() - start) })
        }
    }
}
```

`across` is the axis the band runs across, and `along` the axis the ray runs in.
A curve that's flat in `across` can never cross a ray, so it's left out. The
small tolerance keeps a curve that exactly touches a band's boundary in the band.

The file ends with a tiny random number generator. It's here because everything
that places things procedurally needs one that gives the same answer on every
machine.

```lilac
// file: src/Waffle/Curves/book.lilac
/// A small deterministic random number source. The same seed places the
/// same clutter on every machine.
Random: structure {
    state: Uint32

    of: function (seed: Uint32) Random => Random { state = seed }

    /// A number in [0, 1).
    next: function (self) value: Float32 {
        self.state = self.state.wrapping_multiply(1664525 as Uint32).wrapping_add(1013904223 as Uint32)
        value = (self.state / (256 as Uint32)).to_float32_rounded() / 16777216.0
    }

    /// A number in [low, high).
    between: function (self, low: Float32, high: Float32) Float32 => low + self.next() * (high - low)
}
```

## The shader

Here's the module the fragment shaders import. First, the data, which has
to match the Lilac structures, and the layout check ensures it does.

```slang
// file: shaders/curves.slang
// Curve data shared by the fragment shaders. One set of buffers holds every
// loaded shape: SDL_GPU has no bindless, so an instance selects its shape by
// index.
struct Curve {
    float2 p0;
    float2 p1;
    float2 p2;
};

struct Band {
    uint first;
    uint count;
};

struct Shape {
    float2 origin;
    float2 band_scale;
    uint first_h;
    uint first_v;
    uint count_h;
    uint count_v;
    float2 atlas_origin;    // atlas uv of `origin`
    float2 atlas_scale;     // atlas uv per local unit
};

StructuredBuffer<Shape> shapes;
StructuredBuffer<Band> bands;
StructuredBuffer<uint> refs;
StructuredBuffer<Curve> curves;

__exported import material;

// Which roots of the quadratic count, from the signs of the control points'
// y (or x) values: bit 0 for the first root, bit 8 for the second. The
// classification is Lengyel's (Slug, MIT or Apache-2.0).
uint root_code(float y1, float y2, float y3) {
    uint shift = (y1 < 0.0 ? 1u : 0u) | (y2 < 0.0 ? 2u : 0u) | (y3 < 0.0 ? 4u : 0u);
    return (0x2E74u >> shift) & 0x0101u;
}

// The x of each place the curve crosses y = 0.
float2 solve_horizontal(float2 p1, float2 p2, float2 p3) {
    float2 a = p1 - p2 * 2.0 + p3;
    float2 b = p1 - p2;
    float t1, t2;
    if (abs(a.y) < 1.0 / 65536.0) {
        t1 = p1.y * 0.5 / b.y;
        t2 = t1;
    } else {
        float d = sqrt(max(b.y * b.y - a.y * p1.y, 0.0));
        float ra = 1.0 / a.y;
        t1 = (b.y - d) * ra;
        t2 = (b.y + d) * ra;
    }
    return float2((a.x * t1 - b.x * 2.0) * t1 + p1.x, (a.x * t2 - b.x * 2.0) * t2 + p1.x);
}

// The y of each place the curve crosses x = 0.
float2 solve_vertical(float2 p1, float2 p2, float2 p3) {
    float2 a = p1 - p2 * 2.0 + p3;
    float2 b = p1 - p2;
    float t1, t2;
    if (abs(a.x) < 1.0 / 65536.0) {
        t1 = p1.x * 0.5 / b.x;
        t2 = t1;
    } else {
        float d = sqrt(max(b.x * b.x - a.x * p1.x, 0.0));
        float ra = 1.0 / a.x;
        t1 = (b.x - d) * ra;
        t2 = (b.x + d) * ra;
    }
    return float2((a.y * t1 - b.y * 2.0) * t1 + p1.y, (a.y * t2 - b.y * 2.0) * t2 + p1.y);
}
```

Notice the two solvers. Their near-linear branch (`abs(a.y) < 1/65536`) is
essential: a straight line has `a.y` of about 0, and the quadratic formula
would divide by zero. The clamp on the discriminant takes care of rounding.

Now the inside test, used by every sprite in the G-buffer:

```slang
// file: shaders/curves.slang
// The winding number at `p`: one ray, no footprint. This is the G-buffer's
// inside test, a point sample like the rasterizer's own.
int winding_number(Shape shape, float2 p) {
    int index = clamp(int((p.y - shape.origin.y) * shape.band_scale.y), 0, int(shape.count_h) - 1);
    Band band = bands[shape.first_h + index];
    int winding = 0;
    for (uint i = 0; i < band.count; i++) {
        Curve c = curves[refs[band.first + i]];
        float2 p1 = c.p0 - p;
        float2 p2 = c.p1 - p;
        float2 p3 = c.p2 - p;
        if (max(max(p1.x, p2.x), p3.x) < 0.0) { break; }
        uint code = root_code(p1.y, p2.y, p3.y);
        if (code != 0u) {
            float2 x = solve_horizontal(p1, p2, p3);
            if ((code & 1u) != 0u && x.x > 0.0) { winding += 1; }
            if (code > 1u && x.y > 0.0) { winding -= 1; }
        }
    }
    return winding;
}
```

And the anti-aliased version, kept for text and UI:

```slang
// file: shaders/curves.slang
// Slug's two-ray coverage: the anti-aliased path, for 1x targets and text.
float coverage(Shape shape, float2 p, float2 units_per_pixel) {
    float2 pixels_per_unit = 1.0 / units_per_pixel;
    float xcov = 0.0, ycov = 0.0, xwgt = 0.0, ywgt = 0.0;

    int h = clamp(int((p.y - shape.origin.y) * shape.band_scale.y), 0, int(shape.count_h) - 1);
    Band band = bands[shape.first_h + h];
    for (uint i = 0; i < band.count; i++) {
        Curve c = curves[refs[band.first + i]];
        float2 p1 = c.p0 - p;
        float2 p2 = c.p1 - p;
        float2 p3 = c.p2 - p;
        if (max(max(p1.x, p2.x), p3.x) * pixels_per_unit.x < -0.5) { break; }
        uint code = root_code(p1.y, p2.y, p3.y);
        if (code != 0u) {
            float2 r = solve_horizontal(p1, p2, p3) * pixels_per_unit.x;
            if ((code & 1u) != 0u) {
                xcov += saturate(r.x + 0.5);
                xwgt = max(xwgt, saturate(1.0 - abs(r.x) * 2.0));
            }
            if (code > 1u) {
                xcov -= saturate(r.y + 0.5);
                xwgt = max(xwgt, saturate(1.0 - abs(r.y) * 2.0));
            }
        }
    }

    int v = clamp(int((p.x - shape.origin.x) * shape.band_scale.x), 0, int(shape.count_v) - 1);
    band = bands[shape.first_v + v];
    for (uint i = 0; i < band.count; i++) {
        Curve c = curves[refs[band.first + i]];
        float2 p1 = c.p0 - p;
        float2 p2 = c.p1 - p;
        float2 p3 = c.p2 - p;
        if (max(max(p1.y, p2.y), p3.y) * pixels_per_unit.y < -0.5) { break; }
        uint code = root_code(p1.x, p2.x, p3.x);
        if (code != 0u) {
            float2 r = solve_vertical(p1, p2, p3) * pixels_per_unit.y;
            if ((code & 1u) != 0u) {
                ycov -= saturate(r.x + 0.5);
                ywgt = max(ywgt, saturate(1.0 - abs(r.x) * 2.0));
            }
            if (code > 1u) {
                ycov += saturate(r.y + 0.5);
                ywgt = max(ywgt, saturate(1.0 - abs(r.y) * 2.0));
            }
        }
    }

    float weighted = abs(xcov * xwgt + ycov * ywgt) / max(xwgt + ywgt, 1.0 / 65536.0);
    return saturate(max(weighted, min(abs(xcov), abs(ycov))));
}
```

## Why the G-buffer doesn't use coverage

Slug's anti-aliasing casts two rays and estimates how much of the pixel the shape
covers. That's perfect for text. It would be wrong for a G-buffer, because a
fractional coverage value at an edge would mean a mixture of two surfaces, and you
can't average a normal, a material ID and a depth in any meaningful way. So there
are two rules:

1. The G-buffer uses the one-ray test, a hard inside/outside per sample.
2. If you want smooth edges, render the G-buffer at twice the resolution and
   average the *shaded result*, which is meaningful.

That's the `scale` setting from later chapters: 2 for smooth edges, 1 for crisp
pixel-grid ones. The second option's the right one for the painted look of chapter
16, since it makes hard pixel edges by construction.

There's a further catch for later. Terrain cut into chunks only stays correct for
rays running towards +x, as chapter 18 explains, so `coverage` on those would be
wrong along one axis. It's fine for text and whole shapes, and the main frame
doesn't use it.

## The same test on the CPU

Tools and tests need to agree with the shader, so there's a CPU port of the
winding function. You'll see it used to prove that cutting an outline into pieces
doesn't change what's inside it.

```lilac
// file: src/Waffle/Curves/winding.lilac
using Waffle.Math
using Standard
using Standard.Collections

/// `curves_common.slang`'s `winding_number`, for the cooking and the tests:
/// the ray runs from `p` towards +x.
winding_at: function (curves: readonly List[CurveData], first: Int, count: Int, p: Vector2) winding: Int {
    winding = 0
    i: Int = 0
    loop if i < count {
        c: readonly CurveData = ref curves.read(first + i)
        p1: Vector2 = c.p0 - p
        p2: Vector2 = c.p1 - p
        p3: Vector2 = c.p2 - p
        // The table is Slug's: which of a quadratic's two roots cross.
        shift: Int = 0
        if p1.y < 0.0 {
            shift += 1
        }
        if p2.y < 0.0 {
            shift += 2
        }
        if p3.y < 0.0 {
            shift += 4
        }
        code: Int = 11892 / pow2_of(shift)
        first_root: Bool = code % 2 == 1
        second_root: Bool = (code / 256) % 2 == 1
        if first_root or second_root {
            a: Vector2 = p1 - p2 * (2.0 as Float32) + p3
            b: Vector2 = p1 - p2
            t1: Float32 = 0.0
            t2: Float32 = 0.0
            if a.y.abs() < 0.0000153 {
                t1 = p1.y * 0.5 / b.y
                t2 = t1
            } else {
                d: Float32 = Float32.sqrt((b.y * b.y - a.y * p1.y).max(0.0))
                t1 = (b.y - d) / a.y
                t2 = (b.y + d) / a.y
            }
            x1: Float32 = (a.x * t1 - b.x * 2.0) * t1 + p1.x
            x2: Float32 = (a.x * t2 - b.x * 2.0) * t2 + p1.x
            if first_root and x1 > 0.0 {
                winding += 1
            }
            if second_root and x2 > 0.0 {
                winding -= 1
            }
        }
        i += 1
    }
}

pow2_of: function (n: Int) value: Int {
    value = 1
    i: Int = 0
    loop if i < n {
        value *= 2
        i += 1
    }
}
```
