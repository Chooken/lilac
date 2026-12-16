# 18. An open world with no loading screens

The player should walk from one end of the game to the other and never see a
progress bar. The world is split into a grid of chunks, loaded on other threads,
always ahead of where the camera is going.

A few facts about this kind of game make it easier than it would be in 3D:

- The world is 2D. A chunk is a few kilobytes of curves, not gigabytes of textures.
- The player moves at a known, modest speed, so you can see the need coming seconds
  in advance.
- The art repeats. Props like grass, lamps and trees are in one book that's always
  loaded, and only what's unique to a place (mainly the ground) is per chunk.

The pieces are:

```text
Worker threads              Main thread                     GPU
ChunkSource.load(key)  -->  finished queue
                            pick nearest, one per frame --> fixed slot in the buffers
                            rebuild instance list      --> instance buffer
```

## Cutting the ground into chunks

The hardest problem here isn't the threading. It's that the ground is one long shape,
and each chunk needs its own piece of it that renders identically to the whole.

Remember how the inside test works: a ray from the pixel towards +x counts crossings.
So for a pixel inside a chunk's box:

- Anything to the **left** of the box can't be crossed by a ray going right. Drop it.
- Anything **above or below** the box can't be crossed by a horizontal ray that starts
  inside. Drop it.
- Anything inside the box stays, cut to the box's edges.
- Anything to the **right** of the box *is* crossed. Its exact shape doesn't matter,
  only the net count of crossings in each row. So replace it by straight vertical
  lines along the box's right edge, carrying the same net winding, and called **caps**.

A piece going up the rows and another coming back down over the same rows cancel out
and produce no cap at all.

First some math on one curve. A sub-curve of a quadratic between parameters a and b is
also a quadratic, and its middle control point is the blossom at (a, b). The cut
parameters come from the plain quadratic formula, written in the form that doesn't lose
precision by subtracting nearly equal numbers.

```lilac
// file: src/Waffle/World/clip.lilac
using Waffle.Math
using Standard
using Standard.Collections
using Standard.Testing
using Waffle.Curves

/// A rectangle of the world.
Rect: structure {
    low: Vector2
    high: Vector2

    grown: function (self: Rect, by: Float32) Rect => Rect {
        low = Vector2.new(self.low.x - by, self.low.y - by)
        high = Vector2.new(self.high.x + by, self.high.y + by)
    }

    contains: function (self: Rect, p: Vector2) Bool =>
        p.x >= self.low.x and p.x <= self.high.x and p.y >= self.low.y and p.y <= self.high.y
}
```

```lilac
// file: src/Waffle/World/clip.lilac
/// The point at parameter `t`.
point_at: function (c: CurveData, t: Float32) Vector2 =>
    c.p0 * ((1.0 - t) * (1.0 - t)) + c.p1 * (2.0 * t * (1.0 - t)) + c.p2 * (t * t)

/// The part of `c` from parameter `a` to `b`, which is a quadratic too: its
/// middle control point is the curve's blossom at (a, b).
piece_of: function (c: CurveData, a: Float32, b: Float32) CurveData => CurveData {
    p0 = point_at(c, a)
    p1 = c.p0 * ((1.0 - a) * (1.0 - b)) + c.p1 * ((1.0 - a) * b + a * (1.0 - b)) + c.p2 * (a * b)
    p2 = point_at(c, b)
}

/// Adds the parameters in (0, 1) at which `c` crosses `value` along `axis`.
add_crossings: function (c: CurveData, axis: Int, value: Float32, cuts: lent List[Float32]) nothing {
    p0: Float32 = component(c.p0, axis)
    p1: Float32 = component(c.p1, axis)
    p2: Float32 = component(c.p2, axis)
    a: Float32 = p0 - 2.0 * p1 + p2
    b: Float32 = 2.0 * (p1 - p0)
    k: Float32 = p0 - value
    if a.abs() < 0.0000001 {
        if b.abs() > 0.0000001 {
            add_cut(ref cuts, (0.0 - k) / b)
        }
        return
    }
    discriminant: Float32 = b * b - 4.0 * a * k
    if discriminant < 0.0 {
        return
    }
    root: Float32 = discriminant.sqrt()
    // The form that does not subtract nearly equal numbers.
    q: Float32 = if b < 0.0 then (root - b) * 0.5 else (0.0 - b - root) * 0.5
    add_cut(ref cuts, q / a)
    if q != (0.0 as Float32) {
        add_cut(ref cuts, k / q)
    }
}

add_cut: function (cuts: lent List[Float32], t: Float32) nothing {
    if t > 0.00001 and t < 0.99999 {
        cuts.add(t)
    }
}

sort_floats: function (values: lent List[Float32]) nothing {
    i: Int = 1
    loop if i < values.get_count() {
        j: Int = i
        loop if j > 0 and values.read(j - 1) > values.read(j) {
            held: Float32 = values.read(j)
            values.get(j) = values.read(j - 1)
            values.get(j - 1) = held
            j -= 1
        }
        i += 1
    }
}
```

```lilac
// file: src/Waffle/World/clip.lilac
/// A part of an outline that lies right of the box: all a ray from inside
/// can tell about it is which way it went, and over which rows.
Cap: structure {
    from_y: Float32
    to_y: Float32
}

/// Cuts outlines down to a box. Rays from inside the box run towards +x, so
/// what lies left of the box, above it or below it cannot be seen and goes,
/// and what lies right of it becomes straight lines along the box's right
/// edge, which give every ray the same answer.
Clipper: structure {
    box: Rect

    private {
        cuts: List[Float32]
        caps: List[Cap]
    }

    of: function (box: Rect) Clipper => Clipper { box = box, cuts = List[Float32].new(), caps = List[Cap].new() }
```

Cutting each curve at all four box edges means that between two cuts, a piece is entirely
on one side of each edge, so testing its midpoint tells you where the whole piece is.

```lilac
// file: src/Waffle/World/clip.lilac
    /// Sends what survives of `curve` to `book`.
    add: function (self, curve: CurveData, book: ref ShapeBook) nothing {
        self.cuts.remove_range(Range.of(0, self.cuts.get_count()))
        add_crossings(curve, 0, self.box.low.x, ref self.cuts)
        add_crossings(curve, 0, self.box.high.x, ref self.cuts)
        add_crossings(curve, 1, self.box.low.y, ref self.cuts)
        add_crossings(curve, 1, self.box.high.y, ref self.cuts)
        sort_floats(ref self.cuts)
        start: Float32 = 0.0
        i: Int = 0
        loop if i <= self.cuts.get_count() {
            end: Float32 = if i < self.cuts.get_count() then self.cuts.read(i) else 1.0
            if end > start {
                // Between two cuts, a piece is wholly on one side of each edge.
                middle: Vector2 = point_at(curve, (start + end) * 0.5)
                if middle.y >= self.box.low.y and middle.y <= self.box.high.y and middle.x >= self.box.low.x {
                    piece: CurveData = piece_of(curve, start, end)
                    if middle.x <= self.box.high.x {
                        book.curves.add(piece)
                    } else {
                        self.caps.add(Cap { from_y = piece.p0.y, to_y = piece.p2.y })
                    }
                }
            }
            start = end
            i += 1
        }
    }
```

`finish` gathers all the rows where a cap starts or ends, then walks them, computing the
net winding of each span. Runs with the same net are joined into one line.

