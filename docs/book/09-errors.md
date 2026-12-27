# 9. Errors

Things go wrong: files are missing, users type letters where you wanted a
number, networks drop. Lilac sorts problems into two kinds:

- **Mistakes in the program**, which shouldn't happen if the code is
  right: reading past the end of a list, dividing by zero. These
  **panic**: the program stops at once and says where.
- **Problems the program should expect and handle**: a missing file, bad
  input. These are **failures**: a function says it can fail, and its
  caller must decide what to do.

## Panics

You've seen a panic already, from a list. You can cause one yourself with
`@panic`:

```lilac,panics
using Standard
using Standard.Io

main: function () nothing {
    print_line("about to stop")
    @panic("crash and burn")
}
```

```text
about to stop
panic: crash and burn
  at main (main.lilac:6:5)
```

The program prints `panic:`, the message, and the **stack trace**: the
chain of function calls that led to the panic, newest first. Then it exits
with code 101. Nothing else runs: no more code, no cleanup.

Use a panic when continuing would be wrong and there's nothing sensible
the caller could do. For everything the caller *could* handle, use a
failure.

## Functions that fail

A function that can fail lists two sets of outs, separated by `else`: what
it gives back when it works, and what it gives back when it fails.

```lilac
read_file: function (path: Format) text: String else error: Error
```

This is `Standard.Io.read_file`. When it works, you get the file's `text`.
When it fails, you get an `error` saying why. (The `Format` parameter type
means it accepts a string or a format string; chapter 10 explains.)

A call to a function that can fail is only allowed where its failure is
handled. There are three ways.

### 1. A guard

A guard handles the failure right where the value is declared, and must
leave:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    text: String = read_file("poem.txt") else -> why: Error {
        print_line($"couldn't read poem.txt: {why}")
        return
    }
    print_line(text)
}
```

```text
couldn't read poem.txt: not found
```

`else -> why: Error` captures the failure's out, just like a `match`
captures a payload. If you don't need to know why, leave the capture out:
`else { return }`.

After the guard, `text` is sure to have a value, so the rest of the
function can use it freely.

### 2. A capture `if`

When you want to do one thing on success and another on failure:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    write_file("greeting.txt", "hello from Lilac") else {
        return
    }
    if read_file("greeting.txt") -> text: String {
        print_line($"the file says: {text}")
    } else -> why: Error {
        print_line($"couldn't read it: {why}")
    }
    remove_file("greeting.txt") else {
        return
    }
}
```

```text
the file says: hello from Lilac
```

`write_file` and `remove_file` give back `nothing` when they work, but can
still fail, so even they need a guard. A guard on a call with no value is
just the call followed by `else { ... }`.

### 3. A `loop if`

A failing call can drive a loop: the loop runs while the call works. You
used this to walk through a list:

```lilac
    loop if view.next() -> name: readonly String {
        print_line(name)
    }
```

## Writing a function that fails

Let's write a function that reads a number from a settings file. It can
fail in three ways, so first we describe them with an either:

```lilac
using Standard
using Standard.Io
using Standard.Collections

SettingError: either {
    Unreadable: Error
    Empty
    NotANumber: String

    @format: function (self: readonly SettingError, out: ref Formatter) nothing {
        match self {
            .Unreadable -> why: Error => out.write($"could not read the file: {why}")
            .Empty => out.write("the file is empty")
            .NotANumber -> line: String => out.write($"`{line}` is not a number")
        }
    }
}

read_width: function (path: String) width: Int else error: SettingError {
    text: String = read_file(path) else -> why: Error {
        error = .Unreadable(why)
        fail
    }
    lines: List[String] = text.lines()
    if lines.get_count() == 0 {
        error = .Empty
        fail
    }
    first: String = lines.get(0)
    width = Int.parse(first) else {
        error = .NotANumber(first)
        fail
    }
}

main: function () nothing {
    write_file("width.txt", "80\n") else {
        return
    }
    if read_width("width.txt") -> width: Int {
        print_line($"the width is {width}")
    }

    write_file("width.txt", "eighty\n") else {
        return
    }
    if read_width("width.txt") -> width: Int {
        print_line($"the width is {width}")
    } else -> problem: SettingError {
        print_line($"error: {problem}")
    }

    remove_file("width.txt") else {
        return
    }
    width: Int = read_width("width.txt") else -> problem: SettingError {
        print_line($"error: {problem}")
        return
    }
}
```

