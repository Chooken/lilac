# 3. Common programming concepts

This chapter covers the pieces almost every program uses: variables,
types, functions, comments and control flow. If you know another language,
much of it will look familiar; the differences are in the details.

All the examples start with the same two lines:

```lilac
using Standard
using Standard.Io
```

## Variables

A variable is declared with its name, a colon, its type, `=` and a value:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    apples: Int = 5
    print_line($"I have {apples} apples")

    apples = 6
    print_line($"Now I have {apples} apples")

    apples += 1
    print_line($"And now {apples}")
}
```

```text
I have 5 apples
Now I have 6 apples
And now 7
```

After it is declared, `apples = 6` gives the variable a new value, and
`apples += 1` is short for `apples = apples + 1` (there are also `-=`,
`*=`, `/=` and `%=`).

Every variable needs its type written out. Lilac doesn't guess the type of
a variable from its value; the upside is that you can always see what a
variable is by looking at its declaration.

### Variables that never change

Declare a variable with `=>` instead of `=`, and it keeps its first value:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    price: Int => 3
    apples: Int = 5
    apples += 1
    total: Int => price * apples
    print_line($"{apples} apples cost {total}")
}
```

```text
6 apples cost 18
```

`price = 4` would be an error (`E082`), and so would passing `price` to a
function that could change it. Use `=>` when a value shouldn't change:
whoever reads the code knows it at once, and Lilac checks it.

### Scopes and shadowing

A block `{ ... }` starts a new scope. A variable lives until the end of the
block it was declared in. Inside a nested block you may declare a new
variable with the same name as an outer one; it **shadows** the outer one
until the block ends:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    x: Int = 5
    {
        x: Int = 6
        print_line($"inside: {x}")
    }
    print_line($"outside: {x}")
}
```

```text
inside: 6
outside: 5
```

Declaring `x` twice in the same block is an error (`E020`); the compiler
suggests using a nested block or another name.

### Constants and globals

A **constant** is declared at the top level with `=>`, too. Its value is
worked out when the program is compiled, and every function can see it:

```lilac
SECONDS_PER_HOUR: Int => 60 * 60
```

A **global variable** is declared at the top level with `=`. Every function
can see it and change it:

```lilac
using Standard
using Standard.Io

SECONDS_PER_HOUR: Int => 60 * 60
visits: Int = 0

main: function () nothing {
    visits += 1
    print_line($"{SECONDS_PER_HOUR} seconds in an hour, visit number {visits}")
}
```

```text
3600 seconds in an hour, visit number 1
```

By convention constants are `UPPER_CASE` and everything else is
`snake_case`, except types, which are `PascalCase`.

## Data types

Here are the types you'll use most. They all come from `Standard`.

### Whole numbers

| Type | Holds |
| --- | --- |
| `Int` | a whole number; 64 bits on a 64-bit computer |
| `Int8`, `Int16`, `Int32`, `Int64` | whole numbers of a fixed size |
| `Uint`, `Uint8`, `Uint16`, `Uint32`, `Uint64` | whole numbers that are never negative |

Use `Int` unless you have a reason not to. Long numbers can use `_` to
group digits: `1_000_000`. Arithmetic is `+`, `-`, `*`, `/` (which rounds
toward zero, so `7 / 2` is `3`) and `%` (the remainder, so `7 % 2` is `1`).

When a calculation is too big for its type, the program stops with an
error message ("attempt to add with overflow") instead of quietly giving a
wrong answer. Chapter 14 shows how to say what should happen instead.

### Floating-point numbers

`Float` holds numbers with a fractional part, like `2.5`. A float literal
always has a `.`: write `2.0`, not `2`. The type comes with the maths functions
you'd expect:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    radius: Float = 2.5
    area: Float = Float.PI * radius * radius
    print_line($"area {area}, square root of the radius: {Float.sqrt(radius)}")
}
```

```text
area 19.634954084936208, square root of the radius: 1.5811388300841898
```