```lilac
// file: src/Waffle/World/clip.lilac
    /// Adds the caps, cancelled against each other and joined up: going up
    /// a row and back down it says nothing to a ray, so it costs nothing.
    finish: function (self, book: ref ShapeBook) nothing {
        rows: List[Float32] = List[Float32].new()
        i: Int = 0
        loop if i < self.caps.get_count() {
            rows.add(self.caps.read(i).from_y)
            rows.add(self.caps.read(i).to_y)
            i += 1
        }
        sort_floats(ref rows)
        x: Float32 = self.box.high.x
        running: Int = 0
        begin: Float32 = 0.0
        r: Int = 0
        loop if r + 1 < rows.get_count() {
            low: Float32 = rows.read(r)
            high: Float32 = rows.read(r + 1)
            net: Int = 0
            // Rows closer than this are one row: two halves of a shape meet
            // at nearly, not exactly, the same height.
            if high - low > 0.001 {
                net = self.net_over((low + high) * 0.5)
            } else {
                net = running
            }
            if net != running {
                self.emit(ref book, x, begin, low, running)
                begin = low
                running = net
            }
            r += 1
        }
        if rows.get_count() > 0 {
            self.emit(ref book, x, begin, rows.read(rows.get_count() - 1), running)
        }
    }

    private {
        /// The caps that span row `y`, counted by direction.
        net_over: function (self: readonly Clipper, y: Float32) net: Int {
            net = 0
            i: Int = 0
            loop if i < self.caps.get_count() {
                cap: readonly Cap = ref self.caps.read(i)
                if cap.from_y <= y and y < cap.to_y {
                    net += 1
                } else if cap.to_y <= y and y < cap.from_y {
                    net -= 1
                }
                i += 1
            }
        }

        emit: function (self: readonly Clipper, book: ref ShapeBook, x: Float32, low: Float32, high: Float32, net: Int) nothing {
            n: Int = net.abs()
            loop if n > 0 {
                if net > 0 {
                    book.line(Vector2.new(x, low), Vector2.new(x, high))
                } else {
                    book.line(Vector2.new(x, high), Vector2.new(x, low))
                }
                n -= 1
            }
        }
    }
}
```

```lilac
// file: src/Waffle/World/clip.lilac
/// Cuts `count` of `book`'s curves from `first` to `box` and adds the result.
clip_into: function (book: ref ShapeBook, first: Int, count: Int, box: Rect) nothing {
    clipper: Clipper = Clipper.of(box)
    i: Int = 0
    loop if i < count {
        curve: CurveData = book.curves.read(first + i)
        clipper.add(curve, ref book)
        i += 1
    }
    clipper.finish(ref book)
}
```

There's something to verify here that's hard to get right by inspection, so the tests
are aggressive. They take outlines with holes and overlaps, clip them to boxes in various
positions, then compare the winding of the whole outline and the clipped outline at
thousands of random points.

```lilac
// file: src/Waffle/World/clip.lilac
wobble: function (x: Float32) Float32 => 30.0 * (x * 0.05).sin() + 11.0 * (x * 0.21).sin()

/// Whole shapes and their clipped versions agree at many random points.
expect_clip_agrees: function (book: ref ShapeBook, count: Int, box: Rect, seed: Uint32) nothing {
    clipped_first: Int = book.mark()
    clip_into(ref book, 0, count, box)
    clipped: Int = book.mark() - clipped_first
    random: Random = Random.of(seed)
    i: Int = 0
    loop if i < 4000 {
        p: Vector2 = Vector2.new(random.between(box.low.x + 0.01, box.high.x - 0.01), random.between(box.low.y + 0.01, box.high.y - 0.01))
        whole: Int = winding_at(book.curves, 0, count, p)
        cut: Int = winding_at(book.curves, clipped_first, clipped, p)
        if whole != cut {
            expect_with(false, $"at {p.x},{p.y}: {whole} whole, {cut} clipped")
            return
        }
        i += 1
    }
}

test "clipping a ridge keeps the winding of every point inside" {
    book: ShapeBook = ShapeBook.new()
    book.ridge(-400.0, 400.0, 16.0, 200.0, ref wobble)
    count: Int = book.mark()
    expect_clip_agrees(ref book, count, Rect { low = Vector2.new(-120.0, -50.0), high = Vector2.new(100.0, 60.0) }, 11)
}

test "clipping holes and overlaps keeps the winding" {
    book: ShapeBook = ShapeBook.new()
    book.circle(Vector2.new(0.0, 0.0), 80.0, 1.0)
    book.circle(Vector2.new(10.0, 5.0), 30.0, -1.0)
    book.circle(Vector2.new(60.0, 20.0), 50.0, 1.0)
    book.scallop(Vector2.new(-40.0, 30.0), 40.0, 9, 0.4)
    count: Int = book.mark()
    expect_clip_agrees(ref book, count, Rect { low = Vector2.new(-30.0, -20.0), high = Vector2.new(45.0, 55.0) }, 22)
    expect_clip_agrees(ref book, count, Rect { low = Vector2.new(100.0, -90.0), high = Vector2.new(200.0, 90.0) }, 33)
    expect_clip_agrees(ref book, count, Rect { low = Vector2.new(-200.0, 50.0), high = Vector2.new(5.0, 500.0) }, 44)
}

test "what cancels out leaves no lines" {
    book: ShapeBook = ShapeBook.new()
    // Wholly to the right of the box: the left of its outline goes down the
    // rows and the right comes back, so a ray from the box sees nothing.
    book.circle(Vector2.new(100.0, 0.0), 20.0, 1.0)
    count: Int = book.mark()
    clip_into(ref book, 0, count, Rect { low = Vector2.new(-10.0, -50.0), high = Vector2.new(10.0, 50.0) })
    expect_equal[Int](book.mark() - count, 0)
}

test "a box inside a solid is held up by its caps alone" {
    book: ShapeBook = ShapeBook.new()
    book.rectangle(Vector2.new(-100.0, -100.0), Vector2.new(100.0, 100.0))
    count: Int = book.mark()
    box: Rect = Rect { low = Vector2.new(-10.0, -10.0), high = Vector2.new(10.0, 10.0) }
    clip_into(ref book, 0, count, box)
    clipped: Int = book.mark() - count
    expect_equal[Int](clipped, 1)
    expect(winding_at(book.curves, count, clipped, Vector2.new(0.0, 0.0)) != 0 as Int)
}
```

A note on the limits. The clipped outline only gives the right answer for rays heading
towards +x. That's what the G-buffer's `winding_number` does, but not `coverage`, whose
second ray runs along y.

## A chunk

```lilac
// file: src/Waffle/World/chunk.lilac
using Waffle.Math
using Standard
using Standard.Collections
using Standard.Testing
using Standard.C
using Standard.Heap
using Waffle.Curves

/// World units per chunk, per axis.
CHUNK_SIZE: Float32 => 480.0

/// The grid cell a chunk fills.
ChunkKey: structure {
    x: Int32
    y: Int32

    /// The chunk a world position is in.
    at: function (p: Vector2) ChunkKey => ChunkKey {
        x = (p.x / CHUNK_SIZE).floor().to_int_truncated().to_int32_wrapping()
        y = (p.y / CHUNK_SIZE).floor().to_int_truncated().to_int32_wrapping()
    }

    box: function (self: ChunkKey) Rect => Rect {
        low = Vector2.new(to_f32(self.x as Int) * CHUNK_SIZE, to_f32(self.y as Int) * CHUNK_SIZE)
        high = Vector2.new(to_f32((self.x as Int) + 1) * CHUNK_SIZE, to_f32((self.y as Int) + 1) * CHUNK_SIZE)
    }

    /// Squared distance from a world position to the chunk's centre.
    distance_to: function (self: ChunkKey, p: Vector2) distance: Float32 {
        b: Rect = self.box()
        d: Vector2 = (b.low + b.high) * (0.5 as Float32) - p
        distance = d.x * d.x + d.y * d.y
    }
}
```

```lilac
// file: src/Waffle/World/chunk.lilac
/// In `InstanceData.shape`: an index into the chunk's own book, not the props.
LOCAL_SHAPE: Uint32 => 2147483648

/// What one chunk holds, on its way from a loader to the GPU.
ChunkData: structure {
    key: ChunkKey
    /// The chunk's own outlines. Its atlas coordinates start at its own cell.
    book: ShapeBook
    instances: List[InstanceData]
    /// The first `occluder_count` instances stop light.
    occluder_count: Int

    empty: function (key: ChunkKey, book: ShapeBook) ChunkData => ChunkData {
        key = key
        book = book
        instances = List[InstanceData].new()
        occluder_count = 0
    }
}
```

