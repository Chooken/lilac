# 17. Getting art in: SVG

So far every shape has been typed in as code, which is fine for a test scene and
useless for a game. The fastest way to start producing real outlines is an existing
vector editor, and Inkscape's native format, SVG, happens to be plain text.

The importer is deliberately small. It reads the paths in a file and adds them to a
`ShapeBook`. It's not a general SVG renderer, and shouldn't try to be: SVG is a huge
standard, and you control the files. A few one-time steps in Inkscape get the file
into the simple form this code reads:

1. Select everything and use **Path > Object to Path**, which replaces shapes and
   arcs with plain paths.
2. **Ungroup** until there are no groups left, and make sure each object has no
   transform. Inkscape's preferences have a setting to store transforms optimized, so
   that they're applied to the points.
3. Give each path a useful **id**, which is how your game code will find it.

## Reading numbers

SVG path data is a compact string like `M 10,20 l 5-3 q 1,1 2,0 z`. Its number syntax
has a couple of traps: `1-2` is two numbers, and so is `.5.5`.

Here's a parsing style worth copying. The reader keeps the first problem it finds and
jumps to the end of its input. So the code driving it never checks for errors while
reading. It reads what it wants to read, and asks once at the end whether anything
went wrong.

```lilac
// file: src/Waffle/Curves/svg.lilac
using Waffle.Math
using Standard
using Standard.Collections
using Standard.Testing

/// What was wrong with an SVG, and how many bytes in.
SvgError: structure {
    offset: Int
    what: @byte_buffer
}

LETTER_M: Int => 77
LETTER_L: Int => 76
LETTER_H: Int => 72
LETTER_V: Int => 86
LETTER_Q: Int => 81
LETTER_C: Int => 67
LETTER_Z: Int => 90
MINUS: Int => 45
PLUS: Int => 43
DOT: Int => 46
LOWER_E: Int => 101
UPPER_E: Int => 69

is_digit: function (c: Int) Bool => c >= 48 and c <= 57
is_letter: function (c: Int) Bool => (c >= 65 and c <= 90) or (c >= 97 and c <= 122)
```

```lilac
// file: src/Waffle/Curves/svg.lilac
/// Numbers out of a path's data. The first problem is kept and the reader
/// jumps to the end, so the code that drives it needs no error handling
/// until it has finished.
PathReader: scoped structure {
    bytes: StringByteView
    at: Int
    problem: Optional[SvgError]

    /// The next byte, or -1 at the end.
    peek: function (self) code: Int {
        code = -1
        if self.at < self.bytes.get_count() {
            code = (self.bytes.get(self.at) as Uint).to_int_wrapping()
        }
    }

    complain: function (self, what: @byte_buffer) nothing {
        if self.problem.is_none() {
            self.problem = .Some(SvgError { offset = self.at, what = what })
        }
        self.at = self.bytes.get_count()
    }

    skip_separators: function (self) nothing {
        loop if self.peek() == 32 or self.peek() == 44 or self.peek() == 9 or self.peek() == 10 or self.peek() == 13 {
            self.at += 1
        }
    }

    /// `1-2` is two numbers in SVG, and so is `.5.5`.
    number: function (self) value: Float32 {
        self.skip_separators()
        negative: Bool = self.peek() == MINUS
        if negative or self.peek() == PLUS {
            self.at += 1
        }
        total: Float64 = 0.0
        digits: Int = 0
        loop if is_digit(self.peek()) {
            total = total * 10.0 + (self.peek() - 48).to_float64_rounded()
            self.at += 1
            digits += 1
        }
        if self.peek() == DOT {
            self.at += 1
            place: Float64 = 0.1
            loop if is_digit(self.peek()) {
                total += (self.peek() - 48).to_float64_rounded() * place
                place *= 0.1
                self.at += 1
                digits += 1
            }
        }
        if digits == 0 {
            self.complain("expected a number")
            value = 0.0
            return
        }
        if self.peek() == LOWER_E or self.peek() == UPPER_E {
            self.at += 1
            below: Bool = self.peek() == MINUS
            if below or self.peek() == PLUS {
                self.at += 1
            }
            exponent: Int = 0
            loop if is_digit(self.peek()) {
                exponent = exponent * 10 + self.peek() - 48
                self.at += 1
            }
            loop if exponent > 0 {
                total = if below then total / 10.0 else total * 10.0
                exponent -= 1
            }
        }
        value = (if negative then 0.0 - total else total).to_float32_rounded()
    }

    /// A point, relative to `base`.
    point: function (self, base: Vector2) p: Vector2 {
        x: Float32 = self.number()
        y: Float32 = self.number()
        p = base + Vector2.new(x, y)
    }
}
```

