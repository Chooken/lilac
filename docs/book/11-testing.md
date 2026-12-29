# 11. Writing tests

A program is correct when it does what you meant. The compiler checks a
lot (types, ownership, that failures are handled), but it can't know what
you meant. Tests can: a test runs part of your program and checks that
the result is what you expect.

## A first test

Make a project with `lilac init shapes`, and add a folder `src/Shapes`
with this file, `src/Shapes/rectangle.lilac`:

```lilac
using Standard
using Standard.Testing

Rectangle: structure {
    width: Int
    height: Int

    area: function (self: readonly Rectangle) Int => self.width * self.height
    can_hold: function (self: readonly Rectangle, other: readonly Rectangle) Bool => self.width > other.width and self.height > other.height
}

test "area multiplies the sides" {
    box: Rectangle { width = 3, height = 4 }
    expect_equal(box.area(), 12)
}

test "a larger rectangle holds a smaller one" {
    larger: Rectangle { width = 8, height = 7 }
    smaller: Rectangle { width = 5, height = 1 }
    expect(larger.can_hold(smaller))
    expect(not smaller.can_hold(larger))
}
```

A test is written `test "name" { ... }`, at the top level of any file.
Its body is ordinary code. The `expect` functions, from
`Standard.Testing`, check things:

| Function | Checks |
| --- | --- |
| `expect(condition)` | that `condition` is true |
| `expect_with(condition, message)` | the same, with your message when it isn't |
| `expect_equal[T](actual, expected)` | that the two are `==`; shows both if not |
| `expect_text(format, "text")` | that a format string writes exactly `"text"` |
| `expect_panic(message)` | that the test then panics with exactly that message |
| `expect_check_failed(message)` | the same, for a check that `release-unsafe` leaves out (chapter 14) |

Run the tests with `lilac test`:

```text
$ lilac test
   Compiling shapes-test (.) [debug, x86_64-pc-windows-msvc]
    ...
     Running 2 tests (...\build\debug\shapes-test.exe)
Shapes test "area multiplies the sides" ... ok
Shapes test "a larger rectangle holds a smaller one" ... ok

test result: ok. 2 passed; 0 failed; 0 filtered out
```

`lilac test` builds a separate program, `shapes-test`, that holds your
tests instead of `main`, and runs each test. Each line names the test with
its namespace (`Shapes`).

## When a test fails

Let's add a test that's wrong:

```lilac
test "a wrong expectation" {
    box: Rectangle { width = 3, height = 4 }
    expect_equal(box.area(), 13)
}
```

```text
Shapes test "area multiplies the sides" ... ok
Shapes test "a larger rectangle holds a smaller one" ... ok
Shapes test "a wrong expectation" ... FAILED

failures:

---- Shapes test "a wrong expectation" at Shapes/rectangle.lilac:24:6 ----
panic: expected 13, found 12
  at Standard.Testing.expect_equal[Standard.Int] (Standard/Testing/testing.lilac:56:9)
  at Shapes.test "a wrong expectation" (Shapes/rectangle.lilac:26:5)
  at Standard.Testing.run (Standard/Testing/testing.lilac:23:13)
(exit code 101)

test result: FAILED. 2 passed; 1 failed; 0 filtered out
```

A failed `expect` panics, which ends that test. The report shows the
message (`expected 13, found 12`: put the value you computed first, the
value you expect second) and the stack trace, with the line of your test
that failed. `lilac test` then exits with code 1, so scripts and CI
systems can tell.

Each test runs as its own process, so one test that fails, panics or even
crashes doesn't stop the others, and tests run in parallel.

`expect_equal[T]` shows the two values, so `T` needs an `@format`. For your
own types, either write one (chapter 10) or compare a field.

## Choosing tests to run

`--filter` runs only the tests whose name or namespace contains its text:

```text
$ lilac test --filter=area
Shapes test "area multiplies the sides" ... ok

test result: ok. 1 passed; 0 failed; 2 filtered out
```

Give `--filter` more than once to run tests matching any of them.

`lilac test` also leaves out what it needn't run. A test that passed passes
again while nothing it reaches has changed, so after an edit only the tests
that the edit could break run:

```text,varies
test result: ok. 4 passed; 0 failed; 0 filtered out; 120 skipped, since nothing they reach changed
```

A failed test runs every time, and so does one that reads something outside
your program, such as a file or the time. `--all` runs every test.

## Testing private code

A test belongs to the namespace of its file, so it can use that
namespace's `private` items, which no code outside can:

```lilac
private {
    double: function (n: Int) Int => n * 2
}

test "private helpers can be tested" {
    expect_equal(double(21), 42)
}
```

## Where to put tests

Lilac doesn't separate tests from code. Two common layouts:

- **Next to the code**: tests at the bottom of the file they test. Easy
  to keep in step with the code; good for small functions.
- **A test folder**: a namespace such as `src/Tests` with files of tests
  that use your other namespaces like any caller would. Good for testing
  how pieces work together.

Tests cost nothing in the real program: `lilac build` leaves them out.
Tests in libraries you use (`Standard`, say) aren't run by your
`lilac test`, only your own.

## Testing failures and output

A test that calls a failing function must handle the failure like any
other code. When the failure means the test failed, say so:

```lilac
test "the width setting parses" {
    width: Int = Int.parse("80") else {
        fail_with("80 should parse")
    }
    expect_equal(width, 80)
}
```

And when failing is what you expect:

```lilac
test "words are not numbers" {
    if Int.parse("eighty") -> width: Int {
        fail_with($"`eighty` parsed as {width}")
    }
}
```

To check what a type prints, use `expect_text` with a format string. It
compares as the text is written, so it doesn't build a `String`:

```lilac
test "points print in brackets" {
    p: Point { x = 1.0, y = 2.5 }
    expect_text($"{p}", "(1, 2.5)")
}
```

Some functions should panic when they're called wrongly. `expect_panic`
says which message must come, just before the call that should panic:

```lilac
half_of: function (n: Int) half: Int {
    if n % 2 != 0 {
        @panic($"{n} is odd")
    }
    half = n / 2
}

test "half of an odd number panics" {
    expect_panic("7 is odd")
    half_of(7)
}
```

The test passes when it panics with that message. If it returns, or panics
with another one, it fails. A panic ends the test, so nothing after it
runs: write one test per panic.

## Summary

- `test "name" { ... }` declares a test; `Standard.Testing`'s `expect`,
  `expect_with`, `expect_equal[T]` and `expect_text` check results,
  `expect_panic` expects a panic, and `fail_with` fails a test outright.
- `lilac test` builds and runs every test of your project, each on its
  own, but for those that passed before and that nothing has changed for;
  `--filter` picks some, and `--all` runs all.
- Tests can use their namespace's private items, and never end up in the
  built program.
