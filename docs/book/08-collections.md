# 8. Collections: lists, arrays, strings, maps and sets

A **collection** holds many values. Most can grow and shrink while the
program runs. This chapter covers the six you'll use most:

- `List[T]`: values in order, reached by position.
- `Array[T, N]`: exactly `N` values in order, for when the number never changes.
- `String`: text.
- `Map[K, V]`: values looked up by a key.
- `Set[K]`: a group of values with no repeats.
- `Pool[T]`: values that other values can point at.

`List`, `Array`, `Map`, `Set` and `Pool` live in `Standard.Collections`; `String`
is in `Standard`.

## Lists

```lilac
using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    numbers: List[Int] = List[Int].new()
    numbers.add(1)
    numbers.add(2)
    numbers.add(3)
    print_line($"{numbers.get_count()} numbers, the first is {numbers.get(0)}")
}
```

```text
3 numbers, the first is 1
```

`List[Int]` is a list of `Int`s; the type in brackets says what the list
holds, and every item has that type. `List[Int].new()` makes an empty one.
When you know the items already, list them in braces:

```lilac
using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    primes: List[Int] { 2, 3, 5 }
    primes.add(7)
    print_line($"{primes.view()}")
}
```

```text
[2, 3, 5, 7]
```

Positions start at 0. `numbers.get(0)` is the first item. Asking for a
position that isn't there stops the program with a message saying what
went wrong:

```text
panic: Tried to get index 5 when the list only has 3
  at Standard.Collections.List[Standard.Int].check_index (Standard/Collections/list.lilac:20:17)
  at Standard.Collections.List[Standard.Int].get (Standard/Collections/list.lilac:56:9)
  at main (main.lilac:10:19)
```

This is a **panic**: the program stops at once, and the lines starting
with `at` show which functions it was in, newest first. Chapter 9 says
more about panics.

### Changing a list

