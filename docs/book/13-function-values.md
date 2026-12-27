# 13. Functions as values

A function is code, but it can also be a value: passed to another
function, stored in a variable or a structure, kept in a list. This lets
you write a function whose behavior is partly decided by its caller.

## Passing a function

Here's a function that keeps the items of a list that pass a test. Which
test? The caller decides, by passing a function:

```lilac
using Standard
using Standard.Io
using Standard.Collections

keep[T]: function (items: readonly List[T], test: scoped function (readonly T) Bool) kept: List[T] {
    kept = List[T].new()
    view: MemoryView[T] = items.view()
    loop if view.next() -> item: readonly T {
        if test(item) {
            kept.add(item)
        }
    }
}

is_even: function (n: readonly Int) Bool => n % 2 == 0

main: function () nothing {
    numbers: List[Int] = List[Int].new()
    numbers.add(7)
    numbers.add(12)
    numbers.add(150)
    numbers.add(3)
    numbers.add(204)

    evens: List[Int] = keep(numbers, is_even)
    big: List[Int] = keep(numbers, (n) => n > 100)
    print_line($"{evens.get_count()} even numbers, {big.get_count()} big ones")
}
```

```text
3 even numbers, 2 big ones
```

The parameter's type, `scoped function (readonly T) Bool`, reads: "a function
that takes a `readonly T` and gives back a `Bool`". You call it like any
function: `test(item)`. We'll get to the word `scoped` in a moment.

There are two ways to pass one. `is_even` is a function with a name of its own.
The other is written right where it's needed: `(n) => n > 100`. Lilac
already knows from `keep` what `n` is and what comes back, so you can leave the
types out.

## Using the variables around it

A function written inside another can use the variables around it. That makes it
a **closure**:

```lilac
using Standard
using Standard.Io
using Standard.Collections

each[T]: function (items: readonly List[T], work: scoped function (readonly T) nothing) nothing {
    view: MemoryView[T] = items.view()
    loop if view.next() -> item: readonly T {
        work(item)
    }
}

main: function () nothing {
    sentence: String = "the quick brown fox jumps over a lazy dog"
    words: List[String] = sentence.words()
    limit: Int = 4
    long: Int = 0

    each(words, (word) {
        if word.get_count() > limit {
            print_line(word)
            long += 1
        }
    })

    print_line($"{long} long words")
}
```

```text
quick
brown
jumps
3 long words
```

The closure reads `limit` and changes `long`, and `main` sees the change. A
closure with more than one line has a block, like any function, and `return` in
it leaves the closure, not `main`.

If the closure takes nothing, the braces are enough: `twice({ long += 1 })`.
There's one further down.

If it gives something back from a block, name its out, as always:

```lilac,ignore
keep(words, (word) long: Bool {
    count: Int = word.get_count()
    long = count > limit
})
```

You can also give a closure a name. Then it's a small function that only this
one can use:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    indent: Int = 0

    write: function (text: String) nothing {
        print_line($"{String.repeat(" ", indent)}{text}")
    }

    write("a list")
    indent = 2
    write("its first item")
    write("its second item")
}
```

```text
a list
  its first item
  its second item
```

## Sorting with a comparison

`List` has a `sort_by` (chapter 8). To see how such a function works, let's
write one, which takes the meaning of "comes before" as a function. This is
insertion sort: each item moves left
until the item before it doesn't come after it.

```lilac
using Standard
using Standard.Io
using Standard.Collections

sort_by[T]: function (items: ref List[T], less: scoped function (readonly T, readonly T) Bool) nothing {
    i: Int = 1
    loop if i < items.get_count() {
        j: Int = i
        loop if j > 0 and less(items.get(j), items.get(j - 1)) {
            earlier: T = items.get(j - 1)
            items.get(j - 1) = items.get(j)
            items.get(j) = earlier
            j -= 1
        }
        i += 1
    }
}