An instance's `shape` might mean a shape in the permanent props book, or one in the
chunk's own book. The top bit (`LOCAL_SHAPE`) marks the second kind.

The source of a chunk is the same interface pattern as `Pass`. A generator, a file loader
and a test harness are interchangeable.

```lilac
// file: src/Waffle/World/chunk.lilac
/// Where chunks come from: a file loader, a generator, a test. It runs on
/// worker threads, so `load` must not touch anything they share. A type is
/// a source by having
///
///     load: function (self, key: ChunkKey) data: ChunkData
ChunkSource: structure {
    private {
        target: ref unknown
        loader: ref function (target: ref unknown, key: ChunkKey) ChunkData
    }

    of[T]: function (target: ref T) ChunkSource => ChunkSource {
        target = ref target as ref unknown
        loader = ref T.load as ref unknown as ref function (target: ref unknown, key: ChunkKey) ChunkData
    }

    load: function (self, key: ChunkKey) ChunkData => self.loader(self.target, key)
}
```

The file format is the arrays of a chunk's book, written out as they are. They're
C-layout structures of floats and integers, so this needs no encoding.

```lilac
// file: src/Waffle/World/chunk.lilac
CHUNK_FILE_VERSION: Uint32 => 1

/// A chunk file on its way out: little-endian words and plain arrays.
ChunkWriter: structure {
    bytes: List[Byte]

    new: function () ChunkWriter => ChunkWriter { bytes = List[Byte].new() }

    u32: function (self, value: Uint32) nothing {
        bits: Bits32 = value.to_bits()
        self.bytes.add(bits.intersection(0xFF as Bits32).to_uint32().to_uint8_wrapping())
        self.bytes.add(bits.shift_right(8).intersection(0xFF as Bits32).to_uint32().to_uint8_wrapping())
        self.bytes.add(bits.shift_right(16).intersection(0xFF as Bits32).to_uint32().to_uint8_wrapping())
        self.bytes.add(bits.shift_right(24).to_uint32().to_uint8_wrapping())
    }

    /// The count, then each item's bytes as they lie in memory.
    items[T]: function (self, items: readonly List[T]) nothing {
        self.u32(to_u32(items.get_count()))
        size: Int = @size_of(T) * items.get_count()
        if size > 0 {
            start: ref Byte = ref items.read(0) as ref unknown as ref Byte
            i: Int = 0
            loop if i < size {
                self.bytes.add(@ptr_add(ref start as ref unknown, i as @bit_native) as ref Byte)
                i += 1
            }
        }
    }
}

/// A chunk file on its way in. Each read fails when the file ends first.
ChunkReader: structure {
    private {
        bytes: List[Byte]
        at: Int
    }

    new: function (bytes: List[Byte]) ChunkReader => ChunkReader { bytes = bytes, at = 0 }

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

    /// What `ChunkWriter.items` wrote. The bytes go through memory aligned
    /// for `T` before each item is read out of it.
    items[T]: function (self) items: List[T] else nothing {
        count32: Uint32 = self.u32() else {
            fail
        }
        count: Int = count32.to_int_wrapping()
        size: Int = @size_of(T) * count
        if self.at + size > self.bytes.get_count() {
            fail
        }
        items = List[T].new()
        if count == 0 as Int {
            return
        }
        memory: UnsafeSlice[T] = get_default_allocator().allocate[T](count)
        @memcpy(ref memory.base() as ref unknown, ref self.bytes.get(self.at) as ref unknown, size as @bit_native)
        i: Int = 0
        loop if i < count {
            items.add(@read(ref memory.get(i)))
            i += 1
        }
        get_default_allocator().deallocate[T](memory)
        self.at += size
    }
}

/// A chunk as a file: plain arrays, in the order the structure lists them.
chunk_to_bytes: function (chunk: readonly ChunkData) out: ChunkWriter {
    out = ChunkWriter.new()
    out.u32(CHUNK_FILE_VERSION)
    out.u32(chunk.key.x.to_uint32_wrapping())
    out.u32(chunk.key.y.to_uint32_wrapping())
    out.u32(to_u32(chunk.occluder_count))
    out.u32(to_u32(chunk.book.atlas_w))
    out.u32(to_u32(chunk.book.atlas_h))
    out.items[ShapeData](chunk.book.shapes)
    out.items[BandData](chunk.book.bands)
    out.items[Uint32](chunk.book.refs)
    out.items[CurveData](chunk.book.curves)
    out.items[BakeJob](chunk.book.jobs)
    out.items[InstanceData](chunk.instances)
}

/// Reads what `chunk_to_bytes` wrote; panics on a file cut short or from
/// another version.
chunk_from_bytes: function (input: ref ChunkReader) chunk: ChunkData {
    version: Uint32 = input.u32() else {
        @panic("a chunk file is empty")
    }
    if version != CHUNK_FILE_VERSION {
        @panic("a chunk file is from another version of the engine: cook the world again")
    }
    made: ChunkData = read_chunk(ref input) else {
        @panic("a chunk file is cut short: cook the world again")
    }
    chunk = made
}

private {
    read_chunk: function (input: ref ChunkReader) chunk: ChunkData else nothing {
        x: Uint32 = input.u32() else {
            fail
        }
        y: Uint32 = input.u32() else {
            fail
        }
        occluders: Uint32 = input.u32() else {
            fail
        }
        atlas_w: Uint32 = input.u32() else {
            fail
        }
        atlas_h: Uint32 = input.u32() else {
            fail
        }
        shapes: List[ShapeData] = input.items[ShapeData]() else {
            fail
        }
        bands: List[BandData] = input.items[BandData]() else {
            fail
        }
        refs: List[Uint32] = input.items[Uint32]() else {
            fail
        }
        curves: List[CurveData] = input.items[CurveData]() else {
            fail
        }
        jobs: List[BakeJob] = input.items[BakeJob]() else {
            fail
        }
        instances: List[InstanceData] = input.items[InstanceData]() else {
            fail
        }
        book: ShapeBook = ShapeBook.in_atlas(atlas_w.to_int_wrapping(), atlas_h.to_int_wrapping(), 0, 0)
        book.shapes = shapes
        book.bands = bands
        book.refs = refs
        book.curves = curves
        book.jobs = jobs
        chunk = ChunkData {
            key = ChunkKey { x = x.to_int32_wrapping(), y = y.to_int32_wrapping() }
            book = book
            instances = instances
            occluder_count = occluders.to_int_wrapping()
        }
    }
}
```

```lilac
// file: src/Waffle/World/chunk.lilac
/// A `ChunkSource` over the cooked files of one folder.
ChunkFiles: structure {
    folder: String

    path_of: function (self: readonly ChunkFiles, key: ChunkKey) String => String.new($"{self.folder}/{key.x}_{key.y}.chunk")

    /// A chunk nobody cooked is empty: most of the sky is.
    load: function (self, key: ChunkKey) chunk: ChunkData {
        bytes: List[Byte] = SDL.Filesystem.load_file(self.path_of(key)) else {
            chunk = ChunkData.empty(key, ShapeBook.in_atlas(1, 1, 0, 0))
            return
        }
        input: ChunkReader = ChunkReader.new(bytes)
        chunk = chunk_from_bytes(ref input)
    }

    /// Writes `chunk` where `load` will find it.
    save: function (self: readonly ChunkFiles, chunk: readonly ChunkData) nothing {
        SDL.Filesystem.create_directory(self.folder) else -> error: SDL.Error {
            @panic($"making the folder {self.folder}: {error}")
        }
        out: ChunkWriter = chunk_to_bytes(chunk)
        SDL.Filesystem.save_file(self.path_of(chunk.key), out.bytes) else -> error: SDL.Error {
            @panic($"writing {self.path_of(chunk.key)}: {error}")
        }
    }
}
```

