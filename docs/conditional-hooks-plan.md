# Hooks with a condition

Agreed 2026-12-28, from the second language review. Part 1 is to be built. Part 2 was
looked at and left alone.

> **Part 1 is built** (roadmap 24.1 and 24.2, 2026-12-29).

## Part 1: `if` around a hook

`List[File]` is an error today, even when it is empty and nobody copies it. `List` always has
an `@on_copy`, which needs elements that copy. `Map` and `Pool` fail the same way. So a hook
may say when it exists, with an ordinary `if` in the type:

```lilac
List[T]: structure {
    ...

    if @is_copyable(T) {
        /// Copies each element into new memory from the same allocator.
        @on_copy: function (self) copy: List[T] {
            ...
        }
    }
}
```

- **It means what the `if` around top-level declarations means.** Where the condition is
  false the hook is not there. `List` has an `@on_drop`, so without an `@on_copy` it moves.
- **Only hooks go inside.** A field, method, constant or function there is an error that says
  so. A type whose members come and go is hard to read, and nothing needs it.
- **No `else`** until something needs one.
- **The condition** is what a body may test: `@is_copyable(T)`, `@has_hook(...)` and the other
  tests, a named one (`can_sort[T]()`), `and`, `or`, `not`. One that isn't constant is an error.
- **The body is always checked**, also when no instance has the hook, taking the condition as
  true, as in every other `if`.
- **Nothing is inferred.** A copy hook with no `if` that fails for some `T` stays an error, so
  a mistake in one can't quietly make a type move-only.
- `Shared` has no `if`: a copy of it is another owner, whatever it holds.
- **The compiler learns no type's name.** The rule is about hooks.

### What needs care

- **A type that holds a list of itself.** Whether `Tree { children: List[Tree] }` copies depends
  on `List[Tree]`, which asks whether `Tree` does. While that is being worked out the answer is
  taken to be yes, and it stays yes unless another part says no, as `@is_sendable` does.
  `Tree { children: List[Tree], file: File }` must come out move-only.
- **When it is asked.** An instance's hooks are registered as soon as the type is laid out, when
  the types it holds may not be. So the condition is read when copying is first asked about, or
  when layouts are done.
- **The error for a copy.** `other = files` used again later names the part in the way: "`List[File]`
  can't be copied, because `File` can't", at the user's line.
- The rebuild from the last compile (22.5) and the editor see the same answer.

### The collections

`List`, `Map`, `Set` and `Pool`. What really copies an element (`add_slice`, `add_view`, reading one
into a new variable) stays an error for one that only moves, where the caller wrote it. What
only moves or looks must work: `add`, `insert`, `remove`, `get`, `read`, `view`, `sort`, growing.

Tests, each with a type that counts its drops, so that each value drops exactly once: growth,
removal, sorting, replacing, dropping a list that is not empty, `List[List[File]]`, a list in a
structure, and the recursive types above. `FAILS_list_of_move_only` becomes a test that it works, and
one that copying it doesn't.

This replaces the rule of `copies-plan.md` that a list's elements must copy.

## Part 2: `@sendable` and `@shareable` stay as they are

```lilac
@sendable: function () yes: @bit8 => @is_sendable(T)
```

It is written as a function, though nothing calls it: the compiler reads the condition. These
were looked at in its place, and none was liked (2026-12-28). Each was either too unlike the
rest of Lilac, or cluttered the type:

- `@sendable: always`, `@sendable: never`, `@sendable: if @is_sendable(T)`
- `if @is_sendable(T) { @sendable }`, which also has no way to say never
- `@sendable => @is_sendable(T)`, where always is still `0x1`
- `sendable`, `not sendable`, `sendable if @is_sendable(T)`, as statements in the type
- `sendable structure`, where a condition doesn't fit

Only someone writing a library with raw memory in it meets them.
