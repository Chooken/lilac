# 6. Eithers and `match`

A structure holds several values at once: a rectangle has a width *and* a
height. An **either** holds one of several possibilities: a coin is a
penny *or* a nickel *or* a dime. (Other languages call these enums, tagged
unions or sum types.)

## Defining an either

```lilac
Coin: either {
    Penny
    Nickel
    Dime
    Quarter
}
```

Each possibility is a **variant**. A `Coin` value is exactly one of them.
Write a variant as `Coin.Dime`, or just `.Dime` when Lilac already knows
the type you want (such as when assigning to a `Coin` variable or passing
a `Coin` parameter):

```lilac
    coin: Coin = .Dime
```

## `match`

`match` runs different code for each variant:

```lilac
using Standard
using Standard.Io

Coin: either {
    Penny
    Nickel
    Dime
    Quarter
}

value_in_cents: function (coin: Coin) cents: Int {
    match coin {
        .Penny => cents = 1
        .Nickel => cents = 5
        .Dime => cents = 10
        .Quarter {
            print_line("A quarter!")
            cents = 25
        }
    }
}

main: function () nothing {
    total: Int = value_in_cents(.Dime) + value_in_cents(.Quarter)
    print_line($"{total} cents")
}
```

```text
A quarter!
35 cents
```

An arm is a pattern, then either `=>` and one statement, or a block.

An `else` after the `match` catches every variant the arms don't name:

```lilac
    match coin {
        .Quarter => print_line("A quarter!")
    } else {
        print_line("Not a quarter.")
    }
```

Be careful: a `match` statement doesn't have to name every variant, and if
none of its arms fit and there is no `else`, nothing happens. Lilac won't
warn you that you forgot a variant, so when you add a variant to an
either, check the `match`es that use it. In the editor, the action "Add the
missing arms" on a `match`'s first line writes the ones it leaves out.

Run `lilac report matches` after adding a variant. It lists the variants
each statement leaves out. The quarter example above has an `else`, so it
stays off the list. Write `else {}` when you mean to ignore the rest.

### `match` as a value

`match` can also be a value, like `if ... then ... else`. Each arm gives
a value after `=>`. The arms here name every coin, so there is always a
value and no `else` is needed:

```lilac
using Standard
using Standard.Io

Coin: either {
    Penny
    Nickel
    Dime
    Quarter
}

cents: function (coin: Coin) Int => match coin {
    .Penny => 1
    .Nickel => 5
    .Dime => 10
    .Quarter => 25
}

main: function () nothing {
    print_line($"a dime is {cents(.Dime)} cents")
}
```

Leave a coin out, and Lilac refuses (`E095`) until you add its arm or an
`else` with a value for the rest. That's useful: add a variant to `Coin`,
and every `match` value that has to change is an error.

### Matching numbers and text

`match` also works on numbers, characters and strings. An arm's pattern is
then a literal, and a `match` value always has an `else`:

```lilac
using Standard
using Standard.Io

describe: function (count: Int) String => match count {
    0 => "none"
    1 => "one"
    2 => "a pair"
} else "many"

run: function (command: readonly String) nothing {
    match command {
        "hello" => print_line("Hello to you too!")
        "quit" => print_line("Bye!")
    } else {
        print_line($"I don't know how to {command}.")
    }
}

main: function () nothing {
    print_line($"{describe(2)} of shoes, {describe(12)} of socks")
    run("hello")
    run("dance")
}
```

```text
a pair of shoes, many of socks
Hello to you too!
I don't know how to dance.
```

Each arm asks whether the value `==` its literal, from the top down.

### Comparing with `==`

To check for one variant, `==` is often simplest:

```lilac
    if coin == .Dime {
        print_line("ten cents")
    }
```

## Variants that carry data

A variant can carry a value, called its **payload**. Write the payload's
type after the variant's name:

```lilac
Shape: either {
    Circle: Float
    Square: Float
    Point
}
```

A `Circle` carries its radius and a `Square` its side; a `Point` carries
nothing. Build one by passing the payload: `.Circle(2.0)`.

In a `match`, `-> name: Type` **captures** the payload into a new
variable:

```lilac
using Standard
using Standard.Io

Shape: either {
    Circle: Float
    Square: Float
    Point

    area: function (self: readonly Shape) result: Float {
        match self {
            .Circle -> radius: Float => result = 3.14159 * radius * radius
            .Square -> side: Float => result = side * side
            .Point => result = 0.0
        }
    }
}

main: function () nothing {
    circle: Shape = .Circle(2.0)
    square: Shape = .Square(3.0)
    print_line($"circle: {circle.area()}, square: {square.area()}")
}
```

```text
circle: 12.56636, square: 9
```

As you can see, an either can have methods, just like a structure.

A variant carries one value. When a variant needs several, make a
structure for them:

```lilac
Point: structure {
    x: Float
    y: Float
}

Message: either {
    Quit
    Move: Point
    Write: String
}
```

### Changing a payload in place

A capture like `-> radius: Float` is a copy. To change the payload inside
the value, capture a reference with `ref`:

```lilac
using Standard
using Standard.Io

Shape: either {
    Circle: Float
    Square: Float
}

main: function () nothing {
    shape: Shape = .Circle(1.0)
    match shape {
        .Circle -> radius: ref Float => radius = radius * 10.0
    }
    match shape {
        .Circle -> radius: Float => print_line($"radius is now {radius}")
    }
}
```

```text
radius is now 10
```

## `Optional`: a value that might be missing

Many languages have a `null` that any value might secretly be. Lilac
doesn't. Instead, a value that may be missing has the type `Optional[T]`,
an either from `Standard`:

```lilac
Optional[T]: either {
    None
    Some: T
}
```

The `[T]` means `Optional` works with any type `T` (chapter 10 explains
how). `Optional[Int]` is "maybe an `Int`", `Optional[String]` is "maybe a
`String`", and so on.

```lilac
using Standard
using Standard.Io

plus_one: function (number: Optional[Int]) result: Optional[Int] {
    match number {
        .Some -> n: Int => result = .Some(n + 1)
        .None => result = .None
    }
}

main: function () nothing {
    five: Optional[Int] = .Some(5)
    six: Optional[Int] = plus_one(five)
    nothing_here: Optional[Int] = plus_one(.None)
    print_line($"{six.get_or(0)} {nothing_here.get_or(0)}")
}
```

```text
6 0
```

Because a missing value has a different type from a present one, you can
never use a maybe-missing value by mistake: you must look inside first.
`Optional` has methods for the common cases:

| Method | Does |
| --- | --- |
| `is_some()`, `is_none()` | tells you which variant it is |
| `get_or(default)` | the value, or `default` when it's `None` |
| `get()` | the value; **fails** on `None` (see below) |
| `get_ref()` | a reference to the value in place; fails on `None` |
| `get_or_panic()` | the value, or stops the program on `None` |

`get()` is a function that can fail, like `ask` and `Int.parse` in
chapter 2. A failing function can be the condition of an `if`, with a
capture for its value:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    maybe_age: Optional[Int] = .Some(30)
    if maybe_age.get() -> age: Int {
        print_line($"age is {age}")
    } else {
        print_line("no age given")
    }
}
```

Read it as: "if getting the value works, call it `age` and run the first
block; otherwise run the `else` block."

## Summary

- `Name: either { Variant  Variant: Payload ... }` declares an either.
- `match` picks an arm per variant; `-> name: Type` captures a payload;
  `else` catches the rest. A `match` statement may leave variants out; a
  `match` value with no `else` may not.
- `Optional[T]` is how Lilac spells "maybe a `T`": no nulls.