You write `Float.sqrt(x)` as in maths, and likewise `Float.sin(x)` or
`Float.pow(x, 3.0)`. What adjusts a number you have is a method: `x.abs()`,
`x.round()`.

`Float` is another name for `Float64`, which takes 64 bits. You'll see that name
in error messages. There are also the smaller `Float32`, which games and graphics
use a lot, and `Float16`.

Floats are rounded to fit, so two ways of working out the same number can
differ in the last digit: `0.1 + 0.2 == 0.3` is `false`. To ask whether
two are close enough, use `approximately_equals`, which takes how far apart
they may be, relative to their size and in all:
`sum.approximately_equals(0.3, 0.000001, 0.0)`.

Some calculations have no answer, such as `0.0 / 0.0` or the square root of -1.
While you are building your program, one of those stops it and says where. Chapter 14
has more on that. A float past the largest one there is becomes infinity
(`Float.INFINITY`), and so does `1.0 / 0.0`.

### Booleans

`Bool` is `true` or `false`. Comparisons (`<`, `>`, `<=`, `>=`, `==`,
`!=`) give a `Bool`, and you combine them with `and`, `or` and `not`:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    age: Int = 20
    has_ticket: Bool = true
    can_enter: Bool = age >= 18 and has_ticket
    is_child: Bool = not (age >= 18)
    print_line($"can enter: {can_enter}, is a child: {is_child}")
}
```

```text
can enter: true, is a child: false
```

They work straight in a format string too: `$"{age != 20}"` is `false`.

### Text

`String` holds text of any length. A string literal is written in double
quotes: `"hello"`. A format string, `$"..."`, fills in `{values}`:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    name: String = "Ferris"
    greeting: String = $"Hello, {name}! You have {2 + 3} messages."
    print_line(greeting)
    print_line($"That greeting has {greeting.get_count()} characters.")
}
```

```text
Hello, Ferris! You have 5 messages.
That greeting has 35 characters.
```

To put a `{` in a format string, write `{{`; for `}`, write `}}`.
Strings get a full chapter of their own (chapter 8).

### Converting between number types

A number goes into a type that can hold every value of its own by itself:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    small: Int8 = 100
    bigger: Int64 = small
    print_line($"{bigger}")
}
```

```text
100
```

The other way could lose something, so you have to ask for it, with `as`:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    count: Int = 300
    price: Float = 3.9
    many: Int = 16777217

    // Too big for the type: the low bits stay.
    print_line($"{count as Uint8} {-1 as Int as Uint8}")

    // A fraction, going into an integer: it is dropped.
    print_line($"{price as Int} {(0.0 - price) as Int}")

    // A number a float can't hold exactly: the nearest one it can.
    print_line($"{many as Float32}")
}
```

```text
44 255
3 -3
16777216
```

Leave the `as` out and the error offers to write it for you. What each `as`
does:

| From | To | What happens | Same as |
| --- | --- | --- | --- |
| an integer | an integer it may not fit in | keeps the low bits, so 300 as a `Uint8` is 300 - 256 = 44 | `to_uint8_wrapping()` |
| a float | an integer | drops the fraction; past either end it is the nearest end, and NaN is 0 | `to_int_truncated()` |
| an integer | a float | rounds to the nearest | `to_float32_rounded()` |
| a float | a smaller float | rounds to the nearest | `to_float32_rounded()` |

An `as` never fails and never complains, so use it when you know the number
fits, or don't mind. For a number from outside (a file, a player), use the
method that **fails** when it doesn't fit, such as `to_uint8()`. Chapter 9
shows how to handle that:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    count: Int = 300
    if count.to_uint8() -> small: Uint8 {
        print_line($"{small}")
    } else {
        print_line($"{count} doesn't fit")
    }
}
```

```text
300 doesn't fit
```

A literal that doesn't fit is an error either way: `300 as Uint8` can only be
a mistake. Appendix A lists every case.

## Functions

You've already seen `main`. Here is a function with parameters and a
result:

```lilac
using Standard
using Standard.Io

