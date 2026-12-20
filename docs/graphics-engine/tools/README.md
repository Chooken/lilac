# Guide tools

The guide in the folder above is generated. Edit the sources here, then
rebuild it.

- `engine/` is Waffle, the engine the guide teaches, with its section
  markers (`//# name` lines): the library and the engine's own project
  (`lilac.toml`, `src/`), the demo (`demo/`) and the shaders (`shaders/`).
  It is Waffle's files as they were on 2026-12-21, markers included. The
  guide was frozen then: Waffle has changed since, and this copy does not
  follow it. `engine/reference/` holds the pictures the demo must render
  exactly.
- `templates/` are the chapters, with a `<<< path#section,section >>>` line
  wherever code goes (`<<< path >>>` for a whole file, and ` replace` before
  the `>>>` for a file shown again in full). The manifests, and the few
  early versions of files that a chapter needs before their full version
  can compile, are written in the templates themselves.

To rebuild the guide, from the repository root:

```bash
python -I docs/graphics-engine/tools/mkguide.py docs/graphics-engine/tools/engine docs/graphics-engine/tools/templates docs/graphics-engine
```

It stops on a section used twice, out of order, or never. `--partial`
leaves out what it cannot find instead, while chapters are being written.

To check it:

```bash
python -I docs/graphics-engine/tools/checkguide.py --chapters
```

That checks that the guide's code blocks put back together are the
engine's files, and that the projects as of the end of every chapter pass
`lilac check`: the engine's from chapter 1, and the demo's from the chapter
that writes its manifest. The guide's manifests find Lilac at `../Lilac`,
as Waffle's do; the check runs in `target/engine-check` and points those
paths at this repository. `--final DIR` also runs the engine's tests,
builds the demo, runs it and compares its pictures with
`engine/reference/`. `DIR` is a folder holding `slang.lib`,
`SDL3-static.lib` (SDL built with `SDL_LIBC=OFF`, chapter 1) and the Slang
DLLs a Debug build loads, which are not kept in the repository. While
writing, `--partial` skips comparing the files and `--from N`/`--to N`
check only some chapters.

The helpers:

- `addmark.py` adds section markers to a source file.
- `inventory.py` lists each file's sections and their sizes.
- `bmp2png.py` turns the engine's BMPs into PNGs.
