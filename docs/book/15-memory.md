# 15. Memory: drops, copies, boxes and views

Part III of the book looks under the floor. You can write a lot of Lilac
without any of it, and everything so far has worked without you thinking
about where values live. This chapter is about the times you do want to
think about it: types that clean up after themselves, values shared
between owners, data structures that point at themselves, and borrowing
safely.

## Where values live

A local variable lives in its function's **frame**, a block of memory set
aside when the function starts and given back when it returns. Frames are
fast, but their size is fixed when the program is compiled.

Anything whose size is only known while running (a list that grows, a
string read from a file) lives on the **heap**: memory asked for while the
program runs, and handed back when it's no longer needed. A `List[Int]`
variable is a small fixed-size value in the frame (where its items are,
how many, how much room) that **owns** its items on the heap.

When an owner goes away, it gives back what it owns. That's the **drop**
from chapter 4, and it's how Lilac manages memory without you calling
"free" and without a garbage collector.

## Your own cleanup: `@on_drop`

A type can run code when it's dropped by defining an `@on_drop` hook.
This is useful for anything that must be undone: a file to close, a lock
to release, a terminal to restore. Here we just print:

```lilac
using Standard
using Standard.Io

Noisy: structure {
    name: String

    @on_drop: function (self) nothing {
        print_line($"dropping {self.name}")
    }
}

main: function () nothing {
    first: Noisy { name = "first" }
    second: Noisy { name = "second" }
    {
        inner: Noisy { name = "inner" }
        print_line("leaving the block")
    }
    print_line("end of main")
}
```

```text
leaving the block
dropping inner
end of main
dropping second
dropping first
```

Values drop at the end of the block that holds them, newest first: the
`{ ... }` block drops `inner` when it ends, and `main` drops `second` and
then `first`. Then the `String` inside each drops too, after its owner's
`@on_drop` has run.

A drop runs whenever a value goes away for good, on every path: at the end
of a block, at a `return`, at a `break` out of a loop. It doesn't run for a
value that was moved away (the new owner drops it instead), and it never
runs twice.

## Copies and `@on_copy`

Chapter 4 said that most values copy when assigned, and a few move. Now we
can say exactly which:

- A type **with** an `@on_drop` and **no** `@on_copy` moves. Copying
  something that must be cleaned up would clean it up twice.
- A type that **holds** one that moves, and has no `@on_copy` of its own, moves
  too: a structure with a `Box` in it, say.
- Every other type copies. If it has an `@on_copy`, that hook makes the
  copy; otherwise its contents are copied as they are.

So `Noisy` moves:

```lilac,fails
// does not compile
using Standard
using Standard.Io

Noisy: structure {
    name: String

    @on_drop: function (self) nothing {
        print_line($"dropping {self.name}")
    }
}

main: function () nothing {
    first: Noisy { name = "first" }
    second: Noisy = first
    print_line(first.name)
}
```

```text
error[E063]: `first.name` is used after it was moved
  --> main.lilac:16:16
   |
15 |     second: Noisy = first
   |                     ----- moved here: `Noisy` cannot be copied
16 |     print_line(first.name)
   |                ^^^^^^^^^^ used here while empty
   |
   = note: `Noisy` has an `@on_drop` and no `@on_copy`, so a use by value moves it
   = help: to keep using `first.name`, pass a `ref` to it where it moved, or give `Noisy` an `@on_copy` so it copies
```

An `@on_copy` hook takes the value and gives back its copy:

```lilac
using Standard
using Standard.Io

Ticket: structure {
    number: Int

    @on_copy: function (self) copy: Ticket {
        print_line($"copying ticket {self.number}")
        copy = Ticket { number = self.number + 1 }
    }
}

main: function () nothing {
    first: Ticket { number = 1 }
    second: Ticket = first
    print_line($"first is {first.number}, second is {second.number}")
}
```

```text
copying ticket 1
first is 1, second is 2
```

Here `first` is read after the assignment, so `second` has to be a copy. Leave
that out, and nothing needs `first` any more:

