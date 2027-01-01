# 10. Generics and hooks

This chapter covers two ways to write code once and use it with many
types. **Generics** let one function or type work with any type.
**Hooks** let your own types work with the language's operators and
features: `+`, `==`, format strings, `as`.

## Generic functions

Here is a function that finds the largest number in a list:

```lilac
largest_int: function (items: readonly List[Int]) result: Int {
    result = items.read(0)
    view: MemoryView[Int] = items.view()
    loop if view.next() -> item: Int {
        if item > result {
            result = item
        }
    }
}
```

If we also wanted the largest `Float` or the "largest" `String`, we'd
have to write it again with only the type changed. Instead, we can give
the function a **type parameter**:

```lilac
using Standard
using Standard.Io
using Standard.Collections

largest[T]: function (items: readonly List[T]) result: T {
    result = items.read(0)
    view: MemoryView[T] = items.view()
    loop if view.next() -> item: readonly T {
        if item > result {
            result = item
        }
    }
}

main: function () nothing {
    numbers: List[Int] = List[Int].new()
    numbers.add(34)
    numbers.add(50)
    numbers.add(25)
    print_line($"the largest number is {largest(numbers)}")

    words: List[String] = List[String].new()
    words.add("pear")
    words.add("apple")
    words.add("zucchini")
    print_line($"the last word is {largest(words)}")
}
```

```text
the largest number is 50
the last word is zucchini
```

`largest[T]` declares a type parameter named `T`. Inside the function, `T`
stands for whatever type it's used with. Lilac works that out from what you
give it: `numbers` is a `List[Int]` where `largest` takes a `List[T]`, so
`T` is `Int`.

You can also say it yourself, in brackets: `largest[Int](numbers)`. You
have to when the arguments don't say. A literal doesn't: in `show(5)`, the
`5` could be any kind of number, so Lilac asks (`E044`) and you write
`show[Int](5)`. A literal beside an argument that does say is fine.

### What `T` must be able to do

`largest` compares items with `>`. What if `T` is a type that can't be
compared?

```lilac,fails
// does not compile
using Standard
using Standard.Io
using Standard.Collections

largest[T]: function (items: readonly List[T]) result: T {
    result = items.read(0)
    view: MemoryView[T] = items.view()
    loop if view.next() -> item: readonly T {
        if item > result {
            result = item
        }
    }
}

Point: structure {
    x: Int
    y: Int
}

main: function () nothing {
    points: List[Point] = List[Point].new()
    points.add(Point { x = 1, y = 2 })
    biggest: Point = largest(points)
}
```

```text
error[E042]: type `Point` does not satisfy `largest[T]` requirements
  --> main.lilac:24:22
   |
 6 |   largest[T]: function (items: readonly List[T]) result: T {
   |  _-
...  |
10 | |         if item > result {
   | |            ------------- no exact operator overload
...  |
24 |       biggest: Point = largest(points)
   |                        ^^^^^^^^^^^^^^^ instantiated here
```

You don't write down what `T` needs. Lilac checks the function with each
type it's used with, and if something doesn't work for that type, the
error points at both the line in the generic function and the place that
used it. Here: `Point` has no `>`. We'll fix that below with a hook.

When your function is for other people, you can say what it needs in your own
words. Test for it at the top, and answer a missing one with `@compile_error`:

```lilac,fails
// does not compile
using Standard
using Standard.Io
using Standard.Collections

can_sort[T]: function () Bool =>
    @is_copyable(T) and @has_hook(@less_than, function (T, T) Bool)

print_sorted[T]: function (items: readonly List[T]) nothing {
    if not can_sort[T]() {
        @compile_error("`print_sorted` needs a type that has `<`")
    }

    sorted: List[T] = items
    sorted.sort()
    print_line($"{sorted.get_count()} sorted items")
}

Point: structure {
    x: Int
    y: Int
}

main: function () nothing {
    points: List[Point] = List[Point].new()
    points.add(Point { x = 1, y = 2 })
    print_sorted(points)
}
```

```text
error[E031]: `print_sorted` needs a type that has `<`
```

`@is_copyable(T)` asks whether a `T` can be copied, and `@has_hook` here asks
whether `<` works between two of them. `can_sort` gives the two a name,
so another function can ask the same. All of it is
answered while the program is compiled and costs nothing when it runs. Your
editor shows the message when you hover over `print_sorted`. Most functions don't
need this: the error you saw first is usually clear enough.

## Generic types