```lilac
// file: src/Waffle/World/chunk.lilac
test "a chunk survives being written and read" {
    book: ShapeBook = ShapeBook.in_atlas(4096, 2048, 512, 512)
    first: Int = book.mark()
    book.rectangle(Vector2.new(0.0, 0.0), Vector2.new(10.0, 20.0))
    style: NormalStyle { profile = .Bevel, radius = 2.0, strength = 0.5, noise_scale = 0.1, noise_strength = 0.25 }
    shape: Uint32 = book.finish(first, 4, 1.0, style)
    chunk: ChunkData = ChunkData.empty(ChunkKey { x = -3, y = 7 }, book)
    chunk.instances.add(chunk.book.instance(shape, 2, 1, Vector4.new(0.1, 0.2, 0.3, 1.0)))
    chunk.occluder_count = 1

    out: ChunkWriter = chunk_to_bytes(chunk)
    input: ChunkReader = ChunkReader.new(out.bytes)
    back: ChunkData = chunk_from_bytes(ref input)

    expect_equal[Int32](back.key.x, -3)
    expect_equal[Int32](back.key.y, 7)
    expect_equal[Int](back.occluder_count, 1)
    expect_equal[Int](back.book.curves.get_count(), 4)
    expect_equal[Int](back.book.atlas_w, 4096)
    expect_equal[Uint32](back.instances.read(0).material, 2)
    expect(back.book.jobs.read(0).style.profile == .Bevel)
    expect_equal[Float32](back.book.curves.read(2).p0.y, 20.0)
}

test "a chunk survives a real file" {
    files: ChunkFiles = ChunkFiles { folder = String.new("build") }
    chunk: ChunkData = ChunkData.empty(ChunkKey { x = 8, y = -9 }, ShapeBook.in_atlas(64, 32, 0, 0))
    chunk.book.line(Vector2.new(1.0, 2.0), Vector2.new(3.0, 4.0))
    files.save(chunk)
    back: ChunkData = files.load(ChunkKey { x = 8, y = -9 })
    expect_equal[Int](back.book.curves.get_count(), 1)
    expect_equal[Float32](back.book.curves.read(0).p2.y, 4.0)
    nothing_there: ChunkData = files.load(ChunkKey { x = 123, y = 456 })
    expect_equal[Int](nothing_there.book.curves.get_count(), 0)
}

test "world positions find their chunk" {
    expect_equal[Int32](ChunkKey.at(Vector2.new(-1.0, 0.0)).x, -1)
    expect_equal[Int32](ChunkKey.at(Vector2.new(479.0, 480.0)).x, 0)
    expect_equal[Int32](ChunkKey.at(Vector2.new(479.0, 480.0)).y, 1)
    box: Rect = ChunkKey { x = -1, y = 2 }.box()
    expect_equal[Float32](box.low.x, -480.0)
    expect_equal[Float32](box.high.y, 1440.0)
}
```

The `ChunkFiles` source treats a missing file as an empty chunk. Most of the world is
sky, and you shouldn't have to cook that.

## Loading on other threads

The streamer has two queues, each behind a `Sync.Mutex`: keys waiting to be loaded, and
finished chunks waiting to be collected. Worker threads sleep on a condition variable
until there's work.

```lilac
// file: src/Waffle/World/streamer.lilac
using Waffle.Math
using Standard
using Standard.Collections
using Standard.Heap
using Standard.Testing
using Standard.Os as Os
using Standard.Sync as Sync
using Waffle.Curves

/// The queue of chunks asked for. `stopping` tells the workers to leave.
Requests: structure {
    keys: List[ChunkKey]
    stopping: Bool
}

/// What the main thread and the workers share. It lives on the heap and
/// never moves: the workers hold its address.
StreamState: structure {
    requests: Sync.Mutex[Requests]
    finished: Sync.Mutex[List[ChunkData]]
    wake: Sync.Condvar
    source: ChunkSource

    /// Waits for work. False once the workers should leave.
    next_request: function (self: ref StreamState, key: ref ChunkKey) found: Bool {
        guard: Sync.MutexGuard[Requests] = self.requests.lock()
        loop if guard.value().keys.get_count() == 0 as Int and not guard.value().stopping {
            guard = @move(guard).wait(ref self.wake)
        }
        found = false
        if not guard.value().stopping {
            key = guard.value().keys.read(0)
            guard.value().keys.remove(0)
            found = true
        }
    }
}
```

```lilac
// file: src/Waffle/World/streamer.lilac
worker_main: function (argument: ref unknown) nothing {
    state: ref StreamState = argument as ref StreamState
    key: ChunkKey = ChunkKey { x = 0, y = 0 }
    loop if state.next_request(ref key) {
        // No lock is held while loading: that is the point of the workers.
        data: ChunkData = state.source.load(key)
        guard: Sync.MutexGuard[List[ChunkData]] = state.finished.lock()
        guard.value().add(data)
    }
}
```

The important line is the comment: no lock is held during `load`. A worker takes a
key, releases the lock, does the slow part, and takes the other lock only long enough to
add the result. The main thread can never be held up by disk I/O.

```lilac
// file: src/Waffle/World/streamer.lilac
/// Loads chunks on worker threads. Everything here is called from the main
/// thread; only the two queues are shared.
Streamer: structure {
    private {
        state: ref StreamState
        workers: List[Os.Thread]
    }

    start: function (source: ChunkSource, worker_count: Int) streamer: Streamer {
        streamer = Streamer {
            state = ref get_default_allocator().create[StreamState](StreamState {
                requests = Sync.Mutex[Requests].new(Requests { keys = List[ChunkKey].new(), stopping = false })
                finished = Sync.Mutex[List[ChunkData]].new(List[ChunkData].new())
                wake = Sync.Condvar.NEW
                source = source
            })
            workers = List[Os.Thread].new()
        }
        entry: ref Os.ThreadEntry = ref worker_main
        i: Int = 0
        loop if i < worker_count {
            thread: Os.Thread = Os.spawn(entry, ref streamer.state as ref unknown).get() else {
                @panic("could not start a loading thread")
            }
            streamer.workers.add(thread)
            i += 1
        }
    }

    /// Replaces what is waiting to be loaded, most urgent first. Anything
    /// already being loaded finishes regardless.
    request: function (self, keys: readonly List[ChunkKey]) nothing {
        guard: Sync.MutexGuard[Requests] = self.state.requests.lock()
        guard.value().keys.remove_range(Range.of(0, guard.value().keys.get_count()))
        i: Int = 0
        loop if i < keys.get_count() {
            guard.value().keys.add(keys.read(i))
            i += 1
        }
        self.state.wake.notify_all()
    }

    /// Adds to what is waiting to be loaded, in order.
    add_requests: function (self, keys: readonly List[ChunkKey]) nothing {
        guard: Sync.MutexGuard[Requests] = self.state.requests.lock()
        i: Int = 0
        loop if i < keys.get_count() {
            guard.value().keys.add(keys.read(i))
            i += 1
        }
        self.state.wake.notify_all()
    }

    /// Moves what has finished into `into`.
    collect: function (self, into: lent List[ChunkData]) nothing {
        guard: Sync.MutexGuard[List[ChunkData]] = self.state.finished.lock()
        loop if guard.value().get_count() > 0 {
            match guard.value().pop() {
                .Some -> data: ChunkData {
                    into.add(data)
                }
                .None {
                    break
                }
            }
        }
    }

    /// How many requests no worker has started yet.
    waiting_count: function (self) count: Int {
        guard: Sync.MutexGuard[Requests] = self.state.requests.lock()
        count = guard.value().keys.get_count()
    }

    @on_drop: function (self) nothing {
        guard: Sync.MutexGuard[Requests] = self.state.requests.lock()
        guard.value().stopping = true
        @move(guard).unlock()
        self.state.wake.notify_all()
        i: Int = 0
        loop if i < self.workers.get_count() {
            Os.join(self.workers.read(i))
            i += 1
        }
        get_default_allocator().destroy[StreamState](ref self.state)
    }
}
```

`@on_drop` makes shutdown correct by construction. The streamer signals, wakes everyone,
joins them all, and only then frees what the workers were reading.