```lilac
using Standard
using Standard.Io

Ticket: structure {
    number: Int

    @on_copy: function (self) copy: Ticket {
        print_line($"copying ticket {self.number}")
        copy = Ticket { number = self.number + 1 }
    }
}

main: function () nothing {
    first: Ticket { number = 1 }
    second: Ticket = first
    print_line($"second is {second.number}")
}
```

```text
second is 1
```

The value moved, as chapter 4 said a last use does, and the hook never ran. So
`Ticket` is a bad idea outside a book: its number depends on whether somebody
reads `first` later. An `@on_copy` should give back a value that is as good as the
first. If something has to change, such as the next number, write a method for it,
`first.next_ticket()`, and it happens when you call it.

`String` and `List` are good examples: their `@on_copy` asks for new heap
memory and copies the items into it, so the copy owns its own.

A type that takes another as a parameter often copies only when that one does. Put
the hook in an `if`:

```lilac
using Standard
using Standard.Io

Job: structure {
    name: String

    @on_drop: function (self) nothing {
        print_line($"done: {self.name}")
    }
}

Labeled[T]: structure {
    value: T
    label: String

    @on_drop: function (self) nothing {
        print_line($"dropping {self.label}")
    }

    if @is_copyable(T) {
        @on_copy: function (self) copy: Labeled[T] {
            copy = Labeled[T] { value = self.value, label = $"a copy of {self.label}" }
        }
    }
}

main: function () nothing {
    number: Labeled[Int] { value = 1, label = "one" }
    other: Labeled[Int] = number
    print_line($"{number.label}, {other.label}")

    job: Labeled[Job] { value = Job { name = "sweep" }, label = "a job" }
    moved: Labeled[Job] = job
    print_line(moved.label)
}
```

```text
one, a copy of one
a job
dropping a job
done: sweep
dropping a copy of one
dropping one
```

A `Labeled[Int]` copies. A `Labeled[Job]` has no `@on_copy`, so it moves, as a `Job`
does. `List` and `Map` are made this way. Only hooks can go in such an `if`.

## `Box`: one value on the heap

`Box[T]` puts one value on the heap and owns it. Boxes move, never copy.
You rarely need one, except for one job: a type that contains itself.

