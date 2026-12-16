# 2. Programming a guessing game

Let's jump in with a real program. We'll write the classic guessing game:
the program picks a secret number between 1 and 100, you guess, and it
tells you whether your guess is too small or too big until you get it.

This chapter moves fast and shows a lot of Lilac at once: variables, input,
failing calls, `match` and loops. Don't worry about understanding every
detail; each idea gets its own chapter later.

Start a new project:

```bash
lilac init guessing_game
cd guessing_game
```

## Reading a guess

Replace `src/main.lilac` with this:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    print_line("Guess the number!")

    guess: String = ask("Please input your guess: ") else {
        return
    }

    print_line($"You guessed: {guess}")
}
```

Build and run it, type a number and press Enter:

```text
Guess the number!
Please input your guess: 42
You guessed: 42
```

There is a lot here already, so let's take it apart.

`using Standard` brings in the standard library's basic types, such as
`String` and `Int`. `using Standard.Io` brings in input and output.

```lilac
    guess: String = ask("Please input your guess: ") else {
        return
    }
```

This **declares a variable**. Like everything else, a variable is a name,
a colon and what it is: `guess` is a `String` (a piece of text), and its
value is whatever `ask` gives back. `ask` prints its prompt, waits for you
to type a line, and returns that line.

Reading a line can fail: if the input has ended (you pressed Ctrl+D, or
Ctrl+Z on Windows), there is no line to give back. In Lilac a function
that can fail says so, and you have to say what happens when it does.
The `else { ... }` part is that: if `ask` fails, we `return` from `main`,
which ends the program. This is called a **guard**. Its block must leave
(with `return`, `break`, `continue` or a few others), because after it
`guess` has no value to use.

```lilac
    print_line($"You guessed: {guess}")
```

A string that starts with `$` is a **format string**: anything inside
`{` and `}` is replaced by its value. You can put any expression in the
braces, like `{guess}` or `{1 + 2}`.

## Turning the guess into a number

`guess` is text. To compare it with a number, we need to turn it into one:

```lilac
using Standard
using Standard.Io

main: function () nothing {
    print_line("Guess the number!")

    line: String = ask("Please input your guess: ") else {
        return
    }
    line.trim()

    guess: Int = Int.parse(line) else {
        print_line("That's not a number!")
        return
    }

    print_line($"You guessed: {guess}")
}
```

`line.trim()` removes spaces from both ends of the line, so ` 42 ` reads
as `42`.

`Int` is Lilac's everyday whole-number type. `Int.parse` reads a number out
of text, and it can fail too (what number is `"hello"`?), so it gets its
own guard.

## Generating a secret number

The standard library doesn't have a random-number generator yet, but the
operating system does. `Standard.Os` exposes it as `fill_random`, which
fills memory with random bytes:

```lilac
using Standard
using Standard.Io
using Standard.Os as Os

main: function () nothing {
    random: Uint = 0
    Os.fill_random(ref random as ref unknown, @size_of(Uint))
    secret: Int = (random % 100).to_int_wrapping() + 1

    print_line($"The secret number is: {secret}")
}
```

`using Standard.Os as Os` is a different kind of `using`: instead of
bringing in every name, it gives the namespace a short name, so we write
`Os.fill_random`. That is handy for namespaces whose names would collide
with yours.

`Uint` is an unsigned (never negative) whole number. We fill it with random
bits, take the remainder after dividing by 100 (`%`), which is between 0
and 99, convert it to an `Int` and add 1.

`ref random as ref unknown` and `@size_of(Uint)` reach below the standard
library; chapter 18 explains them. Until a proper `Random` type exists, this
is the recipe.

## Comparing the guess

Now compare the guess to the secret:

```lilac
    match guess.compare(secret) {
        .Less => print_line("Too small!")
        .Greater => print_line("Too big!")
        .Equal => print_line("You win!")
    }
```

`guess.compare(secret)` returns an `Ordering`, which is one of three
things: `Less`, `Greater` or `Equal`. A type that is "one of several
things" is called an **either**, and `match` picks the arm for the one you
have. Each arm is a pattern (`.Less`), then `=>` and a statement to run.

## Looping

One guess is not much of a game. Let's ask again and again with `loop`,
and leave the loop with `break` when the guess is right. Here is the whole
program:

```lilac
using Standard
using Standard.Io
using Standard.Os as Os

main: function () nothing {
    print_line("Guess the number!")

    random: Uint = 0
    Os.fill_random(ref random as ref unknown, @size_of(Uint))
    secret: Int = (random % 100).to_int_wrapping() + 1

    loop {
        line: String = ask("Please input your guess: ") else {
            return
        }
        line.trim()

        guess: Int = Int.parse(line) else {
            print_line("Please type a number!")
            continue
        }

        print_line($"You guessed: {guess}")

        match guess.compare(secret) {
            .Less => print_line("Too small!")
            .Greater => print_line("Too big!")
            .Equal {
                print_line("You win!")
                break
            }
        }
    }
}
```

Two things changed besides the `loop`:

- When the line isn't a number, the guard now uses `continue`, which skips
  the rest of the loop body and asks again, instead of ending the program.
- The `.Equal` arm has two statements, so it uses a block `{ ... }` instead
  of `=>`.

Let's play:

```text
Guess the number!
Please input your guess: 50
You guessed: 50
Too small!
Please input your guess: 75
You guessed: 75
Too big!
Please input your guess: sixty
Please type a number!
Please input your guess: 63
You guessed: 63
You win!
```

## Summary

You've used variables, a format string, functions that can fail and their
guards, `match` over an either, `loop`, `break` and `continue`. The next
chapter slows down and goes through the basics one at a time.