Since workers really do run concurrently, the tests use real threads.

```lilac
// file: src/Waffle/World/streamer.lilac
/// A source that counts its calls, and marks each chunk with its key.
CountingSource: structure {
    loads: Sync.AtomicInt

    load: function (self, key: ChunkKey) data: ChunkData {
        self.loads.increment()
        data = ChunkData.empty(key, ShapeBook.in_atlas(1, 1, 0, 0))
        data.occluder_count = (key.x as Int) * 1000 + (key.y as Int)
    }
}

test "workers load every chunk asked for, once" {
    source: CountingSource = CountingSource { loads = Sync.AtomicInt.new(0) }
    streamer: Streamer = Streamer.start(ChunkSource.of[CountingSource](ref source), 3)
    keys: List[ChunkKey] = List[ChunkKey].new()
    i: Int = 0
    loop if i < 40 {
        keys.add(ChunkKey { x = i.to_int32_wrapping(), y = (i * 2).to_int32_wrapping() })
        i += 1
    }
    streamer.request(keys)
    got: List[ChunkData] = List[ChunkData].new()
    loop if got.get_count() < 40 {
        streamer.collect(ref got)
        Os.yield_thread()
    }
    expect_equal[Int](got.get_count(), 40)
    seen: Int = 0
    n: Int = 0
    loop if n < got.get_count() {
        data: readonly ChunkData = ref got.read(n)
        expect_equal[Int](data.occluder_count, (data.key.x as Int) * 1000 + (data.key.y as Int))
        seen += (data.key.x as Int) + 1
        n += 1
    }
    expect_equal[Int](seen, 820)
    expect_equal[Int](source.loads.get(), 40)
}

test "a newer request replaces what is still waiting" {
    source: CountingSource = CountingSource { loads = Sync.AtomicInt.new(0) }
    // No workers: nothing is taken from the queue while it is examined.
    streamer: Streamer = Streamer.start(ChunkSource.of[CountingSource](ref source), 0)
    keys: List[ChunkKey] = List[ChunkKey].new()
    keys.add(ChunkKey { x = 1, y = 1 })
    keys.add(ChunkKey { x = 2, y = 2 })
    streamer.request(keys)
    keys.remove(0)
    keys.remove(0)
    keys.add(ChunkKey { x = 3, y = 3 })
    streamer.request(keys)
    expect_equal[Int](streamer.waiting_count(), 1)
}
```

A source runs on worker threads, so it mustn't touch anything mutable that's shared, and
it mustn't touch the GPU. All it does is produce a `ChunkData`, which is plain lists.

## Slots on the GPU

Now a chunk has been loaded into main memory. It has to go to the GPU without the
main thread having to do anything expensive, and the design decision that makes this
simple is **fixed-size slots**.

The buffers are divided into identical slots, with room for a chunk's maximum number
of curves, refs, bands and shapes, and each slot owns a 512×512 cell of the normal atlas.
Every chunk fits every slot. There's no allocator, no fragmentation, and evicting a chunk
just means marking its slot as free.

```lilac
// file: src/Waffle/World/world.lilac
using Waffle.Math
using Standard
using Standard.Collections
using Waffle.Shaders
using Waffle.Curves
using Waffle.Render
using Standard.Testing

/// Chunks live in fixed slots of the GPU's buffers, one cell of the atlas
/// each. Every chunk fits every slot, so nothing ever fragments and evicting
/// one chunk is forgetting a number.
SLOT_COUNT: Int => 24
SLOT_CURVES: Int => 2048
SLOT_REFS: Int => 16384
SLOT_BANDS: Int => 256
SLOT_SHAPES: Int => 16
INSTANCE_CAPACITY: Int => 32768

CELL_SIZE: Int => 512
ATLAS_CELLS_X: Int => 8
WORLD_ATLAS_W: Int => CELL_SIZE * ATLAS_CELLS_X
WORLD_ATLAS_H: Int => CELL_SIZE * 4
/// The atlas's top row belongs to the props, which never leave.
PROPS_ROOM_W: Int => WORLD_ATLAS_W
PROPS_ROOM_H: Int => CELL_SIZE

/// How much beyond the view is kept loaded, and when to let go of a chunk.
LOAD_REACH: Vector2 => Vector2.new(520.0, 340.0)
KEEP_REACH: Vector2 => Vector2.new(800.0, 620.0)
/// How far ahead of the camera to load: seconds of its current speed.
LEAD_SECONDS: Float32 => 1.5
```

```lilac
// file: src/Waffle/World/world.lilac
/// Where a slot's data starts in each buffer, and its atlas cell.
SlotPlace: structure {
    curves: Uint32
    refs: Uint32
    bands: Uint32
    shapes: Uint32
    cell_x: Int
    cell_y: Int
}
```

A chunk's indices count from the start of its own book, because the worker doesn't know
which slot it will land in. So once a slot is chosen, the main thread adds the offsets:

```lilac
// file: src/Waffle/World/world.lilac
/// Turns a chunk's indices, which count from its own book's start, into
/// indices into the shared buffers.
relocate: function (chunk: ref ChunkData, place: SlotPlace) nothing {
    i: Int = 0
    loop if i < chunk.book.refs.get_count() {
        chunk.book.refs.get(i) = chunk.book.refs.read(i) + place.curves
        i += 1
    }
    i = 0
    loop if i < chunk.book.bands.get_count() {
        chunk.book.bands.get(i).first = chunk.book.bands.read(i).first + place.refs
        i += 1
    }
    offset: Vector2 = Vector2.new(to_f32(place.cell_x) / to_f32(WORLD_ATLAS_W), to_f32(place.cell_y) / to_f32(WORLD_ATLAS_H))
    i = 0
    loop if i < chunk.book.shapes.get_count() {
        shape: ref ShapeData = ref chunk.book.shapes.get(i)
        shape.first_h = shape.first_h + place.bands
        shape.first_v = shape.first_v + place.bands
        shape.atlas_origin = shape.atlas_origin + offset
        i += 1
    }
    i = 0
    loop if i < chunk.book.jobs.get_count() {
        job: ref BakeJob = ref chunk.book.jobs.get(i)
        job.first_curve = job.first_curve + place.curves
        job.atlas_x += place.cell_x
        job.atlas_y += place.cell_y
        i += 1
    }
    i = 0
    loop if i < chunk.instances.get_count() {
        item: ref InstanceData = ref chunk.instances.get(i)
        if item.shape >= LOCAL_SHAPE {
            item.shape = item.shape - LOCAL_SHAPE + place.shapes
        }
        i += 1
    }
}
```

Chunks move through three stages:

```lilac
// file: src/Waffle/World/world.lilac
ChunkStage: either {
    /// A worker has it, or will.
    Requested
    /// Loaded, in main memory, waiting for its turn to upload.
    Waiting
    /// On the GPU, or empty and needing nothing there.
    Resident
}

ChunkEntry: structure {
    key: ChunkKey
    stage: ChunkStage
    /// Its slot when resident; -1 if it needs none.
    slot: Int
}

Slot: structure {
    used: Bool
    instances: List[InstanceData]
    occluders: Int
}
```

## The world object

```lilac
// file: src/Waffle/World/world.lilac
/// The open world on the GPU: a permanent book of props, and the chunks
/// around the camera, loaded on other threads and never waited for.
World: structure {
    /// What the renderer draws.
    scene: SceneBuffers

    private {
        tools: Tools
        uploader: Uploader
        streamer: Streamer
        props_curves: Uint32
        props_refs: Uint32
        props_bands: Uint32
        props_shapes: Uint32
        /// Drawn wherever the camera is: the parallax layers.
        always: List[InstanceData]
        entries: List[ChunkEntry]
        waiting: List[ChunkData]
        slots: List[Slot]
        wanted: List[ChunkKey]
        new_requests: List[ChunkKey]
        changed: Bool
        uploads: Int
        rebuilt: List[InstanceData]
    }
```

Creating a world allocates the slots and uploads the props book, which stays for good.