A list made of nodes, where each node holds a value and the rest of the
list, can't hold the rest directly: a `Node` inside a `Node` inside a
`Node`... would have no end, so no fixed size. A `Box[Node]` has a fixed
size (it's just where the node is), so this works:

```lilac
using Standard
using Standard.Io

Node: structure {
    value: Int
    next: Optional[Box[Node]]
}

sum: function (node: Node) total: Int {
    total = node.value
    match node.next {
        .Some -> rest: Box[Node] => total += sum(rest.into_inner())
    }
}

main: function () nothing {
    third: Node { value = 3, next = .None }
    second: Node { value = 2, next = .Some(Box[Node].new(third)) }
    first: Node { value = 1, next = .Some(Box[Node].new(second)) }
    print_line($"the sum is {sum(first)}")
}
```

```text
the sum is 6
```

`Box[Node].new(third)` moves `third` onto the heap. `into_inner()` takes
it back out, and frees the box, so this `sum` uses the list up.

To look at the value while it stays in the box, use `read()`, or `value()`
when you want to change it. A `sum` that only reads keeps the list:

```lilac
sum: function (node: readonly Node) total: Int {
    total = node.value
    match node.next {
        .Some -> rest: readonly Box[Node] => total += sum(rest.read())
    }
}
```

## `Shared`: one value, many owners

Sometimes one value has no single owner: several parts of a program use
it, and it should live as long as any of them still does. That's
`Shared[T]`. Copying a `Shared` doesn't copy the value; it makes another
owner of the same value. The value is dropped when the last owner is.

```lilac
using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    scores: Shared[List[Int]] = Shared[List[Int]].new(List[Int].new())
    also_scores: Shared[List[Int]] = scores
    also_scores.value().add(10)
    also_scores.value().add(20)
    print_line($"scores has {scores.value().get_count()} items")
}
```

```text
scores has 2 items
```

`value()` gives a reference to the shared value, so a change through one
owner is seen by all of them.

The compiler can't see that two handles are the same value, so the rule that
references keep their place (chapter 4) is checked while the program runs:

```lilac,panics
using Standard
using Standard.Collections

main: function () nothing {
    scores: Shared[List[Int]] = Shared[List[Int]].new(List[Int].new())
    also_scores: Shared[List[Int]] = scores
    scores.value().add(1)

    first: ref Int = ref scores.value().get(0)
    also_scores.value().add(2)
    first = 10
}
```

```text
panic: a `Shared` value changes while a reference into it is still in use
  at Standard.Shared[Standard.Collections.List[Standard.Int]].@on_change (Standard/shared.lilac:98:13)
  at main (main.lilac:10:5)
```

Had they been two different lists, it would be fine. Reading, and changing
plain values such as numbers, is always fine.

Two values that hold `Shared`s of each other keep each other alive
forever. For a link back (a child pointing at its parent, say) use a
`Weak[T]`, made with `new_weak()`: it can reach the value while it's alive
(`to_shared()` fails once it's gone) but doesn't keep it alive.

## Allocators

Where does heap memory come from? From an **allocator**. Every `List`,
`String`, `Box` and `Shared` asks the program's default allocator, which
is a good choice for almost everything.

Each of them also has a `new_using` that takes an allocator of your
choice. `Standard.Heap` has a few:

- `GeneralAllocator`: the default.
- `ArenaAllocator`: hands out memory quickly from big blocks, and frees it
  all at once with `reset()`. Good for many small values that all go away
  together, like the data for one frame of a game or one request of a
  server.
- `PageAllocator`: whole pages straight from the operating system.

An arena's `allocator()` is the handle to give `new_using`. The shape that
works with an arena is a function that does one frame's work: everything
it makes has dropped by the time it returns, and the arena is reset for
the next frame.

```lilac
using Standard
using Standard.Io
using Standard.Heap as Heap
using Standard.Collections

/// One frame's work: `numbers` drops when it returns.
run_frame: function (arena: ref Heap.ArenaAllocator, frame: Int) nothing {
    numbers: List[Int] = List[Int].new_using(arena.allocator())
    numbers.add(frame)
    numbers.add(frame * 10)
    print_line($"frame {frame}: {numbers.get_count()} numbers, {arena.get_live()} allocation alive")
}

main: function () nothing {
    arena: Heap.ArenaAllocator = Heap.ArenaAllocator.new()
    frame: Int = 1
    loop {
        if frame > 3 {
            break
        }
        run_frame(ref arena, frame)
        arena.reset()
        frame += 1
    }
}
```

```text
frame 1: 2 numbers, 1 allocation alive
frame 2: 2 numbers, 1 allocation alive
frame 3: 2 numbers, 1 allocation alive
```

The arena counts what it has handed out that is still alive. `reset()`
gives all of its memory back, so it panics if something made from it
would outlive it, instead of letting that list go on to use memory the
arena hands to someone else:

```lilac,panics
using Standard
using Standard.Heap as Heap
using Standard.Collections

main: function () nothing {
    arena: Heap.ArenaAllocator = Heap.ArenaAllocator.new()
    numbers: List[Int] = List[Int].new_using(arena.allocator())
    numbers.add(1)
    arena.reset()
}
```

```text
panic: this arena still has 1 allocation alive at `reset`
allocation 1 was made:
  at Standard.Heap.Allocator.allocate_raw (Standard/Heap/allocator.lilac:164:22)
  at Standard.Memory.Memory[Standard.Int].new_using (Standard/Memory/memory.lilac:44:36)
  at Standard.Collections.List[Standard.Int].new_using (Standard/Collections/list.lilac:40:20)
  at main (main.lilac:7:26)
`reset` was called:
  at Standard.Heap.ArenaState.check_none_alive (Standard/Heap/arena_allocator.lilac:340:13)
  at Standard.Heap.ArenaAllocator.reset (Standard/Heap/arena_allocator.lilac:136:9)
  at main (main.lilac:9:5)
```

A debug build says where each allocation still alive was made; a release
build keeps the count and says how many. Dropping an arena checks the same.

`Heap.Allocator` is a handle that can stand for any allocator. A
`GeneralAllocator` of your own gives one with `allocator()` too. Both keep
their state on pages of their own, so they may move while lists made from
them are alive, and both panic when they are dropped before those lists.

## Borrowing safely: views and scoped structures

A **view**, like the `MemoryView` you've used to walk lists, refers to
memory it doesn't own. If the list it looks at were dropped while the view
lived on, the view would point at memory that's been given back. Lilac
stops that by making views **scoped**: a scoped value can only live in a
local variable or a parameter, never in a field of an ordinary structure,
a list or a global, so it can't outlast the function that made it.

```lilac,fails
// does not compile
using Standard
using Standard.Collections

Cursor: structure {
    view: MemoryView[Int]
}

main: function () nothing {
}
```

```text
error[E072]: a scoped value cannot be a field
 --> main.lilac:6:5
  |
6 |     view: MemoryView[Int]
  |     ^^^^^^^^^^^^^^^^^^^^^ `Standard.MemoryView[Standard.Int]` here
  |
  = note: a scoped structure borrows what it views, so only locals and parameters hold one
  = help: keep what it views instead, or make the holder a `scoped structure`
```

The help points the way: a **scoped structure** may hold views, and is
scoped itself. Here's one that walks only the even numbers of a list:

```lilac
using Standard
using Standard.Io
using Standard.Collections

Evens: scoped structure {
    view: MemoryView[Int]

    next: function (self) value: Int else nothing {
        loop if self.view.next() -> n: Int {
            if n % 2 == 0 {
                value = n
                return
            }
        }
        fail
    }
}

evens_of: function (numbers: readonly List[Int]) Evens => Evens { view = numbers.view() }

main: function () nothing {
    numbers: List[Int] = List[Int].new()
    numbers.add(3)
    numbers.add(4)
    numbers.add(7)
    numbers.add(10)
    evens: Evens = evens_of(numbers)
    loop if evens.next() -> n: Int {
        print_line($"{n} is even")
    }
}
```

```text
4 is even
10 is even
```

Lilac also follows what each scoped value borrows. `evens_of` may return a
view because it borrows from a `readonly` parameter, which belongs to
the caller and outlives the call. A view of a local can't leave its function:

```lilac,fails
// does not compile
using Standard
using Standard.Collections

broken: function () view: MemoryView[Int] {
    numbers: List[Int] = List[Int].new()
    numbers.add(1)
    view = numbers.view()
}

main: function () nothing {
    view: MemoryView[Int] = broken()
}
```

```text
error[E080]: `view` cannot borrow `numbers`, which drops when the function returns
 --> main.lilac:8:12
  |
8 |     view = numbers.view()
  |            ^^^^^^^^^^^^^^ borrows `numbers`
  |            |
  |            `numbers` is borrowed here
  |
  = help: borrow from a `ref` or `readonly` parameter instead: what it points at outlives the call
```

A plain `ref` is followed the same way: as chapter 4 showed, a function can't
return one to its own local either (`E080`). It can hand out references to things
the caller gave it, and to values that live for the whole program.

## Summary

- Values drop at the end of their block, newest first; `@on_drop` runs
  your cleanup.
- A type with `@on_drop` and no `@on_copy` moves, and so does one that holds it;
  with `@on_copy`, the hook makes each copy.
- `Box[T]` owns one value on the heap (for types that contain
  themselves); `Shared[T]` lets many owners share one; `Weak[T]` refers
  without owning.
- Allocators decide where heap memory comes from; `new_using` picks one.
- Views and scoped structures borrow, and can't outlive what they borrow.