add: function (a: Int, b: Int) sum: Int {
    sum = a + b
}

main: function () nothing {
    print_line($"2 + 3 = {add(2, 3)}")
}
```

`add` takes two parameters, `a` and `b`, both `Int`. After the parameters
come the function's **outs**, what it gives back. Here there is one out,
named `sum`. The body sets `sum`, and when the function ends, the caller
gets its value.

`return` leaves a function early. It takes no value; set the outs first:

```lilac
using Standard
using Standard.Io

describe: function (n: Int) label: String {
    if n < 0 {
        label = "negative"
        return
    }
    label = "not negative"
}

main: function () nothing {
    print_line(describe(-4))
}
```

### One-line functions

When a function's body is a single expression, write `=>` and the
expression. The out doesn't need a name then:

```lilac
using Standard
using Standard.Io

double: function (n: Int) Int => n * 2
celsius_of: function (fahrenheit: Float) Float => (fahrenheit - 32.0) * 5.0 / 9.0

main: function () nothing {
    print_line($"{double(21)} {celsius_of(212.0)}")
}
```

```text
42 100
```

### Several outs

A function may give back more than one value. The caller declares a
variable for each:

```lilac
using Standard
using Standard.Io

divide: function (a: Int, b: Int) quotient: Int, remainder: Int {
    quotient = a / b
    remainder = a % b
}

main: function () nothing {
    q: Int, r: Int = divide(17, 5)
    print_line($"17 / 5 = {q} remainder {r}")
}
```

```text
17 / 5 = 3 remainder 2
```

A function that gives back nothing says `nothing`, like `main`.

## Comments

`//` starts a comment that runs to the end of the line. `///` is a
**documentation comment**: put it right above a declaration, and editors
show it when you hover over the name.

```lilac
/// How many points a player scores for `stars` stars.
score_of: function (stars: Int) Int => stars * 10 // ten each
```

## Control flow

### `if`

```lilac
using Standard
using Standard.Io

main: function () nothing {
    number: Int = 7
    if number < 5 {
        print_line("small")
    } else if number < 10 {
        print_line("medium")
    } else {
        print_line("large")
    }
}
```

The condition must be a `Bool`; there are no "truthy" numbers.

`if` can also be a value. This form uses `then`:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    number: Int = 7
    size: String = if number < 5 then "small" else "big"
    print_line(size)
}
```

### `loop`

`loop` repeats its block forever, until a `break`. `continue` skips to the
next round:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    total: Int = 0
    n: Int = 0
    loop {
        n += 1
        if n % 2 == 0 {
            continue
        }
        if n > 9 {
            break
        }
        total += n
    }
    print_line($"the odd numbers below 10 add up to {total}")
}
```

```text
the odd numbers below 10 add up to 25
```

### `loop if`

`loop if` repeats while its condition is true, like `while` in other
languages:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    countdown: Int = 3
    loop if countdown > 0 {
        print_line($"{countdown}!")
        countdown -= 1
    }
    print_line("Liftoff!")
}
```

```text
3!
2!
1!
Liftoff!
```

Lilac has no `for` loop. To count, use a variable and `loop if`, as above.
Chapter 8 shows how to walk through a list, and a shorter way to count.

## Summary

- Variables: `name: Type = value`, or `=>` for one that never changes.
  Constants: `NAME: Type => value` at the top level.
- Numbers are `Int` (and friends) or `Float` (and friends). `as` converts
  between them and may lose something; `to_...` methods that fail don't.
- Functions declare their parameters and named outs; `=>` for one-liners.
- `if`/`else if`/`else`, `if ... then ... else ...` as a value, `loop` and
  `loop if`, with `break` and `continue`.

The next chapter is about the idea that makes Lilac different from most
languages: what happens to values when you pass them around.