```lilac
// file: src/Waffle/World/world.lilac
    create: function (tools: Tools, props: readonly ShapeBook, always: List[InstanceData], materials: readonly List[MaterialData], source: ChunkSource, workers: Int) world: World {
        drawing: SDL.GPU.BufferUsage = SDL.GPU.BufferUsage.GRAPHICS_READ
        slots: Uint32 = to_u32(SLOT_COUNT)
        props_curves: Uint32 = to_u32(props.curves.get_count())
        props_refs: Uint32 = to_u32(props.refs.get_count())
        props_bands: Uint32 = to_u32(props.bands.get_count())
        props_shapes: Uint32 = to_u32(props.shapes.get_count())
        uploader: Uploader = Uploader.new(tools.device, 33554432) else -> error: SDL.Error {
            @panic($"making the world's uploader: {error}")
        }
        scene: SceneBuffers {
            instances = storage[InstanceData](tools, INSTANCE_CAPACITY, drawing)
            instance_count = 0
            occluder_count = 0
            shapes = storage[ShapeData](tools, (props_shapes + slots * to_u32(SLOT_SHAPES)).to_int_wrapping(), drawing)
            bands = storage[BandData](tools, (props_bands + slots * to_u32(SLOT_BANDS)).to_int_wrapping(), drawing)
            refs = storage[Uint32](tools, (props_refs + slots * to_u32(SLOT_REFS)).to_int_wrapping(), drawing)
            curves = storage[CurveData](tools, (props_curves + slots * to_u32(SLOT_CURVES)).to_int_wrapping(), drawing.compute_read())
            materials = storage[MaterialData](tools, materials.get_count(), drawing.compute_read())
            normals = tools.target(.Rgba8Unorm, WORLD_ATLAS_W, WORLD_ATLAS_H)
            skin = storage[SkinVertex](tools, 1, drawing)
            bones = storage[BonePose](tools, 1, drawing)
            characters = List[SkinnedDraw].new()
        }

        setup: Recorder = tools.record()
        uploader.begin() else -> error: SDL.Error {
            @panic($"mapping the world's uploader: {error}")
        }
        curves_at: Uint32 = staged[CurveData](ref uploader, props.curves)
        refs_at: Uint32 = staged[Uint32](ref uploader, props.refs)
        bands_at: Uint32 = staged[BandData](ref uploader, props.bands)
        shapes_at: Uint32 = staged[ShapeData](ref uploader, props.shapes)
        materials_at: Uint32 = staged[MaterialData](ref uploader, materials)
        uploader.end()
        copy: ref SDL.GPU.CopyPass = ref setup.copy_pass()
        uploader.to_buffer_range[CurveData](ref copy, curves_at.to_int_wrapping(), scene.curves, span(0, props_curves))
        uploader.to_buffer_range[Uint32](ref copy, refs_at.to_int_wrapping(), scene.refs, span(0, props_refs))
        uploader.to_buffer_range[BandData](ref copy, bands_at.to_int_wrapping(), scene.bands, span(0, props_bands))
        uploader.to_buffer_range[ShapeData](ref copy, shapes_at.to_int_wrapping(), scene.shapes, span(0, props_shapes))
        uploader.to_buffer_range[MaterialData](ref copy, materials_at.to_int_wrapping(), scene.materials, span(0, to_u32(materials.get_count())))
        bake_normals(tools, ref setup, props, scene)
        setup.finish()

        world = World {
            scene = scene
            tools = tools
            uploader = @move(uploader)
            streamer = Streamer.start(source, workers)
            props_curves = props_curves
            props_refs = props_refs
            props_bands = props_bands
            props_shapes = props_shapes
            always = always
            entries = List[ChunkEntry].new()
            waiting = List[ChunkData].new()
            slots = List[Slot].new()
            wanted = List[ChunkKey].new()
            new_requests = List[ChunkKey].new()
            changed = true
            uploads = 0
            rebuilt = List[InstanceData].new()
        }
        i: Int = 0
        loop if i < SLOT_COUNT {
            world.slots.add(Slot { used = false, instances = List[InstanceData].new(), occluders = 0 })
            i += 1
        }
    }
```

And this is all that happens per frame. The sequence is the design:

1. Decide what's wanted: around the camera, and around where it'll be in 1.5 seconds.
2. Forget what's far behind.
3. Ask the workers for anything new.
4. Collect what the workers have finished.
5. Upload **at most one chunk**, the nearest to the camera. If ten finish at the same
   moment, they wait their turn in main memory, and no single frame pays for all of them.
6. If anything changed, rebuild the instance list.

```lilac
// file: src/Waffle/World/world.lilac
    /// Called once a frame, before the frame is rendered. `velocity` is the
    /// camera's, in world units a second: the world loads where it is going.
    update: function (self, frame: ref Frame, camera: Vector2, velocity: Vector2) nothing {
        self.choose_wanted(camera, velocity)
        self.forget_far_chunks(camera)
        self.request_new_chunks()
        self.streamer.collect(ref self.waiting)
        self.drop_waiting_nobody_wants()
        self.mark_waiting()

        // One chunk a frame at most: the rest wait in memory, so a burst of
        // finished chunks cannot make a hitch.
        self.uploader.begin() else -> error: SDL.Error {
            @panic($"mapping the world's uploader: {error}")
        }
        upload: Optional[ChunkData] = self.next_upload(camera)
        place: SlotPlace = SlotPlace { curves = 0, refs = 0, bands = 0, shapes = 0, cell_x = 0, cell_y = 0 }
        chunk_offsets: ChunkOffsets = ChunkOffsets { curves = 0, refs = 0, bands = 0, shapes = 0 }
        has_chunk: Bool = false
        chunk: ChunkData = ChunkData.empty(ChunkKey { x = 0, y = 0 }, ShapeBook.in_atlas(1, 1, 0, 0))
        if upload.is_some() {
            chunk = upload.unwrap_or_panic()
            slot: Int = self.take_slot()
            place = self.place_of(slot)
            self.check_fits(chunk)
            relocate(ref chunk, place)
            chunk_offsets = self.stage_chunk(ref chunk)
            self.finish_entry(chunk, slot)
            has_chunk = true
        }
        instances_at: Uint32 = 0
        if self.changed {
            instances_at = self.stage_instances()
        }
        self.uploader.end()

        if has_chunk or self.changed {
            copy: ref SDL.GPU.CopyPass = ref frame.recorder.copy_pass()
            if has_chunk {
                self.copy_chunk(ref copy, chunk, chunk_offsets, place)
            }
            if self.changed {
                self.uploader.to_buffer_range[InstanceData](ref copy, instances_at.to_int_wrapping(), self.scene.instances, span(0, self.scene.instance_count))
                self.changed = false
            }
            if has_chunk {
                bake_normals(self.tools, ref frame.recorder, chunk.book, self.scene)
            }
        }
    }

    /// How many chunks have gone to the GPU since the last call.
    take_upload_count: function (self) count: Int {
        count = self.uploads
        self.uploads = 0
    }

    /// Chunks in the picture that are not ready: 0 is what the streaming is for.
    holes_in_view: function (self: readonly World, camera: Vector2) holes: Int {
        holes = 0
        half: Vector2 = Vector2.new(to_f32(VIEW_W) * 0.5 + 8.0, to_f32(VIEW_H) * 0.5 + 8.0)
        low: ChunkKey = ChunkKey.at(camera - half)
        high: ChunkKey = ChunkKey.at(camera + half)
        y: Int = low.y as Int
        loop if y <= (high.y as Int) {
            x: Int = low.x as Int
            loop if x <= (high.x as Int) {
                if not self.is_resident(ChunkKey { x = x.to_int32_wrapping(), y = y.to_int32_wrapping() }) {
                    holes += 1
                }
                x += 1
            }
            y += 1
        }
    }

    private {
```

The rest is bookkeeping. Note the two reaches in `forget_far_chunks`. A chunk is requested
inside `LOAD_REACH` and kept until outside the larger `KEEP_REACH`, which stops a player
standing at a boundary from loading and evicting the same chunk over and over.

