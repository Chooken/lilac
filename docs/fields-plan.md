# Walking a structure's fields

`docs/roadmap.md` 8.3, for Waffle's inspector, saves, reloads and undo,
which all go through a value field by field. Decided on 2026-12-21: an
overloaded hook, like `@format`.

## What it is

```lilac
@fields(value, visitor)
```

is a statement. For each field of the structure `value`, in order, it
calls

```lilac
@field(visitor, "name", ref value.name)
```

picking the overload of `@field` whose parameters are exactly the
visitor's type (`ref V`), `@byte_buffer` and the field's type (`ref F`).
A visitor writes one overload per kind of leaf it handles (`Int`,
`Float32`, `Vector2`, ...). A nested structure is one more overload,
which may walk it in turn with `@fields`. With it comes `@type_name(T)`,
`T` as written (`"Standard.Collections.List[Standard.Int]"`), a
`@byte_buffer` constant.

## Rules

- **Exact overloads, no fallback.** A field with no `@field` for its type
  is `E098`, naming the field and the overload to add. Nothing is skipped
  silently, so a field added to a component is a compile error in every
  visitor that has not learned its type, not a field missing from a save.
- **Structures only.** An either, a tagless either, a builtin or a
  reference is `E098`: it has no fields to walk. A visitor handles one
  with an overload for its type (`match` inside).
- **Visibility.** `@fields` walks the fields the calling code can see: a
  `private` field only where the type's namespace reaches, as `value.name`
  would. A library's generic walker sees only public fields of a program's
  types.
- **`ref` fields** pass the reference they hold: an overload for a
  `ref X` field takes `value: ref X`, so it reaches what the field points
  at. An opaque one (`ref unknown`, a function reference) passes as itself.
- **Readonly and lent.** The arguments follow the hook-operand rules of
  `@format` holes: a readonly value needs overloads taking
  `readonly F`, a lent one `readonly` or `lent`, else `E082`/`E084`.
- **Operands.** Each is a place, or a `ref` of one. A call the place reads
  through (`ref list.get(i)`) runs once, before the first field; the place
  is not bound to a hidden reference, so the value is borrowed only for
  each call (a `readonly` or `lent` parameter) and may move afterwards.
- **Generics.** In a template nothing is walked; each instance expands
  for its type, and a missing overload folds into `E042` at the use.

## How

Typeck expands it (`lilac-typeck/src/fields.rs`): `check_expr_stmt` sends
`@fields` to `check_fields`, which binds the operands' calls
(`bind_call_refs`), then emits one `HirExprKind::Call` of the hook per
field (`find_hook`, as `hole` does). Lowering, the ownership pass and the
constant evaluator see ordinary hook calls. `@type_name` folds to
`HirExprKind::Str`, or `Unanswered` in a template.

## Left out

- An editor's extra facts about a field (range, step, tooltip, hidden):
  the visitor's own, by field name, until attributes exist.
- Walking an either's variants by name: an overload with a `match` does it.
- Reading or building a value from fields (deserializing a structure with
  no default): a visitor writes into the fields of an existing value,
  which `@fields` hands it by `ref`.
