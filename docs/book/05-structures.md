# 5. Structures

A **structure** groups related values into one new type. Each value has a
name and is called a **field**. If you have used another language, a
structure is like a `struct`, a record, or an object's data.

## Defining and building a structure

```lilac
using Standard
using Standard.Io

User: structure {
    name: String
    email: String
    active: Bool
    sign_in_count: Int
}

main: function () nothing {
    user: User = User {
        name = "ferris"
        email = "ferris@example.com"
        active = true
        sign_in_count = 1
    }
    user.sign_in_count += 1
    print_line($"{user.name} <{user.email}> has signed in {user.sign_in_count} times")
}
```

```text
ferris <ferris@example.com> has signed in 2 times
```

The type is declared like everything else: `User: structure { ... }`, with
one field per line. To build a `User`, write the type's name and give every
field a value with `=`. Fields can go on one line, separated by commas, or
on their own lines.

Read and change fields with a dot: `user.name`, `user.sign_in_count += 1`.

Writing the type twice in `user: User = User { ... }` gets old fast, so
there is a shorthand that means the same thing:

```lilac
    user: User { name = "ferris", email = "ferris@example.com", active = true, sign_in_count = 1 }
```

## An example program: rectangles

Let's write a program that works out the area of a rectangle, and improve
it step by step. We start with a structure and a function:

```lilac
using Standard
using Standard.Io

Rectangle: structure {
    width: Int
    height: Int
}

area: function (rectangle: readonly Rectangle) Int => rectangle.width * rectangle.height

main: function () nothing {
    rectangle: Rectangle { width = 30, height = 50 }
    print_line($"The area of the rectangle is {area(rectangle)} square pixels.")
}
```

```text
The area of the rectangle is 1500 square pixels.
```

`area` borrows the rectangle (`readonly Rectangle`) since it only needs to
read it.

## Methods

`area` only makes sense for rectangles, so let's make it a **method**: a
function declared inside the structure. A method's first parameter is
`self`, the value it was called on:

```lilac
using Standard
using Standard.Io

Rectangle: structure {
    width: Int
    height: Int

    area: function (self: readonly Rectangle) Int => self.width * self.height

    can_hold: function (self: readonly Rectangle, other: readonly Rectangle) Bool => self.width > other.width and self.height > other.height

    grow: function (self, by: Int) nothing {
        self.width += by
        self.height += by
    }
}

main: function () nothing {
    big: Rectangle { width = 30, height = 50 }
    small: Rectangle { width = 10, height = 40 }
    print_line($"The area of big is {big.area()} square pixels.")
    if big.can_hold(small) {
        print_line("big can hold small")
    }
    small.grow(25)
    if not big.can_hold(small) {
        print_line("after growing, big can't hold small")
    }
}
```

```text
The area of big is 1500 square pixels.
big can hold small
after growing, big can't hold small
```

Call a method with a dot: `big.area()`. A plain `self` is a reference to
the value (a `ref Rectangle`), so a method like `grow` can change the
fields, and the change is seen by the caller.

A method that only reads says so with `self: readonly Rectangle`, as
`area` and `can_hold` do. It is still a reference, so nothing is copied,
and it can be called on a value that is itself `readonly`, like the
`other` that `can_hold` is given. Calling `grow` on `other` would not
compile.

A method can also take `self: Rectangle`, by value. Then it gets its own
copy (or the value moves into it, for a type that can't copy). You'll see
this in the standard library on methods that use up their value, like
`Box.into_inner`.

## Functions that belong to a type

A function declared inside the structure that doesn't take `self` belongs
to the type rather than to a value. These are often **constructors**,
functions that build a value:

```lilac
using Standard
using Standard.Io

Rectangle: structure {
    width: Int
    height: Int

    square: function (size: Int) Rectangle => Rectangle { width = size, height = size }

    area: function (self: readonly Rectangle) Int => self.width * self.height
}

main: function () nothing {
    tile: Rectangle = Rectangle.square(10)
    print_line($"A tile covers {tile.area()} square pixels.")
}
```

Call them through the type: `Rectangle.square(10)`. You've been using
these all along: `Int.parse` and `Box[Int].new` are functions of `Int`
and `Box`. The declaration shorthand works with them too:
`tile: Rectangle.square(10)`.

Where Lilac already knows which type it needs, you can leave the type out and start with
the dot. A function that takes a `Rectangle` can be called with `draw(.square(10))`, and a
field that holds a list can start as `items = .new()`. It's the same function, and it has to
return that very type.

A type can also have **constants**, declared with `=>`:

```lilac
Rectangle: structure {
    width: Int
    height: Int

    UNIT: Rectangle => Rectangle { width = 1, height = 1 }
}
```

Use them as `Rectangle.UNIT`.

## Printing a structure

What happens if we print a rectangle directly?

```lilac,fails
// does not compile
using Standard
using Standard.Io

Rectangle: structure {
    width: Int
    height: Int
}

main: function () nothing {
    rectangle: Rectangle { width = 30, height = 50 }
    print_line($"rectangle is {rectangle}")
}
```

```text
error[E071]: `Rectangle` cannot be formatted into `Standard.Formatter`
  --> main.lilac:12:32
   |
12 |     print_line($"rectangle is {rectangle}")
   |                                ^^^^^^^^^ no `@format` for `Rectangle`
   |
   = help: add `@format: function (self: readonly Rectangle, out: ref Standard.Formatter) nothing` to `Rectangle`
```

Lilac doesn't know how you want a rectangle to look. The help tells you
what to add: an `@format` function, which writes the value into a
`Formatter`:

```lilac
using Standard
using Standard.Io

Rectangle: structure {
    width: Int
    height: Int

    @format: function (self: readonly Rectangle, out: ref Formatter) nothing {
        out.write($"{self.width}x{self.height}")
    }
}

main: function () nothing {
    rectangle: Rectangle { width = 30, height = 50 }
    print_line($"rectangle is {rectangle}")
}
```

```text
rectangle is 30x50
```

Functions whose names start with `@` are **hooks**: you define them, and
the language calls them at the right moment. `@format` is called whenever
the value appears in a format string. Chapter 10 covers the other hooks,
like the ones behind `+` and `==`.

## Private fields

Fields and functions inside `private { ... }` can only be used by the
type's own functions (and code in the same folder, see chapter 7). This
keeps other code from breaking a rule the type depends on:

```lilac
using Standard
using Standard.Io

Counter: structure {
    private {
        count: Int
    }

    new: function () Counter => Counter { count = 0 }

    tick: function (self) nothing {
        self.count += 1
    }

    get_count: function (self: readonly Counter) Int => self.count
}

main: function () nothing {
    clicks: Counter = Counter.new()
    clicks.tick()
    clicks.tick()
    print_line($"{clicks.get_count()} clicks")
}
```

```text
2 clicks
```

Code outside can't write `clicks.count = -5`; it has to go through `tick`.

## Copying structures

A structure copies like its fields: a `Rectangle` (two `Int`s) copies, and
so does a `User` (its `String`s copy too). A structure holding a `Box`
can't copy, so it moves. Chapter 15 shows how a type can decide this for
itself.

## Summary

- `Name: structure { field: Type ... }` declares a structure;
  `Name { field = value ... }` builds one.
- Methods take `self`; functions without `self` belong to the type and are
  called as `Type.function()`.
- `@format` makes a type printable.
- `private { ... }` hides fields and functions from other code.
