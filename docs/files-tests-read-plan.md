# Skipping tests that read files (roadmap 23.4)

A test that passed is skipped while nothing it reaches changed (23.1). One that read a file always ran. Now the program under test tells
`lilac test` what it looks at, and that counts like the code does.

## What others do, and what we took from it

*Read* is the page, the code or the paper itself; *summary* is only what a search or a reader said of it.

| Who | How they know what was read | What we took |
|---|---|---|
| [Go's `go test`](https://github.com/golang/go/blob/master/src/cmd/go/internal/test/test.go), [`testlog`](https://github.com/golang/go/blob/master/src/internal/testlog/log.go) (read through a summary) | The library writes a line for each `open`, `stat`, `getenv` and `chdir`. `go test` works out a number from them | The way itself: the library tells, in a few words |
| [tup](https://gittup.org/tup/build_system_rules_and_algorithms.pdf) (read in part) | Watches what each command opens | Nothing. Watching a program from outside is different on every system, and needs drivers or rights on Windows |
| [Bazel's sandbox](https://bazel.build/docs/sandboxing) (summary) | A test sees only the files it was said to need. The page names Linux and macOS, not Windows, and says that a full path still reaches any file | Nothing: files would have to be listed by hand |
| [Nx](https://nx.dev/docs/features/ci-features/sandboxing), [Turborepo](https://turborepo.dev/docs/crafting-your-repository/caching) (summary) | Inputs are listed by hand. A file that is missing in the list gives an old answer; Nx has a paid check for that | The same |
| [Ninja's depfiles](https://ninja-build.org/manual.html) (summary) | The compiler writes down the headers it read | What was read last time is what to look at next time |
| [redo](https://apenwarr.ca/log/20181113) (summary) | Commands say what they need. Goes by time, size, number and owner of a file | The list of what goes wrong with times: clocks, `mv`, drives that say 0 |
| [Rattle](https://arxiv.org/pdf/2007.12737), 2020 (read in part) | Watches commands, and goes by contents. Its proof is for commands that never read what they write | Contents. Tests do read what they write, so the order counts here |
| [git's index](https://git-scm.com/docs/racy-git) (summary) | Time and size, and contents when a file is as new as the index | A time is believed only when it is well before |
| [pytest-testmon](https://testmon.org/blog/determining-affected-tests/) (summary) | Which lines ran. The page says nothing of data files | Nothing |

A search for work since 2024 found one that counts: [a study of caching in continuous integration](https://arxiv.org/html/2601.19146v1), 2026 (summary), where a third of the projects have old files in their caches.

**Where Go's is known to go wrong**, and what happens here:

| Go | Here |
|---|---|
| Goes by time and size, not by contents, since files may be large | By contents, always |
| A file read by a program that the test started doesn't count ([32285](https://github.com/golang/go/issues/32285), [53053](https://github.com/golang/go/issues/53053), closed as not planned) | A test that starts a program always runs |
| Files outside the module don't count ([26562](https://github.com/golang/go/issues/26562)) | They count |
| A file that changes while the test runs is noted as it was afterwards ([26790](https://github.com/golang/go/issues/26790), open since 2018) | Compared with before the run |
| A test that writes a file is never skipped, since the file is new each time | Skipped, when it starts from what it started from before |

## How it works

1. Under `lilac test`, the functions of `Standard.Os` that take a path say so on standard error: `lilac-test looks at`, a NUL, what they do and the path, and a NUL. They
   are listed as `repeatable` in `Standard`'s `lilac.toml`. A runtime that does neither has such tests run always, as before.
2. `lilac test` takes those marks out of the output. When the test passed, it keeps what the test looked at and what was there **before the test began**.
3. The next time, the test is skipped when its code is as it was and all of that is there again.

**What was there before** is known only when it is known where to look. So:

- Before a run, `lilac test` looks at all that each test looked at the last time.
- What a test looks at for the first time is taken as it is after the run, when the file and every folder above it are at least two seconds older than the run. Else the test is
  run once more next time, and then it is known.
- After the run all is looked at again. What differs, and wasn't changed by the test itself, was changed by somebody else, and nothing is noted.

**What a test makes itself is no input.** From when it made or replaced a file, or made a folder, what is there is the test's own doing. That there was nothing before, or
something, still counts.

## Each case

| Case | What happens |
|---|---|
| A file that wasn't there | Counts, with how much of the path is missing: a missing folder isn't a missing file in it |
| A folder that was listed | The names in it and what each is, in the order the system gives. Not what the files hold |
| A file the test wrote and read again | Its own, from when it wrote it. What was there before counts |
| A link | Followed as the test does, so what it leads to counts. A listing says that it is a link |
| A path from the current folder | Kept as the test said it, so it is looked for from the folder that `lilac test` is started in |
| A file read by a program the test started | The test always runs: starting one isn't on the list |
| A file read through C | The same: an `extern` isn't on the list. A library can speak for it (below) |
| A file that changed while the test ran | Before and after differ, so nothing is noted |
| An environment variable that is read by name | Its value counts (roadmap 23.7, below) |
| All of the environment, or an argument | The test always runs, as before |
| When a file was last changed | Counts for a test that asks for it (`path_info`). One that asks that of a file it made itself always runs, since that is a clock |
| A device, a pipe, or a file that can't be opened | The test always runs |
| A renamed folder | All that is in it |

## What came of it

Contents are always read, with no shortcut by time and size. All that The Lost Grammar's 326 tests read is 11 MB, so there is nothing to save, and nothing that can be fooled. A
project with many large files could want one: then as git does it, for a file well older than the record.

**What isn't seen:**

- A file that somebody changes and changes back while the tests run. Before and after are the same then.
- On Windows, for a file nobody looked at before: one that is overwritten during its first run by a program that also sets its time back. It is seen when a new file takes its place.
- Two tests that use one file at the same time. That is wrong without skipping too.
- Whether a file may be written, and whether the disk is full.

## Other libraries (roadmap 23.5)

A test that calls C always ran, though C may give it the same answer each time, and much of `libraries/SDL` does.

**What others do** for what their own library can't see:

| Who | How | What we took |
|---|---|---|
| [Go](https://github.com/golang/go/issues/53053) (summary of the issue) | Nothing. A test has to open the files itself as well. A function in `testing` that does only that was suggested there | That function is what was missing |
| [Rust's `proc_macro::tracked_path`](https://doc.rust-lang.org/proc_macro/tracked_path/index.html) (summary) | One function: this path counts. Not in a release yet | The same shape: one function, called where the file is read |
| [Go and linked C libraries](https://github.com/golang/go/issues/29843) (summary of the issue) | A changed library wasn't noticed; closed as the same as [24355](https://github.com/golang/go/issues/24355) | They count by contents here |

**What a library does:**

1. It calls `Testing.tell_look(look, path)` before it looks, and with `.Makes` after it changed something. Outside `lilac test` that is one look at a global.
2. It names **the function that tells** under `[test] repeatable` in its `lilac.toml`. A C function that takes a path is never named there: whoever called it
   directly would tell nobody.
3. It may name C functions that take no path and always answer the same.

This is the smallest public way we found. The other two were a new mark on an `extern` in the language, which nobody agreed to, and having `lilac.toml` say which parameter is a
path, which can't say that something was made, nor only after that went well.

**SDL's list** (`libraries/SDL/lilac.toml`): each function was looked up in its header, and the ones for files, pictures and streams in SDL 3.4's code too.

| On the list | Why |
|---|---|
| `Filesystem.exists`, `create_directory`, `remove_path`, `load_file`, `save_file` | They tell |
| Memory, errors, streams over memory, pictures made or loaded from memory, properties | They only see what the program gave them |
| What only ends something: `SDL_DestroyWindow`, `SDL_ReleaseGPUTexture`, `SDL_Quit`, ... | They give nothing back, and what made the thing isn't on the list, so a test with a real window always runs |

| Not on it | Why |
|---|---|
| `Filesystem.path_info` | It says when a file was last read, which is a clock |
| `Filesystem.user_folder`, `SDL_GetBasePath` | Variables, and where the program is |
| `SDL_LoadWAV`, `SDL_SavePNG`, `SDL_SaveBMP`, `SDL_RenamePath`, `SDL_GlobDirectory` | They take a path and tell nobody. `SDL_LoadWAV_IO` and the others with `_IO` are on it |
| `SDL_SetHint` | It changes what other functions do |
| `SDL_Init`, `SDL_InitSubSystem` | They start devices, windows and threads |
| Slang | It reads what its search paths and other DLLs give it. A compile that was asked for says itself which files it read, so a later step could tell those |

**What isn't seen** beyond the list above: `SDL3_DYNAMIC_API`, a variable that puts another SDL in the place of the linked one, and libraries that came with the system.

## Environment variables (roadmap 23.7)

**What others do** (summaries, from a search or a reader):

| Who | How | What we took |
|---|---|---|
| [Go's `testlog`](https://github.com/golang/go/blob/master/src/internal/testlog/log.go) | `os.Getenv` says which variable was read, and its value counts | The same, for a program that asks `Standard` |
| [Go and `TZ`](https://github.com/golang/go/issues/84363) | The `time` package reads it in its own way, so a changed `TZ` isn't noticed | A variable that is read past `Standard` has to be named, or the test always runs |
| Go and `GODEBUG` | Always counts, since the runtime reads it without telling | Naming, for what can't tell |

**What a library does.** Where its own code reads a variable, `Process.environment_variable` tells `lilac test` already (`Testing.tell_look(.Variable, name)` for another way).
Where C does, `lilac.toml` names the variable and the functions:

```toml
[test.variables]
SDL_CPU_FEATURE_MASK = ["C.SDL_ConvertSurface", "C.SDL_ScaleSurface"]
```

Those functions are then like the ones in `repeatable`, and the variable counts for every test that can reach one, whether it does or not. The names are part of the test's number, so a name that is added
later runs its tests once more.

| Case | What happens |
|---|---|
| Empty, and not set | Two values |
| `LILAC_TEST` and `LILAC_TEST_INPUTS` | The test always runs: `lilac test` sets them, to something else for each test |
| A function under `repeatable` and here | The variable counts |
| Another processor, by which SDL chooses its way | All tests run again |

**SDL's**: `SDL_CPU_FEATURE_MASK` for copying, scaling and converting pictures and sound, `SDL_BMP_SAVE_LEGACY_FORMAT`, and the four of `SDL_LoadWAV_IO`, all found in SDL 3.4's code.