```text
the width is 80
error: `eighty` is not a number
error: could not read the file: not found
```

Inside a failing function:

- the success outs (`width`) and the failure outs (`error`) are ordinary
  variables;
- `fail` leaves the function as a failure, like `return` leaves it as a
  success. Set the failure outs first.

Notice how each failure of a call inside `read_width` is turned into a
`SettingError`: set `error`, then `fail`. When a call fails with exactly
what your function fails with, there is nothing to turn, and `else fail`
passes the failure on:

```lilac
using Standard
using Standard.Io

copy_file: function (from: String, to: String) nothing else error: Error {
    text: String = read_file(from) else fail
    write_file(to, text) else fail
}

main: function () nothing {
    copy_file("missing.txt", "copy.txt") else -> why: Error {
        print_line($"could not copy: {why}")
        return
    }
}
```

```text
could not copy: not found
```

Either way, every place a function can fail is visible in its body.

Also notice the last guard: it fills the out `width`, which already exists,
so there is no type. A guard can assign any variable or field this way,
and when the call fails, what was there stays as it was.

### A default instead of failing

Sometimes a failure just means "use a default". An `if` value can take
what the call gives, with the default after `else`:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    line: String = "not a number"
    count: Int = if Int.parse(line) -> parsed: Int then parsed else 10
    print_line($"count is {count}")
}
```

```text
count is 10
```

The failure has a name after `else` when you need it, followed by `=>`:
`if read_file(path) -> text: String then text else -> why: Error => $"{why}"`.

## `Result`: a failure you can keep

A failing call must be handled on the spot. When you'd rather keep the
outcome for later (put it in a list, store it in a field, return it from a
function that can't fail), use `Result[T, E]`, an either from `Standard`:

```lilac
Result[T, E]: either {
    Error: E
    Ok: T
}
```

```lilac
using Standard
using Standard.Io

check_age: function (age: Int) result: Result[Int, String] {
    if age < 0 {
        result = .Error("an age can't be negative")
    } else {
        result = .Ok(age)
    }
}

main: function () nothing {
    good: Result[Int, String] = check_age(30)
    bad: Result[Int, String] = check_age(-1)
    print_line($"good is ok: {good.is_ok()}, bad is ok: {bad.is_ok()}")
    if bad.get() -> age: Int {
        print_line($"age {age}")
    } else -> why: String {
        print_line($"problem: {why}")
    }
}
```

```text
good is ok: true, bad is ok: false
problem: an age can't be negative
```

`get()` turns a `Result` back into a failing call: it works with the `Ok`
value or fails with the `Error` value. `get_or(default)` gives the `Ok`
value or the default.

Which should you write? Prefer a failing function: it's the most direct,
and the compiler makes sure every caller handles it. Reach for `Result`
when you need to store an outcome.

## Exit codes

When `main` ends, the program exits with code 0, meaning success. To exit
with another code, use `Standard.Process`:

```lilac,exits
using Standard
using Standard.Io
using Standard.Process as Process

main: function () nothing {
    print_error_line("something went wrong")
    Process.exit(1)
}
```

`print_error_line` writes to the error output instead of the normal output,
which is where error messages belong.

`Process.exit` never comes back, and its declaration says so, with `never`
where the results go:

```lilac,ignore
exit: function (code: Int32) never
```

So a call of it can end a guard's `else` block, with no `return` after it,
as `@panic` can. Write `never` on your own functions that always stop:
Lilac checks that no path through one comes back.

## Summary

- A panic stops the program; use it for bugs.
- A failing function declares `outs else outs` and leaves with `fail`.
- Handle a failure with a guard (`x: T = f() else { ... }`), a capture
  `if` (`if f() -> x: T { ... } else -> e: E { ... }`) or a `loop if`;
  `else fail` passes it on.
- `Result[T, E]` stores an outcome; `get()` turns it back into a failing
  call.
