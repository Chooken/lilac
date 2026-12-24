# Doc comments

A run of `///` lines right above a declaration is its doc comment:
Markdown, shown in the editor's hover, completion and signature help.
`Standard`, hand-written bindings and `lilac-bindgen`'s output all follow
the conventions here, so they read the same.

```lilac
/// Writes `text` and a newline to standard output, then flushes it.
///
/// | Parameter | Meaning |
/// | --- | --- |
/// | `text` | What to write: a string, a value, or an f-string. |
///
/// Fails with `.WriteZero` when the output takes nothing. See also
/// [print] and [Writer.write].
print_line: function (text: Format) nothing else -> e: Error { … }
```

## The first sentence

The doc starts with one sentence saying what the declaration does or is,
in the present tense ("Writes", "A view of"), never "This function".
It should make sense alone: it is what a reader skimming a list sees.

## Code

- A fence with no language is Lilac: write ```` ``` ````, not
  ```` ```lilac ````. Name any other language (```` ```c ````).
- An indented block (four spaces in, after a blank line) is Lilac too.
  New docs use fences; `Standard`'s older indented blocks are shown the
  same way.
- Names in prose go in backticks: `` `count` ``, `` `List[T]` ``.

### Examples in `Standard` are compiled

`crates/lilac-cli/tests/doc_examples.rs` checks each one, fenced or indented.
An example is a piece of a program, and need not be a whole one:

- Its declarations go at the top level, and its statements in `main`.
- `{ ... }` stands for code left out.
- What it uses without declaring it (`file`, `players`) comes from a small
  program in `crates/lilac-cli/tests/doc_context/`, named as the library's file
  is. Add the name there, not to the example.

## Links

`[Name]` or ``[`Name`]`` links to a declaration: the editor turns it into
a link to where it is declared. The path is looked up from the doc's own
file, the way code there would name it:

- A bare name is first a member of the type the doc belongs to (the type
  itself, or the field, variant or method's type): in `List`'s docs,
  `[add]` is `List.add`.
- Otherwise it is what the file sees: a `using … as` alias, an item, a
  namespace by reach. Each `.` steps into a namespace or a type's members:
  `[Io.print]`, `[Heap.Allocator.create]`.
- A link names no hook (`@format`) and takes no generic arguments: write
  `[List.add]`, not `[List[T].add]`.

A link that names nothing is faded in the editor. The compiler reports
nothing for it. Markdown's own links, `[text](https://…)` and
`[text][label]`, are left as they are.

## Sections

Write sections only when there is something to say in them, in this
order, after the description:

- **Parameters.** A table, `| Parameter | Meaning |`, one row per
  parameter whose meaning the name and type do not already say. Leave the
  table out when there are none.
- **Outs.** In prose: "Returns …" for a single out, else a table like the
  parameters', `| Out | Meaning |`.
- **Failure.** "Fails with `.Kind` when …", one sentence per kind.
- **Panics.** "Panics when …", for a panic a caller can cause.
- **Since.** `Since: SDL 3.2.0.` for bindings, copying the version the C
  header gives. `Standard` has no versions yet and writes none.
- **See also.** "See also [a] and [b]." as the last line.

A generated binding keeps the C header's own text, converted: `\param x`
rows become the parameter table, `\returns` the "Returns" sentence,
`\since` the `Since` line, `\sa` the "See also" links (C names mapped to
the Lilac names the generator gave them) and C code examples ```` ```c ````
fences.

## Not yet

- `lilac doc`, an HTML site of the docs, is its own later plan.