`get` gives you the item in place (it's a reference), so you can assign
through it:

```lilac
using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    scores: List[Int] = List[Int].new()
    scores.add(10)
    scores.add(20)
    scores.add(30)

    scores.get(0) = 15     // change an item
    scores.get(1) += 5     // change it with an operator
    scores.insert(0, 1)    // add an item at a position, moving the rest along
    scores.remove(3)       // remove the item at a position

    i: Int = 0
    loop if i < scores.get_count() {
        print_line($"score {i}: {scores.get(i)}")
        i += 1
    }
}
```

```text
score 0: 1
score 1: 15
score 2: 25
```

Because `get` lets you change the item, it needs a list you may change.
A function that only reads a list, one that takes `items: readonly
List[Int]`, uses `read` instead: `items.read(0)` is the same item in
place, to read and not to change.

`pop` removes the last item and gives it back. The list might be empty, so
it can fail, as `Int.parse` did in chapter 2:

```lilac
    last: Int = scores.pop() else {
        print_line("no scores left")
        return
    }
```

### Walking through a list

Counting with an index works, but the usual way to visit every item is a
**view**:

```lilac
using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    names: List[String] = List[String].new()
    names.add("Ada")
    names.add("Grace")
    names.add("Barbara")

    view: MemoryView[String] = names.view()
    loop if view.next() -> name: readonly String {
        print_line($"Hello, {name}!")
    }
}
```

```text
Hello, Ada!
Hello, Grace!
Hello, Barbara!
```

A view looks at the list's items without owning them. `view.next()` hands
out the next item, and fails when there are none left, which ends the
`loop if`. It's the same failing-call-with-capture you saw with
`Optional.get()`.

`readonly String` means you look at the name where it is, in the list. Write
`name: String` instead and you get a copy of each, to change or keep. For numbers
it makes no difference, so there we just write `Int`.

Views also check the list on every step: if the list shrinks while you're
walking it, you get a clear panic, not garbage.

To walk through numbers instead, take an **iterator** over a range. It
works the same way:

```lilac
using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    numbers: Iterator[Int] = Range.of(1, 4).iterator()
    loop if numbers.next() -> n: Int {
        print_line($"{n} times 7 is {n * 7}")
    }
}
```

```text
1 times 7 is 7
2 times 7 is 14
3 times 7 is 21
```

`Range.of(1, 4)` covers 1, 2 and 3: the end is not included.

When every item gets the same work, `for_each` can do the walking.
A list or array lends each element to the function so it can change it.
Use a view to read the elements, even from a readonly list. You can
read the list and change the element through the reference. Adding
or removing items in the callback can invalidate that reference, so
the compiler rejects it with `E099`.

```lilac
using Standard
using Standard.Collections
using Standard.Io

main: function () nothing {
    scores: List[Int] { 2, 3, 5 }
    scores.for_each((score) { score *= 2 })

    total: Int = 0
    scores.view().for_each((score) { total += score })
    print_line($"total {total}")
}
```

```text
total 20
```

`Range.of(1, 4).for_each((n) { print_line($"{n}") })` visits 1, 2 and 3.
Use `loop if` when you need to stop early. A `return` inside the function
you give `for_each` finishes only that one call.

### Searching and sorting

```lilac
using Standard
using Standard.Io
using Standard.Collections

Player: structure {
    name: String
    score: Int
}

main: function () nothing {
    numbers: List[Int] = List[Int].new()
    numbers.add(5)
    numbers.add(1)
    numbers.add(3)
    numbers.sort()
    print_line($"{numbers.read(0)} {numbers.read(1)} {numbers.read(2)}")
    print_line($"is 3 there? {numbers.contains(3)}")

    players: List[Player] = List[Player].new()
    players.add(Player { name = "Ada" score = 12 })
    players.add(Player { name = "Grace" score = 30 })
    players.sort_by((a, b) => a.score > b.score)
    if players.first() -> best: Player {
        print_line($"{best.name} leads with {best.score}")
    }
}
```

```text
1 3 5
is 3 there? true
Grace leads with 30
```

`sort` uses the items' own `<`. `sort_by` takes a function that says
whether one item comes before another, here one written on the spot (chapter 13
is about passing functions), and items that tie keep their order. `index_of`, `reverse`,
`last` and `clear` do what they say.

### Lists copy

Like `String`, a list copies when you assign it: the copy has its own
items.

```lilac
using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    first: List[Int] = List[Int].new()
    first.add(1)
    second: List[Int] = first
    second.add(2)
    print_line($"first has {first.get_count()}, second has {second.get_count()}")
}
```

```text
first has 1, second has 2
```

To share one list instead, pass `ref first` (chapter 4).

A list can hold things that can't be copied too, such as open files. Such a list
can't be copied either: `second: List[Io.File] = first` moves it, and `first` is empty
from then on (chapter 4).

## Arrays

A list can grow, so it keeps its items on the heap. When you know how many
there will be, such as the 9 cells of a board, use an **array**,
`Array[T, N]`. The number is part of its type, and the items live right
where the array is declared:

```lilac
using Standard
using Standard.Io
using Standard.Collections

Board: structure {
    cells: Array[Int, 9]
}

main: function () nothing {
    board: Board { cells = .filled(0) }
    board.cells.get(4) = 1
    board.cells.get(0) = 2
    print_line($"{board.cells}")

    primes: Array[Int, 3] { 7, 2, 5 }
    primes.sort()
    print_line($"{primes}, of which the last is {primes.last()}")

    squares: Array[Int, 5].from((index: Int) => index * index)
    print_line($"{squares}")
}
```

```text
[2, 0, 0, 0, 1, 0, 0, 0, 0]
[2, 5, 7], of which the last is 7
[0, 1, 4, 9, 16]
```

There are three ways to make one, and each gives every item a value:

- `{ 7, 2, 5 }` lists the items, exactly as many as the type says.
- `.filled(value)` puts a copy of one value everywhere.
- `.from(function)` asks a function for each item, by its index.

After that an array works like a list: `get`, `sort`, `contains`,
`index_of`, `reverse` and `view` are the same. Only `add` and `remove` are
missing, since the number of items never changes. It can hold anything a
list can, `Array[String, 3]` too.

An index the compiler can work out is checked before the program runs:

```lilac,fails
// does not compile
using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    primes: Array[Int, 3] { 2, 3, 5 }
    print_line($"{primes.get(3)}")
}
```

```text
error[E085]: index 3 is out of bounds: the length is 3
 --> main.lilac:8:19
  |
8 |     print_line($"{primes.get(3)}")
  |                   ^^^^^^^^^^^^^ this panics with these constant operands
  |
  = note: reached from:
            at main (main.lilac:8:19)
```

A function can take an array of any length by giving the number a name in
brackets. Chapter 10 explains these; you call it without them:

```lilac
using Standard
using Standard.Io
using Standard.Collections

total[N: Int]: function (scores: readonly Array[Int, N]) sum: Int {
    sum = 0
    view: MemoryView[Int] = scores.view()

    loop if view.next() -> score: Int {
        sum += score
    }
}

main: function () nothing {
    print_line($"{total(Array[Int, 3] { 1, 2, 3 })} and {total(Array[Int, 2] { 10, 20 })}")
}
```

```text
6 and 30
```

If the number of items may ever change, or is only known while the program
runs, use a list.

## Strings

You've used `String` since chapter 2. Here's more of what it can do.

### Building strings

```lilac
using Standard
using Standard.Io

main: function () nothing {
    hello: String = "Hello"
    world: String = "world"

    joined: String = hello + ", " + world    // `+` joins strings
    print_line(joined)

    message: String = String.new($"{hello} there")   // from a format string
    message.add(" friend")                          // add to the end
    message.add($", {2 + 2} times!")                // add a format string
    print_line(message)
}
```

```text
Hello, world
Hello there friend, 4 times!
```

### Searching and changing

```lilac
using Standard
using Standard.Io

main: function () nothing {
    text: String = "one two two three"
    print_line($"has two: {text.contains("two")}, starts with one: {text.starts_with("one")}")

    count: Int = text.replace("two", "2")
    print_line($"{text} ({count} replaced)")

    padded: String = "   tidy   "
    padded.trim()
    print_line($"[{padded}]")
}
```

```text
has two: true, starts with one: true
one 2 2 three (2 replaced)
[tidy]
```

Methods that change the string, like `replace` and `trim`, change it in
place. Most have a partner that leaves it alone and gives back a new
string instead: `replacing`, `trimmed`.

### Splitting

`split`, `lines` and `words` cut a string into a `List[String]`:

```lilac
using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    csv: String = "red,green,blue"
    colors: List[String] = csv.split(",")
    print_line($"{colors.get_count()} colors, the last is {colors.get(2)}")

    sentence: String = "the quick  brown fox"
    words: List[String] = sentence.words()
    print_line($"{words.get_count()} words")

    print_line(String.join(colors, " and "))
}
```

```text
3 colors, the last is blue
4 words
red and green and blue
```

When you just want to read the pieces, `split_view` and `line_view`
walk them one at a time. A `StringView` borrows its text. Trimming it
moves its ends and leaves the string alone. To keep a piece, write
`piece.to_string()`.

```lilac
using Standard
using Standard.Io

main: function () nothing {
    row: String = " 12, 7, 3 "
    fields: StringSplitView = row.split_view(",")
    total: Int = 0

    loop if fields.next() -> piece: StringView {
        piece.trim()
        value: Int = piece.parse_int() else {
            print_line($"bad number: {piece}")
            return
        }
        total += value
    }
    print_line($"{total}")
}
```

```text
22
```

A view remembers byte positions. If you edit the string, a view reads
the new text at those positions. It checks that they still fit and do
not cut a Unicode scalar in two. Chapter 12 uses views to search a file.

### Characters

Text is more complicated than it looks. Consider `"héllo"`: is the `é`
one letter? To a reader, yes. But stored as bytes it may be two or three,
and some letters (like many emoji, or letters with several accents) are
made of several Unicode "scalars".

Lilac's `String` counts what a reader would count. Its unit is the
`Character`: one user-perceived letter, however many bytes it takes.

```lilac
using Standard
using Standard.Io

main: function () nothing {
    greeting: String = "Здравствуйте"
    print_line($"{greeting.get_count()} characters")

    word: String = "héllo"
    letters: StringCharacterView = word.characters()
    loop if letters.next() -> letter: Character {
        print($"[{letter}]")
    }
    print_line("")
    print_line($"the second letter is {word.character_at(1)}")
}
```

```text
12 characters
[h][é][l][l][o]
the second letter is é
```

`get_count()` counts characters. `characters()` is a view over them, used
just like a list's view. When you do need the raw pieces, `bytes()` and
`scalars()` are views over the UTF-8 bytes and the Unicode scalars.

Strings also compare the way a reader would: two strings are `==` when
they show the same text, even if one spells `é` as one scalar and the
other as `e` plus an accent.

A character can tell you what kind it is. Here is a check for a new password:

```lilac
using Standard
using Standard.Io

is_strong: function (password: String) strong: Bool {
    has_letter: Bool = false
    has_digit: Bool = false
    characters: StringCharacterView = password.characters()

    loop if characters.next() -> character: Character {
        if character.is_letter() {
            has_letter = true
        } else if character.is_digit() {
            has_digit = true
        }
    }

    strong = has_letter and has_digit and password.get_count() >= 8
}

main: function () nothing {
    print_line($"{is_strong("tiger")} {is_strong("tiger 2 tiger")}")
}
```

```text
false true
```

The others are `is_uppercase`, `is_lowercase`, `is_number`, `is_whitespace`,
`is_punctuation` and `is_symbol`, and `digit_value()` gives a digit's number.
They know every script: `字` is a letter, and `٧` is a digit, a 7.

### Ignoring case

```lilac
using Standard
using Standard.Io

main: function () nothing {
    answer: String = "Yes"
    print_line($"{answer.equals_ignoring_case("YES")}")

    address: String = "12 Main Street"
    print_line($"{address.contains_ignoring_case("street")}")
}
```

```text
true
true
```

`find_ignoring_case` says where the text is. `lowercased` and `uppercased` give
a string in one case, to show it.

## Maps

A `Map[K, V]` stores values of type `V`, each under a key of type `K`.
Here is a program that counts how often each word appears:

```lilac
using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    text: String = "the cat saw the dog and the bird"
    counts: Map[String, Int] = Map[String, Int].new()

    words: List[String] = text.words()
    view: MemoryView[String] = words.view()
    loop if view.next() -> word: readonly String {
        if counts.get(word) -> count: ref Int {
            count += 1
        } else {
            counts.add(word, 1)
        }
    }

    the: ref Int = counts.get("the") else {
        return
    }
    print_line($"`the` appears {the} times, and there are {counts.get_count()} different words")
}
```

```text
`the` appears 3 times, and there are 6 different words
```

- `add(key, value)` stores a value (replacing any already under that key).
- `get(key)` fails when the key isn't there; when it works, it gives a
  reference to the value, so `count += 1` changes the value inside the
  map.
- `contains(key)`, `remove(key)`, `clear()` and `get_count()` do what
  their names say.

A map can start with its pairs listed too, each made by `.of(key, value)`:

```lilac
using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    ages: Map[String, Int] {
        .of("Ada", 36),
        .of("Grace", 45),
    }
    print_line($"{ages.get_count()} people")
}
```

```text
2 people
```

To go through a whole map, ask it for an **iterator**. Each step gives a
`KeyValue` with the pair's `key` and `value`:

```lilac
using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    prices: Map[String, Int] = Map[String, Int].new()
    prices.add("apple", 3)
    prices.add("pear", 4)

    rise: MapIterator[String, Int] = prices.iterator()
    loop if rise.next() -> item: KeyValue[String, Int] {
        item.value += 1
    }

    total: Int = 0
    walk: MapIterator[String, Int] = prices.iterator()
    loop if walk.next() -> item: KeyValue[String, Int] {
        total += item.value
    }
    print_line($"one of each costs {total}")
}
```

```text
one of each costs 9
```

`item.value` is the value inside the map, so `item.value += 1` changes the
map. The pairs come in no particular order. You may remove a pair during
the walk once you are done with it: using `item` after the map gained or
lost a key is an error (`E099`), since what it pointed at may have moved.

Numbers, strings, characters and structures of numbers work as keys. A
structure with a `String` in it, or one you gave an `@eql` hook
(chapter 10), also needs a `hash` method that gives equal keys the same
number. The compiler tells you when one is missing. `Hash.hash_of` hashes
a part, and `Hash.mix` joins two:

```lilac
using Standard
using Standard.Io
using Standard.Collections
using Standard.Hash as Hash

Player: structure {
    name: String
    team: Int

    hash: function (self: readonly Player) result: @bit64 {
        result = Hash.mix(Hash.hash_of(self.name), Hash.hash_of(self.team))
    }
}

main: function () nothing {
    scores: Map[Player, Int] = Map[Player, Int].new()
    scores.add(Player { name = "Ada" team = 1 }, 12)
    print_line($"{scores.contains(Player { name = "Ada" team = 1 })}")
    print_line($"{scores.contains(Player { name = "Ada" team = 2 })}")
}
```

```text
true
false
```

## Sets

A `Set[K]` is a map with keys only: it remembers which values it holds,
each at most once. `iterator()` walks it, giving each item. One can start with
its items listed, `Set[Int] { 1, 2, 3 }`.

```lilac
using Standard
using Standard.Io
using Standard.Collections

main: function () nothing {
    visited: Set[String] = Set[String].new()
    visited.add("Paris")
    visited.add("Tokyo")
    visited.add("Paris")
    print_line($"been to Paris: {visited.contains("Paris")}, Lima: {visited.contains("Lima")}")
}
```

```text
been to Paris: true, Lima: false
```

## Pools

A structure can't hold a `ref` (chapter 4), so how does an enemy remember
which player it chases? Keep the players in a `Pool`. Adding a value gives
you a `Handle`: a small value that finds it again, and that you can store
anywhere.

```lilac
using Standard
using Standard.Io
using Standard.Collections

Player: structure {
    name: String
}

Enemy: structure {
    target: Handle[Player]
}

report: function (enemy: readonly Enemy, players: readonly Pool[Player]) nothing {
    if players.read(enemy.target) -> player: readonly Player {
        print_line($"chasing {player.name}")
    } else {
        print_line("nobody to chase")
    }
}

main: function () nothing {
    players: Pool[Player] = Pool[Player].new()
    ada: Handle[Player] = players.add(Player { name = "Ada" })
    enemy: Enemy = Enemy { target = ada }

    report(enemy, players)
    players.remove(ada)
    players.add(Player { name = "Bob" })
    report(enemy, players)
}
```

```text
chasing Ada
nobody to chase
```

Once Ada is removed, her handle finds nothing, even though Bob now sits in
her place. That is what a position in a `List` can't do: it would find Bob.

- `add(value)` gives the handle.
- `get(handle)` and `read(handle)` fail when the value was removed.
- `remove(handle)`, `take(handle)` (which gives the value back),
  `contains(handle)`, `clear()` and `get_count()`.
- `iterator()` walks the values; each `PoolItem` has a `handle` and a
  `value`.

## Summary

- `List[T]`: `add`, `get(i)`, `insert`, `remove`, `pop`, `sort`,
  `contains`, `get_count`; walk it with `view()` and
  `loop if view.next() -> item: readonly T`, or `item: T` for copies.
- `Array[T, N]`: `N` items in place, made by `{ a, b, c }`, `.filled(value)` or
  `.from(function)`, then used like a list that can't grow.
- `Range.of(from, to).iterator()` counts.
- `String`: `+`, `add`, `contains`, `replace`, `trim`, `split`, `words`,
  and `characters()` for letters as people see them.
- `Map[K, V]`: `add`, `get` (fails when missing, gives a reference),
  `contains`, `remove`.
- `Set[K]`: `add`, `contains`, `remove`.
- `Pool[T]`: `add` gives a `Handle[T]` to store; `get` fails once the value
  was removed.