It's a `scoped structure` because it holds a `StringByteView`, which is a view into
the string it's reading and mustn't outlive it.

## From cubics to quadratics

Inkscape's curves are cubics, and the renderer only draws quadratics, so each cubic has
to be approximated. A standard bound says how well a quadratic can match a cubic, by
the size of the cubic's third difference:

```text
error <= (sqrt(3) / 36) * |p3 - 3*p2 + 3*p1 - p0|
```

That constant is the 0.0481125 in the code. If the bound is within tolerance, use the
single best-fit quadratic, whose control point is `(3p1 - p0 + 3p2 - p3) / 4`. If not,
split the cubic in half at its midpoint, and try each half. Since each halving reduces
the third difference by a factor of 8, this stops quickly. A tolerance of 0.1 units is
well below a pixel.

```lilac
// file: src/Waffle/Curves/svg.lilac
/// Adds a cubic as quadratics, each within `tolerance` of it: Sederberg's
/// bound, halving until it holds.
add_cubic: function (book: ref ShapeBook, p0: Vector2, p1: Vector2, p2: Vector2, p3: Vector2, tolerance: Float32, depth: Int) nothing {
    three: Float32 = 3.0
    half: Float32 = 0.5
    third_difference: Vector2 = p3 - p2 * three + p1 * three - p0
    if third_difference.length() * 0.0481125 <= tolerance or depth <= 0 {
        book.quad(p0, ((p1 * three - p0) + (p2 * three - p3)) * (0.25 as Float32), p3)
        return
    }
    p01: Vector2 = (p0 + p1) * half
    p12: Vector2 = (p1 + p2) * half
    p23: Vector2 = (p2 + p3) * half
    a: Vector2 = (p01 + p12) * half
    b: Vector2 = (p12 + p23) * half
    middle: Vector2 = (a + b) * half
    add_cubic(ref book, p0, p01, a, middle, tolerance, depth - 1)
    add_cubic(ref book, middle, b, p23, p3, tolerance, depth - 1)
}
```

## The path grammar

M, L, H, V, Q, C and Z, each with an uppercase absolute and lowercase relative form.
Repeated coordinate pairs after a command repeat that command, so `M 0 0 10 10` means a
move and then a line. Every subpath is closed, whether it says so or not, since an open
outline has no inside.

```lilac
// file: src/Waffle/Curves/svg.lilac
/// Adds the outline in an SVG path's `d` attribute to `book`, every subpath
/// closed: M, L, H, V, Q, C, Z, in either case. Arcs and the smooth forms
/// are refused; in Inkscape, "Object to Path" removes them.
add_svg_path: function (book: ref ShapeBook, d: readonly String, tolerance: Float32) nothing else error: SvgError {
    reader: PathReader { bytes = d.bytes(), at = 0, problem = .None }
    start: Vector2 = Vector2.new(0.0, 0.0)
    here: Vector2 = start
    command: Int = 0
    loop {
        reader.skip_separators()
        next: Int = reader.peek()
        if next < 0 {
            break
        }
        if is_letter(next) {
            command = next
            reader.at += 1
        } else if command == 0 {
            reader.complain("a path starts with a command")
            continue
        }
        relative: Bool = command >= 97
        letter: Int = if relative then command - 32 else command
        base: Vector2 = if relative then here else Vector2.new(0.0, 0.0)
        if letter == LETTER_M {
            close_subpath(ref book, here, start)
            here = reader.point(base)
            start = here
            // More pairs after an M are lines.
            command = if relative then LETTER_L + 32 else LETTER_L
        } else if letter == LETTER_L {
            p: Vector2 = reader.point(base)
            book.line(here, p)
            here = p
        } else if letter == LETTER_H {
            p: Vector2 = Vector2.new(base.x + reader.number(), here.y)
            book.line(here, p)
            here = p
        } else if letter == LETTER_V {
            p: Vector2 = Vector2.new(here.x, base.y + reader.number())
            book.line(here, p)
            here = p
        } else if letter == LETTER_Q {
            control: Vector2 = reader.point(base)
            p: Vector2 = reader.point(base)
            book.quad(here, control, p)
            here = p
        } else if letter == LETTER_C {
            c1: Vector2 = reader.point(base)
            c2: Vector2 = reader.point(base)
            p: Vector2 = reader.point(base)
            add_cubic(ref book, here, c1, c2, p, tolerance, 8)
            here = p
        } else if letter == LETTER_Z {
            close_subpath(ref book, here, start)
            here = start
        } else {
            reader.at -= 1
            reader.complain("this path command is not supported: use Object to Path")
        }
    }
    close_subpath(ref book, here, start)
    if reader.problem.get() -> found: SvgError {
        error = found
        fail
    }
}

close_subpath: function (book: ref ShapeBook, here: Vector2, start: Vector2) nothing {
    if here.x != start.x or here.y != start.y {
        book.line(here, start)
    }
}
```

