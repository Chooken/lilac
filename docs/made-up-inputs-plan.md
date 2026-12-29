# Tests with made-up inputs (roadmap 23.2)

A test says what holds for every input. `Standard.Testing` makes inputs up, and when one fails, `lilac test` looks for a small one that
fails the same way and shows it as Lilac code.

```lilac
test "sorting twice changes nothing" {
    for_any((numbers: List[Int]) {
        once: List[Int] = numbers
        once.sort()
        twice: List[Int] = once
        twice.sort()
        expect_equal(twice, once)
    })
}
```

## What others do, and what we took from it

Looked up before it was built. *Read* is the page, the paper or the code itself; *summary* is only what a search says of it.

| Who | What they do | What we took |
|---|---|---|
| [Hypothesis, the paper](https://www.doc.ic.ac.uk/~afd/papers/2020/ECOOP_Hypothesis.pdf) (read in part) | Keeps the random choices and makes those smaller, so what is shown is always something the generator can make. Fewer choices are simpler, then smaller ones. A list says before each item whether there is one, so cutting a stretch of choices cuts an item | All of this |
| [Hypothesis, `shrinker.py`](https://github.com/HypothesisWorks/hypothesis/blob/master/hypothesis/src/hypothesis/internal/conjecture/shrinker.py) (read through a summary of it) | Twelve passes: clear a span, delete runs, put a span in place of the one around it, sort, lower equal values together, move an amount from one number to another. Stops after 200 tries without progress | The passes for spans, single choices, equal ones, and pairs |
| [Hypothesis, `providers.py`](https://github.com/HypothesisWorks/hypothesis/blob/master/hypothesis/src/hypothesis/internal/conjecture/providers.py) (the same) | One in 20 whole numbers is a known troublemaker, such as a power of two and its neighbours. Texts prefer plain letters | The same idea, with more of them, since we try fewer inputs |
| [Zig 0.16, `std.testing.Smith`](https://ziglang.org/download/0.16.0/release-notes.html) (read) | New in 2026: a fuzz test asks for typed values where it had bytes before. `eos` ends a list, and always says yes in the end | Agrees with the choice above |
| [Go's fuzzing](https://go.dev/doc/security/fuzz/) (read) | Finds inputs by the code they reach. A failure is a file that every later run tries. One input may take a second | A failure is shown as code to paste into a test, not as a file. A limit for one input. Not the coverage: see below |
| [proptest](https://altsysrq.github.io/proptest-book/proptest/vs-quickcheck.html) (read) | A strategy for each value, ten times slower to make than QuickCheck's by type | Any type by itself, and a function where that isn't enough |
| [Evaluating Shrinking](https://arxiv.org/abs/2608.09935), 2026 (read) | On four sets of programs, QuickCheck's shrinkers written for each type were quicker than the built-in ones of Hedgehog and Falsify, and as good or better. Says it is no argument against built-in ones, which nobody has to write | A warning: it has to be measured here, how many tries and how close to the smallest |
| [Property-Based Testing in Practice](https://dl.acm.org/doi/10.1145/3597503.3639581), 2024 (read in part) | 30 people at Jane Street. They hate writing shrinkers and generators, give a test between 50 ms and 30 s, and don't know whether their inputs are any good | Neither has to be written. Few inputs by default. Refused inputs are counted |

**What goes wrong with it**, by the same sources: a smaller input that fails for another reason, a number that says how long a list is, floats that
become `5e-324` where a person would say `1.0`, a generator that refuses nearly everything, and code that isn't the same each time.

## The ways compared

| | Smaller inputs | Speed | What it asks of a type |
|---|---|---|---|
| Written for each type (QuickCheck) | Best where somebody took the trouble | Quickest | A function that nobody likes to write, and that can break the type's rules |
| By the choices (Hypothesis, Zig) | Good, and always allowed | More tries | Nothing |
| Bytes and coverage (Go) | Poor for structures | Millions of tries, for hours | Nothing |

By the choices, as the roadmap says. Coverage finds what this can't, a certain word in a file format say. It needs counters in the program and runs for hours, so it
would be a step of its own, and could use the same `MadeUp`.

## How it works

- **A value is loaded.** `Saving.Loader` (30.4) asks a format for each field, item and number. `MadeUp` is a format that makes them up. So every type
  that can be saved can be made up, and its own `load` still refuses what isn't allowed.
- **It is shown by saving it**, to a format that writes Lilac code.
- **A choice is a number from 0 to some most**, with 0 for the simplest. Whatever the choices are, they make a value: one that is too large is
  the most, and after the last all are 0.
- **An item that `load` refuses is cut out**, and the rest tried again. That is how a `Map` gets no key twice.
- **The first input is the simplest there is**, and they grow from there.

## Who does what

1. The test runs as every test does, on the main thread. Under `lilac test` it says which input it tries, before it does.
2. When it fails by a panic, `lilac test` starts it again to look for a smaller one. `for_any` then runs the whole test again for each try, in a
   contained thread, and goes on in the same one until a try fails. This only happens after a failure, so the thread doesn't count for whether the
   test can be skipped.
3. `lilac test` runs it a last time with the smallest input, which is what it shows.

A trap, a stack that ran out or an endless loop has no second step: it is shown with the input that was being tried.

**The same failure** is a panic at the same line of the same function outside `Standard`, whatever its message.

## What came of it

`crates/lilac-cli/tests/made_up_inputs.rs` has 36 planted mistakes, with the input a person would pick for each. All are shown so, and each input fails again
when it is pasted into a test.

- **Tries.** On nine of the first planted mistakes: 55 to 481 tries, of which 24 to 45 failed and so took a new thread. That took 0.7 to 3 seconds with every
  processor busy. The search ends after 5,000 tries or 10 seconds, and shows the best it has.
- **A program with no `for_any`** has none of the code: its Release test program has the same size as before.
- **What it found in `Standard`:** `Box == Box` compared where the boxes are and not what is in them.
- **What it found in the tests of `Math`:** a hundred thousand inputs, in place of the two thousand that run each time, find turns near half a circle whose angle is
  2.6e-6 off, where the test allows 2e-6. `Math` states no bound for it.

**What falls short.** An input that fails only when a large number has one certain remainder isn't made small: every number up to 32 is tried, and past that only halves. In a build
without stack traces, as Release is, the line of a failure isn't known, so two failures may be taken for one.
