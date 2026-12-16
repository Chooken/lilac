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
using Standard.Memory

keep[T]: function (items: readonly List[T], test: ref function (readonly T) Bool) kept: List[T] {
    kept = List[T].new()
    view: MemoryView[T] = items.view()
    loop if view.next() -> item: T {
        if test(item) {
            kept.add(item)
        }
    }
}

is_even: function (n: readonly Int) Bool => n % 2 == 0
is_big: function (n: readonly Int) Bool => n > 100

main: function () nothing {
    numbers: List[Int] = List[Int].new()
    numbers.add(7)
    numbers.add(12)
    numbers.add(150)
    numbers.add(3)
    numbers.add(204)

    evens: List[Int] = keep[Int](numbers, ref is_even)
    big: List[Int] = keep[Int](numbers, ref is_big)
    print_line($"{evens.get_count()} even numbers, {big.get_count()} big ones")
}
```

```text
3 even numbers, 2 big ones
```

The parameter's type, `ref function (readonly T) Bool`, reads: "a
reference to a function that takes a `readonly T` and gives back a
`Bool`". You call it like any function: `test(item)`.

To pass a function, write `ref` before its name: `ref is_even`. A function
value *is* a reference to the function's code, and the `ref` says so.
Leave it out and Lilac tells you:

```text
error[E077]: `is_even` is a function, a value only behind `ref`
  --> main.lilac:27:43
   |
27 |     evens: List[Int] = keep[Int](numbers, is_even)
   |                                           ^^^^^^^ write `ref` before it
   |
   = help: a function value is a reference to its code: add `ref`
```

A function value's type lists the parameter types, without names, and the
outs: `ref function (Int, Int) Int`, `ref function () nothing`.

## Sorting with a comparison

`List` has no `sort` yet, so let's write one that takes the meaning of
"comes before" as a function. This is insertion sort: each item moves left
until the item before it doesn't come after it.

```lilac
using Standard
using Standard.Io
using Standard.Collections

sort_by[T]: function (items: ref List[T], less: ref function (readonly T, readonly T) Bool) nothing {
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

shorter: function (a: readonly String, b: readonly String) Bool => a.get_count() < b.get_count()
alphabetical: function (a: readonly String, b: readonly String) Bool => a < b

main: function () nothing {
    sentence: String = "the quick brown fox jumps over a lazy dog"
    words: List[String] = sentence.words()

    sort_by[String](ref words, ref shorter)
    print_line(String.join(words, " "))

    sort_by[String](ref words, ref alphabetical)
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

## Storing functions

A function value is an ordinary value, so it can be a structure's field or
a list's item. Here's a tiny calculator that keeps its operations in a
list:

```lilac
using Standard
using Standard.Io
using Standard.Collections
using Standard.Memory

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

## Functions don't capture

If you've used other languages, you may expect to write a function inside
another, using the outer function's variables (a *closure*). Lilac has no
closures: a function value refers only to a top-level function or method,
and it can only see its own parameters.

So how would we keep the words longer than some `limit` that the user
chose? Pass the extra value along, as a *context*:

```lilac
using Standard
using Standard.Io
using Standard.Collections
using Standard.Memory

keep_with[T, C]: function (items: readonly List[T], context: readonly C, test: ref function (readonly T, readonly C) Bool) kept: List[T] {
    kept = List[T].new()
    view: MemoryView[T] = items.view()
    loop if view.next() -> item: T {
        if test(item, context) {
            kept.add(item)
        }
    }
}

longer_than: function (word: readonly String, limit: readonly Int) Bool => word.get_count() > limit

main: function () nothing {
    sentence: String = "the quick brown fox jumps over a lazy dog"
    words: List[String] = sentence.words()
    limit: Int = 4
    long: List[String] = keep_with[String, Int](words, limit, ref longer_than)
    print_line(String.join(long, ", "))
}
```

```text
quick, brown, jumps
```

`keep_with` hands `context` to `test` along with each item. The context
can be any type, so to pass several values, put them in a structure.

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

- `ref name` is a function value; its type is `ref function (types) outs`.
- Call one like a function: `test(item)`, `op.apply(3, 4)`.
- Function values can be stored in variables, fields and lists, and
  compared with `==`.
- There are no closures; pass extra values as a context parameter.
- A generic function's value names its type: `ref twice[Int]`.
