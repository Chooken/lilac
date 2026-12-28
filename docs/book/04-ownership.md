# 4. Ownership: copies, moves and references

Lilac has no garbage collector. Instead, every value has exactly one
**owner**: the variable (or field, or list slot) that holds it. When the
owner goes away, the value is cleaned up right then, and any memory it used
is given back. This chapter is about the three things that can happen when
you hand a value to someone else: it can be **copied**, **moved**, or
**lent** through a reference.

The rules are few, and the compiler checks all of them, so you can't get
them wrong by accident; at worst you'll get an error that tells you what to
write instead.

## Scope and dropping

A variable owns its value from its declaration to the end of its block.
At the closing `}` the value is **dropped**: if it holds memory (a
`String`'s text, a list's items), that memory is freed.

```lilac
using Standard
using Standard.Io

main: function () nothing {
    {
        greeting: String = "hello"
        print_line(greeting)
    } // `greeting` is dropped here, and its memory freed
    print_line("done")
}
```

You never call "free" yourself. You also never forget to: every exit from
a block, including `return`, `break` and `continue`, drops what that block
owned.

## Copies

Most types **copy** when you assign them or pass them to a function. The
copy is a complete, independent value:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    a: String = "hello"
    b: String = a
    b.add(", world")
    print_line($"a = {a}")
    print_line($"b = {b}")
}
```

```text
a = hello
b = hello, world
```

Changing `b` didn't change `a`. That's true for numbers, `Bool`, `String`,
lists and almost everything in `Standard`: a copy behaves as if you had
built the value again from scratch.

Copying a long string or a big list takes time, though, so Lilac avoids
copies when it can see they don't matter. If you pass a variable somewhere
and never use it again, the value is **moved** there instead of copied. You get
the same value either way, and no time is spent copying. (Only a type that does
something of its own when it's copied can tell. Chapter 15 shows one.)

To see which assignments run a copy hook, run `lilac report copies` in
your project. Try it on the example above, then remove the line that
prints `a`. The assignment to `b` now moves `a`. The report leaves out
plain copies such as numbers. In VS Code, turn on `lilac.copyHints` to
underline the values. A solid line means a copy runs a hook, a dotted
one means a move and a dashed one means a possible copy. Hover over
the value for details.

## Moves

Some types can't be copied at all. A `Box[Int]` (a number stored on the
heap, see chapter 15) is one: a box has exactly one owner, ever. Assigning
it or passing it to a function **moves** it, and the old variable is left
empty:

```lilac,fails
// does not compile
using Standard
using Standard.Io

main: function () nothing {
    first: Box[Int] = Box[Int].new(1)
    second: Box[Int] = first
    third: Box[Int] = first
}
```

```text
error[E063]: `first` is used after it was moved
 --> main.lilac:8:23
  |
7 |     second: Box[Int] = first
  |                        ----- moved here: `Standard.Box[Standard.Int]` cannot be copied
8 |     third: Box[Int] = first
  |                       ^^^^^ used here while empty
  |
  = note: `Standard.Box[Standard.Int]` has an `@on_drop` and no `@on_copy`, so a use by value moves it
```

After `second: Box[Int] = first`, the box belongs to `second`. Using
`first` again is an error, because there is nothing in it any more. The
compiler tracks this through `if`s and loops too: a variable that *might*
have been moved can't be used either.

You can give an empty variable a new value, and then use it again:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    first: Box[Int] = Box[Int].new(1)
    second: Box[Int] = first
    first = Box[Int].new(2)
    print_line($"{first.into_inner()} {second.into_inner()}")
}
```

```text
2 1
```

### Moving on purpose

To move a copyable value instead of copying it, write `@move(...)`:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    long_text: String = String.repeat("la", 1000)
    kept: String = @move(long_text)
    print_line($"{kept.get_count()} characters")
}
```

After the `@move`, `long_text` is empty, just as if it were a box. Names
that start with `@` are built into the compiler; you'll meet a few more.

## References

Often you want a function to look at a value, or change it, without
taking it. For that, it takes a **reference**: `readonly` to look,
`ref` to change.

```lilac
using Standard
using Standard.Io

length_of: function (text: readonly String) Int => text.get_count()

shout: function (text: ref String) nothing {
    text.add("!")
}

main: function () nothing {
    message: String = "hello"
    print_line($"{length_of(message)} characters")
    shout(ref message)
    print_line(message)
}
```

```text
5 characters
hello!
```

Both mean "a reference to a `String` that lives somewhere else", so
nothing is copied or moved: `length_of` reads `message` where it is, and
`shout` changes it in place, so the caller sees the `!`.

`text: readonly String` promises to only read. The caller passes
`message` as it is, and Lilac takes the reference for you. It can pass
any `String` this way, even one made on the spot: `length_of("hi")` is
`2`. `text: ref String` may change what it is given, so the caller
writes `ref message`, and the call itself says `message` may change.

Inside the function you use a reference just like the value itself:
`text.get_count()`, `text.add("!")`. Lilac follows the reference for you.
It also holds `readonly` to its promise:

```lilac
// does not compile
using Standard

length_of: function (text: readonly String) count: Int {
    text.add("!")
    count = text.get_count()
}
```

```text
error[E082]: `add` may change its receiver, which is readonly here
 --> main.lilac:5:10
  |