```lilac
// file: src/Waffle/World/world.lilac
        place_of: function (self: readonly World, slot: Int) SlotPlace => SlotPlace {
            curves = self.props_curves + to_u32(slot * SLOT_CURVES)
            refs = self.props_refs + to_u32(slot * SLOT_REFS)
            bands = self.props_bands + to_u32(slot * SLOT_BANDS)
            shapes = self.props_shapes + to_u32(slot * SLOT_SHAPES)
            cell_x = (slot % ATLAS_CELLS_X) * CELL_SIZE
            cell_y = (slot / ATLAS_CELLS_X + 1) * CELL_SIZE
        }

        check_fits: function (self: readonly World, chunk: readonly ChunkData) nothing {
            if chunk.book.curves.get_count() > SLOT_CURVES or chunk.book.refs.get_count() > SLOT_REFS or chunk.book.bands.get_count() > SLOT_BANDS or chunk.book.shapes.get_count() > SLOT_SHAPES {
                @panic($"chunk {chunk.key.x},{chunk.key.y} does not fit a slot: {chunk.book.curves.get_count()} curves, {chunk.book.refs.get_count()} refs, {chunk.book.bands.get_count()} bands, {chunk.book.shapes.get_count()} shapes")
            }
        }
```

```lilac
// file: src/Waffle/World/world.lilac
        add_wanted_around: function (self, center: Vector2) nothing {
            low: ChunkKey = ChunkKey.at(center - LOAD_REACH)
            high: ChunkKey = ChunkKey.at(center + LOAD_REACH)
            y: Int = low.y as Int
            loop if y <= (high.y as Int) {
                x: Int = low.x as Int
                loop if x <= (high.x as Int) {
                    key: ChunkKey = ChunkKey { x = x.to_int32_wrapping(), y = y.to_int32_wrapping() }
                    if not has_key(self.wanted, key) {
                        self.wanted.add(key)
                    }
                    x += 1
                }
                y += 1
            }
        }

        /// What should be in memory: around the camera and where it is
        /// heading, nearest the camera first.
        choose_wanted: function (self, camera: Vector2, velocity: Vector2) nothing {
            self.wanted.remove_range(Range.of(0, self.wanted.get_count()))
            self.add_wanted_around(camera)
            self.add_wanted_around(camera + velocity * LEAD_SECONDS)
            i: Int = 1
            loop if i < self.wanted.get_count() {
                j: Int = i
                loop if j > 0 and self.wanted.read(j).distance_to(camera) < self.wanted.read(j - 1).distance_to(camera) {
                    held: ChunkKey = self.wanted.read(j)
                    self.wanted.get(j) = self.wanted.read(j - 1)
                    self.wanted.get(j - 1) = held
                    j -= 1
                }
                i += 1
            }
        }
```

```lilac
// file: src/Waffle/World/world.lilac
        /// Lets go of what is far behind. The margin past `LOAD_REACH` stops
        /// a player at a boundary loading and evicting the same chunk.
        forget_far_chunks: function (self, camera: Vector2) nothing {
            low: ChunkKey = ChunkKey.at(camera - KEEP_REACH)
            high: ChunkKey = ChunkKey.at(camera + KEEP_REACH)
            i: Int = self.entries.get_count() - 1
            loop if i >= 0 {
                entry: ChunkEntry = self.entries.read(i)
                outside: Bool = (entry.key.x as Int) < (low.x as Int) or (entry.key.x as Int) > (high.x as Int) or (entry.key.y as Int) < (low.y as Int) or (entry.key.y as Int) > (high.y as Int)
                if outside and not has_key(self.wanted, entry.key) {
                    if entry.slot >= 0 {
                        self.slots.get(entry.slot).used = false
                        self.slots.get(entry.slot).occluders = 0
                        self.slots.get(entry.slot).instances.remove_range(Range.of(0, self.slots.read(entry.slot).instances.get_count()))
                        self.changed = true
                    }
                    self.entries.remove(i)
                }
                i -= 1
            }
        }
```

```lilac
// file: src/Waffle/World/world.lilac
        request_new_chunks: function (self) nothing {
            self.new_requests.remove_range(Range.of(0, self.new_requests.get_count()))
            i: Int = 0
            loop if i < self.wanted.get_count() {
                key: ChunkKey = self.wanted.read(i)
                if self.entry_of(key) < 0 {
                    self.new_requests.add(key)
                }
                i += 1
            }
            i = 0
            loop if i < self.new_requests.get_count() {
                self.entries.add(ChunkEntry { key = self.new_requests.read(i), stage = .Requested, slot = -1 })
                i += 1
            }
            if self.new_requests.get_count() > 0 {
                self.streamer.add_requests(self.new_requests)
            }
        }

        /// A chunk may finish after the camera has left: its entry is gone.
        drop_waiting_nobody_wants: function (self) nothing {
            i: Int = self.waiting.get_count() - 1
            loop if i >= 0 {
                if self.entry_of(self.waiting.read(i).key) < 0 {
                    self.waiting.remove(i)
                }
                i -= 1
            }
        }

        mark_waiting: function (self) nothing {
            i: Int = 0
            loop if i < self.waiting.get_count() {
                self.entries.get(self.entry_of(self.waiting.read(i).key)).stage = .Waiting
                i += 1
            }
        }
```

```lilac
// file: src/Waffle/World/world.lilac
        /// Takes the waiting chunk nearest the camera, if a slot is free.
        next_upload: function (self, camera: Vector2) chunk: Optional[ChunkData] {
            chunk = .None
            if self.waiting.get_count() == 0 as Int or self.free_slot() < 0 {
                return
            }
            best: Int = 0
            i: Int = 1
            loop if i < self.waiting.get_count() {
                if self.waiting.read(i).key.distance_to(camera) < self.waiting.read(best).key.distance_to(camera) {
                    best = i
                }
                i += 1
            }
            last: Int = self.waiting.get_count() - 1
            if best != last {
                held: ChunkData = self.waiting.read(best)
                self.waiting.get(best) = self.waiting.read(last)
                self.waiting.get(last) = held
            }
            chunk = self.waiting.pop()
        }

        free_slot: function (self: readonly World) found: Int {
            found = 0
            loop if found < SLOT_COUNT {
                if not self.slots.read(found).used {
                    return
                }
                found += 1
            }
            found = -1
        }

        take_slot: function (self) slot: Int {
            slot = self.free_slot()
            self.slots.get(slot).used = true
        }

        finish_entry: function (self, chunk: readonly ChunkData, slot: Int) nothing {
            entry: ref ChunkEntry = ref self.entries.get(self.entry_of(chunk.key))
            entry.stage = .Resident
            entry.slot = slot
            self.slots.get(slot).instances = chunk.instances
            self.slots.get(slot).occluders = chunk.occluder_count
            self.changed = true
            self.uploads += 1
        }
```

```lilac
// file: src/Waffle/World/world.lilac
        stage_chunk: function (self, chunk: ref ChunkData) offsets: ChunkOffsets {
            offsets = ChunkOffsets {
                curves = staged[CurveData](ref self.uploader, chunk.book.curves)
                refs = staged[Uint32](ref self.uploader, chunk.book.refs)
                bands = staged[BandData](ref self.uploader, chunk.book.bands)
                shapes = staged[ShapeData](ref self.uploader, chunk.book.shapes)
            }
        }

        copy_chunk: function (self, copy: ref SDL.GPU.CopyPass, chunk: readonly ChunkData, offsets: ChunkOffsets, place: SlotPlace) nothing {
            self.uploader.to_buffer_range[CurveData](ref copy, offsets.curves.to_int_wrapping(), self.scene.curves, span(place.curves, to_u32(chunk.book.curves.get_count())))
            self.uploader.to_buffer_range[Uint32](ref copy, offsets.refs.to_int_wrapping(), self.scene.refs, span(place.refs, to_u32(chunk.book.refs.get_count())))
            self.uploader.to_buffer_range[BandData](ref copy, offsets.bands.to_int_wrapping(), self.scene.bands, span(place.bands, to_u32(chunk.book.bands.get_count())))
            self.uploader.to_buffer_range[ShapeData](ref copy, offsets.shapes.to_int_wrapping(), self.scene.shapes, span(place.shapes, to_u32(chunk.book.shapes.get_count())))
        }
```