Arcs (A) and the smooth forms (S, T) are refused, with the offset of the problem. Object
to Path removes them. The error is what `else error: SvgError` delivers, and Lilac makes
the caller handle it.

## The file

A real XML parser would be overkill for files you've made yourself. All that's needed
is to find each `<path`, and pull out three attributes. Colours in `style` attributes
are sRGB bytes, so they're converted to linear light on the way in, the same way the
colours a shader works in are.

```lilac
// file: src/Waffle/Curves/svg.lilac
/// One `<path>` of an SVG file.
SvgShape: structure {
    id: String
    d: String
    fill: Vector4
}

/// Where `what` next occurs in `bytes`, from `from`.
find_in: function (bytes: readonly StringByteView, from: Int, what: @byte_buffer) at: Int else nothing {
    needle: StringByteView = String.new(what).bytes()
    at = from
    loop if at + needle.get_count() <= bytes.get_count() {
        i: Int = 0
        loop if i < needle.get_count() and bytes.get(at + i) == needle.get(i) {
            i += 1
        }
        if i == needle.get_count() {
            return
        }
        at += 1
    }
    fail
}

text_between: function (bytes: readonly StringByteView, low: Int, high: Int) String =>
    String.from_bytes_lossy(bytes.view(Range.of(low, high)).unsafe_slice())

/// The value of `attribute` (written with its `="`) in the element from
/// `low` to `high`.
attribute_of: function (bytes: readonly StringByteView, low: Int, high: Int, attribute: @byte_buffer) value: String else nothing {
    named: Int = find_in(bytes, low, attribute) else {
        fail
    }
    if named >= high {
        fail
    }
    begin: Int = named + String.new(attribute).bytes().get_count()
    end: Int = find_in(bytes, begin, "\"") else {
        fail
    }
    value = text_between(bytes, begin, end)
}

hex_digit: function (c: Int) value: Float32 {
    value = 0.0
    if is_digit(c) {
        value = to_f32(c - 48)
    } else if c >= 97 and c <= 102 {
        value = to_f32(c - 87)
    } else if c >= 65 and c <= 70 {
        value = to_f32(c - 55)
    }
}

/// Two hex digits at `at`, as one channel of linear light.
channel_at: function (bytes: readonly StringByteView, at: Int) value: Float32 {
    high: Float32 = hex_digit((bytes.get(at) as Uint).to_int_wrapping())
    low: Float32 = hex_digit((bytes.get(at + 1) as Uint).to_int_wrapping())
    value = Float32.pow((high * 16.0 + low) / 255.0, 2.2)
}

/// `fill:#rrggbb` in a style attribute; white without one.
fill_of: function (style: readonly String) color: Vector4 {
    color = Vector4.new(1.0, 1.0, 1.0, 1.0)
    bytes: StringByteView = style.bytes()
    fill: Int = find_in(bytes, 0, "fill:#") else {
        return
    }
    at: Int = fill + 6
    if at + 6 <= bytes.get_count() {
        color = Vector4.new(channel_at(bytes, at), channel_at(bytes, at + 2), channel_at(bytes, at + 4), 1.0)
    }
}

