# Lilac's documents

**To learn Lilac**, read [the book](book/). [The graphics engine
guide](graphics-engine/README.md) builds an engine with it.

**To look something up**: [`SPEC.md`](../SPEC.md) is the language,
[`IR_SPEC.md`](../IR_SPEC.md) the compiler's intermediate form,
[`errors/`](errors/) every error code, [doc comments](doc-comments.md) how
to write them, and [`AGENTS.md`](../AGENTS.md) how the compiler and
`Standard` work inside.

**What comes next** is in [the roadmap](roadmap.md), and nowhere else.
[Its finished stages](roadmap-done.md) keep their numbers, which code
comments use. The
plans below are the reasons behind work that is mostly done. Where one
disagrees with `SPEC.md` or `AGENTS.md`, the plan is out of date.
[Standard changes](standard-changes.md) lists what changed in the library.

## Plans with open work

| Plan | Status | Still open |
|---|---|---|
| [Roadmap](roadmap.md) | stages 0 to 10 [done](roadmap-done.md) | stages 11 to 19 |
| [Strings](string-plan.md), [how](string-implementation.md) | phases 0 to 5, and case mapping | character properties, UTF-16, speed: the roadmap's stage 14 |
| [Memory safety](memory-safety-plan.md) | done, phases 0 to 7 | checked builds: the roadmap's stage 19 |
| [Threads](threads-plan.md) | done, phases 1 to 6 | a thread pool, `RwLock`: the roadmap's stage 14; async |
| [Math](math-plan.md) | phases 0 to 6; `Random` came with the roadmap (2.9) | choosing the CPU, linear algebra, SIMD: the roadmap's stages 15 and 16 |
| [Vectors, matrices and shapes](math-types-plan.md) | not started | all of it: the roadmap's 16.5 |
| [Math speed](math-speed-plan.md) | not started | all of it: the roadmap's stage 15 |
| [iOS](ios-plan.md) | built | it has never run on a Mac: the roadmap's stage 17 |
| [Moves](moves-plan.md) | phases 1 to 4 | phase 5, only if it is needed |
| [Loop if](loop-if-plan.md) | phases 1 and 2 | phase 3, an editor hint: the roadmap's 13.3 |

## Finished plans

| Plan | About |
|---|---|
| [C interop](c-interop-plan.md) | bindings from headers, unions, tag numbers |
| [Compiler review](compiler-review-plan.md) | robust diagnostics, typed IR |
| [Copies](copies-plan.md) | collections copy; assigning through a call |
| [Editor](editor-plan.md) | hovers, completion and signatures from the compiler |
| [Engine](engine-plan.md) | shaders, the SDL wrappers, Waffle; its [experiments](engine-spikes/README.md) |
| [Export and editor](export-and-editor-plan.md) | functions C can call |
| [F-strings](fstring-plan.md) | formats as data, without allocating |
| [Fields](fields-plan.md) | `@fields`, walking a structure for saves and editors |
| [Function values](function-values-plan.md) | `ref function`, tables of functions |
| [Input and output](io-plan.md), [how](io-implementation.md) | writers, readers, files |
| [Manifest](manifest-plan.md) | `lilac.toml` |
| [Mutex](mutex-plan.md) | locks and condition variables |
| [Operators](operators-plan.md) | `!=`, `not`, `+=` |
| [Ownership](ownership-plan.md) | one owner per value, drops |
| [Reference captures](ref-captures-plan.md) | `-> v: ref T` |
| [Reflection](reflection-plan.md) | `@has_method` and the others |
| [Robustness](robustness-plan.md) | layouts, limits, literals |
| [Terminal](terminal-plan.md) | colors, keys, the canvas |
| [Views](views-plan.md) | scoped structures |

Older ones are in [`history/`](history/) and [`superpowers/`](superpowers/).