Structures and eithers can have type parameters too. You've used several:
`List[T]`, `Optional[T]`, `Map[K, V]`. Here's one of our own:

```lilac
using Standard
using Standard.Io

Pair[T]: structure {
    first: T
    second: T

    swapped: function (self: readonly Pair[T]) Pair[T] => Pair[T] { first = self.second, second = self.first }
}

main: function () nothing {
    names: Pair[String] = Pair[String] { first = "Ada", second = "Grace" }
    flipped: Pair[String] = names.swapped()
    print_line($"{flipped.first} and {flipped.second}")

    numbers: Pair[Int] = Pair[Int] { first = 1, second = 2 }
    print_line($"{numbers.swapped().first}")
}
```

```text
Grace and Ada
2
```

Inside the structure, `T` is the type parameter; its methods use it like
any type. Each use (`Pair[String]`, `Pair[Int]`) gets its own copy of the
code, made for that type, so generic code is as fast as code written for
one type.

A generic can take a **value** too. Say what type the value has, and the type
or function can use it as a constant:

```lilac
using Standard
using Standard.Io

Dice[SIDES: Int]: structure {
    rolled: Int

    describe: function (self: readonly Dice[SIDES]) nothing {
        print_line($"{self.rolled} of {SIDES}")
    }
}

main: function () nothing {
    small: Dice[6] { rolled = 4 }
    large: Dice[20] { rolled = 17 }

    small.describe()
    large.describe()
}
```

```text
4 of 6
17 of 20
```

`Dice[6]` and `Dice[20]` are two types, so one can't be passed where the other
is wanted. The value has to be known before the program runs: a number, some
text, `true`, a variant, or a constant made of those.

A long type can be given a short name with `alias`. Both names are the
same type:

```lilac
Scores: alias Map[String, List[Int]]
```

An alias can be generic too. Each use says what to put in, so `Grid[Int, 8]` is
eight arrays of eight `Int`s:

```lilac
Grid[T, SIZE: Int]: alias Array[Array[T, SIZE], SIZE]
```

## Hooks

A **hook** is a function with a special `@name` that the language calls for
you. You met `@format` in chapter 5. Let's look at the others.

### Operators

Every operator is a hook. `a + b` calls `@add(a, b)`, `a < b` calls
`@less_than(a, b)`, and so on. To make an operator work for your type,
define its hook at the top level:

```lilac
using Standard
using Standard.Io

Point: structure {
    x: Float
    y: Float

    @format: function (self: readonly Point, out: ref Formatter) nothing {
        out.write($"({self.x}, {self.y})")
    }
}

@add: function (a: Point, b: Point) Point => Point { x = a.x + b.x, y = a.y + b.y }
@sub: function (a: Point, b: Point) Point => Point { x = a.x - b.x, y = a.y - b.y }
@eql: function (a: readonly Point, b: readonly Point) Bool => a.x == b.x and a.y == b.y

main: function () nothing {
    a: Point { x = 1.0, y = 2.0 }
    b: Point { x = 3.0, y = 4.5 }
    sum: Point = a + b
    same: Bool = a == b
    print_line($"{a} + {b} = {sum}")
    print_line($"equal: {same}, back again: {sum - b}")
}
```

```text
(1, 2) + (3, 4.5) = (4, 6.5)
equal: false, back again: (1, 2)
```

| Operator | Hook |
| --- | --- |
| `a + b`, `a - b`, `a * b`, `a / b`, `a % b` | `@add`, `@sub`, `@mul`, `@div`, `@mod` |
| `a < b`, `a > b` | `@less_than`, `@greater_than` |
| `a <= b`, `a >= b` | `@less_than_or_equal`, `@greater_than_or_equal` |
| `-a` | `@negate` |
| `a == b` | `@eql` (`!=` is `not (a == b)`) |

`+=` and friends use the plain operator's hook.

Each parameter of a hook takes its operand either by value (`a: Point`)
or as a readonly reference (`a: readonly Point`), which reads the operand
where it is instead of copying it. That matters for big values like
strings.

A hook is found by the **exact** types of the operands. `@add` for
`(Point, Point)` doesn't cover `Point + Float`; for that, write another
`@add` with parameters `(a: Point, b: Float)`. Lilac never converts an
operand to make an operator fit.

`==` is special in one way: a type with no `@eql` still has `==`, which
compares the two values field by field, each with its own `==`. Two
`Player`s with the same name and score are equal without you writing
anything. Write an `@eql` only when "the same" means something else.

### Making `largest` work for points