/// Every `<path>` of an SVG file with no transforms: in Inkscape, ungroup
/// and "Apply Transform" first.
read_svg: function (text: readonly String) shapes: List[SvgShape] {
    shapes = List[SvgShape].new()
    bytes: StringByteView = text.bytes()
    at: Int = 0
    loop {
        low: Int = find_in(bytes, at, "<path") else {
            break
        }
        high: Int = find_in(bytes, low, ">") else {
            break
        }
        at = high
        d: String = attribute_of(bytes, low, high, " d=\"") else {
            continue
        }
        id: String = String.new("")
        if attribute_of(bytes, low, high, " id=\"") -> found: String {
            id = found
        }
        style: String = String.new("")
        if attribute_of(bytes, low, high, " style=\"") -> found: String {
            style = found
        }
        shapes.add(SvgShape { id = id, d = d, fill = fill_of(style) })
    }
}
```

And the tests, which is where the error offsets and the parser's behaviour are pinned
down.

```lilac
// file: src/Waffle/Curves/svg.lilac
test "an svg path keeps its shape" {
    book: ShapeBook = ShapeBook.new()
    // A 10 by 10 square, drawn with relative and absolute commands.
    add_svg_path(ref book, String.new("M 0,0 h 10 V 10 l -10,0 Z"), 0.1) else {
        expect_with(false, "the path should parse")
        return
    }
    expect_equal[Int](book.curves.get_count(), 4)
    expect(winding_at(book.curves, 0, 4, Vector2.new(5.0, 5.0)) != 0)
    expect_equal[Int](winding_at(book.curves, 0, 4, Vector2.new(15.0, 5.0)), 0)
}

test "cubics become quadratics within the tolerance" {
    book: ShapeBook = ShapeBook.new()
    add_cubic(ref book, Vector2.new(0.0, 0.0), Vector2.new(0.0, 100.0), Vector2.new(100.0, 100.0), Vector2.new(100.0, 0.0), 0.1, 8)
    expect(book.curves.get_count() > 1)
    // The curve's top is at t = 0.5: x 50, y 75.
    best: Float32 = 1000.0
    i: Int = 0
    loop if i < book.curves.get_count() {
        c: CurveData = book.curves.read(i)
        s: Int = 0
        loop if s <= 32 {
            t: Float32 = to_f32(s) / 32.0
            p: Vector2 = c.p0 * ((1.0 - t) * (1.0 - t)) + c.p1 * (2.0 * t * (1.0 - t)) + c.p2 * (t * t)
            best = best.min((p - Vector2.new(50.0, 75.0)).length())
            s += 1
        }
        i += 1
    }
    expect(best < 0.25)
}

test "an arc is refused, and says where" {
    book: ShapeBook = ShapeBook.new()
    add_svg_path(ref book, String.new("M 0 0 A 5 5 0 0 1 10 10"), 0.1) else -> e: SvgError {
        expect_equal[Int](e.offset, 6)
        return
    }
    expect_with(false, "an arc should be refused")
}

test "paths are found in an svg file" {
    text: String = String.new("<svg><g><path style=\"fill:#ff8000;stroke:none\" d=\"M 1 2 L 3 4\" id=\"rock\" /><rect/><path d=\"M 0 0\"/></g></svg>")
    shapes: List[SvgShape] = read_svg(text)
    expect_equal[Int](shapes.get_count(), 2)
    expect_text($"{shapes.read(0).id}", "rock")
    expect_text($"{shapes.read(0).d}", "M 1 2 L 3 4")
    expect(shapes.read(0).fill.x > 0.99 and shapes.read(0).fill.z < 0.01)
}
```

## Using it

```lilac
text: String = String.new(load_your_file())
shapes: List[SvgShape] = read_svg(text)
i: Int = 0
loop if i < shapes.get_count() {
    first: Int = book.mark()
    add_svg_path(ref book, shapes.read(i).d, 0.1) else -> e: SvgError {
        print_error($"{shapes.read(i).id}: {e.what}, at byte {e.offset}\n")
        return
    }
    index: Uint32 = book.finish(first, 8, 1.0, your_style)
    // Remember that `shapes.read(i).id` now means shape `index`.
    i += 1
}
```

This parser has passed its tests, but it hasn't yet been tried on a file saved by
Inkscape itself. Expect to find some attribute or number format it doesn't handle yet
the first time you do. They'll be simple fixes, but do it early.

## Beyond SVG

For a real production, consider what an artist still has to do by hand:

- Choose bands, texture resolution and a `NormalStyle` for every shape. Have the cook
  tool take those from an id convention or a sidecar file.
- Set materials, depths and colours per shape.
- Author animation and proxy meshes.

The right long-term answer is an editor of your own, which is a real project, one that
probably takes more time than the renderer did. That's why chapter 5
called art tools the biggest risk. The roadmap in chapter 23 comes back to this.