The instance list is rebuilt from what's resident, with the occluders from every slot
first, since the light pass draws just the first `occluder_count` instances.

```lilac
// file: src/Waffle/World/world.lilac
        /// Rewrites the instance list from what is resident: everything that
        /// stops light goes first, as the occluder draw expects.
        stage_instances: function (self) offset: Uint32 {
            self.rebuilt.remove_range(Range.of(0, self.rebuilt.get_count()))
            i: Int = 0
            loop if i < SLOT_COUNT {
                slot: readonly Slot = ref self.slots.read(i)
                n: Int = 0
                loop if n < slot.occluders {
                    self.rebuilt.add(slot.instances.read(n))
                    n += 1
                }
                i += 1
            }
            self.scene.occluder_count = to_u32(self.rebuilt.get_count())
            i = 0
            loop if i < SLOT_COUNT {
                slot: readonly Slot = ref self.slots.read(i)
                n: Int = slot.occluders
                loop if n < slot.instances.get_count() {
                    self.rebuilt.add(slot.instances.read(n))
                    n += 1
                }
                i += 1
            }
            i = 0
            loop if i < self.always.get_count() {
                self.rebuilt.add(self.always.read(i))
                i += 1
            }
            if self.rebuilt.get_count() > INSTANCE_CAPACITY {
                @panic($"{self.rebuilt.get_count()} instances are resident: raise INSTANCE_CAPACITY")
            }
            self.scene.instance_count = to_u32(self.rebuilt.get_count())
            offset = staged[InstanceData](ref self.uploader, self.rebuilt)
        }
```

```lilac
// file: src/Waffle/World/world.lilac
        entry_of: function (self: readonly World, key: ChunkKey) index: Int {
            index = 0
            loop if index < self.entries.get_count() {
                if same_key(self.entries.read(index).key, key) {
                    return
                }
                index += 1
            }
            index = -1
        }

        is_resident: function (self: readonly World, key: ChunkKey) resident: Bool {
            resident = false
            index: Int = self.entry_of(key)
            if index >= 0 {
                match self.entries.read(index).stage {
                    .Resident {
                        resident = true
                    }
                    .Requested {
                    }
                    .Waiting {
                    }
                }
            }
        }
    }
}
```

```lilac
// file: src/Waffle/World/world.lilac
ChunkOffsets: structure {
    curves: Uint32
    refs: Uint32
    bands: Uint32
    shapes: Uint32
}

/// Copies `items` into the uploader; empty lists take no room.
staged[T]: function (uploader: lent Uploader, items: readonly List[T]) offset: Uint32 {
    offset = 0
    if items.get_count() > 0 {
        offset = to_u32(uploader.add[T](items.get_unsafe_slice()))
    }
}

/// `count` elements from `first`, as an uploader's range.
span: function (first: Uint32, count: Uint32) Range => Range.of(first.to_int_wrapping(), (first + count).to_int_wrapping())

same_key: function (a: ChunkKey, b: ChunkKey) Bool => a.x == b.x and a.y == b.y

has_key: function (keys: readonly List[ChunkKey], key: ChunkKey) found: Bool {
    found = false
    i: Int = 0
    loop if i < keys.get_count() {
        if same_key(keys.read(i), key) {
            found = true
            return
        }
        i += 1
    }
}
```

```lilac
// file: src/Waffle/World/world.lilac
test "relocating moves every index by its slot" {
    book: ShapeBook = ShapeBook.in_atlas(WORLD_ATLAS_W, WORLD_ATLAS_H, CELL_SIZE, CELL_SIZE)
    first: Int = book.mark()
    book.rectangle(Vector2.new(0.0, 0.0), Vector2.new(10.0, 10.0))
    style: NormalStyle { profile = .Round, radius = 1.0, strength = 1.0, noise_scale = 1.0, noise_strength = 0.0 }
    shape: Uint32 = book.finish(first, 2, 1.0, style)
    origin_before: Vector2 = book.shapes.read(0).atlas_origin
    ref_before: Uint32 = book.refs.read(0)
    chunk: ChunkData = ChunkData.empty(ChunkKey { x = 0, y = 0 }, book)
    local: InstanceData = chunk.book.instance(shape, 0, 0, Vector4.new(1.0, 1.0, 1.0, 1.0))
    local.shape = shape + LOCAL_SHAPE
    chunk.instances.add(local)
    shared: InstanceData = local
    shared.shape = 7
    chunk.instances.add(shared)

    place: SlotPlace { curves = 100, refs = 200, bands = 300, shapes = 40, cell_x = 512, cell_y = 1024 }
    relocate(ref chunk, place)

    expect_equal[Uint32](chunk.book.refs.read(0), ref_before + 100)
    expect_equal[Uint32](chunk.book.bands.read(0).first, 200)
    expect_equal[Uint32](chunk.book.shapes.read(0).first_h, 300)
    expect_equal[Uint32](chunk.book.jobs.read(0).first_curve, 100)
    expect_equal[Int](chunk.book.jobs.read(0).atlas_x, 512)
    expect_equal[Uint32](chunk.instances.read(0).shape, 40)
    expect_equal[Uint32](chunk.instances.read(1).shape, 7)
    expect((chunk.book.shapes.read(0).atlas_origin.x - origin_before.x - 0.125).abs() < 0.0001)
    expect((chunk.book.shapes.read(0).atlas_origin.y - origin_before.y - 0.5).abs() < 0.0001)
}
```

## Normals across a seam

Baking a chunk's terrain against only its clipped outline would be a mistake. The
clipped outline has an edge at the chunk's boundary, and the distance field would see
this false edge and make a bright rim along every boundary.

So the generator hands the bake more than the chunk's curves: it first adds the whole
ridge, padded 64 units beyond the box. The chunk draws only the clipped curves, but its
bake reads the padded version, through `bake_from`. The normal at the edge of a chunk is
what it would have been if the chunk continued. The sample points of the ridge are at
multiples of 16, shared by every neighbour, so adjoining chunks really do cut the same
curves.

![A view across a chunk boundary](images/seam.png)

*The camera is centred on x = 480, exactly on the boundary between two chunks.*

## What it measures

A headless test flies the camera across the world at 8 units per frame, which is one
chunk per second at 60 frames per second, and faster than a player runs. It uses 2 worker
threads, in a Release build.

| | RTX 4070 SUPER | AMD integrated |
| --- | --- | --- |
| Frames without an upload: mean | 0.41 ms | 10.76 ms |
| Frames without an upload: worst | 1.80 ms | 12.10 ms |
| Frames with an upload: mean | 0.55 ms | 12.58 ms |
| Frames with an upload: worst | 0.80 ms | 14.81 ms |

Over 800 frames, 30 had an upload, and **a chunk in view was never missing**. An upload
costs about 1.8 ms on the integrated GPU, nearly all of it the normal bake.

An important caveat is that this flight is fed by a generator. Reading cooked files from
a real disk has different timing, though workers make that a matter of how far ahead you
load, not of hitches.

## What to add next

**A low-detail fallback.** If a chunk isn't ready when it comes into view, there's a hole.
With this much lead it didn't happen, but a teleport or a slow disk will do it. The usual
answer is a very coarse version of the whole world's ground that's always resident.

**Moving things.** Terrain per chunk is static. Characters and physics objects are
handled separately, and they'd be instances that don't belong to any chunk.

**More than one water body.** See chapter 14.

**Terrain you can edit** (digging, for example) would mean rebuilding a chunk's curves at
run time. The cost is reasonable, since one chunk's work is what a worker does anyway.
The hard part is a design question, what a dig looks like in a world of curves.