main: function () nothing {
    sentence: String = "the quick brown fox jumps over a lazy dog"
    words: List[String] = sentence.words()

    sort_by(ref words, (a, b) => a.get_count() < b.get_count())
    print_line(String.join(words, " "))

    sort_by(ref words, (a, b) => a < b)
    print_line(String.join(words, " "))
}
```

```text
a the fox dog over lazy quick brown jumps
a brown dog fox jumps lazy over quick the
```

One `sort_by`, any order. `items.get(j)` names the item where it sits,
and `less` takes it `readonly`, so it reads the item in place. The
swap copies: `items.get(j - 1) = items.get(j)` writes one item's value
over the other's.

## Lent or kept

What does `scoped` mean? `keep` and `each` call your function and are done with
it when they return. So the closure can work on your variables directly, as a
`ref` parameter does. It only *borrows* them.

Some functions hold on to what you give them. A thread pool (chapter 16) runs a
job later, when the function that made it may be long gone. Its parameter has no
`scoped`, and a closure you pass there gets **its own copy** of each variable it
uses:

```lilac
using Standard
using Standard.Io

/// Calls `work` twice. It has no `scoped`, so it could also keep it.
twice: function (work: function () nothing) nothing {
    work()
    work()
}

main: function () nothing {
    count: Int = 10

    twice({
        count += 1
        print_line($"the closure has {count}")
    })

    print_line($"main still has {count}")
}
```

```text
the closure has 11
the closure has 12
main still has 10
```

So when you write a function that takes a function, ask: do I only call it before
I return? Then say `scoped`, and your callers' closures can use everything. If you
keep it, leave `scoped` out, and Lilac makes sure nobody hands you a closure
whose variables could disappear.

A copy needs something to copy. A closure that is kept can't use a `ref`
variable or `self`, which only point at somebody else's value (`E106`). Copy what
it needs into a variable first.

## Storing functions

To keep functions in a structure or a list, all of one kind, use a *reference* to a
function: `ref function (Int, Int) Int`, and `ref add` for the function `add`. It's
the address of the function's code, so it's for functions with a name of their own,
not closures.

A function value is an ordinary value, so it can be a structure's field or
a list's item. Here's a tiny calculator that keeps its operations in a
list:

```lilac
using Standard
using Standard.Io
using Standard.Collections

Operation: structure {
    symbol: String
    apply: ref function (Int, Int) Int
}

add: function (a: Int, b: Int) Int => a + b
multiply: function (a: Int, b: Int) Int => a * b
power: function (base: Int, exponent: Int) result: Int {
    result = 1
    loop if exponent > 0 {
        result *= base
        exponent -= 1
    }
}

main: function () nothing {
    operations: List[Operation] = List[Operation].new()
    operations.add(Operation { symbol = "+", apply = ref add })
    operations.add(Operation { symbol = "*", apply = ref multiply })
    operations.add(Operation { symbol = "^", apply = ref power })

    view: MemoryView[Operation] = operations.view()
    loop if view.next() -> op: Operation {
        print_line($"3 {op.symbol} 4 = {op.apply(3, 4)}")
    }
}
```

```text
3 + 4 = 7
3 * 4 = 12
3 ^ 4 = 81
```

`op.apply(3, 4)` calls the function stored in the field. (If a structure
had both a method and a field called `apply`, that would be ambiguous, so
Lilac doesn't allow it.)

Function values also compare: `f == ref add` is true when `f` refers to
`add`.

A parameter can be a `ref function` too, but then its callers can't pass closures.
Leave the `ref` out unless you need to store the function.

## Generic functions as values

A generic function is many functions, one per type. To take one as a
value, say which: `ref largest[Int]`.

```lilac
using Standard
using Standard.Io

twice[T]: function (value: T) Pair[T] => Pair[T] { first = value, second = value }

Pair[T]: structure {
    first: T
    second: T
}

apply: function (make: ref function (Int) Pair[Int], value: Int) Pair[Int] => make(value)

main: function () nothing {
    pair: Pair[Int] = apply(ref twice[Int], 5)
    print_line($"{pair.first} {pair.second}")
}
```

```text
5 5
```

## Summary

- A parameter of type `function (types) outs` takes any function: one with a name,
  or a closure.
- `(a, b) => value`, `(a) { … }` or just `{ … }`, given to a call, is a closure.
  It uses the variables around it by name. Anywhere but in a call it starts with
  the word `function`.
- With `scoped` the function is only called, and closures work on your variables.
  Without it the function may be kept, and closures get their own copies.
- `name: function (…) … { … }` inside a function is a closure with a name.
- `ref name` is the address of a function, of type `ref function (types) outs`. It
  can be stored in fields and lists, and compared with `==`.
- A generic function's address names its type: `ref twice[Int]`.