4 | length_of: function (text: readonly String) count: Int {
  |                      ---- `text` is declared `readonly` here
5 |     text.add("!")
  |     ---- ^^^ takes `self`, a `ref`
  |     |
  |     readonly
  |
  = help: to change it, declare `text: ref Standard.String`
  = help: if `add` only reads it, declare `self: readonly String`
```

Take `readonly` whenever a function only reads; reach for `ref` when it
really changes the value.

Methods do this automatically. When you write `message.add("!")`, the
method receives a reference to `message`, so you never write `ref` for the
value before the dot.

### A reference stands for its value

Everywhere you use a reference, it means the value it points at:
`text.add("!")`, `$"{text}"`, `text == "hi"`. To hand the reference
itself on, write `ref` again, so every call that may change something
still shows it:

```lilac
using Standard
using Standard.Io

shout: function (text: ref String) nothing {
    text.add("!")
}

shout_twice: function (text: ref String) nothing {
    shout(ref text)
    shout(ref text)
}

main: function () nothing {
    message: String = "hello"
    other: String = "bye"
    loud: ref String = ref message
    shout_twice(ref loud)
    loud = ref other
    loud = "hi"
    print_line($"{message} {other}")
}
```

```text
hello!! hi
```

A variable can hold a reference too: `loud: ref String = ref message`
points it at `message`. Assigning `ref` of a place points it somewhere
else (`loud = ref other`), and assigning a value writes where it points:
`loud = "hi"` changes `other`.

### References keep values in place

While something still points at a variable, Lilac won't move that variable
behind your back, since the reference would be left pointing at nothing:

```lilac,fails
// does not compile
using Standard
using Standard.Io

keep: function (b: Box[Int]) nothing {
    print_line("kept")
}

main: function () nothing {
    b: Box[Int] = Box[Int].new(1)
    r: ref Box[Int] = ref b
    keep(b)
    print_line($"{r.value()}")
}
```

```text
error[E079]: cannot move `b` implicitly: `r` points into it and is used after
  --> main.lilac:12:10
   |
11 |     r: ref Box[Int] = ref b
   |                       ----- a reference to `b` is taken here
12 |     keep(b)
   |          ^ `Standard.Box[Standard.Int]` cannot be copied, so this would move `b`
13 |     print_line($"{r.value()}")
   |                   - `r` is used here
   |
   = help: finish with `r` first
```

The order is what matters. A reference counts only until it's used for the
last time, so printing first and calling `keep(b)` after compiles.

### References never outlive their value

A local variable is dropped when its function returns, so a reference to
one must not leave the function. Lilac checks that:

```lilac,fails
using Standard

broken: function () result: ref String {
    text: String = "temporary"
    result = ref text
}

main: function () nothing {
    broken()
}
```

```text
error[E080]: `result` cannot borrow `text`, which drops when the function returns
 --> main.lilac:5:14
  |
5 |     result = ref text
  |              ^^^^^^^^ borrows `text`
  |
  = help: borrow from a `ref` or `readonly` parameter instead: what it points at outlives the call
```

It also follows the reference through other variables and calls, so there's
no way to do this by accident. The rule: **a function may give back a
reference only to something its caller gave it**: a `ref` or `readonly`
parameter, or something inside one. A method may give back a reference into
`self`. If a function makes something new, give back the value itself.

### References keep their place

A `List` keeps its items in one piece of memory. When it runs out of room,
`add` moves them all to a bigger piece, and a reference to an item would
still point at the old one. So Lilac doesn't let a value change under a
reference into it:

```lilac,fails
using Standard
using Standard.Collections

main: function () nothing {
    numbers: List[Int] = List[Int].new()
    numbers.add(1)
    first: ref Int = ref numbers.get(0)
    numbers.add(2)
    first = 10
}
```

```text
error[E099]: `numbers` is changed while `first` still points into it
 --> main.lilac:8:5
  |
7 |     first: ref Int = ref numbers.get(0)
  |                      ------------------ points into `numbers` from here
8 |     numbers.add(2)
  |     ^^^^^^^^^^^^^^ `add` may replace what `numbers` holds
9 |     first = 10
  |     ----- `first` is used here
  |
  = help: to keep the value rather than the place, copy it: declare `first` without `ref`
  = help: finish with `first` first, or take it again after the change
```

As with moves, only the order matters: set `first` before adding, and it
compiles. Nothing else is in the way while you hold a reference. You can
read the list, change its other items, and hold references to several of
them at once. Only a change that could free or replace what the reference
points at counts, and the compiler works out which functions do that by
looking inside them.

A value with several owners (`Shared`, chapter 15) is checked while the
program runs instead.

## Summary

- Each value has one owner, and is dropped at the end of the owner's
  scope.
- Most values copy; a value used for the last time moves instead.
- Some types (like `Box`) never copy; using them by value moves them, and
  using a moved variable is an error.
- A `readonly` parameter lends a value to be read, without copying or
  moving it: the caller passes the value as it is. A `ref` parameter
  lends it to be changed, and the caller writes `ref`. Methods borrow
  their receiver automatically.
- A reference stands for the value it points at; write `ref` to pass
  it on (`shout(ref text)`) or to point a `ref` variable elsewhere.
- A reference can't outlive the value it points at: a function gives back
  only references into what it was given.
- While a reference into a value is still used, nothing may move or replace
  what it points at.

With ownership in hand, we can build our own types.
