# Lilac self-hosting plan

> **Proposed.** Write the compiler and language server in Lilac. Keep the
> Rust compiler as the bootstrap compiler and reference implementation
> throughout the transition. Use Waffle's editor to measure the cost of
> everyday edits. A clean build sets the standard for correctness.

Changing a button colour in Waffle should cost about as much as checking
the function that draws it, regenerating the affected code and linking.
Typing `player.` should cost about as much as finding the type of
`player` and looking up its members. Neither operation should routinely
have to check the whole engine.

Spend effort first on avoiding repeated work, then on sharing the remaining
work across cores. Keep every ownership, lifetime and thread check. Keep
whole-program optimisation for release builds.

## Phase 0. Measure the Rust compiler

[Stage 22](roadmap-done.md#225-what-did-not-change-is-not-worked-out-again-xl)
recorded 2.30 s for a clean debug build of Waffle's editor, 1.09 s after
changing text and 800 ms on watch for either a text edit or an engine
statement. Those runs used `check-unused = false`. A separate experiment
reduced the check phase from 661 to 535 ms by parallelising later passes.
These are historical measurements. Repeat them before choosing what to
optimise.

Measure `Waffle/editor` and the Waffle root separately. Record the machine,
compiler revision, build settings, worker count and cache state. Run the
same saved edit sequence against both compilers, with default settings
and the watch configuration above. Record median and p95, peak memory,
retained memory after a long session and time spent on cancelled work.

| Waffle editor operation | Proposed p95 target |
|---|---:|
| Warm hover or go to definition | under 2 ms |
| Member completion or syntax diagnostics | under 10 ms |
| Local type diagnostics | under 30 ms |
| Typical incremental project diagnostics | under 100 ms |
| Small watch rebuild, save to executable | under 250 ms |
| Larger implementation edit on watch | under 500 ms |
| Clean project check | under 500 ms |
| Clean debug build | under 1.5 s |

Time editor work from request or edit to response, including queueing.
Keep detection, analysis, LLVM and link times separate in the build trace.
Count reparsed files, rechecked instances, changed safety summaries,
lowered functions and rewritten objects. For any repeated check, be able
to print the dependency that made it necessary.

Three experiments can start in Rust.

1. Compare editing before and after an ordinary VS Code hover. The
   [source hover](../editors/vscode/extension.js#L382) can request final
   LIR. The [server](../crates/lilac-lsp/src/server.rs#L375) then enables
   [stage capture](../crates/lilac-lsp/src/compile.rs#L406) on later jobs.
   Measure retaining only the requested stage and evicting unused views.
2. Reuse parsed sources between [LSP jobs](../crates/lilac-lsp/src/compile.rs#L397).
   Measure the cost of a fresh session, including additional open projects.
3. Publish semantic answers before [lowering](../crates/lilac-driver/src/lib.rs#L715)
   finishes. Keep the full validation pass running and compare its diagnostics.

**Exit** when the edit sequence is repeatable and timings explain where
the user waits. Revise targets against that baseline if necessary.

## Phase 1. Own the workspace and its memory

Give the CLI, watch and LSP one compiler library. A standalone command
can open a workspace for one build. A long-lived client keeps it across
revisions. Start with in-memory reuse.

One coordinator owns revision changes. Each request sees a consistent
snapshot of source text, embedded files, project settings and build inputs.
An editor overlay and the saved file can differ. A watch build must use the
saved revision even while the editor is checking newer text.

Use distinct small IDs for files, declarations, types, expressions and
function instances. Keep nodes in contiguous tables. Separate a declaration's
stable identity from its position in a particular table. Check generations
on reusable slots. A stale ID must never name a different declaration.

| Owner | Storage | Reclaim when |
|---|---|---|
| Workspace | Names, canonical types, dependency indexes | Evicted with no live users or workspace closed |
| File revision | Text, line map, tokens, syntax | Last reader releases the revision |
| Function instance | Typed body, uses, diagnostics, summaries | Last dependent snapshot releases it |
| Worker | Scratch arena and temporary buffers | Batch completes |
| Request or codegen part | Response or backend temporaries | Consumer finishes |

Borrow read-only inputs through scoped work. Move owned results out before
resetting scratch storage. Keep references out of persistent tables. Use
the copy report to catch accidental deep copies of lists and syntax trees.
Bound retained revisions and measure memory after repeated edits and undos.

**Exit** when two simultaneous readers can observe different revisions,
cancel independently and release all obsolete storage.

## Phase 2. Parse and resolve edits

Start by reparsing one changed file. Match declarations by namespace,
owner, kind, name and overload identity. Keep source positions separately
so adding a comment can update diagnostics without changing types. Give
closures identities within their enclosing body and track captures and
their types. If matching is ambiguous, rebuild the enclosing unit.

The Rust [outline](../crates/lilac-module/src/outline.rs) and
[recheck](../crates/lilac-typeck/src/recheck.rs) paths are useful
comparisons. Today a closure can prevent reuse, a moved span can require
all bodies in a file to be checked again, and a diagnostic can force a
clean check.

Represent missing syntax explicitly. Preserve valid declarations and
expected types around an incomplete initializer. Distinguish complete,
incomplete, erroneous and cancelled results. Cache complete diagnostic
results, including failures. An incomplete result proves nothing about
safety.

**Exit** when inserting lines, editing a closure, breaking an expression
and repairing it preserve unrelated declarations and correct source ranges.

## Phase 3. Check one dependency at a time

Start with a single worker. Each query records its inputs, their versions
and its result. On demand, validate the inputs, recompute if necessary
and replace the old dependency list, including edges that disappeared.
If the answer is unchanged, stop propagating that change to consumers.

| Result that changed | Work to reconsider |
|---|---|
| Name or visibility | Lookups in affected scopes |
| Signature or hook candidates | Calls, conversions and overload selection |
| Function body | Its typed instances and local ownership decisions |
| Closure captures | Layout, loans, copy, drop and thread checks |
| Constant or compile-time predicate | Conditions, layouts and other consumers |
| Safety summary | Call sites and dependent summaries |
| LIR or inline body | Owning part and parts embedding it |
| Source locations | Editor ranges, debug data and panic traces |

Key a generic instance by its declaration, arguments and relevant
environment. Record unsuccessful lookups too. Adding `Player.update` can
change a previously false `@has_method`. Adding `@on_copy` can change
ownership decisions without changing a field. Track hooks, reflection,
array lengths, `=>` bodies used at compile time and build conditions.

Share syntax across Waffle projects where inputs agree. Check namespace
mounts, usings, target, features, mode, embedded bytes and observed
`@builtin.Build` values before sharing semantic results. Fall back to
broader invalidation whenever a dependency cannot be established.

**Exit** when editing a literal in one ordinary function rechecks that
body and leaves unrelated callers alone, while adding a previously absent
hook or member rechecks every affected instance.

## Phase 4. Preserve safety across edits

Port the clean ownership and safety passes first. Compare against Rust
before allowing reuse. Keep local moves, copies, drops, reference sources
and exclusive loans tied to the checked body and its dependencies.

Cache what each function can change, retain, return by reference or
access through globals and callbacks. Include indirect call targets and
thread starts. Follow [stays](../crates/lilac-typeck/src/stays.rs) and
the [fixed-point solver](../crates/lilac-typeck/src/fixpoint.rs).

Use the existing [callback cases](../crates/lilac-cli/tests/stays.rs#L207)
as an incremental test. Keep `NUMBERS.for_each(ref drain)` unchanged.
Change `drain` from clearing `OTHERS` to clearing `NUMBERS`. Its signature
is unchanged. Its effects now invalidate the caller's borrow. Recheck the
call site and report `E099`. Undo the edit and require the error to clear.
Even when the caller's own outward effects stay the same, its local use
of the changed callee still needs validation.

Rebuild the call graph and its strongly connected components initially.
Solve affected recursive groups together from the initial facts,
particularly when an edge disappears or a group splits. Propagate only
changed results. Keep a full [global race check](../crates/lilac-typeck/src/races.rs)
over cached facts until incremental propagation agrees on changes to
entry points, aliases, address-taken functions and thread reachability.

**Exit** when clean and incremental results agree on `E080`, `E099`,
`E100`, `E101` and `E103`, including edits that remove errors.

## Phase 5. Run independent work in parallel

Use one persistent [Standard.Threads.ThreadPool](../lib/Standard/Threads/pool.lilac)
for front-end work. Budget concurrency across checking and LLVM. Compare
one, two, four and eight workers before increasing the limit. The
[Rust implementation](../crates/lilac-span/src/parallel.rs) found memory
contention beyond eight on its test machine.

1. Freeze the available declarations, signatures, hook indexes and types.
2. Distribute ready function instances. Batch small jobs. Give each job
   its own output slot and each worker private scratch storage. Use
   `Threads.parallel(ref jobs).for_each_on` for independent batches.
3. Merge new structural types and generic requests in a stable order.
   Remap temporary IDs and deduplicate requests. Queue work waiting on
   layouts or constants again once its prerequisites are available.
4. Schedule independent recursive groups as their dependencies finish.
   Detect dependency cycles explicitly. Workers must never all wait for
   queued work that only they can run.

Keep diagnostics in source order and base recursion limits on logical
instantiation chains. Test deeply nested valid and broken input. Rust
reserves 64 MiB stacks for recursive compiler walks. Standard defaults to
8 MiB on 64-bit hosts. Measure stack use and move deep walks to explicit
work lists or provide appropriately sized workers.

**Exit** when varying worker counts and task order preserves diagnostics,
instantiation decisions and generated output. Keep a serial path for tiny
edits and measure the point at which parallel work pays off.

## Phase 6. Serve the editor progressively

Parse immediately. Prioritise requested completion, hover and navigation
over background work. Publish the current revision's results as each
stage finishes. Keep the full project check running after local answers
arrive. Debounce expensive background work independently.

| Ready information | Editor can provide |
|---|---|
| Text and syntax | Positions, folding and syntax diagnostics |
| Declarations | Symbols, imports and definitions |
| Local types | Members, hover and parameter information |
| Ownership | Copy and move findings, borrowing errors |
| Cross-function analysis | Callback and thread diagnostics |
| Lowering and reachability | Live errors and requested IR |

Index uses and copy findings by function and file. Retain intermediate IR
only on demand. Cancel superseded jobs between batches. Publish only for
the matching revision. A finished query from an older job may be reused
after validating its inputs. Never publish a cancelled check as success.

**Exit** when typing `player.` in Waffle gives useful members during an
unrelated project error, rapid edits never restore stale diagnostics,
and idle diagnostics agree with the complete check across build arms.

## Phase 7. Generate and link programs

Port lowering and the LIR runtime. Preserve extern and platform checks,
pruning, live `E031` and `E078` checks, stack traces and verification.
Use a versioned LIR handoff to the Rust LLVM backend initially. Include
target settings, symbols, debug metadata and all other backend inputs.
Reject incompatible or malformed data. Test round trips before relying
on this boundary for bootstrap.

Keep [stable debug partitions](../crates/lilac-codegen-llvm/src/parts.rs)
and track inline definitions imported by each part. Measure object churn
from source mapping separately. Stage 22.3 recorded one rewritten object
out of 64 for a string edit, 20 for a new `List` instance and 51 for a
line added atop `list.lilac`. Investigate separating debug and trace data
where the format allows. Always verify debugger locations and panic lines.
Measure link time before increasing part count.

**Exit** when programs built through the new front end agree with Rust
on the run suite, Waffle and The Lost Grammar, with correct debug locations
and no measured release performance regression beyond benchmark noise.

## Phase 8. Bootstrap and switch over

1. Pin a known Rust compiler and toolchain as stage 0. Build the Lilac
   compiler with it to produce stage 1.
2. Build the same Lilac sources with stage 1 to produce stage 2. Repeat
   with stage 2 to produce stage 3.
3. Compare stages 2 and 3 under identical settings. Compare verified LIR
   and executable behaviour. Investigate byte differences and document
   any unavoidable platform metadata separately.
4. Run the compiler, Standard, editor, cross-target and application suites
   with the bootstrapped compiler. Document clean bootstrap and recovery
   from a known release before changing the default.

Record the remaining Rust backend dependency explicitly. Retiring that
bridge is a separate milestone. Keep standalone builds working. Consider
sharing a process between watch and the LSP only after measuring the
benefit and proving isolation of saved and unsaved revisions.

## Correctness gate throughout

Extend the [rebuild tests](../crates/lilac-cli/tests/rebuild.rs). Replay
each edit against a clean Rust build, a clean Lilac build and a warm Lilac
workspace as the corresponding phases become available. Compare accepted
and rejected programs, diagnostic codes, order and ranges, types, ownership
decisions, constants, reachable functions, normalised LIR and behaviour.

Include edits to fields, hooks, closures, generic predicates, recursion,
function pointers, thread starts, library mappings and embedded files.
Delete, rename, undo, break and repair code. Cancel at different stages,
vary worker scheduling, corrupt cached artifacts and restart cold.
Save failing seeds and minimise them into regression tests.

When reuse is uncertain, run the clean path. A fast result that accepts
an unsafe edit blocks the switch to self-hosting.
