# 7. Projects, folders and namespaces

So far every program has been one file. Real programs grow, and need to be
split up. Lilac's rule for this is short: **a folder is a namespace**.

## Files in one folder are one namespace

All the `.lilac` files directly in a folder share one namespace. A function
declared in one file can be used in every other file of that folder,
without any `using`. You can split a big file into several, in any order,
and nothing else has to change.

The project's root folder (`src` in a project made by `lilac init`) is the
**root namespace**. That's where `main` lives.

## Subfolders are child namespaces

A folder inside `src` is a namespace of its own, named after the folder.
Let's make a project with one:

```text
garden/
  lilac.toml
  src/
    main.lilac
    Garden/
      garden.lilac
      Vegetables/
        vegetables.lilac
```

`src/Garden/garden.lilac`:

```lilac
using Standard
using Standard.Io

plant: function (name: String) nothing {
    print_line($"Planting a {name} in plot {next_plot()}")
}

private {
    next_plot: function () Int => 7
}
```

`src/Garden/Vegetables/vegetables.lilac`:

```lilac
using Standard

count_of: function (name: String) Int => name.get_count()
describe: function () String => "carrots, peas"
```

`src/main.lilac`:

```lilac,ignore
using Standard.Io
using Garden
using Garden.Vegetables as Veg

main: function () nothing {
    plant("tomato")
    print_line($"{Veg.count_of("carrot")} carrots")
    print_line(Garden.Vegetables.describe())
}
```

```text
Planting a tomato in plot 7
6 carrots
carrots, peas
```

Namespace names are written in `PascalCase`, like the folders.

## Three ways to reach a name

`main.lilac` shows all three:

1. **The full path**: `Garden.Vegetables.describe()` always works, with no
   `using` at all.
2. **`using Garden`** brings every public name of `Garden` into the file,
   so `plant` can be called directly.
3. **`using Garden.Vegetables as Veg`** gives the namespace a short name
   and brings in nothing else: you write `Veg.count_of`. This is the best
   choice when two namespaces have names that clash, or when the prefix
   makes the code clearer (`Os.fill_random` reads better than
   `fill_random`).

A `using` applies to the file it's written in, not to the whole folder.

## Private items

Everything in a namespace is public unless it's inside `private { ... }`.
A private item can be used in its own namespace and in the namespaces
below it (its subfolders), but not from outside. Above, `next_plot` is
private to `Garden`, so `main` can't call it: to `main`, it doesn't exist.

Use `private` for helpers that other code shouldn't depend on. It lets you
change them later without breaking anyone.

## The project file, `lilac.toml`

Every project has a `lilac.toml`. The one `lilac init` writes lists every
setting with a comment; here are the parts you'll change most.

### `[project]`

```toml
[project]
name = "garden"
root = "src"
usings = ["Standard", "Standard.Io", "Standard.Collections"]
```

`usings` is a list of `using`s that **every file of the project** gets,
as if each file started with them. `lilac init` writes the three you need
most, so you never write those lines yourself. A file can still add its
own `using`s, and you can add to the list what most of your files use.

This book keeps the `using` lines in each listing, so that every listing
is complete on its own.

### `[libraries]`

```toml
[libraries]
Standard = { bundled = true }
Geometry = "../geometry/src"
```

A **library** is a folder of Lilac code that becomes a top-level namespace
in your project. `{ bundled = true }` means "the one installed with
Lilac", which is how `Standard` is found. A path (relative to
`lilac.toml`) uses a folder of your own: here the folder
`../geometry/src` becomes the namespace `Geometry`, and your code can say
`using Geometry`.

Libraries let several programs share code. A library is a folder of
`.lilac` files, with no `main` of its own. It may have a `lilac.toml` of
its own that says only what it links: the system functions it calls
(`[imports]`, chapter 18) and, for iOS, the frameworks it needs
(`frameworks` under `[ios]`). Your project then needn't list them.

### `[build]` and `[link]`

These choose the build mode, the target computer and how the program is
linked. Chapter 14 covers them. Any setting can be overridden for one
build with a flag; for example `lilac build --release`.

## How Lilac finds your code

When you build a project, Lilac loads every `.lilac` file in `src` and in
every folder below it, and checks all of it, even code nothing calls yet.
So an error in a file you aren't using yet still shows up. Unused code
costs nothing in the finished program, though: only what `main` reaches
is compiled into it.

Two kinds of folders are skipped: the `build` folder, and any folder that
has a `lilac.toml` of its own (that's a different project).

## Summary

- A folder is a namespace; its files share it. Subfolders are child
  namespaces.
- Reach a name by its full path, by `using A.B`, or by `using A.B as C`.
- `private { ... }` hides items from code outside the namespace.
- `lilac.toml` sets the project's name, global `usings` and libraries.
