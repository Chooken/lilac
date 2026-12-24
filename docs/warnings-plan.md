# Warnings

The compiler gives very few. A warning is for code that is allowed, can only be a
mistake as it is written, and would do something wrong without a word. What is
only untidy (an unused variable, a value nobody uses) is a faded hint in the
editor, as before.

## The rule

A warning must not need turning off. Either it is never wrong, or the code it
points at has a plain way to say "this is meant", and the warning names it. So
there is no `@allow` and no list of codes in `lilac.toml`: those are what a
language needs once its warnings guess.

A check that cannot keep to that is a hint, or nothing.

## What there is

- **`W001`**: a closure that is kept sets its own copy of a variable and never
  reads it. Reading the copy, as a counter does, is the sign that it is meant.

## If that stops being enough

A warning worth having that is sometimes wrong would need a way out at the place
itself, seen by whoever reads the code. The form to try first is a name in front of the
statement (`@meant("W002")`), one place at a time, never for a whole file. It is not
built, since nothing needs it.