Now we can fix the `largest(points)` error from earlier. "Largest" needs a
meaning; say, furthest to the right:

```lilac
using Standard
using Standard.Io
using Standard.Collections

largest[T]: function (items: readonly List[T]) result: T {
    result = items.read(0)
    view: MemoryView[T] = items.view()
    loop if view.next() -> item: readonly T {
        if item > result {
            result = item
        }
    }
}

Point: structure {
    x: Int
    y: Int
}

@greater_than: function (a: readonly Point, b: readonly Point) Bool => a.x > b.x

main: function () nothing {
    points: List[Point] = List[Point].new()
    points.add(Point { x = 1, y = 2 })
    points.add(Point { x = 7, y = 0 })
    points.add(Point { x = 3, y = 9 })
    rightmost: Point = largest(points)
    print_line($"the rightmost point is at x = {rightmost.x}")
}
```

```text
the rightmost point is at x = 7
```

### `@format` and `Format`

`@format` is called when a value appears in a format string. Its `out` is
a `Formatter`; write to it with `out.write(...)`, which takes a string or
a format string:

```lilac
Temperature: structure {
    degrees: Float

    @format: function (self: readonly Temperature, out: ref Formatter) nothing {
        out.write($"{self.degrees}°C")
    }
}
```

You've seen functions like `print_line` and `read_file` take a parameter
of type `Format`. A `Format` is "text that hasn't been written out yet": a
string, or a format string with its values. The function that receives it
decides where the text goes, and nothing is built in between. That's why
`print_line($"{a} + {b}")` doesn't make a temporary `String` first.

Your own functions can take a `Format` too:

```lilac
using Standard
using Standard.Io

announce: function (message: Format) nothing {
    print_line($"*** {message} ***")
}

main: function () nothing {
    announce("hello")
    announce($"{6 * 7} is the answer")
}
```

```text
*** hello ***
*** 42 is the answer ***
```

A `Format` refers to the values in it, so it can only live in variables
and parameters, never in a structure's field or a list. When you need to
keep the text, turn it into a `String` with `String.new(message)`.

### Conversions and `as`

`as` converts a value to another type by calling a hook, usually
`@conversion`. Declare it on the type you convert *to*, taking the value you convert
*from*:

```lilac
using Standard
using Standard.Io

Feet: structure {
    value: Float
}

Meters: structure {
    value: Float

    @conversion: function (feet: Feet) meters: Meters {
        meters = Meters { value = feet.value * 0.3048 }
    }
}

main: function () nothing {
    height: Feet { value = 10.0 }
    converted: Meters = height as Meters
    print_line($"10 feet is {converted.value} meters")
}
```

```text
10 feet is 3.048 meters
```

A conversion is also used without `as` where a value of the target type is
expected, such as an argument. That's how a string literal becomes a
`String` when you pass it to a `String` parameter. So keep `@conversion` for
changes that lose nothing and can't fail.

When something may be lost, write a `@cast` instead. It looks the same, but
only a written `as` runs it:

```lilac
using Standard
using Standard.Io

Seconds: structure {
    value: Float
}

Minutes: structure {
    value: Int

    /// Whole minutes: the seconds left over are dropped.
    @cast: function (time: Seconds) Minutes => Minutes { value = (time.value / 60.0) as Int }
}

main: function () nothing {
    song: Seconds { value = 200.0 }
    shown: Minutes = song as Minutes
    print_line($"about {shown.value} minutes")
}
```

```text
about 3 minutes
```

`shown: Minutes = song` is an error there, whose fix writes the `as`. Say what
is lost in the hook's `///`: the editor shows it when you point at an `as`.
Two types have one or the other, not both. For a change that can fail, write a
method (like `to_int8()`).

### Other hooks

A few more hooks run when a value is copied or dropped (`@on_copy`,
`@on_drop`). Chapter 15 covers them, along with how they decide whether a
type copies or moves.

## Summary

- `name[T]` makes a function or type generic. A type always spells out its
  argument (`Pair[String]`); a call works it out from what it's given, or
  takes it in brackets (`largest[Int](numbers)`).
- `Name[N: Int]` takes a value in place of a type: `Dice[6]`.
- What a generic needs from `T` is checked for each type it's used with.
- Operators call hooks (`@add`, `@less_than`, `@eql`, ...), found by the
  exact operand types.
- `@format` prints a type; `Format` is "text to be written"; `@conversion`
  and `@cast` power `as`, and only `@conversion` also runs without it.
