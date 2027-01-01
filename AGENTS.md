# AGENTS.md

## LLVM toolchain (M5b)

- **LLVM 18.1.8 dev tree is required** at `C:\Users\joshu\llvm-18.1.8`
  (`bin\llvm-config.exe`, `include\llvm`, component `.lib`s, `clang.exe`).
- `LLVM_SYS_181_PREFIX` is set to that path in `.cargo/config.toml` (which is
  gitignored) so cargo finds LLVM from any shell. Do not duplicate it in
  per-shell environment scripts.
- The official release omits `libxml2s.lib`. A link-time stub was placed at
  `C:\Users\joshu\llvm-18.1.8\lib\libxml2s.lib`. **Do not remove it** or
  `llvm-sys`/`inkwell` linking breaks.
- On macOS the LLVM tree is Homebrew's `llvm@18` (`LLVM_SYS_181_PREFIX =
  "/opt/homebrew/opt/llvm@18"`), and `zstd` must be installed for its
  `libzstd.a`. `lilac-codegen-llvm/build.rs` links LLVM there instead of
  `llvm-sys` (`no-llvm-linking`, macOS only): every archive, `libzstd.a`
  included, from a folder of its own, so `lilac` loads nothing outside
  `/usr/lib` (`llvm-sys` linked Homebrew's `libzstd.dylib`, and its search
  path let Apple's linker bind `libSystem`'s `libunwind` re-export to
  LLVM's). Homebrew's `lld` loads `@rpath/libLLVM.dylib`, so it runs only
  from its own place: the run tests' sysroot symlinks it on Unix, and
  `scripts/package.sh` builds a static one (`scripts/build-lld.sh`,
  `scripts/lld/main.cpp`, every flavor). Both scripts refuse a binary that
  loads a library outside `/usr/lib`.
- **`inkwell` is confined to `lilac-codegen-llvm`.** No other crate may depend
  on `inkwell`, `llvm-sys`, or link LLVM. The
  workspace denies `unsafe_code`, every other crate has
  `#![forbid(unsafe_code)]`, and `lilac-codegen-llvm` allows it in one
  module, `address.rs` (one function: a `getelementptr`), and `lilac-alloc`,
  `lilac-c-api` and `lilac-interrupt` (Ctrl+C on Windows while `lilac profile` waits), which are one file each; `crates/lilac-cli/tests/unsafe_code.rs` checks all of that.
- **`lilac-alloc` is the compiler's memory allocator** (`lilac` and `lilac-lsp` name it
  as `#[global_allocator]`): size classes up to 1 KiB, two batches of free blocks a
  thread, a store all share; the rest is the system's. Nothing in it may allocate
  or panic, so no `std` lock: macOS' allocates when first locked. The library for other programs (`lilac-c-api`) doesn't use it: it would take a fifth
  less processor time there, but gives nothing back when a workspace closes. A mistake there breaks the compiler anywhere, so every change needs its tests,
  in debug and release. To see whether one is to blame, take the two statics out.

## Runtime and symbols

- The builtin runtime (byte buffers, `@load_u8`/`@store_u8`, format-args
  tables, the entry stub `.lilac.start` and the panic handler) is written
  once as ordinary LIR in `lilac-ir::runtime` and shared by all backends. It
  makes no OS call: the compiler has no OS layer. Backends hand-write only
  the leaf intrinsics (`@ptr_add`, `@memcpy`, `@memmove`, `@memset`,
  `@memcmp`, `@lilac_abort`, `@trace_head` and `@panic_depth`: thread-local slots,
  `@spin_hint`: x86 `pause`, aarch64 `yield`, else nothing, `@unlikely`,
  which is no code but the weights of the branch to its block
  (`Lower::weigh`), and
  `@image_header`, the ELF header's address). An intrinsic is an operation
  processors have, never one system's (SPEC.md §3). `IR_SPEC.md`, "What a backend writes itself",
  lists every hand-written routine with the test that pins it. Write no
  new float or memory routine as LLVM text: it goes in
  `lilac_ir::runtime` as LIR, where any backend gets it.
- Instruction builtins (lowering's `leaf_of`, to a `lilac_ir::Leaf`, the
  enum `LirCallee::Builtin` holds, with its signature, `Leaf::sig`): `@memcpy`/
  `@memmove`/`@memset`/`@spin_hint` call their leaf, `@ptr_add`
  is a `getelementptr i8` in place (wrapping, not `inbounds`), `@trap` calls
  `@lilac_abort` then ends the block `unreachable`, and `@ptr_to_address`/
  `@address_to_ptr` lower inline to `bitcast`s. `@align_of` is a constant like `@size_of`. Reachable
  `@fbit128` arithmetic, negation or ordering, which no target has
  instructions for and nothing links the routines of, is `E078`, checked
  after DCE like `E031` (`check_live_wide_floats`).
- Floats (`lilac-codegen-llvm/src/float.rs`): `f.mod` calls the
  backend's own exact remainder (`.lilac.fmod.32`/`.64`, internal IR
  text after musl; `@fbit16` goes through the 32-bit one), never `fmod`,
  so it links without a libm in every mode. Native x86-64 also defines
  the half conversions LLVM calls (`__extendhfsf2`, `__truncsfhf2`).
  `crates/lilac-cli/tests/numeric_link.rs` cross-links every numeric
  intrinsic for the six native targets, so a new one cannot leak a
  libcall: add new intrinsics to its program.
- Numeric operations (math plan phase 1; `lilac-codegen-llvm/src/lower/math.rs`):
  `LirInst::Unary`, `LirInst::MulAdd`, the new `ArithOp`s and the
  number `ConvertOp`s. Integer ones are LLVM intrinsics; float ones are
  aarch64 instructions, elsewhere internal IR-text routines (never C's
  `floor`/`fma`/`fmin`), and `@fbit16` runs at 32 bits (the fused
  multiply-add rounds to odd so it rounds once). Halves convert through
  32 bits, never `__truncdfhf2`. The constant evaluator folds them with
  `lilac-float`'s exact operations (`ops.rs`), never to a NaN, so a
  global may be a float constant (`globals.rs` encodes its bits).
  `crates/lilac-cli/tests/numeric_differential.rs` runs each one on
  generated inputs, debug and release, against Rust's results bit for
  bit: add new operations to it. `Lower::features` (from `build.cpu`) lets
  the fused multiply-add and the roundings be instructions on x86; the test
  runs with `--cpu=native` too.
- Vectors (`@vector(T, N)`, `TypeKind::Vector`, `LirTy::Vector`, spelled
  `<N x #t>`; SPEC §1, `docs/roadmap-done.md` stage 16): a scalar to LIR
  (`LirTy::is_scalar`: a register holds one), but compared as bytes
  (`compares_as_one`). `lilac_ty::lane_bytes` and `is_vector_length` say
  which there are (`E107`, `lilac-typeck/src/vectors.rs`), and
  `Target::vector_align` how C aligns them. A lane operation is the scalar's
  name with `WxN` (`Intrinsic::Lanes`, `lilac-hir/src/intrinsics/vectors.rs`);
  those only vectors have are `Intrinsic::Vector*`; the conversions are the
  scalars' own, where a vector is expected (`check_vector_convert`). All
  become the one instruction `LirInst::Vector` (`lilac-ir/src/vectors.rs`:
  `VectorOp`, its printing and its types). In LLVM
  (`lower/vectors.rs`) one that LLVM would make a call of the C library
  (`llvm.fma`, `llvm.floor`) runs lane by lane through the scalar's way
  unless `Lower::features` has the instruction. None crosses to C by value.
  `crates/lilac-cli/tests/vectors.rs` compares every operation with the
  scalar one on generated inputs and links them for the six targets: add new
  ones there.
- Threads: a thread starts in a C function, `Standard.Os`'s
  `thread_start` (an `export`, symbol `lilac_thread_start`), which runs the
  start block's `entry(argument)`; `CreateThread`, `pthread_create` and
  `Os.Linux.clone_thread` (an `assembly function` per processor, whose
  child calls the entry) get its address. Its `thread_local` memory on
  Linux is `@thread_local_size` and `@thread_local_setup`, LIR in
  `lilac_ir::runtime::thread_locals`: it reads `PT_TLS` from the program's
  own ELF header (the leaf `@image_header`, the linker's `__ehdr_start`)
  and lays the block out as the processor's ABI says (variant II on
  x86-64, I on aarch64). Where the system does that (Windows, macOS) the
  size is 0. It may use no thread-local, a panic included.
  The trace head is `thread_local` on Windows, Linux (local-exec) and
  macOS, so a native Linux `.lilac.native_main` first calls
  `.lilac.main_tls` (`lilac-codegen-llvm/src/threads.rs`: the main
  thread's block, by the same function, which `lilac_ir::entry_roots`
  keeps from DCE, unless a loader set the thread pointer), native Windows
  defines `_tls_used`/`_tls_index`, and macOS links `__tlv_bootstrap`.
- Aggregates live in memory: a LIR register holds a scalar only
  (`LirTy::is_scalar`; the verifier rejects an aggregate one), so an
  structure, array or builtin layout moves place to place. `copy` of one is a
  `memcpy` and `zero` a `memset` of the layout's size at its alignment;
  `copy ref %p -> %dst` (`LirInst::CopyDeref`) copies what a `ref` place
  points to (`FnState::read_place`/`read_into`); aggregate `==` is
  `@memcmp` of the two places against zero (the C `memcmp`; native mode
  defines it). In LLVM an aggregate is `[size x i8]` with the layout's
  alignment, a field is the base plus its offset (`Lower::offset_ptr`, a
  `getelementptr inbounds i8`), and
  every scalar load and store carries its alignment, so the IR's layout
  (`lilac-layout`) is the only one and LLVM has no struct types. A data
  `const` is a `ref #bit8`; string literals fill a `#byte_buffer` place
  (`lilac_ir::runtime::fill_byte_buffer`).
- `release-unsafe` (`OptimizeMode::has_runtime_checks`, `@builtin.Build.runtime_checks`):
  `@check_failed(message)` is `@panic` for a caller's mistake, and lowering ends its
  block `unreachable` there (`Lower::checks`, with `fail_check` for the compiler's own:
  `@array_at`, division, `@from_tag`, format pieces). In `Standard` a panic is a
  `@check_failed` when only a mistake in the program leads to it; no memory left, a
  system's refusal and `get_or_panic` stay `@panic`s, and overflow is
  `overflow_checks`'. State kept only for a check is under `runtime_checks`
  (`Shared`'s borrows). Its tests use `expect_check_failed`.
- F-strings (`lilac-typeck/src/formats.rs`): `@format_args(W)` is
  `TypeKind::FormatArgs { writer }`; `W` comes from the expected type
  (`fstring_writer`: an `@format_args(W)`, else the `W` of its one
  `@conversion` from a format, `E043`/`E073` otherwise), and each hole
  binds the exact `@format(ref T, ref W)` hook (`E071`, `E022` for a bad
  shape). In an `@format_args(W)` slot a string literal or one value is a
  format (`format_slot`). A format lives only in locals and parameters
  (`E072`: `format_place`, `format_store`), and a new local's temporary
  holes are extended into hidden locals (`extend_holes`). Typeck emits
  `HirExprKind::Format`; lowering emits a template (`LirModule::formats`,
  `LirFormat`, printed `!fmt0: format "a" {@f} "b"`) and `format !fmt0
  (&h) -> %d` (`LirInst::Format`), which fills a `#format_args` place
  (template, hole-address array). A template is a constant in
  `format_template_layout` (the hole count, then `#.lilac.format_part`s).
  The consumers `@format_args_holes`/`_piece`/`_hole` call the
  always-inline runtime readers, built per target by
  `build_runtime(&Target)`, after lowering's bounds check
  (`lower_format_consumer`). The verifier checks each formatter is
  place-ABI `ref #T, ref #W` with no outs and each hole register is its
  `ref #T`; DCE keeps a template a live `format` names and treats its
  formatters as taken addresses. `Standard`'s writer is the library
  structure `Formatter` (`lib/Standard/format.lilac`; `Format` is its
  alias): `Io.print*` and `Runtime`'s `@compiler_print` take a `Format`,
  so the compiler still names no formatter.
- Scoped structures (`docs/views-plan.md`): `Name: scoped structure { … }`
  (`ItemKind::Object::scoped`, `Def::is_scoped`; `scoped` is contextual,
  only before `structure`) is a view, confined like a format by `E072`
  (`formats.rs`: `is_scoped`, `scoped_place`, `no_scoped_slots`,
  `scoped_store`, `Requirement::ScopedPlace`): locals, parameters, outs
  and a scoped structure's fields hold one; an ordinary field, payload,
  array element, global or constant does not, and it is never stored
  through a `ref` or `@write` (a field assigned through `self` is fine).
  One a generic's argument puts there is reported once, where the generic
  is named ("`List` cannot hold `Writer`, a scoped value":
  `Checker::scoped_failure`, `no_scoped_slots`), not in the library.
  A scoped structure's fields may hold formats too (`no_scoped_slots`),
  so `Standard.Terminal`'s `Styled` keeps its text as a `Format`; a
  format may still not be an out, but a scoped structure holding one may.
  A new local's by-value scoped value has its formats' temporary holes
  extended like a format's (`extend_holes`, through call arguments and
  structure fields of scoped type, which moves those holes' evaluation
  before the call's other arguments), and so is a temporary the value
  borrows by `ref` (`extend_borrowed`, `extend_place`: `make_list().view()`
  keeps the list; `extend_call` for guards, capture `if`s and several
  locals); assigned it is `E072`
  (`has_temporary_hole`, `borrows_temporary`; a scoped temporary counts when it has
  something to drop, `is_mere_view`). One in an arm of a value `if` or
  `match` makes the choice a statement before the local, which sets hidden locals
  that begin as `Unset` (`extend_choice`, `choose`). Anywhere else an arm's
  temporaries drop at its end, but those its value points into: the ownership pass says
  through how many arms each lasts (`HirExpr::lasts`, `places/lasting.rs`), **by the
  same rule that the errors go by** (`handed_back`), so nothing lasts that borrows a
  capture. Lowering hands them on to the scope around with a flag each
  (`Temp`, `outlive`, `drop_temps`). `tests/language`'s `arm_temporaries` is the table of
  cases: add new ones there. A
  reference (`ref make().get(0)`) is the same: a new local, a capture and a
  place that is read and written (`make().get(0) += 1`, `bind_call_refs`, a
  block of its own by `push_statement`) keep the temporary, and one set into
  anything else is `E072` (`lasting_reference`), unless the temporary is a
  handle. The ownership pass tracks what each
  by-value scoped local and each typed reference (local, out, capture)
  points into (`Pass::points`, `Flow::sources`, `Pass::sources`, `reach`:
  `ref x` of an owned local, what a local already holds, a format's holes'
  sources, and a call's `handed_back` arguments: a method's receiver, by
  `Checker::hands_back_self`, else every `ref` and scoped one), merged as a
  union. A parameter starts with `Pass::given`, a stand-in for what it points
  at, which `check_out` reads to hold a method to its receiver and
  `keep_owned` drops elsewhere. An `unsafe ref` field, a cast through an
  opaque `ref` and a global give none.
  `crates/lilac-cli/tests/references.rs` is the table of cases. `E080`
  (`store_sources`, `hold`, `check_stale`): one with a source set into
  an out or stored through a `ref`, set into a scoped local its source
  drops before (`drops_before`: an inner scope, or later in the same
  one), or used after a source moved (`invalidate` in `move_path` marks
  it `Flow::stale`). A drop that runs a scoped type's `@on_drop` is a use
  (`drop_reads`, `check_stale_drop`; `check_old_drop` for an assignment).
  What a call stores in a scoped value it gets by `ref` is `stays.rs`'s
  (below).
- Atomics (`Intrinsic::Atomic(AtomicOp, Ordering, IntWidth)`,
  `Intrinsic::Fence`): the ordering is in the name and an invalid one is no
  intrinsic. They lower to the LIR instructions `AtomicLoad`/`AtomicStore`/
  `AtomicRmw`/`CmpXchg`/`Fence` (the verifier checks types and orderings)
  and to LLVM atomics aligned to their width.
- Arrays (`TypeKind::Array`, `LirTy::Array`, spelled `[N x #t]`): the
  element is by value (`E087`). One with hooks makes the array copy, drop and
  compare element by element, in glue like a structure's
  (`lilac-lower/src/elements.rs`, `for_each_element`); `slot_types` lists the
  element, in typeck and in lowering, which is all the ownership rules need.
  `@array(T, N) {}` is a zeroed `Struct` with no fields, `E089` for an element
  with hooks; `@uninitialized()` (`Intrinsic::Uninitialized`, a place nothing
  is written to) is how `Array.from` makes one. `N` is a
  literal or any constant expression of one integer
  (`lilac-typeck/src/lengths.rs`, `Checker::array_length`, memoized by the
  expression's span; `E093`): a type needs it before the program's
  constants and functions are checked, so `check_used` checks what it
  reaches on demand (`Lengths::checking` is the stack that finds a cycle),
  with `type_stack` set aside. It may call hooks, so `collect_hooks` takes
  hooks and aliases over a type with such a length after every other one
  (`computed_length_types`, by name, from the syntax).
  `@array_at` lowers to an unsigned bounds check that panics (saying the
  index with `HirProgram::index_format`, the `@format` of a `@bit_native`
  into the panic's writer, where there is one), then, in
  the in-bounds block only (the array and index cross the check in
  places, since a register lives in its block), the
  `elem.addr` instruction (LLVM: the index times the element size through
  `Lower::offset_ptr`);
  `@array_len` folds in typeck.
- A `match` value over a `@bit_native` whose arms are the constants for 0,
  1, 2, … (four or more) lowers to a table (`lilac-lower/src/tables.rs`,
  `!.lilac.table.N`; its texts are `AddressTarget::Data`), which is how
  `@test_name` and `@layout_path` are one read.
- Memory builtins (`Intrinsic::is_memory`, checked in
  `lilac-typeck/src/memory.rs`): `@move(place)` becomes
  `HirExprKind::Move`, `@needs_drop(T)` folds to a `@bit8` literal
  (`Checker::needs_drop`), and `@write`/`@read`/`@drop` take a `ref` to a
  known type (`E010` for `ref unknown`). Lowering treats `@write(p, v)` as
  an assignment to `*p` with `HirOld::Empty`, `@read(p)` as a move out of
  `*p`, and `@drop(p)` as the drop routine on `*p`. `@discard(x)` (`E066`:
  an owned structure, in a function of its type, `Env::owner`) lowers to
  nothing; the ownership pass gives it its meaning.
- Thread safety (`lilac-typeck/src/threads.rs`, SPEC "Threads and
  sharing", `docs/threads-plan.md` phase 2): `@is_sendable(T)` and
  `@is_shareable(T)` fold like the reflection tests;
  `@require_sendable`/`@require_shareable` (`Intrinsic::is_requirement`)
  are `E100` through `emit_requirement` (`Requirement::Threads`) and
  lower to nothing. `Checker::value_is` decides by structure from
  `out.layouts` (a reference in an ordinary type is an `unsafe ref`; in a
  scoped one the field's syntax says, `holds_unsafe`), memoized in
  `Checker::threads` unless the answer hangs on a type still being
  decided (`depends_on`) or on an assumption. A type's `@sendable` and
  `@shareable` hooks are read from their syntax (`condition_holds`, each
  test through `check_reflect` in the type's environment), so they never
  enter the hook table (`add_hook` returns early); `check_thread_hook`
  checks their shape. `blocker` finds the part in the way and quotes the
  hook's `///`: the compiler names no library type. In `Standard`,
  `Memory`, `Box`, `Shared`, `Weak`, `Allocator`, the arenas and
  `GeneralAllocator` declare theirs, and the rest follows by structure.
  The sync types' changing methods take `self: readonly` and change
  their words through a private `cell()` (a cast through `ref unknown`).
  `Shared[T]` asks `T` for the constant `IS_SYNCHRONIZED`: its access hooks
  see no plain write, so they are no lock.
- Exclusive values (`lilac-typeck/src/places/loans.rs`, SPEC "Threads and
  sharing", `E101`): an `exclusive scoped structure` (`ItemKind::Object::exclusive`,
  `Def::is_exclusive`), or a scoped one that holds one
  (`Checker::note_exclusive` when the type
  is laid out) has what it borrows to itself while a value of it lives.
  `Flow::loans` keeps, per local that may hold an address, the places it
  may point into, field by field and through `ref` locals and parameters
  (`loans::root`), each with whether it may change them; unlike
  `Flow::sources`, which only `E080` reads. Every use of a place says how
  (`Access`, passed down in `Pass::access`) and goes to `Pass::touch`. One
  with no local yet is in `Pass::pending` for the rest of its call. One reached
  through a reference is found by `Pass::keepers`, and what it is given
  is in `Flow::behind`. All of
  it is off in a body with no exclusive value (`Pass::lends`).
  `crates/lilac-cli/tests/loans.rs` is the table of cases: add new ones
  there.
- Globals across threads (`lilac-typeck/src/races.rs`, SPEC "Threads and
  sharing", `docs/thread-globals-plan.md`, `E103`): `Checker::check_races`
  runs last, over a program with no error whose constants are known
  (`HirExpr::known` leaves out arms), from `@entry`, `@test_entry`,
  `@connect` or a library's exports. `races/values.rs` follows function
  values to the functions they may be (a field is one place for all values
  of its type; one that nothing is seen to reach is every function taken
  with its type). `races/walk.rs` lists what each body does in order
  (`Event`: uses, changes, calls, starts, each with what may have started a
  thread before it), over `Summary`s to a fixed point. A `Root` is whose
  memory a reference changes (`Of`); `seen_as` keeps one erased for a table
  apart from targets of other types, and an address is its owner's, by the
  owner's `@on_drop`. A change through a `readonly` is none, which is how
  locks and atomics pass with no type named. `@starts_thread`
  (`Intrinsic::StartsThread`, lowers to nothing) says what a thread runs. The
  way out is `ref g as ref unknown`. `places/loans.rs` has globals as paths
  (`loans::global_of`) for `E101`, and notes the calls made while one is lent
  (`Checker::lent`), which `races.rs` checks (`broken_loans`).
  `crates/lilac-cli/tests/globals.rs` is the table of cases: add new ones
  there. `lilac check` runs it over each other build that picks an arm of
  the project's own too (`lilac_typeck::check_globals`).
- Deadlocks (`Os/deadlock.lilac`): in Debug, `Os.wait_on_address` with no
  time limit and `Os.join` count the thread as waiting, and a waiter looks
  four times a second: all live threads waiting and no wait begun or ended
  for two seconds is a panic. Only where `CAN_CHECK`: the only `export`s in
  the program are `Standard`'s two (`thread_start` and `lilac profile`'s; `@builtin.Build.export_count`, counted
  over every arm by the driver), since a foreign thread could end a wait;
  loading a library turns it off (`expect_outside_threads`).
- `Sync.Channel` (`channel.lilac`): a `Shared` state of one `Mutex`ed
  queue (`ChannelItems`, a ring over `Memory`, so `T` may only move),
  counts of the ends (kept by their `@on_copy`/`@on_drop`) and of the
  sleepers, and a `Condvar` each for an item and for room. Items never drop
  with the lock held: one may hold an end of the channel.
  `crates/lilac-cli/tests/channel_model.rs` models the protocol over every
  interleaving; change both together. `Once` and `Lazy` are a `RawMutex`
  and an acquire/release flag. The integer atomics are generated by
  `scripts/numeric_types.pl` (`atomic_file`).
- `examples/assets` (roadmap 9.8, `tests/assets_example.rs`) is the
  engine-shaped proof of the thread tools: workers with an arena each, a
  channel each way, a lock-free table on the main thread.
- `Standard.Simd`: the vector types and their masks, each a structure over one
  `@vector`, are written by `python scripts/simd_types.py lib/Standard/Simd`
  (all but `wide.lilac`, and `functions.lilac` with its polynomials,
  `function_tables.lilac`, which `gen_quick.py` writes): change the script and
  rerun it. The elementary functions of the `Float32` vectors work in
  `Float64x4`s, and a lane in doubt goes to the `Float32` function: run
  `bench/simd every` after changing them (every `Float32` there is). `vectors.rs` checks
  that the files are its output; `tests/standard/src/Simd` has the tests.
- `Standard.Math` (`docs/math-types-plan.md`): every file that says so (vectors, matrices, `rect`, `rectint`, `bounds3d`) is written by
  `python scripts/math_types.py lib/Standard/Math`: change the script and rerun it
  (`vectors.rs` checks). What is measured goes through `Float64` (`exact_length`), so no
  square overflows. `tests/standard/src/Math` has the tests, `bench/math-types` the times.
- `Standard.Threads` (`docs/threads-plan.md` phase 3): `Thread[T]` and
  `ThreadGroup[T]` own their jobs; `ScopedThread[T]` and
  `ScopedThreadGroup[T]` are exclusive scoped structures whose jobs may
  borrow. All go through `job.lilac` (private): one block per thread
  holding a `JobBlock` (state, `Os.Thread`, allocator) and the job after
  it, addressed as bits, since no structure may hold a scoped job; it is
  put there by `@write(address as ref unknown, job)`
  (`Checker::check_untyped_write`). `detach` puts the block in
  `detached_blocks`, the thread drops its own job, and `join_finished`
  (in every `start` and `detach`, and `@disconnect`) joins the finished
  ones, since a thread cannot free its own stack.
- `Threads.ThreadPool` and `Threads.parallel` (`pool.lilac`): a pool is a
  `Shared` queue of tasks (a function and an address) and a `ThreadGroup` of
  workers. `parallel(ref list)` is an exclusive scoped value, so `E101` keeps
  the work off the list. `share_out` puts a `PoolRegion` in its own frame,
  adds a task for each helper, works itself, then takes back the tasks nobody
  has begun and waits for the rest. Taking them back is what lets work on a
  pool share out more on the same pool without waiting for itself.
- Contained threads (`Threads/contained.lilac`, `docs/self-host-plan.md`): a panic's hooks
  (`Runtime`) write into a report and end the thread (`Os.exit_thread`), with no part of the
  compiler in it. `lib/Standard/contained.lilac` (all `private` to `Standard`, so every namespace in it
  reaches it) has each such thread's `ThreadRecord`, on its own stack: what it holds
  (`hold`, `let_go`, with what happens to that when the thread ends) and its `ThreadPhase`.
  `is_containing()` is one read of a global, and all that a lock or an allocation costs in a
  program with none. `kin.lilac` is the tree of threads: each waits for those it started before
  its stack goes, and `end_if_asked` ends one that was asked to stop. **So any lock or
  allocation in `Standard` may end a contained thread** where it holds no lock, and any wait
  where it does: what a thread took over is noted (`hold`) or handed on before the next one, and nothing others
  depend on is counted in a local across one
  (`PoolRegion.not_queued`). A lock nobody may panic under is taken by `lock_briefly`.
  `own_memory.lilac` is the memory that goes whole. Change `RawMutex`, `Condvar` or `RwLock` together with
  `lock_models.rs`, and run `tests/contained` (`contained.rs`) some twenty times after a change.
- Taking apart and making values of any type (SPEC "Any type at all", `docs/saving-plan.md`): `@field[T]`, `@variant`,
  `@read_field[T]` and `@read_variant[T]` in a type's body are `DefKind::Func`s like `@from_values`
  (`lilac_resolve::is_body_function`), found by `Checker::body_function`, their shapes checked by `check_body_function`
  (`fields.rs`). `@fields` takes an exact `@field` hook first, then the visitor's `@field[T]`, and makes a `match` of an
  either. `@build(T, source)` (`build.rs`) is a call of the generated `@builtin.build[T, S, E]`, whose body per instance
  is `build_body`'s: `read_field`s, each passing its failure on, then the literal. So ownership and failures are the ordinary rules.
  `@type_doc`, `@field_doc` and `@variant_doc` (`docs.rs`) give the `///` texts, so **a comment is part of a program that reads one**: `Checker::reads_docs` says so, and only then
  `outline::declares_the_same` compares them. A field's number is its place among those that `@fields` walks from there.
  What is private is judged where `@build` stands, not in that body. `HirProgram::field_calls` says which of these calls is for which
  field, and an `E031` names it (`dce::fields_behind`). A member test that is known true rules out the code where it would have to be
  false (`Assumption::never`), and `@fields` and `@build` in ruled out code of an instance do nothing (`Checker::is_left_out`).
- `Standard.Saving` (`docs/saving-plan.md`): `Saver` and `Loader` are handles over a format's table, as `Io.Writer` is.
  `value[T]` takes a type's `save`/`load` methods, else its fields if it sees all, else is a `@compile_error`. A type whose methods write
  one value says so with `WRITES_ONE_VALUE`; `may_be_none` is for one that could look like an empty `Optional`. The formats are
  `Json/saving.lilac` and `Bytes/saving.lilac`: in bytes each type's fields are written with its first value (`KnownTypes`),
  the loader learns them in the same order, and the first-time paths are functions of their own, called behind `@unlikely()`.
  `Archive` is the third, for what is kept: the shapes of all values stand in front, learned while they were written (`Slot`s; a slot whose
  values turn out to be of several kinds has all written once more), and its loader goes by them, not by the types it is asked for. **Every
  value there takes a byte at least**: that is what keeps passing over one linear in the bytes. What it makes of a changed type is what
  JSON makes of it (`Saving/archive.lilac` in `tests/standard` compares them), and `first.archive` there has to stay readable.
  A failure is `false` in the tables and a `LoadError` in the handles. The integers' methods come from `numeric_types.pl`.
- `Standard.CommandLine` (`docs/command-line-plan.md`): only `read_options.lilac`, `commands.lilac`'s `commands_of` and `option_shape.lilac` know types; they tell an
  `OptionTable` of each field, and all rules are in ordinary functions over that (`typed_options.lilac`, `help_text.lilac`). A type's `option_shape` and `from_option`, which
  `Optional`, `List`, `String` and `Bool` have, come before its `parse`. **Texts are compared by bytes there** (`is_same`), since `==` brings Unicode's tables, 40 KB, into every program with options.
  A mistake in `UNNAMED` or `LETTERS` panics at every start (`name_options`), whatever was typed: the constant evaluator can't read a text.
- `Standard.Profiling` (`docs/profiling-plan.md`, `docs/profile-format.md`): a thread claims a
  `ThreadLog` with its outermost part (`has_log`) and lets it go with that one, so nothing
  is left of a thread that ends; a contained one that panics lets it go by `leave_log`. **Whoever writes to it is between
  `begin_use` and `end_use`**: a part's name is put together in there, by hooks that may wait, measure or count, which use the same log.
  What the recorder reads for itself is behind a `Quiet`, or it is a wait of the program's (on Linux a thread's name is a file). A
  record is 16 bytes, published by `Block.used`, and a full block goes behind `recorder_lock`, taken by
  `lock_briefly`: nothing there may panic or allocate, so memory is pages. Each block restates the
  open parts (`restate_open`), so any may be given up. A `Snapshot` keeps blocks from being
  used again while it is read, and **what is after its `now` doesn't count**: a thread moves between
  logs, so without that a part's end may be missing. There is one clock scale for all
  records (`TickScale`); one for each block puts parts out of the ones around them. A name's number
  is found by its literal's address, forgotten when a library went (`Os.libraries_gone`).
  Times alone don't say which part lies in which: a Mac's clock ticks every 42 ns, so a part may begin and end where the one before it
  ended. A thread's parts keep the depth and the order that the records have (`TimelinePart.order`).
  All that a `Snapshot` reads together (blocks, logs, threads, counts) is read under one hold of `recorder_lock`: a thread may begin between two.
  What it reads has its number (`Block.look`) and stays. Other full blocks are used again meanwhile, or quick threads fill gigabytes while one looks, and the next look takes longer still.
  The calls and files of samples are read after it: these only grow, and each is there before a sample names it.
  `RecordKind`'s numbers are in files. `bench/profiling` has the costs: under 2 ns off, under 50 on.
- Samples of where threads are (33.3; `Profiling/sampler.lilac`, `follow_calls.lilac`, `call_tree.lilac`, `known_code.lilac`,
  and below them `Os/other_thread*.lilac`, `code_file.lilac` and `look_lock.lilac`). **A stopped thread may hold
  any lock there is**, so between stopping one and letting it go (`Os.copy_thread`) there are only system calls and
  copying: no lock, no memory, no other function of the system's, nothing that may panic. Calls are followed afterwards, on the copy, where every address is
  looked up in it or read by `Os.read_memory`, which fails where a plain read would crash. Windows x86-64: by each
  function's own table (`leave_function`; a function that is ending is known by its instructions), without `RtlVirtualUnwind`,
  which takes locks. Elsewhere by frame pointers, which `build.frame-pointers` keeps
  (`native::keep_frame_pointers`, and `set_frames_first` keeps LLVM from putting them behind a quick way out). Linux stops nobody: the
  thread gets a `SIGURG` and answers in an `assembly function` (`Os/Linux/look.lilac`, offsets of
  `ThreadQuestion` in it), and there the kernel copies the stack (`process_vm_readv`): **where a stack ends isn't known**, since `/proc/self/maps` makes
  one piece of two that touch, and the upper one may go (`gone_above.lilac`). So a system call there may end with `EINTR` though the kernel is asked to go on: **a new wrapper of a
  waiting one must wait again**. A sample's time is taken while the thread stands still, on Linux by the handler (`right_part.lilac`).
  On Windows a stopped thread needs a processor to answer, so it goes first while it is held, and ends its turn itself after `TURN`; one that queues for a
  processor is never stopped. How long a thread is left alone after a stop (`pause`) **may not depend on where the sample was**, or shares go wrong (`full_computer.lilac`).
  What tells one file from another at its place is `is_still_there`: beginnings alone can be the same. The looks have a lock (`lock_looks`): a library goes, and the program ends, only
  between two of them. A sample stands for the time since the last look when the thread ran, and for none when
  it waited. On macOS a thread that waits for a processor looks like one that runs, so there it stands for what the thread worked (`StoppedThread.worked`)
  while all are busy. Never otherwise: by that count short bursts get too little, and their ends too much (`bursts.lilac`, which `sampling_alone.rs` runs: a test that nothing may run beside goes in a file that `alone` in `scripts/test.sh` names). But all lengths of a thread are made shorter by one part, so that together they say what it worked lately. On Linux a look that pushes a thread off its processor finds it not running: `Os.thread_pause` says so
  (`known_shares_are_measured_right_on_one_core`), and on Windows its cycles do (`has_made_room`). **Whoever looks has to have the priority that a stopped thread is given there**: with less, one that was let go took its processor and kept it for 300 ms. Its length and its time are of one moment, when the thread
  stood still. Every Windows function needs an unwind table (`say_how_to_unwind`), the backend's own too.
  After a change run `tests/sampling/never_hangs.lilac` for ten minutes in both modes (its argument is seconds), and `known_shares.lilac 60000`.
- Who allocates and who waits (33.4; `notes.lilac` in `lib/Standard`, `Profiling/{own_notes,allocation_notes,wait_notes}.lilac`): the hooks are an `if` on `noting` or
  `noting_waits` with the atomic load written out, as for `watching` below, and what else has to hold in an `if` inside that one. **They stand after an allocator's lock is let go**: a note follows its own calls (`Os.own_calls`), which asks the
  system. A new way to give memory back calls `note_given` before another thread can have it, one that grows in place `note_resizes`, and one that lets go of all at once `note_all_given`.
  What the recorder allocates while it makes a report is behind a `Quiet`. A block is noted by chance (`1 - e^(-(size + 1) / distance)`) and
  stands for one over that. Waits are noted in the slow ways alone, the outermost only, and a lock's by the name that `name_wait` gave it: a new wait
  in `Standard` calls `begin_noted_wait` and `end_noted_wait`, and who ends one notes that (`begin_wake`, `note_woke`). A lock has a `LockWait` instead: **whatever a thread does between waking and
  unlocking keeps all others waiting**, so the choice what to note (`stretch_of`: one moment in about a millisecond), the clock (`noting_waits` says which) and the following of calls come before it takes
  the lock, and nothing there changes a word that several threads look at. Measure eight threads on one lock after a change: it was 8 times as slow once. **Each way to get a lock that has a name says so** (`name_wait`, `hold_again` after a `Condvar`), since
  that is the beginning of what its holder is blamed for (`HeldLock`); what isn't known is nobody's. `enter_notes` and `leave_notes` stand around all
  that uses the tables, since the end of a recording waits for whoever is in there. `known_code.lilac` and `call_tree.lilac` are shared with the sampler: no lock is
  held there while the system is asked.
- What is told live (`Profiling/live_writer.lilac`) names calls, files, names and threads, and the program makes new ones all the time. **Take what names something first and what it names after it, and
  send them the other way round.** `Profile` takes nothing else: a number in a stream that names something is checked when it comes (`ProfileSections.checked_calls`), and `tests/profile`'s
  `Living/named_first.lilac` puts wrong ones everywhere. Add new ones there.
- A loaded library records with its program (`Profiling/host.lilac`): the program sets each library's own `recording` and
  `host_functions` (`tell_libraries`), and whatever writes a record there asks `host_functions` first.
- Live (33.7; `Profiling/{live,live_writer,live_records,own_view}.lilac`, `Os/{served_pipe,helper_thread}.lilac`): two may watch, `OUTSIDE` and `INSIDE`, and each has its own `sent` in every `Block`, so whatever takes a full block out of the
  list calls `give_up_unsent` before. `live_lock` is held by whoever begins or ends a recording and while one is looked at, and comes before `recorder_lock`; nobody holds either while something is written. What a log still fills goes before the full blocks of others (`copy_ahead`), or one busy thread would keep the samples back. **The program reads nothing from the pipe.** **Wherever the sender waits it calls `Os.refuse_readers`**, since other viewers stand in line behind it, and whatever waits for a program or a viewer has a limit (`tests/profile`'s `Living/stuck.lilac`). A
  record that others belong to says how many (`RecordKind.extra`), or a piece ends between them. What the sender's thread does isn't noted (`Quiet`) or sampled (`is_live_thread`). In `lib/Profile`, `LiveProfile` counts each record once, when the
  look that it came in is over (`live_sums.lilac`), in ticks: a system sets its clock right by letting it go slower for a while, so nothing keeps nanoseconds made with the scale of an earlier look. A block keeps the times of what it says (`LiveBlock.from`, `to`), or a stretch would cost what all of it costs: a new record with a time of its own goes in there.
- Memory in `Standard.Profiling` (33.2; `allocator_list.lilac` and `count_sheet.lilac` in
  `lib/Standard`, `Heap/*_counts.lilac`): **ask `watching` or `listing` where the `if` stands, with the atomic
  load written out, not through a function**: `settle_unwritten_globals` (below) then takes it out of a
  program that never looks, in Debug too. So nothing outside such an `if` may change for it: an
  allocator's place in the list is on pages after its state that nobody writes (`ListPlace`), and
  its counts on pages of their own. Check with `llvm-size` against the version before. Every count changes behind
  the allocator's own lock, beside the change it is for, so *before + taken - given back = in use* holds for each
  `CountSheet`; `GeneralAllocator` begins all its rows with every lock held. A type is said
  (`say_type`) just before the call, with its size, so that another call in between doesn't take it. `list_lock`
  comes before any allocator's lock, never after. `tests/standard`'s `Profiling/memory.lilac` adds
  everything up in each test: use its `check_types` in new ones.
- A global that no live function writes is its first value (`lilac-ir/src/unwritten.rs`,
  `settle_unwritten_globals`, after DCE and the live checks): an atomic load of it becomes that number, a branch
  on it is decided, and what falls away is pruned, until nothing changes. One whose address goes anywhere but to an
  atomic load is left alone.
- `lilac profile` (`docs/profiling-plan.md`, step 6) is in two halves. `lilac-cli/src/profile.rs` builds the program (`Purpose::Profile`: `<name>-profile`, or
  `<name>-profile-new` for `--compare`, in the ordinary build folder, so that the version before keeps its names) and starts the tool, which is written in Lilac: `tools/profile`, beside `lld` in a
  package, else built from the checkout (the one around `lilac`, or `LILAC_CHECKOUT`) into `lilac-tools` beside `lilac`. The program records itself: `Runtime/profiled.lilac`, only where `@builtin.Build.is_profiled` is set, so
  **nothing outside an arm on it may name what is there**. It saves in memory first, since opening a file would be a large part of a short program. The exit hooks
  save it, after a panic too, on a thread of its own: the one that panicked may hold a lock that saving needs.
  What is compared is the time the system counted (`Os.process_work`, `ProgramFacts.worked`): samples miss much on a full computer, so they only share it out. The statistics
  are `change.lilac` (ranks) and `comparison.lilac` (Student's t), with their known values in `tests/profile`. `profile_command.rs` runs it all, Ctrl+C too.
  `telling.lilac` says only what is worth it, and each sentence is an `Advice` in `lib/Profile`, so that a viewer has it too: **one that a healthy program gets is a mistake**
  (`a_healthy_program_is_told_nothing_of_it`). A leak goes by `AllocationSite.in_use_by_age`, and three quarters of the time always count (`judge_leaks`): with two, a cache looks like one more often.
- How much each thread worked (33.9; `Profiling/thread_work.lilac`, `work_report.lilac`, `Os/work_counts.lilac`): **what a system doesn't say is `.None`, and a number that means something else on one
  system is one it doesn't say** (its file says which). A thread tells its counts right before it ends (`thread_notes.lilac`), so a new way for a thread to end calls `note_thread_ends`. It has a lock of its own,
  and nobody holds that and `recorder_lock` together. A thread of the profiler's own is in `WorkReport.profiler` and has no samples (`is_profiles_thread`, `is_live_thread`): a new one has to say so, or it is taken for the program's work.
- `lib/Profile` (`docs/profiling-plan.md`, step 5) is a library beside `Standard`, for viewers: `Symbols` gives an address its functions and lines, from a
  PDB, DWARF 2 to 5 or a Mach-O program's objects (`Formats/`), and `SavedProfile`, `PartTree` and `Advice` read a `.profile`. **Nothing in a file is
  believed**: numbers go through `Cursor`, lists that entries share through an `Allowance`, and what was found damaged stays so (`check`). A unit or module is read at
  its first address. Its `demangle` is `demangle_text` of `mangle.rs` again: change both. A record or section added in `Standard.Profiling` has to be read in
  `profile_sections.lilac` or `timeline_maker.lilac`. `FunctionTimes` names samples: it goes over the tree of calls once, never over each sample's way, which a
  file could make as long as it likes, and opens only a file of the same identity (`named_file.lilac`, `Formats/identity.lilac`, which has to say what `Os.find_code` says). Whatever may be a Mach-O file is opened by `read_program`, since it can be universal. `ReadNames` shares opened files between all who ask
  for names of one profile: whoever makes an `OpenFile` gives it those of the profile, and a Windows library is never read whole. `FunctionNames.work` answers every question about functions, for
  `FunctionTimes` too, by one walk over the calls: **nothing there may take longer than there are calls, times what is open**, so no loop from each call outwards. `FunctionTree` makes nodes when they are asked for.
  `Telling/working.lilac` compares each number with adding up samples one by one: add new ones there. `crates/lilac-cli/tests/profile.rs` compares it with LLVM's tools on `tests/standard` for each
  format (for a PDB's lines with its raw records, since LLVM's reader has two mistakes there), and `tests/profile` has the small tests.
- Reflection tests (`lilac-typeck/src/reflect.rs`, `docs/reflection-plan.md`):
  `@has_field`/`@has_method`/`@has_function`/`@has_constant`
  (`T, name, type`), `@has_variant` (`T, Name`, then the payload type
  or nothing; `has_variant` reads `variants_of`), `@has_hook`
  (`@name, function (P…) O`: an exact, non-failing overload of a
  top-level or member hook, `has_hook`), `@is_copyable(T)`,
  `@compares_bits(T)` (no `@eql` in `T`, `equality.rs`),
  `@copies_bits(T)` (copyable with no `@on_copy` in it, `needs_copy`) and
  `@is_same(T, U)`
  (`Intrinsic::is_reflection`) fold to a `@bit8` literal per instance,
  like `@needs_drop`. A member test answers by the lookup a use takes
  (`Resolved::member`, `fields_of`, `const_type`, `sig_of` substituted
  at the owner's arguments; `private_hidden` is `private_denied`
  without its `E026`), true only when the found type is the stated one
  (`TypeRef` equality); a member's function type is its parameters, its
  success outs and its failure outs (`member_function_type`), and a
  generic member never matches. A false test reports nothing. In a
  template an answer a parameter could change is
  `HirExprKind::Unanswered` (`same_type` over `could_match`), which
  lowering never meets (`bug!`). The type operand may be a bare or
  failing function type: the parser reads `function (…) …` as an
  operand (`Expr::TypeApp`; as a value it is `E077`, `check_type_app`).
  Walking fields (`fields.rs`, `docs/fields-plan.md`): the statement
  `@fields(value, visitor)` (`check_expr_stmt` sends it to
  `check_fields`; as a value it is `E098`) binds the calls its places
  read through (`bind_call_refs`), then emits one `HirExprKind::Call` of
  the hook `@field(visitor, "name", ref field)` per field of the
  structure the call can see (`walked_fields`: `fields_of`, not a union,
  `private_hidden`), picked by exact types through `find_hook` as a
  format hole's is (a `ref` field passes the reference); a miss or a
  non-structure is `E098` through `emit_requirement`
  (`Requirement::Field`, phrased by its message in `E042`). A template
  expands nothing. `@type_name(T)` folds to `HirExprKind::Str` of
  `Types::display_bounded`, `Unanswered` in a template.
  Layout leaves (`leaves.rs`, `docs/engine-plan.md` step 3):
  `@layout_count(T)` folds to the leaf count and `@layout_path`/
  `_offset`/`_size`/`_scalar(T, i)` to a `match` of `i` over every leaf,
  trapping past the last (as `testing.rs` does), from `out.layouts` and
  `sizes`: structures (private fields too) and arrays are walked, anything
  else (scalars, `ref`s, eithers, other builtins) is a leaf named by
  `show`. A template's answer is `Unanswered`; past `MAX_LAYOUT_LEAVES`
  (65,536) the listing ones are `E083`.
  Assumptions (phase 4): a member test not known true sets
  `FnCx::tested`; `check_condition` turns conditions into `Facts`
  (`when_true`/`when_false`: `not` swaps, `and` checks its right side
  under the left's `when_true`, `or` under its `when_false`), and
  `check_if`, `check_if_value` and `check_logic` push them on
  `FnCx::assumed` over the code they guard. `field_access`,
  `method_call`, `static_call` and `static_member` try the stack first
  (`assumed_field`, `assumed_call`, `assumed_constant`): a stand-in
  field is `HirExprKind::Assumed { base: Some(object) }`, a place the
  ownership pass treats like a `Deref` (no borrow of the object), a
  constant `Assumed { base: None }`, a method or function
  `HirCallee::Assumed` checked against the stated `TypeKind::Func`
  (failure outs and flag appended, `E057` unless handled), a variant
  `HirExprKind::AssumedVariant` (built by `variant_value`, from a tag,
  `T.Name` or `T.Name(p)`) and `HirPattern::Assumed` (`check_pattern`).
  What a condition proves also holds after an `if` whose one side leaves
  (`Facts::after`, `FnCx::proved`, `check_stmts`; `Pass::block` for copies), so
  the constant walk stops at a known one that leaves, and lowering at one in
  `HirFunc::ruled_out`. A comparison of `@variant_count(T)` rules out as well (`counts_variants`), so code for
  eithers isn't made for structures. A `=>` function
  with no arguments is read through (`read_through`, `named_test`): its body
  stands for the call as the condition. Behind a fact that is false of its types
  (`Assumed::ruled_out`), a function called is parked, not built
  (`Checker::request_call`; a type's RAII hooks are still built), and
  `stays.rs` takes a parked one as changing nothing. An operator's hook is tested
  as the operator finds it (`operands_fit`). A generic's hover lists the tests a
  `@compile_error` answers at the top of its body (`lilac-lsp`'s
  `requirements.rs`).
  Hook assumptions live on `Assumed::hooks` (conversions and
  format slots are checked with no `FnCx`; `Checker::assume`/`unassume`
  push both stacks, `with_env` clears it for another body), and
  `Checker::find_hook` tries them before the real overloads: an
  operator (`operator_call`), a hole or format slot (`hole`;
  `HirHole::format` is a `HirCallee`), a conversion (`try_convert`)
  and a call `@name(…)` (`stand_in_hook_call`) bind a
  `HirCallee::Assumed`.
  Lowering
  `bug!`s on a stand-in: `Evaluator::outcome` keeps it from ever lowering
  one. An `@is_copyable(T)` test not known true keeps `T` on
  its node (`HirExpr::copy_test`); the ownership
  pass reads `not`/`and`/`or` over them (`places::copy_facts`) and pushes
  `T` on `Assumed::copyable` over the guarded code
  (`Pass::assuming`), where `is_copyable` answers true and caches
  nothing.
- Globals: a top-level `name: T = constant` (or `name: T`, zeroed) is a
  `DefKind::Global` (`=>` stays a `Const`), checked into
  `HirProgram::globals` and named by `HirExprKind::Global`, a place (an
  assignment target too: `Checker::item_place`). Typeck folds each
  initializer (`Evaluator::global_constant`, into `HirGlobal::constant`:
  struct and variant literals of hooked types too, since building one runs
  no hook and a global never drops, so `Optional[T] = .None` is constant
  for any `T`; a `=>` constant's or `=>` function's body builds in place
  the same way, `eval_built`, so `G: T = T.EMPTY` and
  `G: Mutex[Int] = Mutex[Int].new(0)` are constant for a hooked type; an
  argument with a hook builds in place too, and its parameter is constant
  only as a `HirExprKind::Move` into the value (it leaves the frame), so
  `Mutex[Optional[T]].new(.None)` is constant, while a body that copies
  it is not and one that leaves it unmoved has a drop `inline_body`
  refuses: `FAILS_global_hooked_argument_copied`/`_dropped`), and
  `lilac-lower/src/globals.rs` encodes it as runs (`LirGlobal::init`: `(offset, bytes)` over an otherwise zero object,
  never the whole structure; the backend fills the gaps with
  `zeroinitializer`) in the C layout (a non-constant one is `E038`);
  a use is `addr.global` into an indirect
  place. `LirModule::globals` are pruned by DCE like data, never dropped.
  An initializer may hold addresses (static vtables): the constant
  evaluator's `Value::Func` (`ref f`) and `Value::Global` (`ref G`), passed
  through `ref` casts and a `=>` function's `ref` parameters, never compared or tested (`has_address`), encode as
  `LirGlobal::addresses` (`LirAddress`: an offset and an `AddressTarget`,
  printed `8: addr @f`, `16: addr !g`), slots no run covers. The verifier
  checks each is pointer-aligned, inside, clear and names a module item.
  DCE's `global_funcs` gives an `addr.global` an `EdgeKind::Address` edge
  to every function the global's address closure reaches (so traces pass
  through tables), and a kept global keeps the globals it points at. The
  backend defines globals with null slots, then `fill_global_addresses`
  once every function is declared (`function_address`: an export's is its
  C entry).
- **Platform hooks** (`lilac_hir::PLATFORM_HOOKS`): the top-level
  `@entry`, `@exit` and `@compiler_print`, emitted as `.lilac.entry`,
  `.lilac.exit` and `.lilac.compiler_print`, and `@test_entry`
  (`.lilac.test_entry`), which replaces `@entry` in a test build; and the
  optional `@connect`/`@disconnect` a shared library exports (below). Typeck checks their shapes
  (`E022`, `sigs::platform_hook_shape_ok`) and duplicates (`E034`). An
  `@entry` body names the program through `@root` (`paths::ROOT_HEAD`,
  `Resolved::root_namespace`: `@root.main()` in `Standard`'s), and each
  function it calls there is a root (`Checker::entry_root`,
  `HirProgram::roots`, `Lowered::roots`), checked against the call: a
  plain, non-generic, non-failing function the call fits, else `E022` at
  its declaration. A miss is `E032` under `Options::require_entry`, else
  the hook is dropped (`State::Dropped`, `entry_unresolved`). The compiler
  names no program function: `main` is `.root.main` like any root
  function, and a compile with no root (no `@entry`, no stub) is a
  library, whose own functions all stay. Under `--libc` an `export` or
  `extern` of the C symbol `main` is `E055`/`E028`
  (`Session::check_c_main`). The driver reports a missing hook under
  `require_entry` as `E033` (`check_platform_hooks`). The stub calls
  `.lilac.entry`, `.lilac.exit(0)`, then traps; the panic handler prints
  through `.lilac.compiler_print`, calls `.lilac.exit(101)`, then traps. A
  missing `@exit`/`@compiler_print` outside an executable is declared by
  `lilac_ir::hook_externs`: an `extern` of `LirAbi::Places`. A `LirFunc`
  states how calls pass arguments (`abi`: `Places`, or `C` for a C
  function's `extern`, which the verifier allows nowhere else) and who
  wrote it (`origin`: `Program`; `Hook` for a platform hook's body;
  `Compiler` for runtime, glue and hook declarations; the last two are
  `LirFunc::is_hidden`: never instrumented, spliced out of traces); nothing tests a
  name's `.lilac.` prefix. `LirModule::roots` are what DCE keeps alive
  (`prune_unreachable`): the entry stub, `HirProgram::roots`, the exports,
  or in a library every `Program` function. `lib/Standard/Runtime` defines the hooks
  over `Standard.Os`.
- `Standard.Os` is two levels. The raw namespaces `Os.Windows` (kernel32
  `extern`s), `Os.Linux` (wrappers of `system_call`, an `assembly function` per
  processor, for the calls x86-64 and Arm
  share) and `Os.MacOs` (libSystem `extern`s) mirror the platform exactly:
  its names, argument orders, constant values and failure convention
  (`GetLastError`, raw `-errno` with `is_error`/`errno_of`, `errno()`).
  `Os` itself is the portable surface (`Handle`, `read`/`write`, `open`,
  `remove_file`, `map_pages`, `is_terminal`, `terminal_size`, clocks,
  `fill_random`, `exit`, `Error`, threads:
  `spawn`/`join`/`yield_thread`, waiting on an address:
  `wait_on_address`/`_timeout`, `wake_one`/`wake_all`,
  `current_thread_id`; `wait.lilac`), each
  function one `match PLATFORM` over them (`platform.lilac`: Standard's
  own `Platform`, `Darwin` for both macOS and iOS, so a system sharing
  another's interface is one line there); `--libc` only moves
  the exit to C. `Os` has no heap (a heap is policy): its own scratch
  memory (paths, thread start blocks) is pages. The rest of `Standard` uses only `Os`, and
  `Standard.C` is ISO C only. Text goes
  to the system as a private `SystemText` (`Os/text.lilac`: UTF-16 on Windows,
  else bytes, zero-ended, its pages given back when it drops), and no other
  file of `Os` converts; the console's and `String`'s UTF-16 is
  `Unicode/utf16.lilac`. Each Windows DLL is a namespace of its own
  (`Os.Windows` is kernel32, `Os.Windows.Synchronization` the
  `WaitOnAddress` API set, `Os.Windows.BcryptPrimitives`), which
  `lib/Standard/lilac.toml`'s `[imports]` names, with `libSystem` for
  `Os`, `Os.MacOs` and `C`; nothing else lists them.
- Other programs (`Process.Command`, `Process/child.lilac`; below them `Os/program.lilac` and
  `Os/pipe.lilac`). This program's end of a pipe never waits: overlapped on Windows, where a pipe
  so has a name and each end memory of its own, else `O_NONBLOCK` and `poll`. So one thread
  can write a child's input and take its output (`ChildProcess.pump`, which everything that waits
  goes through: `pause`). An idle input pipe is always ready, so wait on it only with something to write. When
  the child has ended, a pipe that a grandchild holds isn't waited for. Linux copies the
  process (`clone` with no stack, so a `fork`), and the copy makes only system calls, then says over a pipe
  why it couldn't `execve`. macOS is `posix_spawn`, which closes every other descriptor; Windows
  gets a list of handles. The path is looked for in `Process/command.lilac` (`program_path`), never by the
  system, which would also look in the current folder. A pipe here gives `.BrokenPipe`,
  never the signal (`write_without_signal`, `F_SETNOSIGPIPE`).
  `crates/lilac-cli/tests/start_program/children.lilac` starts itself in every way: add new ones there.
- `Standard.Bytes` and `Standard.Json` (`docs/saving-plan.md`): each has a plain writer, a scoped reader over a
  `MemoryView` that holds nothing, and a scoped stream over an `Io.Writer`. Nothing a reader is given may lead to a panic, or decide how much
  memory is taken: `ByteReader.count` has the check. `JsonReader` finds its bytes anew for each piece (`bytes`), and names no global in its
  fields: a thread that handed the reader on would be `E103`. The parser is this one alone: `JsonValue` and `skip` go through it, and
  `tests/standard`'s `Json` has both read each damaged text. A `JsonNumber` is only ever made of what the grammar allows,
  since `JsonWriter.number` writes it as it is.
- Floats as text: `float_decimal.lilac` does nearly every number with one exact step, `Scale.of` (a number times a power of two and one of ten, and
  what is left after the point), and says when it can't: more than 18 digits after the point, 17 in all for `scientific`, or a text of more than 19 digits
  that lies too near the middle of two floats. Those, and texts with underscores, words or mistakes, go to the large integers of `float_format.lilac`, in
  functions of their own behind `@unlikely()`: their stack would slow the quick way. `tables/powers_of_ten.bin` (840 bytes) is written by
  `python tools/math-reference/gen_powers.py lib/Standard`, which first proves that 128 bits of each power are enough for the ways it is used; another
  use (more bits of a number, or fewer left out: `Scale.shift`) needs that proof again. `float_format_differential.rs` compares with Rust, on
  `hard_floats.txt` (`--hard`) too. `bench/floats` has the times.
- Notes (`build.notes`, `--notes=`; SPEC "Notes"; `lilac-driver/src/notes.rs`,
  `lilac-typeck/src/notes.rs`, `lilac-lower/src/notes.rs`): in the files of `Options::notes`,
  `check_stmts` puts a `HirStmt::Note` (a call of the program's `@note`) before each statement and after
  one that made something, and after a function's beginning one for each parameter (`note_given`); an editor's compile has none. **The ownership pass and `last_uses` pass it by**, so it
  moves and keeps nothing; `stays.rs`, `races` and `live_at` take it as the call it is. A new pass must pick
  one of the two. It reads only what was just set, never through a call. `@note[T]` is the one top-level hook with
  parameters of its own (`Declarations::notes`, outside the hook table). Lowering calls it only while the thread-local
  `.lilac.noting` is 0. `crates/lilac-cli/tests/notes.rs` runs `tests/language` with every file noted
  (`tests/libs/Noting`).
- `thread_local` globals (`docs/roadmap-done.md` 9.14; `ItemKind::Global`,
  `HirGlobal` and `LirGlobal` each say so, `Checker::is_thread_local`):
  lowered like any global, and the backend gives them the trace head's
  thread-local model (`runtime::make_thread_local`; every part of a split
  module declares it). `check_thread_locals` is `E102`,
  `BadKind::ThreadLocal` the `E038` of an address in an initializer, and
  `Walk::report_thread_kept` the `E080` of a reference stored where a
  parameter points. A native Linux thread's block is sized at run time
  (`@thread_local_size`), the main thread's from the module
  (`Lower::thread_local_bytes`). `Standard` keeps few, such as
  `Os.current_thread_id`'s answer and `Threads`' name.
- `@panic_head` (optional platform hook, `lilac_hir::PANIC_HEAD_HOOK`)
  writes a panic message's start in place of `panic: `; `Standard`'s adds
  the thread's name, and `lilac test` accepts both (`test.rs`,
  `wrote_panic`).
- `Standard`'s panic text is `lib/Standard/panic_text.lilac`: the first line, from `panic: ` to its end, is one write (as much as
  a pipe takes whole), gathered on the stack with no allocation and no lock, since threads that write to standard error would get into it
  and `lilac test` looks for that line. It goes by the order in which `panic_runtime` calls the hooks: head, message, line end.
  A second panic in the message writes what there was of it first (`panic_text` has its address).
  `tests/files_tests_read.rs` has six threads talking while a test panics.
- `@trace_site(depth)` (`Intrinsic::TraceSite`, the runtime function
  `.lilac.trace_site`) is line `depth` of the stack trace a panic there
  would write, a data constant's `@byte_buffer`, or empty past the last
  frame and without stack traces.
- `@embed_file("path")` (`Intrinsic::EmbedFile`): `FileUnit::parse` finds
  each in the tokens and the loader reads it (`Fs::read_bytes`,
  `FileUnit::embedded`), since nothing after it does I/O; typeck looks it up
  by its literal's span (`Resolved::embedded`) and makes a
  `HirExprKind::Str`, or `E104`.
- `Standard.Heap`: `Allocator` is any allocator as a handle (its address
  and a `ref` to a static table of its functions, `AllocatorTable[T]`,
  erased), built by `Allocator.unsafe_from[T]` from the type's
  `ALLOCATOR_TABLE` constant (or an allocator's `allocator()`); it names
  no concrete allocator, and every table's functions must be safe from any
  thread. The handle only forwards: each allocator checks sizes and
  alignments itself, answers a zero size with an aligned address, and
  panics when out of memory, so a returned reference is always live. Its
  typed calls hand out bare memory and are named so (`unsafe_create`/
  `unsafe_destroy` only move values in with `@write` and drop them with
  `@drop`; `unsafe_free`, `unsafe_allocate`, `unsafe_reallocate`,
  `unsafe_deallocate`); owners (`List`, `Box`, ... `new_using`) are the
  safe tier. Each
  allocator type is its own file: `PageAllocator` (`Os.map_pages`,
  stateless), `ArenaAllocator`, `GeneralAllocator` and `CAllocator`
  (`calloc`, needs `--libc`); the stateless ones offer
  `Type.ALLOCATOR` over a global instance. Both arenas bump through the
  private `ArenaBlocks` (`arena_blocks.lilac`: page blocks, custom blocks
  for large or aligned requests, `reset` zeroing what was used).
  `ArenaAllocator` is a handle (`state: ref ArenaState`) to its lock,
  live count (`Sync.AtomicInt`: one more per allocation, one less per
  free, none per resize or zero size) and blocks, kept in its first
  block, so `allocator()` (no `ALLOCATOR_TABLE`) survives moving it;
  `reset` and its `@on_drop` panic while the count is not 0
  (`check_none_alive`, `AliveReport`), `unsafe_reset` skips that. A
  Debug arena puts a `Tracked` before each allocation (live-list links
  and eight `@trace_site` lines, from 2: the caller of `allocate_raw`),
  which the panic lists for the first three. `LocalArena` is the
  unlocked arena over `ArenaBlocks` alone, with no `Allocator`. `GeneralAllocator` is size
  classes (36, up to `MAX_SMALL`, each a free list of slots carved from
  slabs whose header sits at their end, so slots start page-aligned and
  keep no header; `class_of` rounds the size to the alignment first,
  which keeps every class's slots aligned enough) and, past them or a
  page's alignment, a mapping per allocation with a `LargeHeader` just
  before it. It is a handle to a private `GeneralState` on its own
  pages after the shards (`map_state`, panicking when out of memory), so
  it may move; its `@on_drop` panics while `get_used` is not 0, and
  `keep_forever` (the runtime's default allocator) never drops it. So no allocator state depends on zeroed memory; only the
  links (`SizeClass.free`/`slab`, `Slab.next`, `LargeHeader.next`/
  `previous`) are `Link`s of their real types (`Heap/link.lilac`, private:
  an either over a reference, `None` when zeroed). `free` picks the
  class from the size and alignment it is given, so the two must match
  the allocation's. It is split into 16
  `Shard`s, each a `Sync.RawMutex` and size classes of its own, so threads
  seldom meet: `lock_shard` picks one by the address of the thread's stack
  and moves on when it is busy. Any shard may take back any slot, so one
  that has none left takes the others' free ones (`take_from_others`, which
  skips busy shards, then `take_waiting`, which holds no lock) before it
  maps a slab; without that, memory freed on another thread piles up
  (`Heap/general_allocator_handoff`). `bench/threads` measures it. A Debug
  build has one shard, so every free is checked; Debug builds keep a live flag per slot after the slab header,
  poison freed slots and check frees and resizes against them
  (`tests/run/general_allocator_*`, and
  `tests/standard/src/Heap/general_allocator_threads`). `default_allocator` is an `Optional[Allocator]`
  global, `.None` until `Standard.Runtime`'s `@entry` sets it to a
  program-long general allocator; `get_default_allocator` panics while
  it is unset. `Box` keeps the `Allocator` it came from. The typed
  array functions (`allocate[T]`, `reallocate[T]`, `deallocate[T]`, on
  the handle and each allocator) work in `UnsafeSlice[T]`s (`unsafe_slice.lilac`: an
  address and a count, owning nothing). `UnsafeSlice.copy_to` copies element
  by element with `@write` from a `ref T`, so `@on_copy` runs;
  `move_to` is a `@memmove` that leaves the source slots empty.
  `MemoryView[T]` (`memory_view.lilac`, `docs/views-plan.md`) is
  the safe run: a scoped structure holding `readonly Memory[T]` and a
  `readonly` live count (a list's, or the memory's own), which every
  access checks `back` against; it only reads (`read`, `next`,
  `first`, ...), so `List.view`/`view_range`, `Memory.view` and
  `List.add_view` never read past the elements (`Memory.free` zeroes the
  count); `get_unsafe_slice`/`unsafe_slice` are the explicit way out. A view of an
  `Array` (`fixed`) has neither: both references are the address of its first element,
  which is how `is_fixed` tells, so the view is no larger (a fifth field made vector
  loads 14% slower).
  `List.for_each` and `Array.for_each` lend each element by `ref`. A
  `MemoryView` lends the remaining ones readonly without advancing, and
  `Range.for_each` gives each integer. The callbacks are scoped.
  A hole may borrow the destination of `String.add`, even through another
  formatter. Only literals and fresh strings (`fill`) can write straight
  in. `Io.Writer.appends_to_string` checks for the same case through
  `StringWriter` and `BufferedWriter`.
  `String.view()`, `line_view()` and `split_view()` (`string_view.lilac`)
  give borrowed text. A `StringView` checks both byte offsets against
  the current string and its scalar boundaries on each read. Its `find`
  gives a range in the original string. `to_string` copies the piece.
  Both line walks use `String.line_break` on valid UTF-8. Keep its
  break set in sync with `Character.is_newline_scalar` and CRLF together.
  `String.bytes()`/`scalars()` are the same over a string
  (`string_views.lilac`: `StringByteView`, `StringScalarView`, a
  `readonly String` and byte offsets, checked against the string's count on every
  access); the scalar view decodes with the checked `Unicode.decode`
  and panics on a broken scalar, since an edit can move boundaries
  under it. `String.characters()` (`StringCharacterView`) walks
  `Character`s (`character.lilac`: a private `String` of one extended
  grapheme cluster); segmentation is `Unicode/grapheme.lilac` (UAX #29
  for Unicode 18: `GraphemeState` forward, `is_grapheme_boundary`
  backward, `skip_graphemes` with a word-at-a-time ASCII path) over
  `Unicode/tables.lilac`, generated by `python tools/unicode/gen_tables.py
  lib/Standard/Unicode/tables.lilac` from `tools/unicode/ucd/` (change
  the generator and rerun it). `crates/lilac-cli/tests/unicode.rs` checks
  every `GraphemeBreakTest.txt` row in Debug and Release; `Padded` counts
  characters too (`CharacterCounter`). Strings and characters compare
  by canonical equivalence (`Unicode/normalize.lilac`, UAX #15 over the
  same generated tables: `combining_class`, `nfc_quick_check`,
  `decomposition_entry`, `DECOMPOSITIONS`, `COMPOSITIONS`; Hangul is
  algorithmic): `==` is `canonically_equal`, `compare`/`<` is
  `canonical_order` (NFC scalars) and `hash` is `canonical_hash`, all
  taking the byte path when `is_nfc` (the quick check) passes both
  sides, so `==` and `hash` agree for `Map` keys; `Scalar` compares by
  value. `Normalizer` streams NFC or NFD with fixed buffers, putting a
  U+034F after 30 marks in a row (Stream-Safe Text Format);
  `String.normalized(form)`/`is_normalized` use it. `unicode.rs` also
  checks every `NormalizationTest.txt` row and every unlisted scalar.
  What kind of character one is (`Unicode/category.lilac`: the
  `GeneralCategory`, `is_letter`, `digit_value`, ...) is one byte per code
  point (`character_values` in the generator).
  Case mapping (`Unicode/case.lilac`) reads one row per code point from
  `CASE_ROWS` (`case_row`, the generator's `case_mapping` has the
  layout): the simple mappings as sums, the full ones that differ as
  lists in `CASE_LISTS`, and Cased and Case_Ignorable. `String.map_case`
  takes runs of ASCII in place and has the one rule that sees the text,
  the final sigma (`Unicode.ends_word`); `case_folded` composes first, so
  `==` strings fold alike. `unicode.rs` checks every scalar.
  `Hash.Wyhash` is Zig's final version 4, streaming (`new`, `update`,
  `final`) and one-shot alike (`tests/standard/src/Hash`). The text functions (`contains`,
  `find`, `replace`, `split`, `join`, ...) take a `Format` through
  `gather` (`gathered.lilac`: a valid literal in place, else a copy, so
  searching a string for itself is safe), search with
  `Memory.find_bytes`, and accept a match only on character boundaries
  at both ends (`String.find_match`). Positions are `StringIndex`/`StringRange`
  (`string_index.lilac`: a private byte offset, checked by
  `String.check` on every use); the edits (`insert`, `remove`,
  `replace_range`, `slice`) all go through the private
  `String.splice`, which moves the tail once (`StringInline.splice`
  inline, `List.replace_range` on the heap). A string never goes back
  inline by itself. `String.get_count` is the character count, and
  `index_after`/`index_before` step by character; byte counts inside
  `Standard` are the private `count()`.
  `Standard.Collections.List` (`tests/standard/src/Collections/list`) shifts with
  `move_to` and copies in with `copy_to`. A `List` copies (its
  `@on_copy` copies the elements into memory from the same allocator,
  `Collections/list_copies`) in an `if @is_copyable(T)`, so a list of
  what only moves is move-only, as a `Map` is (`Collections/move_only`).
  What copies an element (`add_view`, `add_slice`) is `E042` there. `Box` stays move-only, the single-owner
  wrapper (`docs/copies-plan.md`). `List.new`, `Map.new` and `Set.new` are
  constant: a `Memory` that has allocated nothing has block address 0
  (`Memory/memory.lilac`: `MemoryBlock`, a tagless either of the address
  and the header, which holds only the allocator), so it points at no
  global and outlives a shared library that made it
  (`tests/shared_library.rs`); its elements are always the block address
  plus `header_size()`, a dangling aligned address when empty, so `get`
  takes no branch, and `resize` then takes the default allocator.
  `Memory` is move-only and frees its block in its `@on_drop` (`free`
  frees it early and empties it); it drops no elements, so `List`'s and
  `Map`'s `@on_drop` drop only the ones they hold. No
  value in `Standard` a program may keep holds an address in the code
  that made it, but those whose doc says so: `Allocator` (a function
  table), `Gathered` and
  `CString.literal` (literals); `Terminal.Control` keeps its final byte,
  not a literal. `bench/list` is the hand-run benchmark of `List`'s hot
  paths. A `Map` so has no slots before its first key. A by-value `T` parameter
  passed on or stored as its last use moves (a last-use move, even when
  `T` is copyable), so `create`, `Box` and `List.add` need no `@move`
  (`tests/language/src/box_moves_copyable`); one read again later, or
  borrowed, copies unless it says `@move(value)`.
- `Standard.Collections.Iterator[T]` walks anything that is not a
  `List` (which has `view`): a scoped structure of an erased `ref`, a
  number and a step function (`from`). What lends its items in place cannot
  use it, since a generic argument is never scoped: `MapIterator` and
  `PoolIterator` give a scoped `KeyValue` or `PoolItem`, so `E099` sees one
  used after its map or pool changed. A `Map` finds keys by
  `Hash.hash_of[K]`, in groups of eight slots with a tag byte for each and a count of
  the keys that went past (`map.lilac`, the end; `bench/map`). `standard.natvis` and
  `standard_lldb.py` read that layout. The hash is the key's `hash` method, else its bytes when
  `@compares_bits(K)`, else a `@compile_error` (`E031`). `List`, `Map` and
  `Set` have an `@eql` over what they hold, and `List` a `hash`. `Range.iterator` counts with one.
  `List.sort` (by `<`) and `sort_by`, and `Array`'s, are a stable merge sort that moves
  the elements as bytes, so no `@on_copy` or `@on_drop` runs (`sort.lilac`, private).
- `Standard.Collections.Array[T, N: Int]` (`array.lilac`): a structure over `@array(T, N)`
  with `List`'s names, no heap (its sort's scratch is bytes, so that nothing drops the
  elements passing through), and no way to make one that leaves an element without a
  value. `get` and `read` are `=>`s over `@array_at`, so a constant index past
  the end is `E085` where it is written (`Evaluator::index_panic`).
- `Standard.Collections.Pool[T]` (`pool.lilac`): a `List` of slots, each a
  generation and an `Optional[T]`, with the empty ones linked. A
  `Handle[T]` is an index and a generation; emptying a slot raises its
  generation, and a slot at `Int.MAX` is never filled again, so no old
  handle finds a new value.
- `Standard.Io` (`docs/io-implementation.md`): `Writer` and `Reader` are
  scoped structures: a target address and a `ref` to a static
  table (`WriterTable[T]`: `write`, `flush`; `ReaderTable[T]`: `read`),
  erased, from the type's `WRITER_TABLE`/`READER_TABLE` (`from[T]`) or
  any table (`over[T]`). Table functions return `Result`s, since a
  function value cannot fail (`E057`); the handle's methods fail
  instead, retry `.Interrupted`, and `write_bytes` makes a zero write
  `.WriteZero`. `Writer.write(Format)` formats through the private
  `WriterFormatter` (the plan's `Catch`), a formatter sink that keeps
  the first error and writes nothing after it: a `@format` hook cannot
  fail, so the format runs out, then `write` fails. `BufferedWriter`
  (8 KiB, line mode for a terminal) never flushes on drop. It and
  `BufferedReader` are scoped, over a plain `WriteBuffer`/`ReadBuffer`
  that is given the writer or reader on each call, so a global can keep
  one. Standard
  output (`standard.lilac`) is a `WriteBuffer` and its `File`, set
  up on first use inside a `Sync.ReentrantMutex[Optional[…]]` global,
  reentrant so a `@format` hook may print and the exit flush may run
  inside a print that panicked; `print`/`print_line` flush per call,
  and `flush_standard` (`try_lock`: skipped while another thread holds
  it) runs from `Standard.Runtime`'s `@exit` and `Process.exit`.
  Standard error is unbuffered. Folders (`folders.lilac`,
  `docs/files-plan.md`) are functions over `Os/folders.lilac`; on Windows only a symbolic link's or junction's reparse
  tag is a `.Link`. `File` is an `Os.Handle` and `owned`
  (`open`/`create`/`open_with` own theirs, closed on drop; the standard
  streams do not); written to a Windows console it converts UTF-8 to
  UTF-16 (`write_to_console`, bad sequences U+FFFD). Standard input
  (`input.lilac`) is a `Sync.Mutex`'d buffer that flushes standard
  output before each read; on a Windows console it reads `ReadConsoleW`
  and converts UTF-16 to UTF-8 (`InputSource`: a high surrogate ending
  one read waits for the next, a lone one is U+FFFD, Ctrl+Z at a line
  start ends the input). `BufferedReader.read_line` strips `\n`/`\r\n`
  and validates the line whole (a long line gathers in a scratch list
  first, so no scalar is split): `.InvalidData` leaves the string
  unchanged, `read_line_lossy` repairs, and the end of input fails with
  `.None`; `Io.read_line` is the lossy one. Tests: `tests/standard/src/Io`
  (writers, files, `reading`), and run tests for real streams, which
  feed standard input with `// stdin:` (a line, newline added) or
  `// stdin-raw:` (exact bytes, with `\n`, `\r`, `\t`, `\\`, `\xHH`
  escapes); with neither it is empty (`crates/lilac-cli/tests/run.rs`).
- Terminal output (`docs/terminal-plan.md`, phases 1 to 5): a `Formatter`
  carries the `TerminalSupport` (`format.lilac`: `ColorDepth` and whether
  cursor control works) of its destination, set by `over_terminal` and
  read by `terminal_support()`; `over` is `TerminalSupport.PLAIN`, so
  strings, files and pipes get no escape bytes. Each `WriterTable` has a
  `support` slot (`plain_support[T]` for plain sinks; `BufferedWriter`
  forwards its inner writer's), and `WriterFormatter` passes the writer's
  on. The standard streams detect theirs once (`Io/terminal.lilac`:
  `detect_handle` turns on Windows virtual terminal processing through
  `Os.enable_virtual_terminal`, reads `TERM`, `COLORTERM`, `NO_COLOR`,
  `FORCE_COLOR` and `CLICOLOR_FORCE` into stack buffers, so it never
  allocates, and `detect_support` decides from those `DetectFacts`, a
  pure function tested as a table); `Io.set_colors` overrides the depth.
  `Standard.Terminal` (`lib/Standard/Terminal`) builds on it:
  `style.lilac` has `Color`, `Rgb`, `Style` (by-value `=>` builders, so a
  style is a constant; attribute fields are `is_bold` and so on, since a
  field and a method cannot share a name) and `Styled`, a scoped
  structure holding a `Format`, whose `@format` writes one SGR sequence,
  the text and a reset. Nesting works through the formatter's private
  `style` (a `ref unknown` to the active `Style`, null outside any): the
  inner style is added to the outer one and the outer one is written
  again after the inner reset. Colors a destination cannot show are
  downgraded (`palette.lilac`: nearest by squared RGB distance over
  xterm's defaults). The top-level shortcuts `red(text)`, `bold(text)`,
  ... paint with one color or attribute. `control.lilac` is cursor and
  screen control: `Control` values (`Cursor.to`/`up`/.../`SAVE`/`HIDE`,
  `Screen.CLEAR`/`ENTER_ALTERNATE`, `Line.CLEAR`) whose `@format`
  writes only where `control` is on, and a move of 0 writes nothing.
  `terminal.lilac` has the beginner functions (`clear_screen`,
  `move_to`, `hide_cursor`, `enter_alternate_screen`, ..., each printing
  and flushing; `flush`) and `size()` over `Os.terminal_size`
  (`GetConsoleScreenBufferInfo`'s window, `TIOCGWINSZ` elsewhere; 0
  fails). `state.lilac` records what changed in atomic flags (no lock,
  so a panic mid-change still restores) and registers `restore` with
  `Io.at_exit` on the first change. `Io/exit.lilac` is the exit list:
  `at_exit` (8 hooks, panics past that) and `run_exit_hooks` (once,
  newest first), called by `Runtime`'s `@exit` and `Process.exit` before
  `flush_standard` (which stays a flush) and by `@compiler_print` before
  a panic message, so the message is not wiped with the alternate
  screen (`tests/run/exit_hooks_before_panic`). Raw mode (phase 3):
  `Os.terminal_mode`/`set_terminal_mode`/`raw_terminal_mode` (an opaque
  `TerminalMode`: the console mode, or Linux's or Darwin's `termios`;
  raw is `cfmakeraw`'s input, local and size flags with `OPOST` left on,
  so `\n` still returns, and on Windows virtual terminal input) and
  `wait_readable` (`poll`/`ppoll`; Windows waits on the console and
  takes off events that give no character). `keys.lilac` is the pure
  decoder (`KeyDecoder.feed` a byte at a time, `timeout` after a
  50 ms quiet, `is_waiting`) of `Key`/`KeyEvent`/`Event` (`Paste` from
  bracketed paste, `Resize`); `raw.lilac`'s `RawMode` (move-only, one
  at a time through `state.lilac`'s `raw_on`) reads through
  `Io.StandardInput.read_raw`/`has_buffered`, polls the size every
  100 ms, and its drop (and `restore`) turns bracketed paste off and
  puts the saved input mode back. Ctrl+C is a key there. Display width
  (phase 4): `Unicode.scalar_width`/`character_width`
  (`Unicode/width.lilac`, over the generated `display_width` table:
  East Asian Wide/Fullwidth and Emoji_Presentation 2, marks, `Cf` and
  controls 0, else 1; a cluster takes its first scalar's, or 2 for a
  1 with U+FE0F) and `Character.width`; `width.lilac`'s `width(Format)`
  streams through `WidthCounter` (a sink skipping CSI, OSC and two-byte
  `ESC` sequences, so styled text measures as plain), and `pad`/
  `truncate` return the scoped `PaddedText`/`TruncatedText`;
  `truncate` measures, then writes again through `Cutter`, which drops
  text bytes past the cut and passes every escape. The canvas (phase
  5, `canvas.lilac`): `Canvas` is a `List[Cell]` (a `Character`, a
  `Style`, `continued` for a wide character's right half, `is_pixel`)
  plus the frame last shown; drawing clips, and a wide character
  overdrawn by half is blanked. `open` is `RawMode.enter` (its
  `Optional[RawMode]` field), the alternate screen and a hidden cursor
  (its `@on_drop` undoes them; `new` makes one with no terminal);
  `show_to` renders the cells that differ into its `output` string
  through `over_terminal` with the writer's support (synchronized
  output, `Cursor.to` only on a jump, `ESC [ 0m` and the style's
  sequence on a change), then writes it once, and `show` first follows
  a resize. Pixels are half blocks whose colors are the cell's style.
  `key` is `read_key_timeout(0)` (a 0 ms timeout still polls once);
  Ctrl+C exits 130 unless `set_interrupt_is_key`. `FramePacer` is
  `next_frame`'s arithmetic. Tests:
  `tests/standard/src/Terminal` (`keys.lilac`: the decoder; `width`;
  `canvas`), `Io/exit_hooks`, `tests/terminal_link.rs` (cross-links
  Terminal for the six native targets), and by hand
  `examples/terminal/keys` and `examples/terminal/canvas`.
- `Standard.Sync` locks (`docs/mutex-plan.md`): `RawMutex` is the
  futex mutex over one zeroed `@bit32` (unlocked, locked, contended:
  Drepper's three states, after Rust's), plus an `owner` thread id
  (`Os.current_thread_id`, low 32 bits) that only Debug reads and writes:
  relocking from the holder panics "deadlock", unlocking from another
  thread panics. `lock` is one compare-and-swap, `unlock` one swap and a
  wake only when contended; the slow path (`lock_contended`) spins on
  `@spin_hint` while the lock is held uncontended, then sleeps in
  `Os.wait_on_address` (Linux `futex`, Windows `WaitOnAddress`, macOS
  `__ulock_wait2`). `Mutex[T]` owns its value and hands out a
  `MutexGuard[T]` (a `ref` to the mutex) whose `@on_drop` unlocks; both
  are move-only, and a Debug `Mutex` dropped while locked panics. The
  guard's `wait`/`wait_timeout` take a `Condvar` (a sequence counter)
  and carry the guard over the wait with `@discard`, on the guard so no
  call names its `T`; `Condvar.wait_raw` is the same
  for a `RawMutex`. `Mutex[T].new(v)` is a constant global: a `=>` body
  builds in place in a global initializer (`eval_built`), like a
  constant's. Tests: `tests/standard/src/Sync` (`mutex_*`,
  `condvar_queue`), `tests/run/mutex_*` and `raw_mutex_foreign_unlock`
  (the panics), and `tests/sync_link.rs` (cross-links Sync
  for the six native targets).
  `RawReentrantMutex`/`ReentrantMutex[T]` (`reentrant_mutex.lilac`)
  let the holder lock again: a `RawMutex` plus the holder's full thread
  id (atomic, read before locking) and a depth, so every lock calls
  `Os.current_thread_id`. Each guard undoes one lock, and they reach one
  value (no `wait`: it would free a lock an outer guard counts on).
  `RwLock[T]` (`rw_lock.lilac`) is a futex protocol of its own over the
  private `RawRwLock` (a count of readers and two marks for who waits, and a
  second word writers sleep on), and `Semaphore` a `Mutex[Int]` and a
  `Condvar`. `crates/lilac-cli/tests/lock_models.rs` models both over every
  interleaving: change them together.
  Standard output's lock is one, so a `@format` hook may print
  (`Sync/reentrant_mutex`, `tests/run/reentrant_mutex_foreign_unlock`).
- Elementary functions (math plan phase 5): the `Float16/32/64` functions
  (`Float64.exp(x)`, `ln`, `sin`, `pow`, `atan2(y, x)`, `sqrt`, ...: static, where
  what adjusts a number is a method, `x.abs()`; `Float` is an alias of
  `Float64`) are generated by
  `scripts/numeric_types.pl` (its `@math_functions` list and
  `math_methods`) and call `*_kernel` functions in the `private` files
  `lib/Standard/float_dd.lilac` (double-double `Dd`, `Scaled`, the final
  `finish64`/`finish32`/`finish16` roundings), `float_exponential`,
  `float_power`, `float_trigonometry`, `float_inverse_trigonometry`,
  `float_hyperbolic` and `float_special`. A kernel takes a `Float64` and
  returns a `Scaled` pair (value and binary exponent); `Float32`/`Float16`
  call the same kernel on `self as Float64`. Specials (NaN, infinities,
  zeros, domain errors) are the kernel's `Scaled.exact`. A correctly
  rounded method (the script's `%accurate`) rounds the kernel's pair when
  `Scaled.sure64`/`32`/`16` (a 2^-70 margin) says that is sure, else the
  `*_accurate` function (`float_accurate.lilac`) in `Mp`
  (`float_mp.lilac`, 384 bits) through `mp_round*`. Before all that, every
  `Float64` function tries its `fast_*` one (`float_fast.lilac`: a pair
  within 2^-63, mostly in plain doubles, rounded by `quick64` with a margin
  of 1.5 2^-63, which is NaN when unsure), and every `Float32` and `Float16`
  function its `single_*` one (`float_single.lilac`: plain
  `Float64`s within 2^-43, rounded by `quick32`/`quick16` with a 2^-42
  margin, NaN for what it leaves to the kernel). Their tables,
  `float_fast_tables.lilac` and `float_single_tables.lilac`, are written by
  `python tools/math-reference/gen_quick.py lib/Standard` with the fits of
  `minimax.py` (their bounds are certified). The tables of numbers are
  `lib/Standard/tables/*.bin`, read with `@embed_file`: as literals, 10,000 of
  them made every compile 17% slower. The slow way
  is a `private` function (`exp_slow`) behind `@unlikely()`. `float_tables.lilac`
  is generated by `python tools/math-reference/gen_kernels.py
  lib/Standard/float_tables.lilac` (constants, the kernels' tables,
  unrolled Horner evaluators): change the
  generator and rerun it. Reference tables for the tests are
  `tools/math-reference/data/*.txt`, written by `python
  tools/math-reference/gen_tests.py [function]` (checked in, and
  `math.rs` regenerates a few to compare; standard library Python,
  `reference.py` computes with `decimal`; the output is deterministic).
  `crates/lilac-cli/tests/math.rs` checks them in Debug and Release,
  `tools/math-reference/stress.py <function> <width> <rows>` checks fresh
  random rows, `tools/math-reference/worst/*.txt` (CORE-MATH's hardest
  inputs, picked by `pick_worst.py`) join every `Float64` table, and
  `bench/math` (with `bench/math/c` for the C library) is the hand-run
  benchmark. A new function needs a `Spec` in `gen_tests.py`, a
  `Table` in `math.rs`, and a line in `numeric_link.rs`'s `MATH_*` lists.
  A kernel's `///` accuracy is stated by `accuracy_text` in the script.
- Compiler-generated symbols use the reserved `.lilac.` namespace
  (`.lilac.byte_buffer_ptr`, `.lilac.start`, `.lilac.memcpy`). User
  identifiers cannot contain `.`, so the namespace is collision-proof; the IR
  verifier also rejects duplicate function names.
- An ELF object spells a hook's `@` as `$` (`lilac-codegen-llvm/src/elf.rs`,
  applied just before an object is written), since GNU `ld` cuts a name at
  an `@`; `demangle_text` writes it back.
- `inkwell` is still confined to `lilac-codegen-llvm` (see above); the runtime
  move does not add LLVM dependencies elsewhere.
- The single pointer-width rule lives in `lilac-target` and funnels through
  `Arch::is_64_bit`. Typeck and lowering read
  `Target::bit_native_width()` (which calls `Arch::is_64_bit`), and
  `lilac-codegen-llvm` (`LlvmBackend::new` takes the `Target`) reads
  `Arch::is_64_bit` to pick `@bit_native`'s LLVM width. Because both funnel
  through `Arch::is_64_bit`, their widths cannot drift. Typeck takes the whole
  `Target` (`Options::target`), lowering takes it as a `lower` argument, and
  `LirModule::target` is a `Target` (printed as its triple).
- `Target::to_triple` is the LLVM/Clang triple: `Arch::llvm_name` renders
  `x86` as `i686` (the user-facing and `@builtin` name stays `x86`; `parse`
  reads `i686` back). `Target::parse` refuses a pair no C ABI exists for
  (`ParseError::Unsupported`: WebAssembly with a vendor or an OS), so every
  accepted triple builds an LLVM `TargetMachine` (`target_tests` in
  `lilac-codegen-llvm`). `Target::supported()` lists one target per
  accepted architecture and OS pair.
- The target machine's CPU and features are `Arch::baseline_cpu` and
  `Target::baseline_features`: `pentium4` on 32-bit x86 (SSE2; x87 rounds
  twice), `+vfp2` on 32-bit Arm (and Armv7 Thumb on Windows, which runs no
  Arm code), else `generic`.
- `build.cpu` (`lilac_target::Cpu`: baseline, native or a named one) asks for
  more. What each can do is `cpu/table.rs`, written by `tools/cpu-table/gen.py`
  from Clang, so the driver and the editor know it without LLVM
  (`@builtin.Target.Features`, `builtin::Facts::features`); `native` asks the
  running processor. `Cpu::fits` is the command's check (`check_cpu`), and
  `LlvmBackend::with_cpu` the backend's. `builds.rs` checks arms with every
  feature and with none. Results never depend on it: `tests/cpu.rs`.
- An optimized build copies an aggregate of up to four scalars with no
  padding scalar by scalar (`Lower::small_parts`): a wide read right after
  narrow writes makes the processor wait.
- An optimized object's functions are internal (`keep_private`), so LLVM
  knows every call; what is called from outside is the backend's own. In
  Release (not Release-Small), one that passes a small structure may cost more
  and still be inlined, and one called only from `@unlikely()` arms never is
  (`inlining.rs`). LLVM's
  SLP pass is off (`LlvmBackend::pass_options`), and `.lilac.fma.64` is
  `noinline`: inlined, it makes the small functions around it too big to inline.
- 64-bit Arm with no OS is `+strict-align`: before a program sets up the
  memory unit, an unaligned access faults.
- Debug builds (`O0`) run two passes, `always-inline`, so a
  `=>` function is no call, and before and after it `sroa`, which puts temporaries in registers (a loop is
  8 times quicker for it, 29.2). Named variables stay in memory for the debugger:
  `Debug::keep_in_memory` gives their addresses to an empty line of assembly (never in an optimized build:
  it more than doubled the time and the code).
  They zero a place of up to 64
  bytes with stores (`Lower::zero_with_stores`): without optimizations LLVM
  calls the `memset` function for every `llvm.memset`, even of one byte. A place
  that every block writes before it reads (`lilac_ir::written_first`) isn't zeroed at all.
- Checking the compiler's own output (`docs/roadmap-done.md` 7.4):
  `lilac_ir::verify` and LLVM's `Module::verify` run only under
  `Config::verify_ir` (`LlvmBackend::with_verify`): on in a compiler built
  with debug assertions, so in every test, else with `--verify-ir`. They
  find the compiler's mistakes, never the program's; the live checks
  (`E031`, `E078`) always run.
- Debug information (`docs/roadmap-done.md` 8.1): under `Config::debug_info`
  (`build.debug-info`, `--debug-info=`, on in Debug like stack traces)
  the driver keeps `lilac_ir::debug::DebugSources` (each `FileId`'s path
  and lines, the functions' source names; `Session::take_debug_sources`,
  whose relative paths the CLI places in its working folder), and
  `LlvmBackend::with_debug` writes it (`crates/lilac-codegen-llvm/src/debug.rs`):
  a `DISubprogram` per function not `LirOrigin::Compiler` with a line in
  a file on disk, at its first located span, named as in source, and on
  each instruction its span's line and column (`Lower::lower_func`; an
  instruction from another file sits in a lexical block of that file, a
  dummy span is line 0). CodeView on Windows, linked with `/debug` (or
  `-g` through a C driver) into a PDB (a library's goes to `name.1.pdb`
  while a debugger keeps `name.pdb` open: `link::free_pdb`); DWARF 4
  elsewhere, left in the
  objects on macOS. Every part of a split module has its own unit.
  CodeView knows an inlined function by its name and its type alone, so what may share its
  name, a hook or a closure, has its real type there (`Debug::slots`), or they would have each
  other's lines.
  A PDB also holds how debuggers show values (10.2): types are spelled as
  C++ on Windows (`lilac_ir::natvis::spelling`), the build writes
  `obj/<name>.natvis` for the eithers (`natvis::text`, from
  `DebugSources::variants`), and `link.natvis` names a library's or the
  project's. `Standard`'s is `standard.natvis`: it reads private fields, so
  change both (`standards_natvis_names_what_is_there`). Try one with `cdb`:
  `dx name`.
  lldb's counterpart is Python: the build writes `obj/lilac_<name>.py`
  (`lilac_ir::lldb`, from `lldb.py`) for the eithers, which loads the files of
  `link.lldb`, such as `standard_lldb.py`. `tests/lldb.rs` runs it live; on Windows
  set `LILAC_LLDB` to an lldb with Python (a JetBrains IDE has one).
  Variables (8.2): lowering lists each function's named parameters, outs
  and locals (`Lowered::variables`, `lilac_ir::debug::LirVariable`) and
  each layout's type as written (`Lowered::type_names`), and
  `Debug::declare_variables` declares them after the entry block's
  allocas, each in the scope of its block (`LirVariable::block`,
  `Debug::add_blocks`; an instruction's is the innermost around its span), with types built from `LirModule::layouts` (`Debug::ty`: an
  either is its tag and a union of payloads; a layout met again through a
  `ref` is a forward declaration).
  `tests/build.rs`'s `debug_builds_say_where_the_code_came_from` reads it
  back with `llvm-pdbutil`/`llvm-dwarfdump`.
- Writing in parts (`crates/lilac-codegen-llvm/src/parts.rs`, 7.4, 22.3, 29.3):
  `Backend::emit_objects` writes a module as several objects. At `O0` a
  module is split by its size into up to `MOST_PARTS`, a power of two
  (`automatic_count`; `LlvmBackend::with_parts` forces a count,
  `LILAC_CODEGEN_PARTS` in `lilac build`, which the run tests set to 3),
  never a shared library on ELF (`library::hide` makes its functions local)
  or `build.emit = "object"`. `parts::plan` puts the functions of one source file
  in one part (`LlvmBackend::home`; a large file in a few, by function name), so an
  edit moves no other function, and gives a part `available_externally`
  copies of the `=>` functions it calls, so they still inline. **A part holds
  only what its functions use**: `Lower::function` and `Lower::data_address`
  declare a function or define a constant when it is first asked for, so never
  call `module.get_function` for a function of the program. Its functions go
  by name and its private data has no names (`forget_private_names`), so
  numbers like `c12` do not reach it. Up to `MOST_THREADS` threads share the parts
  (`parts::shares`), each lowering, checking, inlining
  (`optimize_settings`, then `globaldce`) and writing its own, in a `Context` per part, and meet at a
  `Barrier` after each step (`parts::Steps`, which a thread that panics
  meets too) so `--timings` times the steps. Part 0 defines what there is one
  of (`Lower::defines_shared`): the globals (external there, declared
  elsewhere), the thread slots (elsewhere declared, with a copy of
  the function that finds one, to inline), `native::define`, the entry, exports' C entries and assembly;
  another part makes the backend's other routines internal
  (`keep_own_routines`). The objects are `name.obj`, `name.1.obj`, ...
  (`build::part_path`), linked together.
- An optimized build is split by size too (29.3; `parts/optimized.rs`, never Release-Small), but
  LLVM only sees one part at a time, so a part has `available_externally` copies of what it might
  inline (`copies`, by `Costs`), a function named in one part only is internal there (`Held::Private`), and
  what is decided from the whole program (`inlining::called_only_unlikely`) is among what
  a part reads. `LILAC_CODEGEN_PARTS=1` against 16 shows what splitting costs: `bench/` run with both.
- How functions call each other is `lower/convention.rs`: small places by value, in and out, the rest by address,
  decided from the slots' types alone, since a call through an address must agree. Whatever calls or
  defines a place-ABI function goes through `call_places`, `enter` and `leave`, and backend text that names one
  (`threads.rs`) must match.
- Reusing the last build (`docs/roadmap-done.md` 22.3). A part's `Origin` is a
  fingerprint of its LLVM code before any pass and of how it is to be written
  (`LlvmBackend::origin`): whatever can reach the object is in there. When `lilac
  build` still has an object of that origin (`lilac-cli/src/kept.rs`: `<name>.kept`
  beside the objects, with each one's contents' fingerprint, by one
  compiler), the part goes no further. So LLVM code must come out the same for
  the same functions: no order of a `HashMap`, no path or time.
  Before that, `reads.rs` makes a number of all the lowering of a part reads
  (`Origin::reads`, from the LIR): with an object made from the same, the part is
  not even lowered (22.5). **Whatever `Lower` and `Debug` read of the program must be
  in it**, followed by contents, never by number (`c12`). The first part, which
  reads everything, has none. With `with_verify` (so in every test) each part is
  lowered all the same and a different result is an error.
  `lilac-cli/src/unchanged.rs` skips a build when nothing it read changed: `WatchedFs`
  notes every file, folder and link the driver looks at, `<name>.built` keeps
  them with the linker's inputs and the program made, and `Request::key` is what
  was asked for. **A new setting or variable a build reads goes in that key** (all of
  `Settings` is), and a file read past `Fs` in `note_done`. It never skips for a C
  compiler's link, iOS, tests, `--timings` or a build that warned.
  `lilac build --watch` (`watch.rs`, 22.4) builds in a loop with one `Watch`: the
  `ParsedFiles` the loader finds through `Fs::parsed` (a tree is used again for the same
  text under the same `FileId`), and what the last build read, which it looks at
  by listing folders (`Places::glance`). `--watch=until-input-ends` (`Until`) is for a
  program that starts it: it exits when its standard input ends, so a program it
  starts must not inherit that (`Command::output` doesn't). `unchanged::matters` says which of a folder's entries
  count. The passes' outputs live in `Output::passes` so that `cmd_build` can end
  without freeing them.
- Compiling again from the last compile (22.5; `Config::keep_compile`, the watch's).
  `Session::last` (`lilac-driver/src/again.rs`: `LastCompile`) holds the files, the
  type table, the HIR and what the checker knew (`lilac_typeck::Retained`). When an
  edit left every declaration as it was (`lilac_module::outline`: the tokens outside
  functions' blocks), `lilac_typeck::recheck` checks only the functions of the edited files
  (all of them: their spans moved) and runs the passes over the whole program again.
  **It may only succeed**: with any diagnostic, or anything it cannot tell (a closure
  in the file, `@entry`, a generic without an instance), the full compile runs, so
  errors have one wording. So:
  - What a body's check reads of *another* function must be its declaration. A new
    rule that looks into a block belongs in `Checker::check_whole`, or the edited file has
    to be more than that block.
  - Whatever a body asks for goes through `request`, `request_call` or `use_hook`, which note who asked
    (`GenericErrors::origins`): `drop_unused` drops what no body asks for now. An answer
    kept from an earlier body must not hide a later one's use.
  - A pass over the whole program that changes bodies saves them first
    (`Checker::originals`).
  - `@builtin.Build.fingerprint` changes with every library edit: used outside blocks, it
    makes each a full check.

  `crates/lilac-cli/tests/rebuild.rs` compares each object with a build from
  nothing after each of several edits: add new kinds of edits there.

## Layouts (`lilac-layout`)

- **Layouts are C layouts.** An `structure` is the C struct with the same
  fields in the same order on the target (equal `sizeof`, `_Alignof`,
  every `offsetof`); fields are never reordered; an empty structure is size 0,
  align 1. `Target::scalar_layout(Scalar)` in `lilac-target` is the one
  table of C ABI scalar sizes and alignments (8-byte scalars align to 4 on
  32-bit x86 off Windows and on 32-bit Arm on macOS; the 128-bit float to
  16 everywhere; otherwise natural); `Target::max_object_size` is the
  target's `isize::MAX`.
- `lilac-layout` (depends on `lilac-target` only) is the one layout
  function: `struct_layout`, `array_layout` and `tagged_layout` compose
  from `SizeAlign`s, `layout` does a whole `Shape` tree, and all
  arithmetic is checked (`TooLarge`, never a wrap).
- **Vectors are C's `vector_size` ones** (`vector_layout`).
- **Eithers are tagged unions**: the C `struct { uintN_t tag; union { P0
  p0; … } payload; }` (`tagged_layout`), the union one member per payload
  variant, none when no variant has a payload; no niche layouts.
  `lilac_hir::Layout::slots` is the one place that says what an either holds
  (`tag`, then each payload by variant name); typeck sizes it with
  `tagged_layout` and lowering lays it out as `LirLayoutKind::Tagged`, so
  every payload field has the payload area's offset and `payload_field`
  stays a field index.
- Tag numbers (`docs/c-interop-plan.md`, step 1;
  `lilac-typeck/src/tags.rs`): `Name: either(T) { … }` fixes the tag
  type (`ItemKind::Enum::tag_type`, `Def::tag_type`): a bit type, or a
  structure of one field (nested, no RAII hook) such as `Uint32`, else
  `E091`. `QUIT = 0x100` (`EnumVariant::tag`, `Def::tag`, after any
  payload) is an integer or character literal, or a negated integer one
  (which needs a tag type); a variant with none takes the previous
  number plus one, from 0. A number fits the width signed or unsigned
  (`E091`), and two variants with one are `E020`. `Layout::Enum` keeps
  `tag` (the `@bitN` container: the declared type's scalar, a
  `@bit_native` one at its fixed width; else the smallest holding the
  largest number, which matches the old count rule), `tag_type` and
  `numbers` (two's complement at the width). The constant evaluator
  keeps variant indices; only lowering (`variant_value`,
  `pattern_test`) and global encoding write `Layout::tag_number`.
  `@tag(x)` reads the number as the tag type (`HirExprKind::Tag`),
  `@is_tag(T, n)` tests it (`IsTag`) and `@from_tag(T, n)` builds a
  payload-less variant (`FromTag`, `E091` on an either with payloads),
  panicking with "no variant has this tag number": lowering
  (`lilac-lower/src/tags.rs`) tests one range per run of consecutive
  numbers. A zeroed either holds tag 0, which may be no variant's. `==` is a `memcmp` over every byte, so every either
  write is a whole value: `variant_value` builds in a zeroed temporary,
  copies are whole-object, and globals encode over a zero object; nothing
  writes one payload into a place that held another variant.
- Tagless eithers (`docs/c-interop-plan.md`, step 2): `Name: tagless
  either { … }` (`ItemKind::Enum::tagless`, `Def::is_tagless`; `tagless` is
  contextual, only before `either`; a tag type or `= n` on one is `E001`)
  is a C union: `Layout::Union` (`union_layout`, every payload at 0, no
  tag; `LirLayoutKind::Union`, an abi `Shape::Union`). `fields_of` lists
  its payloads, so each is a field place (read, assigned, borrowed, per
  field in the ownership pass), and `variants_of` lists them as payload
  variants, so `T.name(v)` builds one (`variant_value` with no tag: the
  rest of the bytes zero). It is never matched (`check_scrutinee`), never
  a structure literal and has no `@tag` (`E088`, `Checker::is_union`);
  every variant has a payload, and a payload with an RAII hook is `E089`
  once hooks bind (`TypeLayouts::unions`, beside `check_array_hooks`), so it
  copies, drops and compares as bytes.
- Typeck lays out each concrete structure, either and array type when
  `ensure_type` first builds it (`layout.rs`, `TypeLayouts::sizes`); one past
  the limit is `E067` at the field or array length that crossed it, through
  `emit_requirement` (`Requirement::Size`), so a generic instance folds it
  into `E042`. Templates are never laid out. A `ref`'s referent met
  while a type is laid out waits in `TypeLayouts::deferred_refs` until the
  whole by-value nest holding it is `Done`, then is laid out with the
  nest's outermost type still on `type_stack` (so growth through a `ref`
  still meets `E051`): laid out inside, it would find the nest's field
  types `Active` and report a false `E053` (`Holder { a:
  Optional[NodeRef] }` before `Node`, where `NodeRef` holds a `ref Node`).
- Lowering fills `LirModule::layouts` (`LirLayout`: kind, size, align, and
  each field's offset) once, from `lilac-layout`; everything after reads it
  (`lilac_ir::size_align` is a lookup, global initializers use the field
  offsets). The verifier recomputes every layout for the module's target;
  the LLVM backend sees aggregates as `[size x i8]` and computes none.
  `builtin_fields` / `builtin_layout` are the builtin aggregates'.
- Conformance: `crates/lilac-layout/tests/c_conformance.rs` declares a
  corpus in C with `_Static_assert`s and checks it with the toolchain Clang
  for every supported target (skipped without Clang);
  `crates/lilac-lower/tests/enum_c_layout.rs` does the same for the
  layouts lowering gives a corpus of real Lilac eithers (the C shape from
  the HIR kind, the numbers from `LirModule::layouts`); `target_tests` in
  `lilac-codegen-llvm` compares the scalar table with LLVM's data layout
  for every target `parse` accepts.

## Folder modules and visibility (M6a)

- `lilac-module` is the folder loader: it discovers the root folder, reads every
  `*.lilac` file directly in it, and runs a `using` fixpoint over an injected
  `Fs` trait (the driver stays I/O-free; `lilac-cli` supplies `StdFs`, the
  language server `OverlayFs`). A folder is one namespace and its files
  merge. `E025` is the module-load error: a missing/not-a-directory `using`
  target, an unreadable root folder, an unreadable file, or a folder
  reached by a second path. `Fs::canonicalize` names a folder with links
  resolved (`OverlayFs` canonicalizes a path only open documents give
  below its nearest folder on disk), and `Loader::reach` keeps each loaded
  namespace's canonical folder (`Loader::folders`): a second path to one,
  such as a link `A/B -> A`, is `E025` "folder `A.B` is `A` again (through
  a link)", once per path, and is neither loaded nor walked ("through a
  link" only when `Loader::through_link` finds one on either path). The
  root folder counts only when the root namespace loads it (not for a
  file argument or a lone library namespace). A library mounted inside
  the tree being walked (a vendored library, `Loader::mounted_at`) loads
  once, under its mount name: the walk skips its folder silently, unless
  it reaches it through a link, and a `using` naming it by its path in
  the project is `E025` "folder `vendor.Util` is mounted as library
  `Util`" with the `using` to write.
- `lilac-resolve::resolve` builds one definition table (`Resolved`): every
  item, member, field and variant is a `Def` addressed by `DefId`, namespaces
  are `NsId`s, and each file has a `FileScope` (its visible-name map, already
  filtered by visibility and reach). Typeck and lowering look names up through
  `Resolved::lookup` with the file's id (`E029` on an ambiguous use).
- Libraries: `--lib=Name=dir` and `lilac.toml`'s `[libraries]` (the
  language server's `lilac.libraries` setting is its `--lib=`) mount `dir`
  as the top-level namespace `Name`;
  `Config::libraries` carries them into `lilac_module::load_with_status`.
  `using *.A` is relative to the importing file's namespace.
- Projects and mounted libraries load whole: after the `using` fixpoint
  the loader reaches every identifier-named folder under the root and each
  library (`Loader::reach_children`; a missing library folder is `E025`),
  and typeck already checks every non-generic item, so unused code is
  checked and the editor compiles every project file in its project. The
  root skips the build folder (`build`, or the manifest's `build.dir`) and
  a library's mount name, and any tree a folder with its own `lilac.toml`
  (another project, such as `libraries/SDL/tests`); a root with no `*.lilac` file (a folder of projects) loads
  only what `using`s reach. `using` is visibility only. DCE prunes unused functions, data and type layouts
  (`prune_layouts`), so an unused library emits only its `export`s. Extern `ref` slots
  lower as `ref #unknown` (casts at each call), so declarations of one C
  symbol that differ only in pointee merge. Under `build.check-unused = false`
  (`Options::check_unused`, `lilac build` alone) what a library declares
  is checked once something uses it (`Checker::waits_for_use`): its functions and
  types on request, its hooks parked (`use_hook`), its constants through
  `Worklist::constants`. What is used with no request to see stays eager: `export`
  and `assembly` functions, globals, RAII and access hooks, platform hooks. A new
  way to reach a declaration must go through one of those;
  `crates/lilac-cli/tests/check_unused.rs` compares the programs. `lib/Standard`
  is only usable mounted (`--lib=Standard=lib/Standard`); the run test
  `tests/run/stdlib` exercises all of it.
- `using A.B as Name` (`ItemKind::Using::alias`, `lilac_module::Using::alias`)
  loads `A.B` but imports none of its names: the resolver binds `Name` in
  the file's `FileScope::aliases` (`Resolved::alias`), and `lookup_head`
  tries it before the visible names, so it shadows ancestor-reached and
  imported names and namespaces. An alias named like an item of the file's
  own namespace, or a second alias of one name, is `E054`
  (`collect_aliases`). Locals shadow aliases; a failed member access on such
  a local says so (`Checker::shadowed_alias`).
- Conditional items (`ItemKind::Conditional`: a top-level `if` chain or
  `match` over items) are decided once the program is resolved, which
  happens once per compile. The resolver defines the items of every arm and
  marks each `Def` with its arm (`Def::arm`; `lilac-resolve/src/conditions.rs`:
  `Resolved::conditions`, each with a `selector`, an `if`/`match` value of
  the arm index). `Resolved::bind` fills the namespaces' items, `hooks`,
  `tests` and file scopes from the live declarations only, and
  `Resolved::ids` lists the live ones, so walk those, never `defs`.
  Two arms may declare one name; clashes (`E020`, `E054`, `E055`) are
  reported once no condition is open. `lilac_typeck::decide_conditions`
  (`conditions.rs`) runs in rounds over the open ones (in live code,
  undecided): check just their selectors and the constants and functions
  those use (every hook body is parked, `Worklist::park_hooks`, and queued
  when checked code uses it; `check_used`), evaluate them, and tell
  `Resolved::decide`. A selector that fails to check waits while others
  progress, then reports its in-condition errors (or `E039`); one that
  checks but is not constant is `E039`. The rounds and the final check
  share one `Types`, so the editor sites inside the conditions are
  ordinary ones (`HirProgram::take_sites`/`add_sites`). The loader loads
  every arm's `using`s (`FileUnit::arm_usings`).
- Arms this build does not pick (`lilac-driver/src/builds.rs`,
  `Config::check_arms`: set by `check`, `test` and the editor) are checked
  after the program, each in a build that picks it: a clone of the
  undecided `Resolved` whose `@builtin` constants say the other facts
  (`state`), for each other OS, then modes, then libc, then those inside
  another system's arm. `lilac_typeck::check_arms` checks only what the
  picked arms declare and what that uses (`Worklist::only`, hooks parked).
  One no build picks is forced (`Resolved::force`), and a name it misses
  that a dead arm declares is not reported. Only errors inside the arms
  count, with a note naming the build; a mounted library's arms are
  skipped (`Session::is_own`). `crates/lilac-cli/tests/arms.rs` has the
  cases.
- Visibility reach is ancestor-public + descendant-private (Rust's rule). A
  top-level `private { … }` excludes an item from `using` (importers see it as
  unresolved, not `E026`); an structure-member `private { … }` reaches the same
  way (the type's namespace and its descendants, `Checker::private_denied`
  over `Resolved::reaches`, so `Shared` and `Weak` build each other) and gates
  any other access with `E026`. Top-level hooks are unit-global and carry no
  namespace prefix.
- Paths (`lilac-typeck/src/paths.rs`): a type name is a dotted path
  (`A.B.Type`), and an expression member chain is flattened into one
  (`Checker::qualified_name`) while it walks namespaces;
  `Checker::lookup_item` resolves every name and path. Locals, generic
  parameters and the own type's names (below) come first. The head is the
  file's name, else a namespace by reach (`Resolved::namespace_named`), and
  each step is `Resolved::ns_member` (an item, a `private` one only within
  reach, else a child namespace); an item ends the path. `@builtin` is an
  ordinary top-level namespace in this.
- Types are top-level only: the resolver rejects an `structure`/`either` in a
  type's body as `E036` (`Collector::nested_type`) and defines nothing for
  it. The parser still accepts the syntax (also in either bodies) so the
  error is that one, not a parse error. A type alias (`Name: alias Type`,
  `DefKind::Alias`) follows the same rule.
- Type aliases (`lilac-typeck/src/aliases.rs`) are transparent: an alias
  is its type's `TypeId`. Typeck resolves every alias first
  (`Checker::resolve_aliases`, before the hooks, except one over a type
  with a computed array length, in the alias's own file scope, memoized; a cycle is `E074`), so an alias's error is never folded
  into an instance's `E042`; `resolve_named`, `static_receiver` and
  `check_struct_lit` then see through it. `Types::add_alias` records it
  for display only (a type spelled with arguments that one alias names
  prints as the alias); mangling and layouts never see aliases.
- Member constants (`NAME: Type => value` in a structure or either body, a
  `DefKind::Const` whose `parent` is the type): a static access
  `Type.NAME` (`Checker::static_member`, also `Generic.NAME`,
  `Generic[X].NAME` and a parameter's `T.NAME`) tries the type's constant
  (`member_constant`) before a variant, and a miss on a non-either is
  `E021` through `emit_requirement` (`missing_constant`). A constant is
  checked in `const_env`: the type as `owner` (its private members
  reach), no generic parameters (one value for every instance;
  `owner_param_note` says so). Never reachable through a value; `=` in a
  type's body is a parse error (`E001`).
- Own names (`lilac-typeck/src/own.rs`): in a body whose `Env::owner` is
  a type (methods, hooks, member constants), the type's constants and
  static functions (`Def::is_own_name`) are bare names, after locals and
  generic parameters and before aliases and items: `check_name`
  (`own_value`), `check_named_call` (`own_call`), and `static_receiver`
  and `path_prefix` stop at one (a value, not a path head). A static is
  instantiated at the own type's arguments (`own_type`, as bare `self`
  is typed); a generic type's member constant has none, so naming one
  there is `E021`. A miss naming a field or method gets
  `own_instance_help`; did-you-mean includes `own_names`. The editor
  completes them in the type's span (`Scope::own_type`).
- Namespace qualification: every non-root symbol/type is prefixed by its dotted
  namespace path (`A.B.foo`, `A.Object.Method`). A **root free function is
  `.root.`-prefixed** (`.root.foo`, `lilac_lower::namespace_prefix`) so it
  can never take a C symbol (`main` too), and root types and
  their methods stay unprefixed (`Object.Method` already has a `.`).
  `extern` and `export` symbols stay unmangled, and a file argument on the CLI
  is single-file mode (its parent is not a project root).
- Types in symbols (`lilac-ty/src/mangle.rs`, after Rust's v0): the
  readable path stays, and types go in regions, `[…]` for generic
  arguments (`GenObject[m].get[y]`) and `(params E returns)` for a hook's
  signature (`GenBox[m].@on_drop(RI6GenBoxmEE)`), with every repeated type
  or path a backreference, so a symbol is linear in the distinct types it
  names (`IR_SPEC.md`, "Symbol names", has the grammar). `Types::mangle`
  names a type (layouts, glue), `mangle_args`/`mangle_signature` write
  regions, and lowering caches each type's name (`Lower::type_names`).
  `lilac_ty::demangle` (bounded, `None` for a malformed region) and
  `demangle_text` read them back; `lilac demangle` is the CLI filter.
  There is no type length limit: every walk over a type memoizes by
  `TypeId` (`substitute`, `ensure_type`, `has_hooks`, …), and
  `Types::display`/`display_ref` are bounded (`DISPLAY_LIMIT`).

## Extern C ABI (M6b)

- `extern` declarations and calls use the platform C ABI on the LLVM backend:
  bit integers by value, `ref T` → pointer, structures and eithers by value as
  their C struct, 0 outs = `void`, 1 out = the C return value, and an
  unmangled symbol: the `extern "name"` link name, else the declared name
  (`lilac_lower::extern_symbol`). `>1` out, an array, an empty type or an
  aggregate where `Target::passes_c_aggregates` is false (32-bit Arm
  macOS) is `E028` (`c_slot_problem`). A structure wrapping one scalar
  passes as that scalar (`abi_slot`), even where C would pass the struct
  differently.
- Aggregates by value (`lilac-codegen-llvm/src/abi.rs`, pure Rust):
  `classify` takes each slot's `Shape` (a struct, union, array or scalar
  tree built from `LirModule::layouts` by `Lower::shape_of`; a tagged
  layout is the tag then a union) and returns a `Pass`/`Return` per slot,
  mirroring clang's `TargetInfo` for every supported target: SysV x86-64
  eightbytes with register exhaustion, Win64 power-of-two sizes, i386,
  AArch64 HFAs (AAPCS and Darwin), 32-bit Arm, RISC-V and wasm.
  `lower/c_call.rs` turns that into LLVM: `CSignature` (the function type
  plus `byval`/`sret`/`align`/`alignstack` attributes, on the
  declaration and every call site), `c_call` (extern calls and `call c`
  through `CTarget::Func`/`Pointer`) and `emit_export`.
  `crates/lilac-cli/tests/c_abi.rs` emits a generated corpus of structures
  and eithers through `emit-llvm` and clang for every target `Target::parse`
  accepts and compares the normalized signatures; `tests/run/c_abi_objects`
  calls real C both ways (`// c-source:`). Change the classifier only with
  that test green.
- Small scalars in C calls: sizes in the compiler, signs in the bindings.
  Most C ABIs pass an 8- or 16-bit scalar in a wider register and trust
  the writer to have filled it. Lilac zero-fills (`zeroext`,
  `Lower::extension` in `c_call.rs`) every one it hands to C, on every
  target: a call's arguments and an `export`'s result (RISC-V 64 also
  sign-fills 32-bit ones), and marks nothing it receives. Lilac's types
  have no sign there, so a signed 8- or 16-bit parameter is declared
  `CInt` and the caller converts with `as`, which fills it: write a
  hand-written `extern` so too. `lilac-bindgen` does (`widen_signed`),
  but for one past the eighth integer argument, which Apple arm64 packs
  on the stack by size (listed in `SKIPPED.md`); a callback's parameters
  keep their sizes, and its signed small result is `CInt`. Nothing inside
  a structure is filled. `c_abi.rs`'s `small_scalars_fill_their_registers`
  compares with clang on every target.
- Externs sharing a link name lower to one `LirFunc` (named by the link
  name); `check_extern_signatures` makes a signature mismatch `E028`.
- Variadic externs (`...`, `FuncDecl::variadic` → `LirFunc::variadic`,
  printed `in ...`): typeck checks the extra arguments
  (`check_variadic_arg`), `lilac_ir::is_variadic_arg_type` is the accept-set
  the verifier shares, and LLVM gets `fn_type(…, true)` with the extras
  passed by value.
- `E028` is validated pre-codegen in the driver via
  `lilac_lower::check_extern_signatures`, so `check`/`emit-llvm` report it as an
  ordinary diagnostic rather than a backend failure. `lilac_ir::is_c_abi_type` is the single accept-set shared by that
  frontend check and `lilac-codegen-llvm`'s signature lowering, so they cannot
  drift.
- `export` (`FuncDecl::is_export`) is `extern` with a body: C calls it by
  its unmangled symbol. The resolver checks it (`E055`, `check_exports`:
  top-level, not generic, no other `export` or `extern` of the
  symbol); `check_extern_signatures` checks its slots (`E028`). It lowers
  as an ordinary place-ABI function with `LirFunc::export` (a
  `LirExport`: the symbol and the C slot types), and the backend emits the
  C entry (`Lower::emit_export`: arguments into stack slots, a place-ABI
  call, the out returned). Direct Lilac calls skip it. The driver roots
  every export in DCE once the module has a root (`main` or the entry
  stub); `--export` is gone.
- Function values (`docs/function-values-plan.md`, phase 1): a function
  value is `ref function (…) …` (`ref export function (…) …` for C), the
  function's address. A function type's outs are `nothing`, one slot or
  a parenthesized list (`Parser::parse_type_outs`, Go's rule), so one
  ends at its out inside a slot list; a declaration may write its outs either way
  (`parse_out_slots` hands a `(` to `parse_type_outs`; no type starts
  with `(`), and `Types::display`, the demangler and the editor's
  `render::type_outs_text` parenthesize more than one out. A type body's
  `name: function` is always a method (`parse_func_rest`). A bare function type is `E077`
  (`Checker::bare_function_type`) except as an alias's target, and it
  recovers as the `ref` type. `ref f`, `ref A.f` and `ref Type.method`
  build `HirExprKind::FuncRef` (`Checker::func_value`: a method's receiver
  is its first parameter; a name without `ref` is `E077`: `Naming`,
  which `check_name`, `static_member` and `own_value` pass on). A generic
  function's value is one instance (phase 4): `ref id[@bit32]` parses as
  an `Expr::TypeApp` and `ref Box[@bit8].convert[@bit32]` (brackets past
  anything but a path) as an `Expr::Instance`; `check_type_app` rebuilds
  the path's chain (`paths::path_expr`) and `check_instance_value`
  resolves it with `Naming::generic_args`, which `func_value` appends to
  the owner's (`E044` on a wrong count, none inferred). Any expression
  of the type is callable (`Checker::value_call`, `E022` otherwise) as
  `HirCallee::Value`; a
  member call `value.f(x)` is a method or a field call by what `f` is.
  Lowering (`Lower::emit_call`) reads the callee into a place first, then
  the arguments, then loads it into a register in the call block (a
  register lives in its block), and calls `LirCallee::Reg`, or `CReg`
  through `emit_c_call` (`Callee::Place`) for C. A function reference is
  opaque like `ref unknown` (`Types::is_opaque_ref`): never
  auto-dereferenced, no fields, `@read`/`@write`/`@drop` `E010`, `==`
  compares addresses; `Types::read_type` is the type a place of it reads
  as and `value_type` restores the `ref` on an expected `TypeId`. Casts go
  only through `ref unknown` (`check_cast`; another function type is
  `E010`). `lir_ty` makes a bare function type an ICE. Addresses are
  identities: the backend never sets `unnamed_addr` on a function
  (`codegen.rs`'s `functions_keep_their_addresses`).
- Any function, and closures (SPEC §4 "Closures"; `lilac-typeck/src/closures.rs`):
  a parameter typed `function (…) …` with no `ref` has a hidden generic
  parameter (`FuncDecl::add_implicit`, named `.param`; `FuncDecl::implicit`
  counts them, `written_generics` the others), and `Declarations::bounds` keeps
  what it says (`Bound`). `infer_arguments` checks such an argument last
  (`function_argument`, `Checker::check_function`), and `FnCx::stated` has the body
  call it as declared. What it may be: a closure, a structure with a `@call` hook,
  or `Resolved::plain_function` (a synthetic structure over a function's address).
  A call's argument may leave out the word `function`, and the `()` before a block
  (`Parser::parse_argument`, `short_closure_follows`: what follows the `(…)` says);
  elsewhere that is `E001` (`closure_outside_call`). The tree is the same.
  The parser lists each `Expr::Closure` in its function (`FuncDecl::closures`,
  with every name in it), and the resolver defines three synthetic items for it
  (`ClosureIds`: an owning type, a scoped one and the function), which
  `Resolved::ids` leaves out. `check_closure` checks the body in an `FnCx` of its
  own, inside the function around it and with its generic arguments; each variable
  it names is a hidden `ref` local of that name, bound to a field of the closure
  (`Captured::binds`). One it never changes is `readonly` (`Uses`), and a closure
  that changes any takes itself by `ref` and is not shareable (`Threads::changes`).
  So the ownership pass, `E080`, `E099` to `E103` see an ordinary scoped structure.
  `crates/lilac-cli/tests/closures.rs` is the table of cases: add new ones there.
- Warnings (`docs/warnings-plan.md`): only what is never wrong, or can say in
  the code that it is meant. `Sink::warn` reports one, `W001` is the only one.
- Assembly functions (`name: assembly function (…) … { "line" … }`;
  `assembly` is contextual, only before `function`; `FuncDecl::assembly`,
  `parse_assembly_lines`, `Form::Assembly`): an `extern` (`is_extern`, so
  typeck, calls, `E028` and lowering's `extern` are unchanged) whose
  lines lowering puts in `LirModule::assembly` (`LirAssembly`, printed
  `assembly "symbol"`). The resolver checks it like an `export`
  (`check_exports`, `E055`: top-level, not generic, defines its symbol).
  The backend appends each as module assembly (`assembly.rs`: `.globl`,
  ELF `.type`/`.size`, COFF `.def`, `_` on Apple and 32-bit Windows).
  A mounted library's that a built program doesn't reach is dropped
  (`drop_unused_assembly` in `dce.rs`), so most programs start no child.
  `lilac build` first assembles them in a child `lilac assemble-check
  <triple>` (`build::check_assembly`, `LlvmBackend::assembly_text`,
  `assemble`): an assembler error ends the process LLVM reports it in,
  and in the build's own context it would not be reported at all
  (`link_in_module` leaves inkwell's handler installed, pointing at a
  dead stack slot), so it must never reach codegen. Each `error: <inline
  asm>:LINE:…` is `E096` at the line's string
  (`assembler_error`). Tests: `tests/run/assembly_function`,
  `FAILS_assembly_line`, `FAILS_assembly_place`.
- C function values: `ref export function (…)` (`FuncType::is_export`,
  `TypeKind::Func::c_abi`). `ref` of an `export` or non-variadic `extern`
  has that type, and `addr.func` of an export is its C entry. A call
  through one is `LirCallee::CReg` (`call c &r`), lowered by
  `emit_c_call` and the backend's `c_call` like an extern call (wrapper
  structures pass their field),
  and `check_c_function_types` makes a non-C slot or `>1` out `E028`.

## C bindings (`lilac-bindgen`)

- `lilac-bindgen` (`crates/lilac-bindgen`, `docs/c-interop-plan.md`
  step 4) is a separate binary that generates checked-in bindings from
  C headers. **The `clang` crate (and `clang-sys`) is confined to it**,
  as `inkwell` is to `lilac-codegen-llvm`. No compiler crate depends on
  it, and it uses no `unsafe`. libclang is loaded at run time: from
  `LIBCLANG_PATH`, else clang-sys's search (`llvm-config`, `PATH`). The
  tests set `LIBCLANG_PATH` from `LLVM_SYS_181_PREFIX`. Only one `Clang`
  may exist in a process, which `generate`'s mutex enforces.
- `bindings.toml` (`config.rs`) is read with `lilac-toml`, the same TOML
  reader. Syntax errors are `E075`; an unknown key or a wrong value is
  `E081`, with did-you-mean fixes.
- For each target, the headers are parsed with `-nostdinc` over the
  stub C headers in `stubs.rs` (`write_stub_headers` writes them to a
  folder, so the C layout test compiles over the same ones). A header
  that needs a system header the stubs lack gets a stub there. `extract.rs` (and `extract/`: `items`,
  `records`, `types`, `macros`) writes each declaration as a
  `merge::Unit`. `merge.rs` writes a declaration that is the same on
  every target once, and puts one that differs under a top-level `if
  @builtin.Target.os == …` (`#if defined(…)` in `layout_test.c`: macOS
  and iOS by Clang's `__ENVIRONMENT_…_VERSION_MIN_REQUIRED__`, since both
  define `__APPLE__`; the stub `TargetConditionals.h` follows it).
  `docs.rs` converts Doxygen by `docs/doc-comments.md`.
- The output is one file per header, starting with `HEADER_LINE`.
  `SKIPPED.md` lists what has no binding. `layout_test.c` and
  `layout_test.lilac` are written when `[output]` names `tests` and
  `namespace`.
- Bindings use `Standard.C`'s scalars (`CInt`, `CUlong`, `CWchar`, …),
  `CString` (`CString.literal`) and `CPointer[T]`/`CVoidPointer` for
  pointers held by arrays or behind pointers.
- `libraries/SDL` is SDL 3.4's bindings: the vendored headers
  (`include/`, zlib licence), `bindings.toml` and the generated `C/`
  (namespace `SDL.C`), with the test project `tests` (its own
  `lilac.toml`, so the library's load skips it) holding the layout
  tests. `examples/sdl3` uses it. Its add-ons sit inside it, so
  mounting `SDL` loads them too: `Image`, `Mixer`, `Ttf` and `Net`
  (SDL_image, SDL_mixer, SDL_ttf, SDL_net; namespaces `SDL.Image.C`
  and so on), each with its own `include/`, licence and
  `bindings.toml`, and layout tests in `tests/src/<Name>`.
- `[bindings] uses = [".."]` names other bindings a header includes:
  their `include` folders join the search path (`Config::search_dirs`),
  their declarations are named by their own config (an `Extractor` per
  used config, `adopt`ed before the own `name_all`), so a type from
  `SDL.h` keeps its `SDL.C` name, and each output file gets their
  `using` (`used_namespaces`). A cycle is `E081`.
- `[bindings] language = "c++"` parses with `-xc++ -std=c++17`
  (`layout_test.cpp`, `c_test_file`) for headers that are C++ around a
  C API: `extract::top_level` flattens `extern "C"` blocks and takes
  structures and unions from namespaces, a function binds only inside
  `extern "C"`, and a record with C++ members (`records::is_class`) is
  an empty `structure {}`, an opaque type pointers keep.
  `libraries/Slang` is Slang 2026.21's (`slang.h`, Apache-2.0 with the
  LLVM exception; `Slang.C`, tests in `tests`); `examples/slang`
  compiles a shader and walks its reflection.
- `libraries/Mobile` (`docs/roadmap.md`, stage 17) is hand-written: what a phone
  offers a game, answered by `Mobile.poll`. `Mobile.Desktop` is the simulated phone,
  the only backend so far, and nothing but `Mobile` names it. `libraries/ObjC` is
  the Objective-C runtime (`Raw` as it is; `Object` counts its owners by
  `@on_copy` and `@on_drop`). `crates/lilac-cli/tests/bindgen.rs` checks both on
  every target and tests them, `ObjC` on macOS only.
- Wrappers over the bindings (`docs/engine-plan.md`, "Conventions"),
  hand-written, never generated by bindgen: `SDL.Error` (SDL's message)
  and `SDL.Properties` (move-only) in `libraries/SDL`, with `Sdl` and its
  subsystems (`VideoSystem`, `EventSystem`, `AudioSystem`,
  `GamepadSystem`); `SDL.GPU` in `libraries/SDL/GPU`; `SDL.Video`,
  `SDL.Events`, `SDL.Filesystem`, `SDL.Time` and `SDL.Surface` in their
  folders; `SDL.Mixer` beside its bindings (`libraries/SDL/Mixer/*.lilac`,
  filters through `export` trampolines); and `Slang` in
  `libraries/Slang/*.lilac`. Objects
  are a `Shared` private container that releases the handle on drop, with
  `raw()` for the C handle; failures are `else error: SDL.Error` (or
  `Slang.CompileError`); C enumerations are `either(CInt)`s with SDL's
  numbers as tags and flags are structures over `BitsN`, both pinned to
  the C constants by tests (`libraries/SDL/tests/src/GPU`,
  `libraries/Slang/tests/src/Wrappers`, which cannot call SDL or Slang:
  those projects link neither). Passes, `Mapping`s, the command buffer
  and `CompileRequest` are move-only, so ending one is
  `cmd.end_render_pass(@move(pass))`; regions, targets and Slang's
  reflection are scoped structures over `readonly` wrappers. No C
  structure is zeroed: every field is written. `examples/gpu` (run by
  hand; its `SDL3.lib` is made from `SDL3.def` by `llvm-dlltool`, as its
  README says) is the smoke test on a real device.
- Tests: the fixture `crates/lilac-bindgen/tests/fixtures/basic` (a
  header, its `bindings.toml` and the checked-in output) and every
  `libraries/*` with a `bindings.toml`.
  `crates/lilac-bindgen/tests/bindgen.rs` runs `--check` on each and
  compiles `layout_test.c` (or `.cpp`) for each target over the stubs, skipping
  without libclang or clang. `crates/lilac-cli/tests/bindgen.rs` runs
  `lilac check` on each target and `lilac test` on the host over the
  fixture's `project`, `libraries/SDL/tests` (the add-ons too) and
  `libraries/Slang/tests` (each has an empty `main`, so `check` has a
  root). After changing the generator, run
  `cargo run -p lilac-bindgen -- crates/lilac-bindgen/tests/fixtures/basic`
  (and `-- libraries/SDL`, `-- libraries/SDL/Image` and the other
  add-ons, `-- libraries/Slang`) and review the difference.

## Build and link

- `lilac build [<file-or-dir>]` compiles, writes an object file
  (`Backend::emit_object`, with an `Entry` and a `CodegenStep` callback) and
  links an executable. A project's configuration is its `lilac.toml`, and
  a flag overrides its setting for one run (`docs/manifest-plan.md`);
  the language server reads it too.
- The CLI (`main.rs`): `build`, `check`, `emit-ir` and `emit-llvm` take a
  file or folder, `.` by default. The flag parsers fill
  `lilac_manifest::Overrides`, not the session; `Common::configure` reads
  a folder argument's manifest (`Manifest::read` over `StdFs`, the folder
  made absolute, so every manifest path is), resolves the flags over it
  (`Settings::resolve`, with `LILAC_LINKER` as `env_linker`), applies it
  to the session and returns what to compile (`project.root`, else the
  argument). A manifest with any error is printed through the session
  (human or JSON, with the summary) and the command exits 1 before
  compiling. A file argument reads no manifest. A setting neither gives
  is `None` and the command keeps its own default: `check`/`emit-ir`
  `x86_64-unknown-none` and `Entry::CMain`, `emit-llvm` and `build` the
  host, `build` `Entry::Native`; with a manifest the target is the host
  and `link.libc` is off. `check`/`emit-*` take stack traces only from
  the flag. `--libc[=on|off]` and `--target=host` are common flags.
- `lilac.toml` (`lilac-manifest`, std-only, no TOML crate):
  `lilac_toml::read` (its own crate, which `lilac-bindgen` reads with too)
  is TOML 1.0
  less numbers, dates, multi-line strings and `[[…]]`, all `E075` like
  every other mistake (TOML's redefinition rules: `Kind` says what made a
  table). Each key and value keeps its span; the reader recovers at the
  next line (after any array the statement left open) and returns a
  table only with no error. Arrays and inline tables nest, and keys have
  parts, at most `MAX_NESTING` (32), which bounds its recursion;
  `tests/progress.rs` checks it on random input. `settings.rs` is the
  schema: `SETTINGS` (section, key, kind, default, flag, description) is
  the one table of keys, and `Manifest::read` (through `lilac_module::Fs`,
  `None` without a `lilac.toml`) checks each against it, `E076` at the key
  or value (did-you-mean fixes for sections, keys and modes); a setting
  with an error is left out. `Settings::resolve` puts `Overrides` (the
  flags, and `LILAC_LINKER` after `--linker=`) over the manifest over the
  defaults, joining the manifest's paths to its folder, and
  `Session::configure` (the driver's) takes it. `{ bundled = true }` mounts
  `bundled_dir()/Name` (`LILAC_LIB_DIR`, else `<exe dir>/../lib`).
  `Config::build_dir` is the folder the loader skips
  (`load_with_status`'s `build_dir`; `None` is `<root>/build`); `apply`
  sets it only with a manifest, so without one nothing changes.
- Global `using`s: `project.usings` (`"A.B"`, `"A.B as Name"`; relative
  `*.` and duplicate aliases are `E076`) is a `GlobalUsings`, the
  `lilac_module::Using`s and the manifest's text. `Session::configure` adds
  that text to the session's source map and moves the spans there
  (`Config::usings`), since the language server reads the manifest into
  a map of its own; a folder compile passes them to `load_with_status`
  (`Walk::Whole`), which reaches each (`E025` at the manifest) and keeps
  them as `Project::usings`. The resolver adds them after a file's own
  when its namespace's `Origin` is `Project` (not a mounted
  library's or `@builtin`'s), and a global alias yields silently to the file's own alias and
  to an item of its namespace or an ancestor's (`global_aliases`). The
  language server's folder units outside the project take none.
- `lilac init [<dir>]` (`init.rs`) copies the project template
  `templates/project/` (`lilac.toml`, `src/main.lilac`): the install
  folder's (`template_dir`: `LILAC_TEMPLATE_DIR`, else
  `<exe dir>/../templates`; `scripts/package.sh` copies the repository's
  `templates/`), read through `Fs` (`read_template`) and filled in
  (`fill`: `{{name}}` from the folder via `default_name`, `{{host}}`,
  and the line holding `{{libraries}}` becomes the `bundled_libraries`
  mounts). The manifest is written first with `create_new`, so an
  existing `lilac.toml` is an error (exit 1) and nothing is written;
  any other existing file is kept. The template's `lilac.toml` must
  state every `SETTINGS` key with its flag and the true defaults
  but `project.usings`, which it sets to the three
  `Standard` namespaces most files use (`settings_tests::the_template_*` read the repository's file), so a
  new setting needs a line there.
- Tests: `test "name" { … }` (`ItemKind::Test`, `Parser::parse_test`;
  an empty, blank or control-character name, or a test in a type body,
  is `E001`) is a private `DefKind::Func` named `test "name"` that no
  namespace binds, listed in `Resolved::tests` (`Test`: its def, name
  and `run`; `test_index`), a duplicate per namespace `E020`
  (`check_tests`). Its symbol is `<namespace>.test.<index>`
  (`lilac_lower` symbols). `@test_count`, `@test_name(i)` and
  `@test_function(i)` (`lilac-typeck/src/testing.rs`) fold over the run
  set, the tests outside mounted libraries (`Session::select_tests`,
  also `Output::tests`, a `TestInfo` each): the count a constant, the
  others a `match` on the index that traps past the last.
  `Config::testing` swaps `@entry` for `@test_entry` in the required
  hooks and the entry stub (`lilac_ir::test_entry_point`), so `main` is
  not required; otherwise a test is dead code DCE drops. `lilac test`
  (`lilac-cli/src/test.rs`) builds through `build::build(args, true)`
  (the executable is `<name>-test`), then runs it once per test, in
  parallel, naming the test by index in `LILAC_TEST` (an environment
  variable, since native Windows passes no arguments), and prints the
  results in order, each failure's output and a summary
  (`--filter=TEXT`, repeatable, on the name or namespace).
  It skips one that passed when nothing it reaches changed (`docs/roadmap-done.md` 23.1):
  `lilac_ir::test_inputs` (`test_inputs.rs`) gives each test a number from the LIR
  before `trace::instrument`, `TestInfo::inputs`, and `passed.rs` keeps those of the tests that passed
  (`obj/<name>.passed`). **Whatever a function's LIR says must be in its node**, by
  contents and never by number (`c12`), and never by where it is: a new thing LIR
  names is followed there as in `reads.rs`. An `extern` reached makes a test always run,
  unless a manifest's `[test]` calls a function on the way `repeatable` (`outside.rs`);
  a new wrapper of a system call in `Standard` that every test reaches needs a
  line there, and `lilac test --timings` says what stands in the way.
  `crates/lilac-cli/tests/skipped_tests.rs` has the edits meant to fool it: add new ones there. A Rust test that runs `lilac test`
  passes `--all`, since its build folder outlives a run.
  Files count by what they hold (`docs/files-tests-read-plan.md`): `Standard`'s `looks.lilac` says on standard error what a test looks at
  and what it makes, and `lilac-cli/src/looks.rs` has what that was before the test began. **A function of `Os` that takes a path and is
  `repeatable` calls `tell_look`** before it looks, and after it changed something with `.Makes`; one that doesn't gives old answers.
  For another library it is `Testing.tell_look`, and its list in its own `lilac.toml` names the function that tells, **never the
  `extern` under it**, or a direct call would go unseen. `libraries/SDL/lilac.toml` is the one: each call there was looked up in SDL's docs, and one in doubt stays off.
  Environment variables count too: `Process.environment_variable` tells which it reads, and `[test.variables]` names those that C reads
  (`Outside::variables`, `TestInputs::Program`). What looks at one past both must not be `repeatable`.
  What is linked counts by contents (`linked.rs`), since a shared library changes with no build.
  Each mark for `lilac test` is one write (`write_look`, `Testing.write_mark`), or those of two threads mix.
  When something can't be told, the answer is that the test runs. `tests/files_tests_read.rs` has the edits: add new ones there.
  Made-up inputs (`docs/made-up-inputs-plan.md`; `Testing.for_any`): `made_up.lilac` is a `Loader` format that makes each
  value from choices (numbers from 0, the simplest, to some most), `code.lilac` a `Saver` format that writes Lilac code, and
  `smaller.lilac` the search, which changes choices and never knows what they make. A new way to make a value has to give the
  simpler one for smaller and fewer choices, and record the choice it used, not the one it was given. `for_any` starts the search when
  `lilac test` asks for one, and it runs the whole test again for each try. So a program with no `for_any` has none of it, and
  `[test] repeatable` names it: it only runs after a failure. That thread has its turn while the runner waits (`UNSAFE_STARTER_WAITS`, `Os.unsafe_spawn_in_turn`), so `E103` isn't told of it.
  `lilac-cli/src/made_up.rs` runs one test, and knows an input only as text it hands back. A type with a new kind of list
  whose `load` counts its items needs a line in `MadeUp.begin_list`. `crates/lilac-cli/tests/made_up_inputs.rs` has the
  planted mistakes, each with the input that has to be shown: add new ones there.
  `LILAC_TEST` and the exit code (and the marks below) are the only
  agreement between `lilac test` and a runtime: `tests/tiny` runs its
  tests on `tests/libs/TinyRuntime`, which shares nothing with `Standard`
  (`testing.rs`'s `a_second_runtime_runs_tests`; `tests/run/custom_runtime`
  builds it). An operator on raw bits names the types wrapping the raw
  type that have it, found by shape (`Checker::wrappers_with`).
  `Testing.expect_panic` writes `PANIC_MARK`, the message and a NUL to
  standard error; `test.rs`'s `judge` then passes the test only for exit
  code 101 with `panic: <message>` after the mark.
  `Standard.Runtime`'s `@test_entry` calls `Standard.Testing.run`
  (`expect`, `expect_with`, `expect_equal[T]`, `expect_text`: a
  `Format` compared as it is written, allocating nothing), which reads
  the variable through `Os.environment_variable`. `Standard`'s tests
  are the project `tests/standard` (one namespace per area), run by
  `crates/lilac-cli/tests/testing.rs` in Debug and Release; prefer a
  test there over a stdout run test for library behavior. The
  language's tests are the project `tests/language` (one namespace per
  program, run the same way): a program whose run test would check only
  its output and exit code is a `program` function there, and its
  `test` checks what it printed and the code it computed. Both projects
  mount `tests/libs/Transcript`, whose `print*` take `Standard.Io`'s
  arguments and keep the text (`using Transcript` in place of `using
  Standard.Io`, `Transcript.record` as a writer's sink) for
  `expect_printed`, with `expect_code` and `fail_with` for the codes. The
  editor never fades a test as unused (`hints.rs`).

- The build folder is the manifest's `build.dir` (`build` beside it),
  else `<project>/build` (folder project) or `./build` (single file), with
  one folder per mode (`debug`, `release`, `release-small`) and a
  `<triple>/` level for a cross target. The mode folder holds the
  executable and `obj/` with the kept object file. `--build-dir` and `-o`
  override it; the program's name is `project.name`, else the folder's or
  file's. In a manifest build the linker runs in the manifest's folder
  (`link::run`'s `dir`), with the structure, the executable, the sysroot and
  a linker path made absolute, so a relative `link.args` or
  `--link-arg=` is relative to the manifest.

- `Target::link_info` in `lilac-target` is the single table of per-OS link
  facts (`LinkInfo`: lld flavor, suffixes, entry symbol, system stubs).
- iOS (`docs/ios-plan.md`): `Os::Ios` and `Abi::Simulator`
  (`aarch64-apple-ios`, `aarch64-`/`x86_64-apple-ios-simulator`);
  `Os::is_apple` is every "Darwin" test (C ABI, the `LC_MAIN` entry,
  thread-local slots, `@builtin.Target.libc`, pages). `lilac build` links
  it against Xcode's SDK (`lilac-cli/src/ios.rs`: `find_sdk`, `SDKROOT`
  else `xcrun`; `link_args`: `-syslibroot`, `-lSystem -lobjc`, the
  `[ios]` frameworks, `{sdk}` in `ios.link-args`, Clang's
  `libclang_rt.ios[sim].a` last) straight into `<mode dir>/<name>.app`,
  then `ios::bundle` writes `Info.plist` (`info_plist`), compiles the
  icon (`actool`), copies resources and `embed`, and signs: ad hoc for
  the Simulator, else `codesign` with `ios.identity`, the profile
  (`ios.profile`, else `choose_profile` over Xcode's installed ones,
  decoded by `security cms -D`) and its entitlements. `[ios]` is
  `lilac-manifest/src/settings/ios.rs`. A key `info_plist`
  writes is listed in its `WRITTEN_INFO` (a test compares them), which
  `ios.info` refuses. `lilac run` (`run.rs`) runs a
  host program, or installs and launches the app (`simctl`/`devicectl`).
  The pure steps are unit-tested; the tools need a Mac.
- **Native mode is the default** (`Entry::Native`, on Windows, Linux and
  macOS). It links with the sysroot's `lld` (the sysroot is
  `LILAC_SYSROOT`, else `<exe dir>/../lib/lilac`; `scripts/package.sh`
  builds that layout, `bin/lld` and nothing else) and import stubs the
  build writes, no C library. Stubs (`docs/roadmap-done.md` 6.5): a
  `lilac.toml` (a mounted library's, read by the driver as
  `<Name>/lilac.toml`, `imports.rs`; or the project's, `Config::imports`)
  has `[imports]` (`lilac-manifest/src/settings/imports.rs`): a system
  library (`.dll`, or a dylib's install name; `ImportKind`) to the
  namespaces, relative to it (`"."` its own), whose `extern`s it gives.
  Only `extern`s declared directly in one count; a DLL and a dylib may
  share a namespace, since a target links one kind. A mounted library's
  manifest that says more than `[imports]`, `[renamed]`, `[test]`, `ios.frameworks`,
  `link.natvis` and `link.lldb`
  (`Manifest::says_only_library`) is a project's and is not read, and
  the editor passes over a library's (`Manifest::is_library`) when it
  looks for a file's project. After DCE the driver maps each live
  `extern` to its library (`Session::imports`, a `SystemImport` each, for
  the target's `import_kind`: DLLs on Windows, dylibs on macOS), and
  `lilac build` writes them (`lilac-cli/src/stubs.rs`) into
  `obj/imports/`: a COFF import library of short import objects per DLL
  and a TAPI v4 `.tbd` per dylib, adding `LinkInfo::runtime_imports`
  (what the backend calls in `libSystem` on macOS). `ios.frameworks` in
  a library's manifest joins the project's (`library_frameworks`), so
  `libraries/SDL/lilac.toml` names SDL's. A library's subfolders take no
  `lilac.toml` (the loader skips such a folder as another project). The
  program is entered at `.lilac.native_entry` (`LinkInfo::entry_symbol`),
  the backend's wrapper of the stub `.lilac.start(count, arguments,
  environment)` (`lilac_ir::entry_point`, added and rooted only under
  `require_entry`; `Lower::emit_entry_wrapper`): the C `main` shape on
  macOS (`LC_MAIN`), no arguments on Windows (zero and nulls), and on
  Linux an assembly entry reading `argc`/`argv`/`envp` off the stack that
  calls the C-ABI `.lilac.native_main`. Standard's `@entry` stores them in
  `Standard.Os` (`argument_count`, `argument_vector`,
  `environment_vector`); `main` takes nothing, and
  `Process.arguments()` reads them (on Windows it splits
  `GetCommandLineW` by `split_command_line`; a run test passes some with
  `// arg:`). The backend also defines
  `memcpy`/`memmove`/`memset`/`memcmp` (IR text marked `no-builtins`),
  plus `_fltused` and
  `__chkstk` on Windows (`lilac-codegen-llvm`'s `native.rs`), all weak, so
  a static library that brings its own links and its copy wins
  (`tests/run/c_own_memory`; `examples/sdl3/static` links SDL3 built with
  `SDL_LIBC=OFF`). Linux links `-static`, or with `-dynamic-linker` (from `LinkInfo`)
  when a `--link-arg` names a shared library (`.so`, `-l`), and asks for a build id made
  from the contents (`link::BUILD_ID`), so a build made twice stays one file. macOS links
  `libSystem` (Apple's only stable system interface; lld ad-hoc signs arm64
  executables) and takes `memcpy`/`memset`/`bzero`/`memcmp` from it, so the backend
  defines none of the C-runtime replacements there.
- A machine with no OS (`*-unknown-none`, x86-64 and AArch64;
  `docs/roadmap-done.md` 6.6) links like Linux without a loader:
  `LinkInfo` for `Os::None` is a static ELF entered at
  `.lilac.native_entry`, which the backend writes taking nothing, like
  Windows' (`emit_entry_wrapper`); its trace head is a plain global. On
  x86-64 every defined function is `noredzone` (`native::no_red_zone`,
  after `native::define`). Settings: `build.code-model`
  (`lilac_target::CodeModel`, `LlvmBackend::with_code_model`),
  `build.emit` (`Emit`: `object` writes the object to `-o`, else
  `<mode dir>/<name><obj suffix>`, and links nothing, for any target:
  `build.rs`'s `link_info` gives one `lilac build` cannot link an
  object suffix), `link.script` (`-T`, ELF only) and `link.entry`
  (`link::Native`), each with a flag (`parse_build_flags`). The SSE/FP
  unit and one thread are the library's duties (SPEC, "A machine with
  no OS"). `examples/bare` is the proof: its own library `Machine` (boot
  code as an `assembly function`, the three hooks, a PL011 serial port,
  PSCI power-off) on QEMU's `virt` machine; `tests/build.rs` links it,
  and CI boots it in QEMU on Linux.
- Shared libraries (`build.emit = "library"`, `Emit::Library`;
  `docs/roadmap-done.md` 7.1): `Config::library` makes the roots the
  project's own `export`s (`Session::library_exports`: an export whose
  def's namespace is `Origin::Project`; none is `E097`), adds no entry
  stub and needs `@exit` and `@compiler_print` but no `@entry`
  (`check_platform_hooks`). `Session::exports` gives their C symbols to
  `LlvmBackend::as_library`, whose `library::hide` leaves only them
  visible: `dllexport` on COFF; every other definition hidden on Mach-O
  and local on ELF, where `lld` reads the `@` of a hidden
  `Standard.Int.@add` as a version (weak ones stay global, hidden);
  assembly functions get `.hidden`/`.private_extern`. Thread slots take
  the general model there (`Lower::is_library`). The file is
  `LinkInfo::library` around the name (`library_path`; `None` on iOS and
  with no OS, refused by `library_problem`), linked by `native_args`
  (`link::Native::library`): `/dll /noentry` (lld writes `name.lib`),
  `-shared -soname`, `-dylib -install_name @rpath/…`. A Linux library is
  always `Entry::CMain` (the C library's semantics: `pthread_create`,
  its `exit`) but links with `lld`, not a C driver, its C calls left to
  bind to the loading program's C library; elsewhere `libc` on is
  refused. `crates/lilac-cli/tests/shared_library.rs` swaps two
  libraries under a host on each system and cross-links all six.
  A library uses the program's runtime through two optional platform
  hooks (7.3): a library build exports `@connect` and `@disconnect`, where
  defined, as `lilac_connect`/`lilac_disconnect` (`lilac_hir::LIBRARY_HOOKS`;
  the driver's `export_library_hooks` sets their `LirFunc::export` and
  adds them to the roots and `Session::exports`). `Standard.Runtime.load`
  (`Os.load_library`/`find_symbol`/`unload_library` in `Os/library.lilac`:
  `LoadLibraryW`, else `dlopen` with `RTLD_NOW`, none in a native Linux
  program) returns a move-only `Library` (`find`, `unload` by `ref`,
  which `@on_drop` calls); it calls `lilac_connect` with a private
  `Host` (`@builtin.Build.fingerprint` first, the default allocator,
  `Io.SharedStreams`: function references to the program's print,
  writer, flush and exit-hook functions). `Standard`'s `@connect`
  checks the fingerprint and sets `Heap.default_allocator` and
  `Io.use_streams` (`Io/host.lilac`: `borrowed_streams`, which
  `print_standard`, `standard_output`, `flush_standard`, `at_exit`,
  `remove_exit_hook` and `run_exit_hooks` forward to; the library's own
  exit list then only remembers what it added), and `@disconnect` panics
  while `Os.thread_count` (spawned, not joined) is not 0, then
  `stop_using_streams` takes those hooks back and flushes. The library's
  own `@exit` and `@compiler_print` need nothing more. The fingerprint
  (`builtin::fingerprint`) is FNV-1a over the compiler's version, the
  triple, libc, the mode and every `Origin::Library` namespace's files,
  never the project's.
  `examples/reload` (7.5) is the proof: `game` (a library: `create`,
  `frame`, `describe`, `destroy` over a `State` from the program's
  allocator) and `host` (watches the file's bytes each second, loads a
  numbered copy, since Windows locks a loaded DLL; `host --check a b`
  runs both versions over one state without a terminal), run by
  `shared_library.rs`'s `the_reload_example_keeps_its_state` with the
  greeting changed. Its README is the list of what a library may leave
  behind when it is unloaded.
- `--libc` links through a C compiler driver (`--linker`, `LILAC_LINKER`,
  else `cc`/`clang` on `PATH`) with a C `main(argc, argv, envp)`
  (`Entry::CMain`) that calls `.lilac.start`; `@builtin.Target.libc` is then set, so `Standard.Os`
  takes its exit from the C library and `CAllocator` works; it also
  links `LinkInfo::libc_libs` (`-lsynchronization` on Windows, `-lm` on Linux, which no
  C runtime brings). It is the
  permanent opt-in for static C libraries that need a C runtime (a
  freestanding one links natively), and how code using `Standard.C`
  builds while that is phased out. Shared C libraries work in native mode
  (an `extern` plus `--link-arg=`); free their memory with their own free
  function, and note a native exit skips C `atexit`/`stdio` flushing.
- `build` sets `Config::require_entry` (all three hooks required, see
  "Runtime and symbols") and
  `Config::progress`, a `Stage`/`StageEvent` callback. The driver only calls
  it; timing and printing stay in `lilac-cli` (`progress.rs`), so the driver
  stays I/O-free.
- A file argument is compiled with `Session::compile_file_with_stages`
  (`lilac_module::load_file`): the file is the root namespace's only file,
  and its `using`s load mounted libraries (and folders next to it).
- Run tests build natively on Windows, Linux and macOS, with a development
  sysroot under cargo's test scratch folder holding
  `$LLVM_SYS_181_PREFIX/bin/lld` (`tests/support`); `// libc` programs and
  other hosts use `--libc` with `LILAC_LINKER` set to the toolchain `clang`.
  The harness mounts `Standard` for every program (`// no-standard` opts
  out; `tests/libs/TinyRuntime` is a minimal runtime library). Tests that
  link and run a program use `lilac build` (`support::build_and_run`):
  `emit-llvm` output has no entry stub.

## Language server (lilac-lsp)

- `lilac-lsp` is the editor language server: a stdio binary that speaks the
  Language Server Protocol and publishes compiler diagnostics for `.lilac`
  projects. It is editor tooling, not part of the compiler pipeline.
- It is the **only** crate permitted to depend on `lsp-server`, `lsp-types`,
  and `serde_json` (and thus serde). The compiler crates stay std-only.
- The VSCode extension under `editors/vscode/` launches it via the
  `lilac.serverPath` setting (default `lilac-lsp` on PATH).
- Settings (`manifest.rs`, `Server::read_manifest`): the workspace's
  `lilac.toml`, read from disk by `Manifest::read` and resolved with the
  `lilac.libraries` setting as the `--lib=` overrides
  (`Settings::resolve`), so the editor checks what `lilac build` builds:
  `new_session` calls `Session::configure` (root, libraries, target, mode,
  libc, build folder; `require_entry` stays off), and without a manifest
  the session is the default one. An `E075` keeps the last good manifest
  (`Server::good_manifest`), an `E076` drops only its setting. The
  manifest's diagnostics ride in each compile's publish on `lilac.toml`
  (`Job::manifest`), with the project's spanless ones, so neither clears
  the other; a manifest makes the server compile at startup. A workspace
  with a `lilac.json` and no `lilac.toml` gets one `window/showMessage`
  warning (`lilac.json` is not read).
- Compile units: the project (the manifest's `project.root`, else the
  workspace folder); an open file it does not reach is compiled with the
  project of the nearest `lilac.toml` above it, under that manifest, when
  the file is in its root (`Job::compile_other_projects`, which is how a
  later folder of a multi-root workspace gets its settings); else as its library
  namespace (`Session::compile_namespace_with_stages`), else its folder, else
  alone (`compile::unit_of`: alone when the parser finds a top-level
  function that a mounted library's `@entry` calls through `@root`,
  `declares_root` over `entry_roots`, counting a failed declaration whose
  header read `main: function`: `ItemKind::Error` keeps the name and
  `function`; with no `@entry` mounted, always alone). Sessions run tolerant and keep their
  analysis (`Config::keep_analysis` is `Keep::Partial`; the CLI's is
  `Keep::Nothing`). `Analysis` owns the resolver output, the type table
  and the HIR, which lowering borrowed before they moved in, so keeping it
  copies nothing. Every compile goes through
  `Session::begin_load` and `run_loaded`, which drop the last compile's
  analysis and report the Load stage. URIs are compared via
  `roots::canonical_file_uri`, which on macOS and Windows also spells the
  path in the disk's case (`disk_case`), so an editor that kept a file's
  old case after a case-only rename still finds its compile.
- What the server keeps of a check (`docs/code-api-plan.md`, "What the library keeps in memory"): `Retained::build_with` makes
  the lists that questions are answered from (`index.rs`, `meaning::Index`), **takes the checker's own lists for them and then drops all bodies**
  (`hir.funcs`, `templates`: 370 MB for Waffle's editor). A new question about a body needs a note in `AnalysisIndex`, small and
  each once, not the body.
- `Config::only_checks` is for a compile whose module nobody reads: each function keeps only what `uncalled_failures`,
  `prune_unreachable` and the `check_live_*` checks look at (`lilac_ir::keep_checked_part`), and nothing is verified or
  instrumented. **A new check after lowering has to find there what it reads**; `tests/only_checks.rs` compares both.
- All compiles of a server share the trees of files that didn't change (`Server::parsed`, a `ParsedFiles` that any thread may use), found by the path and the
  file's number. `forget_old_trees` lets go of the others.
- The last check answers until the next one is there. Then it is freed on the thread that checks (`Order::LetGo`), before the next check begins: it takes up to a
  second, for which every request had to wait. After it `Server::tidy` runs: `lilac-c-api` has the system give back what is free there.
- Lists in trees and bodies are made with no room to spare (`fitted` in the parser, `shrink_to_fit` in the checker): a `Vec`'s first item makes room for four.
- A diagnostic with a trace is also published at each call site in it, in
  that site's file (`convert::trace_diagnostics`), linking back to the
  error, and the error lists the sites as related information. So a
  `@compile_error` in a library marks the user's call too.
- A file with a syntax error keeps the `using`s that lead to a folder (`Loader::keep_found`), or every name
  from them would be unknown while a line is being typed.
- Diagnostics: a compile runs once no change has arrived for 200 ms (a
  deadline, so requests never postpone it), on the worker thread
  (`compile.rs`: a `Job` snapshots the documents, root and libraries), so
  requests are answered from the last compile meanwhile. One compile runs
  at a time; its analysis is installed when it finishes, but its
  diagnostics are published only if no edit arrived since (`generation`).
  When the next compile is due while one runs, the running one is
  cancelled: each `Job` carries a cancel token (`Job::cancel`, an
  `Arc<AtomicBool>` the server keeps as `Server::running`) that every
  session of the job gets as `Config::cancel`. The driver checks it
  between stages, typeck before each instance (`drain_queue`) and
  template, and lowering before each function; a cancelled compile
  returns an error with no diagnostic (`Unreported::Cancelled`,
  `Session::cancelled`) and drops its partial analysis. `Job::run` then
  returns `None` (`Outcome::Cancelled`), which installs no analysis and
  publishes nothing, and the due compile starts once it has stopped, so a
  slow compile never holds up the next. The compiler crates take the token
  as a plain `Arc<AtomicBool>` (std-only, no I/O).
  Each publish carries the version of the document it compiled. The
  retained analysis must stay `Send + Sync` (no `Rc` in `Resolved`, and
  `lilac_driver::Progress` is `Send + Sync`). A diagnostic without a span goes to
  `lilac.toml`, else the unit's `main.lilac`, else its first open file by
  URI (`Job::project_anchor`). The server registers watchers for
  `**/*.lilac` and `**/lilac.toml` (recompile; a change to the
  workspace's `lilac.toml` re-reads the settings) and takes `lilac.libraries` from
  `workspace/didChangeConfiguration` without a restart.
- Navigation (`navigate.rs`): a name is an item (`DefId`: the index's
  `defs` and `uses`), a local, keyed by its declaration's name span
  (`HirProgram::locals`, a `LocalSite` per declaration and use, recorded by
  typeck's `record_local`/`record_local_use`), or a `using … as` alias,
  keyed by its name's span in the `using` (`HirProgram::alias_uses`, an
  `AliasSite` per path head, recorded in `lookup_item`; the index adds
  each declaration as a site). References, highlights,
  definition, type definition, rename (`prepareRename` refuses hooks and any
  edit in the builtins or in a library other than the requesting file's),
  document and workspace symbols are all built from those. A `.Variant` tag
  is a use of its either and of the variant; the variant wins (its name is
  the span's text). An f-string hole is a use of its `@format` hook
  from its braces and the space inside them (`navigate::holes_at`):
  `HirProgram::holes` has a `HoleSite` per hole and instance (the `{…}`
  span, which `FStrPart::Hole` keeps, the value's span, the formatted
  type and the hook; `Checker::record_hole`), so definition lists a hook
  per instance of a generic body, the hook's references list its holes,
  and the hover shows each type with its hook; a hover of the whole value
  shows the formatted type and adds `formatted by`. Declarations are
  rendered once (`render.rs`), as Lilac writes them, from the definition
  table and the declaration's syntax tree, never the source text: a
  function with its owner, generics, `extern`/`export` and failure outs
  (`Pair[T].get: function (self) value: T`), a type with up to
  `MAX_SLOTS` fields or variants, a field or variant with its owner as
  context, an alias, a constant or global with its initializer printed
  from its expression (elided whole to `…` past a length or depth), and
  an intrinsic from `Intrinsic::signature`. `Rendered::params` are the
  parameters' UTF-16 ranges for signature help; a call through a
  function reference (a field, global or local) renders the reference's
  type (`render::value_call`: the slots of its type, named from the
  declaration's `function (…)` or its alias's, `Scope::func_syntax`). A
  hover, on a use or on
  the declared name (`navigate::declaration_at`), is the
  declaration in a `lilac` block, its context, then its `///` doc
  (`Def::doc`, `Intrinsic::doc`, `Builtin::doc`); signature help shows
  the doc, and completion items carry the declaration as `detail` and
  the doc as `documentation`. `@array` and `@format_args` show their
  shape (`handlers::TYPE_CONSTRUCTORS`, which completion lists after `@`
  too).
- Doc comments (`docs.rs`, `docs/doc-comments.md`): before a hover,
  completion item or signature help shows a `///` doc
  (`docs::markdown`), a fence with no language and an indented code
  block (after a blank line, outside a list) become `lilac` fences, and
  each link to a declaration (`[List.add]`, ``[`top`]``: a path outside
  code, not after a name, not followed by `(`, `[` or `:`; `docs::links`)
  resolved by `Resolved::doc_link` (a member of the doc's own type
  first, then the file's alias, visible name or namespace, then members
  step by step) gets a `file:…#Lline,column` target. One that names
  nothing stays as written and is a faded hint (`hints.rs`,
  `docs::link_span` maps it back through the `///`s).
- Editing (`complete.rs`, `actions.rs`): completion and signature help
  run before the edit is compiled, so the context is read from the
  document's current tokens (`context.rs`: `Context` lexes it, and answers
  in a comment, in literal text (`Token::unclosed` marks a string or char
  its line ends inside; an f-string's holes are code), the name being
  typed and the `@` or `.` before it, and the call and argument index by
  matching brackets over tokens; rename's `is_identifier` is one `Ident`
  token; nothing scans characters) and names come from the last compile, the cursor
  mapped back into its text through the edits made since
  (`documents::map_offset`). Sync is incremental: each `Document` keeps
  its line starts (`lilac_span::line_starts`, read through
  `convert::LineIndex`, which converts UTF-16 positions and is a
  subtraction on an ASCII line) and a log of its edits by version
  (`Edit`; a change with no range is its smallest edit,
  `Edit::between`), pruned once a compile of that version is installed
  (`Server::compiled_versions`, `Documents::forget_edits`). A log that
  does not account for the text's length falls back to one
  `Edit::between` of the two texts. Locals in scope come from
  `LocalSite::scope` and `ty` (typeck's `FnCx::open`/`close` track block
  spans); `@` lists `Intrinsic::names()` and the builtin types. A
  member test's name operand (`@has_field(Point, |`) lists the type
  operand's members of the test's kind (`Scope::tested_members`, over
  the path `Context::first_argument` reads); a generic one never
  matches, so none is listed.
  After a `.` (`complete::needs_current_compile`) the request instead
  waits for a compile of the current text: the server parks it
  (`Server::parked`, skipping the debounce), answers it when a compile of
  the newest generation finishes (an edit meanwhile keeps it parked) and
  drops it on `$/cancelRequest`. The answer comes from the sites at the
  cursor (`Scope::dot_entries`): a `HirProgram::members` site lists the
  members of what typeck looked the name up in (`Checker::record_member`:
  a value's fields and methods, a type's statics and variants, a
  namespace's items, a declaration's type's static functions
  (`MemberReceiver::Constructor`, for `name: Type.function(args)`), from
  `field_access`, `method_call`, the static receivers, `check_construct`
  and `lookup_item`'s path steps); else the `HirProgram::tags`
  site lists the expected either's variants (`Checker::record_tag`), minus
  those other `match` arms name, and none when no either is expected. The
  parser reads a `.` with no name after it on
  its line as an empty tag, member or path segment (one `E001`, at the
  `.`), so the rest parses; typeck stops there silently, and a selector
  holding one stays undecided (`Checker::empty_names`).
  Likewise an `if` with no block yet keeps its condition (an empty
  `then`, `parse_if_stmt`), and an `if` value with no `then` or `else`
  keeps what it has (`Expr::Error` for the rest), one `E001` each.
  A diagnostic's fixes ride in its published `data` (`convert::fixes`) and
  `textDocument/codeAction` turns them into quick fixes without a compile.
  "Add the missing arms" (`actions::missing_arms`, a `refactor.rewrite`)
  does read the last compile, when no edit came since: a
  `HirProgram::matches` site per `match` statement with no `else` that
  leaves variants out (never reported). A `match` value there is `E095`
  (`check_no_else`), and an exhaustive one's `els` is a `@trap` value.
  A fix only replaces a span the compiler knows; one that would insert
  new code (a missing `@format`) isn't offered: the compiler keeps no layout
  to place it by, though `lilac-format` could now lay it out.
- Semantic tokens (`handlers::semantic_tokens`) merge item declarations
  and uses with `Analysis::semantics`: typeck's `SemanticSite`s
  and the resolver's `Resolved::namespace_sites` (each `using`
  segment naming a loaded namespace, and each alias name, from the
  parser's `ItemKind::Using::segments`). A path segment that walks a
  namespace (`Checker::lookup_item`) is a `Namespace` site, placed by
  `paths::segment_spans` only when the path's span is exactly its text
  (no space or comment between segments); otherwise it is left uncolored.
  VS Code maps `namespace` under `entity.name.type`, so it colors like a
  type. A constant (`DefKind::Const`: `true` is one of `Standard`'s) is a
  `variable` with the `readonly` modifier, which the extension maps to a
  theme's constants; a global has none.
- Faded hints (`hints.rs`) are editor-only: computed from the retained
  analysis and published with a file's diagnostics as `Hint` +
  `Unnecessary`; the compiler reports none, and the CLI prints nothing.
  They cover unused locals and parameters (a `LocalSite` declaration with
  no other site; `LocalSite::kind` leaves out `LocalKind::Signature` names,
  `self` and `_`-prefixed names), unused `using … as` aliases, unused
  top-level `private` items (no `NameSite`), and unreachable statements
  (`HirProgram::unreachable`: the rest of a block after `return`, `break`,
  `continue`, `@panic`, `@trap` or `@compile_error`, recorded by
  typeck's `check_stmts`),
  an `else break` ending a `loop if` (`HirProgram::needless_breaks`, with
  a fix that removes it), and statements whose value has no effect
  (`HirProgram::no_effect`, from
  `HirExpr::has_no_effect`: nothing in them is a call, so `5 + 5` but not
  `a + b`, which calls an operator hook). A scope with an error gets none.
  Discarded call results are never flagged, and nothing here is an error.
- Resilience: a compile that panics keeps the previous analysis and shows
  one `window/showMessage` error until a compile succeeds
  (`Server::reported_panic`); a request handler that panics is answered
  with `InternalError` (`compile::guarded`), and the server keeps running.
- The driver's `Session::project_files()` (fed by
  `lilac_module::load_with_status`) is the `FileId -> PathBuf` map the server
  uses to attach diagnostics to document URIs.
- The `lilac/lir` request and `lilac/lirInvalidated` notification are the
  IR-view protocol: the request serves a captured stage's rendered LIR text, and
  the notification tells the client the view is stale. Compiles capture no
  stage until the client asks (`Job::capture_lir`, on from the first
  request): that request is parked until a compile that captured finishes
  (`Server::lir_wait`, `IrView`), and `compile::Capture`
  copies each stage but `final`, the compile's result, which it moves in.
  `lilac-ir` is now also a `lilac-lsp` dependency (alongside the compiler
  crates).

## The compiler as a library (`lilac-c-api`)

- `lilac_compiler.dll` (`liblilac_compiler.so`, `.dylib`; stage 31) is the language server for
  other programs: eight C functions (`crates/lilac-c-api/include/lilac_compiler.h`) that pass
  JSON messages to `lilac_lsp::workspace::Workspace`, which runs `Server::main_loop` on a thread of its
  own over `Connection::memory`. There is no second server: what it answers goes in `lilac-lsp`. It may not
  link LLVM (`tests/c.rs` checks).
- **C sees numbers, not addresses** (`OPEN`), so a closed workspace is only unknown. The unsafe
  lines are the text C gives and the text it frees. Every function catches its panics (`caught`).
- `Workspace::close` sets `Server::closing`, cancels the compile and joins both threads, since the
  caller may unload the library then. **A thread or a long loop that doesn't look at the cancel flag
  breaks that.** `serve` goes on with `main_loop` after a panic outside a compile.
- `initializationOptions` has what only it needs (`server::Options`): `bundledLibraries`, since the program's
  own folder says nothing there, and `reportChecks`, the notification `lilac/checked` with how many
  changes a check knew of and what went wrong in the compiler. `lilac-lsp` sends nothing new without them. `hints: false` leaves out the faded
  hints, which were nearly all there was of a library's files.
- `Server::publish` sends a file's problems when they, or the version of its text, aren't what was sent last. So nothing may count on a message for each file after each
  check. `Workspace.next_news` reads for a millisecond, since it is called in every frame.
- `lilac/tree`, `lilac/items` and `lilac_compiler_read` are its own ("The tree of a file"). **A change of what a
  function or one of these messages gives raises `VERSION`**, in the crate, the header and `compiler.lilac`.
- `Config::planted` is a mistake for tests: a panic, or a check without end, at a function of a given
  name. Only a compiler with debug assertions reads it (`plantedPanic`, `plantedEndless`, `LILAC_PLANTED_PANIC`).
- `libraries/Lilac` is the safe wrapper: `Workspace`, `CodeFile`, `Question[T]`, `CompilerPlace`, and `CodeTree`,
  `Node` and `CodeReader`. It loads
  the library while the program runs (`Runtime.load`), so on Linux it needs `--libc`. All that comes in goes through
  `WorkspaceState.listen`; a question about the last check waits in `held` until that knows the
  last change. Its `lilac.toml` makes it a project for its own tests,
  which `crates/lilac-cli/tests/compiler_library.rs` runs, with `examples/workspace`.
  `tests/program.c` uses the header, unloads the library and counts threads.

## The tree of a file (`lilac-tree`)

- All of a file for tools (stage 32, `docs/code-api-plan.md`, "How the tree is made"): `Tree::pieces` are the tokens and
  comments, and a `Node` is a run of them, in the order of their beginnings. Spaces are what lies between two pieces, so the text
  comes back whole, however broken it is (`tests/files.rs`).
- **There is one parser.** With `Parser::with_nodes` it notes a `ParsedNode` (`lilac_ast::nodes`) as each thing ends
  (`lilac-parse/src/nodes.rs`), and nothing else pays for it but one `if` each. **New syntax calls `done` with its `NodeKind` and
  `part` for what each part is to it**; the matches in `stmt_done`, `expr_done` and `item_done` don't compile without. Names
  there, in `PieceKind` and in `libraries/Lilac/node_kind.lilac` go as numbers, in one order (`the_lilac_library_has_the_same_kinds`).
- `Node::has_mistake` is a mistake of its own, not one in a node inside of it. **All the parser says goes through `Parser::report`**, which notes the
  token and how many nodes were done (`Mistake`); the first node done later that reaches there has it, so of `f(1 2)` it is the call.
  One that shows itself on a later line is before that line. Whatever drops nodes does so by `keep_nodes`. `lilac-parse/tests/mistakes.rs` checks
  each one that is reported there.
- `Known` keeps a number for each node over edits (`same.rs`, whose head has the rules): by comparing the two trees, never by
  what the edit was. **When nothing says which one a node was, it is gone**: a wrong one is worse. What went away is
  remembered, so it has its number again after an undo. `tests/edits.rs` makes thousands of edits and
  knows what each did: run it after any change of a rule.
- `lilac-lsp/src/trees.rs` answers `lilac/tree` from the text alone, at once, with no compile. `read` is for code in no file
  (`Loose`). Lists of numbers go as in source maps.
- `lilac-format` lays out by this tree.

## Trying a function (`lilac-interpret`)

- `lilac/try` (`lilac-lsp/src/trying.rs`, `docs/code-api-plan.md`) runs a function without a build. `trying/call.rs` writes one more function into the
  file, which makes the inputs and calls it. Then the project is compiled with `Config::tried`, and `lilac-interpret` runs its LIR. A
  `TryWorker`, a thread of its own, does all of that. `lilac` has none of it: the crate is a dev-dependency of `lilac-cli`.
- **`Options::tried` checks only what that function uses** (`lilac-typeck/src/tried.rs`): everything waits for a use, globals, exports and the hooks that
  drop and copy among it, which `use_glue` finds by the types of the values in the bodies. A new hook that lowering calls with no
  use to see belongs in `is_raii_hook`, or a try ends in an ICE. `trying.rs`'s `programs_of_the_language_are_tried` would show it.
- The interpreter turns a function into flat code when it is first called (`translate.rs`), over registers of 8 bytes, and runs that in one loop (`run.rs`).
  **It must give what the backend gives**: a new `LirInst`, operation or leaf goes in both, and a change to what one does too.
  `crates/lilac-cli/tests/interpret.rs` runs the tests of `tests/language` and `tests/standard` in it, and `numeric_differential.rs` and `vectors.rs` have it run their programs.
- Its memory is one row of bytes whose addresses are numbers (`memory.rs`), so nothing it does can reach the program around it. Every loop in it
  that a function can make long counts `steps`, and whatever takes memory asks `Memory::take`.
- What isn't known has a flag beside its byte or register (`run/unknown.rs`), and `is_passed_on` asks before each instruction, once there
  is something unknown (`KEEPS`): in a program from the start, since nobody knows what `@entry` is given. A new `Op` needs its line there, and whatever
  writes to memory without one clears the flags (`set_unknown`). `foreign` follows every address that a foreign function can reach, those handed over as numbers
  too (`lilac_system_call`), so a word that looks like an address in there counts as one: `FIRST` is large for that.
- **Each system has its own way to the same thing**, so `trying.rs` and `interpret.rs` compile for all three and want one answer
  (`nothing_that_only_the_system_knows_is_made_up`): add what `Standard` asks of a system in a new way.
- It names nothing of `Standard`: `libraries/Lilac/answers.json` says which functions aren't run and what comes of them, and `reporter.txt` has the
  `@note`s. **A change to `Os.map_pages`, `Os.write` or another one named there has to fit what `Answer` says it gives.**

## What code means (`lilac-lsp/src/meaning.rs`)

- What tools ask beside the tree (stage 32, `docs/code-api-plan.md`, "Meaning"): `lilac/meaning`, `values`, `membersOf`, `fits`, `slots`, `uses`
  and `flow`. All is read from the last check. **Nothing here works anything out that the checker knows**: under
  `Options::meaning` (`Config::keep_meaning`, which only `keepMeaning` turns on) it notes `lilac_hir::Meaning`: the type of each value
  (`check_expr`), what a place wants (`note_slot`), the conversions and operators, and what each statement changes (`stays/walk.rs`).
  `Effects::writes` is everything a function changes, `replaces` only what can break a reference. **A new way to check a value
  or to fit one to a place notes it**; `tests/meaning_on_projects.rs` counts the values without a type.
- **An answer is about the text that was checked, and says so** (`current`). Nodes are named by their numbers: `Trees::view` makes the tree of that text
  beside the file's own, and a node that isn't in it gets a reason, never a guess.
- What fits (`meaning/fits.rs`) is ordered by the numbers in `far`, found by asking for each value of real files as if it weren't there.
  To change one, run that test in Release with `LILAC_MEANING_PROJECT` on a large project before and after, and on another one that you didn't look at.
- A column in a trace or a note counts whole letters, one of the editor's protocol UTF-16. `statement_at` takes the first.

## Changing code (`lilac-lsp/src/changing.rs`)

- What tools ask for that change code (`docs/code-api-plan.md`, "Changing"): `lilac/change`, `rename`, `extract` and `accepts`. Nothing here
  writes a file or a document: the reply says what would be where.
- **An edit is a list of `Cut`s, places in the text, and all else is never written again.** `Code::apply` parses the result and wants the old tree
  but for what the edit says (`Want`): each untouched node in its place, no new mistake, and new code that is what was asked for. An edit that isn't sure
  gives several ways, the best first, and that decides: there is no table of what needs brackets. New code is laid out by `lilac-format` in a small file of its own
  between its neighbours (`layout.rs`). Several edits are one change, each about the text as it was: those before are told which nodes leave (`leaving`), and
  neighbours that leave together share the empty lines between them (`run_of`). A statement that shares its line leaves alone, and what stays
  has the line as if it had always been so (`without_part_of_line`).
- **A change that keeps what the code means has to keep it or be refused**: `rename.rs` looks at each use for what the new name would hide or be
  hidden by, and what `extract.rs` makes is checked by the compiler before it is offered.
- `accepting.rs` checks the texts as they would be. When only functions differ, it checks those alone (`Options::focus`, which has all else wait
  for a use, as `tried` does); when a declaration does, the whole project. **What a focused check can't see** (a caller that a summary breaks,
  `E103`) is told in `ask_would_accept`'s documentation: say it there when there is more.
- `Trees::numbers_after` keeps the numbers of a change until the file has that text, so `made` still names what was put in.
- An editor gets its offers from the text alone (`offers.rs`), and the one that is picked is worked out by `codeAction/resolve` in a check of its own.
- What comes from the compiler and not from an edit is in `whole.rs`: `lilac/corrections` (the fixes of a problem that was published, found by its
  range and text) and `lilac/layout`, in which only spaces, line ends and commas change (`layout_cuts`), so that a cursor stays where it is.
- `tests/changes_on_projects.rs` makes random changes of every kind, and what was accepted has to compile. Run it in Release with
  `LILAC_CHANGE_COUNT=1000` after a change here, on Waffle too (`LILAC_CHANGE_PROJECT`). A new edit needs a row there.

## Pipeline

`lilac-module` load, which lexes and parses each file once
(`FileUnit::parse`: the tree, the syntax errors it holds until
`Project::report_syntax`, and the `using`s) → the generated `@builtin`
namespaces (`Project::add_generated`) → `lilac-resolve` (once) →
top-level conditionals (`decide_conditions`) → `lilac-typeck` (a
worklist of `(def, type args)` instances emitting HIR directly, then the
ownership pass over each body that checked, then the constant walk over
the whole program, below) →
`lilac-lower` (HIR → LIR: the moves, drops and drop flags typeck decided,
copies, drop/copy glue, and constant conditions as typeck recorded them:
only the live arm of an `if`/`and`/`or`/`match` on a constant expression
is lowered, and of one whose outcome is known though part of it runs,
after lowering the condition for its effects: `known_condition`) → runtime
injection → DCE →
live `@compile_error` check → stack-trace instrumentation (when on) →
verify → backend. `Session::run` in `lilac-driver` is the only
orchestration.

Constants have one evaluator, `lilac-const` (`Evaluator`, over the HIR;
what it reads comes through the `Facts` trait, which `Checker` implements).
`Checker::check_constants` (`lilac-typeck/src/constants.rs`) runs its walk
(`Evaluator::answers`) over every checked body, constant and global once the
whole program has checked. The walk visits what lowering lowers, so an arm
a constant condition rules out is skipped. It leaves what is known on the
expression (`HirExpr::known`, a `Known`: a condition's outcome, a `match`'s
arm, an array index or division operand), which is all lowering reads: it
evaluates nothing. What fails whenever it runs (`E037`, `E038`, `E085`) is a
`BadConstant` in `Checked::bad_constants`, which the driver reports
(`report_bad_constants`), after lowering with every call that reaches it,
live or not, and without those beside a program's other errors. In a
program with errors, and in a template, code behind a condition with no
value that reads no local is left alone (`unsure`). Selectors and array
lengths use the same evaluator. `crates/lilac-cli/tests/constants.rs`
evaluates one list of expressions as a global, a condition, an array length
and at run time and wants one answer: add new foldable operations to it.

`@builtin` (`lilac-driver/src/builtin.rs`) is Lilac source the driver
generates from the session (`Target`, `Entry`, `OptimizeMode`) and appends to
every project as the namespaces `@builtin`, `@builtin.Target` and
`@builtin.Build`, file name `<builtin>`. Code reaches them only qualified:
the parser takes dotted type names after `@builtin`, typeck flattens a
`@builtin.…` member chain into a name, and `Resolved::lookup_path` finds it.
Its types and constants are checked on first use (not eagerly like user
items), so a program that never names `@builtin` lowers byte-identically.
`@builtin.Build.fingerprint` (`builtin::fingerprint`, a `Facts` field) is
hashed from the loaded project before it is added.
`lilac-target` owns the variant names (`Arch::builtin_name`,
`Os::builtin_name`), `Target::page_size` and the C ABI scalar table
(`Target::scalar_layout`).

Every pass recurses over the tree, so depth is bounded once, in the
parser: past `lilac_parse::MAX_NESTING` (256) levels is `E001`, reported
once per item, and the construct is skipped (`Parser::nested`). Each link of
a chain built left to right (an operator of `a + b + c`, an `as`, a `.b` or
call of `a.b().c`, a prefix `-`/`ref`) is a level too (`Parser::link`). Every
compile runs on a thread with `lilac_driver::COMPILE_STACK_BYTES` (the CLI's
`main`, the LSP server and its worker), which covers that depth in a debug
build (`deepest_accepted_nesting_checks`). A new recursive syntax form must
count its levels the same way.

Where things live:

- `lilac-parse`: `lib.rs` holds the `Parser` and its recovery; `items.rs`,
  `types.rs`, `stmt.rs` and `expr.rs` parse each kind of syntax.
- `lilac-lower`: `lib.rs` drives lowering and holds `FnState` (one
  function's emission state); `symbols.rs` (names, mangling, externs),
  `ownership.rs` (typeck's drops and flags, temporaries, copies, glue),
  `control.rs` (`if`,
  `match`, loops, `and`/`or`), `expr.rs` (values by expression kind),
  `calls.rs` and `intrinsics.rs`.
- `lilac-ir`: `lib.rs` holds the LIR types, `print.rs` the printer,
  `verify.rs` the verifier and the post-DCE `check_live_*` checks.
- LIR names are typed (`names.rs`): `Reg` (`&`), `PlaceName` (`%`),
  `Label` (`$`) and `Symbol` (`@`, data `!`); each displays with its sigil.
  A `const` holds a `LirConst` (`Int(u64)`, `Float(FloatBits)`,
  `Data(Symbol)`); the verifier checks it fits its type (`check_const`)
  and the backend never parses text.
- Literals are read once, in typeck (`literals.rs`): the HIR holds the
  value (`HirExprKind::Int(u64)` at its type's width, a negative one in
  two's complement; `HirExprKind::Float(FloatBits)`; `HirPattern::Int`),
  and nothing after typeck parses literal text. `lilac-float` (std-only)
  is the float model: `FloatBits` is a value's exact IEEE pattern at one of
  the four widths, `FloatBits::parse` rounds a decimal literal once to its
  type (Rust's parser at 32/64 bits, an exact big-integer converter at
  16/128), and `FloatBits::apply` is IEEE arithmetic at a width (the exact
  result rounded once; `%` is `fmod`), so a literal fold
  (`Checker::fold_binop`) runs at the type the expression takes and gives
  the bits the run-time operation would. The LLVM backend bitcasts an
  integer of the pattern's width. A literal match pattern is an integer or
  a character that fits a bit scrutinee (`E060`); a float or string one is
  `E090` (`Checker::literal_pattern`). On any other type it is
  `HirPattern::Eql`: the checked `scrutinee == literal`, which reads the
  scrutinee through a hidden `ref` local (`equality_pattern`) that lowering
  binds (`Lower::arm_test`) and the constant evaluator puts in its frame
  (`choose`).
- AST type syntax is a `lilac_ast::TypeShape` (`Named`, `Function`,
  `Array`, `SelfType`, `Error`): a type the parser could not read is
  `Error`, never a name. Builtin types are `lilac_ty::Builtin`, whose
  `id()` is its fixed `TypeId` in every table; look one up by spelling
  (`Types::builtin`) only for source names. Intrinsic slots carry a
  `Builtin`. Every intrinsic parameter is named (`Signature::params`, a
  `Param`); the intrinsics typeck checks specially (`Intrinsic::is_special`,
  `check_special_intrinsic`) have signatures of descriptive slots
  (`Slot::is_checked` is false: `Type`, `Param`, `RefArray`, ...), so the
  table describes every intrinsic and a unit test keeps the two in step.
- Functions that can fail (`outs else outs`, `fail`): typeck
  (`lilac-typeck/src/failure.rs`) lays out the outs as success, failure,
  then a hidden `@bit8` flag (`HirFunc::failure`, a `HirFailure`), set at
  body entry and cleared before `HirStmt::Fail`, which lowers like
  `return`. A call that can fail is allowed only where `FnCx::handled`
  names it (a capture `if`, a guard, a `loop if`); elsewhere it is `E057`.
  A guard may assign a place (`Stmt::Guard::target`) instead of binding,
  and `else fail` (`passes_on`) moves the call's failure outs into the
  function's (`FnCx::fail_outs`, `pass_on`). An
  `if` value over such a call (`check_if_value`, `check_head`) is built
  from `HirExprKind::Bind`s (`failure::bound`: locals bound in scope of one
  value), whose locals the ownership pass drops after the value is taken;
  `Pass::check_escape` keeps an arm's scoped value from borrowing them.
  Callers bind every out to hidden locals and branch on the flag, so
  lowering and LIR need nothing new. Each side moves every hidden out it
  owns into a capture or a hidden local (`bind_captures`, `bind_rest`):
  the ownership pass tracks a hidden out as full only on its side of the
  flag (`Own::Cond`, refined by `if flag`), so none is left to drop.
- Functions that never return (`FuncDecl::never`, the contextual out
  `never`; a declaration's only): `Checker::never_returns` reads it off a
  `HirCallee::Func`, and `call_value` and `check_expr_stmt` wrap such a
  call in `HirExprKind::Never` (of whatever type is expected), which
  `HirExpr::ends_path` names and lowering ends with `unreachable`. The
  ownership pass, which knows what is reached, reports a body that
  returns (`Pass::returns_never`, `E094`). A function value of one is a
  plain `nothing` one.
- Hooks are looked up by name and the type of a parameter (`lilac-typeck/src/hooks.rs`,
  `Hooks::taking`), never by walking all overloads: there are hundreds, and every
  operator, hole, conversion and drop asks. `find_hook` takes the first
  parameter's type.
- The ownership pass runs once the queue is empty, over all bodies on several threads
  (`ownership.rs`, `Waiting`): `Pass` has a `&Checker`, answers about types of its
  own (`copying.rs`, `CopyRules`) and errors of its own, which are reported where they
  would have been had it run right after the body's check. So `HirExprKind::Move`,
  drops and flags are missing in a body that waits: what reads one before the end
  asks for it (`decide_early`; only `lengths.rs` does).
- What a function does, told by its callees (the summaries of `stays.rs`), is `fixpoint.rs`'s
  `solve`: callees first, on several threads, functions calling each other in a circle
  together. A summary may only grow with those it is given, or it depends on the order.
- Work that only reads the checked program and answers for one function alone
  (the errors of `stays.rs`, the constant walk) runs on several threads through
  `lilac_span::parallel`'s `each`, in the functions' order. `races.rs`
  walks only the functions reached from what enters the program (`Callees`, `walk_all`, on
  several threads: each has a `Program` over the one `Whole`), and when it finds more, goes on
  from what it knows (`walk_from`).
- Lowering runs on several threads (`lilac-lower/src/shares.rs`, 22.5): each lowers a run
  of functions into a module of its own, joined in order, so the LIR is the
  one a single thread makes. A function may so depend on nothing another one's
  lowering leaves in `Lower`: what all need is in its `Arc`s before the first. What
  a share numbers is renamed in `join`. `trace::instrument` does the same.
- `HashMap` and `HashSet` are `lilac_span::hash`'s (a quick hash), but where another
  crate's type wants the standard one.
- Operators (`+` to `>=`, `-x`, `==`) find their hook by
  `Checker::operator_hook`: the operand types exactly, each parameter
  taking its operand by value or by `ref` (`operand_arg` borrows it with
  `RefOf`, as a method borrows `self`, or passes on a `ref` operand), so
  the ownership pass sees an ordinary borrow. An operator's overloads are
  keyed by operand types alone (`sigs::is_operator_hook`, `E020` in
  `add_hook`). `-x` is the call `@negate(x)`, routed to `negate_call`
  after `fold_negative`; a direct `@add(a, b)` is an ordinary hook call.
- `.name(args)` (an `Expr::Tag` called) is a variant, or a function of the expected type
  (`names_own_function` in `calls.rs`), which goes the way of the declaration shorthand,
  `construct_call`. `HirProgram::repeated_types` are the declarations that say their type
  twice, for the editor's hint (`repeated_types` in `hints.rs`), which `Standard` must not
  have (`tests/libraries.rs`).
- Conditions as values (`lilac-typeck/src/condition_type.rs`): `not`,
  `and`, `or`, `!=` and a built-in `==` are `@bit8`s in the HIR, and
  `Checker::condition_value` wraps one used as a value in a literal of the
  type `@condition: alias Bool` names (`Resolved::condition_types`; one
  `@bit8` field, `E022`, defined once, `E034`), unless another type is
  expected. `Checker::condition_bits` takes the `@bit8` out again where it
  is tested or meets a `@bit8`, so no conversion runs. With no `@condition`
  they stay `@bit8`.
- `==` calls the `@eql` overload of the operand types
  (`Checker::check_equality`; shape checked in `hook_shape_ok`, `E022`),
  and without one is `HirExprKind::Eq`, bit equality of one type
  (`bit_equality`, which `@mem_eql` always takes, so an `@eql` body can
  compare bits; a literal side takes the type the one fitting `@eql`
  wants, `fit_literal`), or `HirExprKind::PartsEq` when a part of the type has an
  `@eql` (`lilac-typeck/src/equality.rs`: `compares_parts` records and uses
  each in `HirProgram::equality`). `PartsEq` lowers to a call of
  `.lilac.eql.<type>` (`lilac-lower/src/equality.rs`), glue like a copy's,
  and the constant evaluator does the same on values (`parts_equal`). `!=` and `not` are built in (no hook): typeck emits
  `HirExprKind::Not` (`a != b` is `Not(Eq(a, b))`, or `Not` of the hook's
  out as a condition), lowering `c == 0`, and the constant evaluator
  folds it. A compound assignment (`Stmt::CompoundAssign`,
  `x += e`) is desugared in typeck, not the parser
  (`check_compound_assign`): the target is checked once and its place is
  the left operand of `operator_call`, then `assign_checked` stores the
  result, so the HIR is that of `x = x + e`. A call returning a non-opaque
  `ref T` is a place too (`check_place`: `*call`, `E086` otherwise), so
  `list.get(i) = v` writes through it; `op=` first binds each such call's
  `ref` to a hidden local (`bind_call_refs`), so the call runs once.
  Ownership, liveness and lowering need nothing new: a non-path place
  is walked as an expression and `place_of` spills the `ref`.
- Ownership (`lilac-typeck/src/places.rs`, `Checker::check_places`): a
  tree walk over each instance body that checked without an error
  (`Sink::holds_error`). The state is an `Own` per local (full, empty,
  maybe, per field, or `Cond`); branches merge and a loop body is walked
  on copies (`dry`: no diagnostics, no flags) until its head state is
  stable, then for real. `merge` is the join of a lattice of finite
  height (unit-tested: commutative, associative, idempotent, monotone), so
  the heads only climb, at most `Pass::round_bound` times (the sum over
  the body's locals of `height` of their type, plus one each, plus one);
  a loop still changing past it is an ICE, never a guess. It decides
  everything lowering does with ownership: a moving read is
  `HirExprKind::Move` (`@move(a)` writes one too), each block ends in a
  `HirStmt::Drop` of its full locals (each early exit drops the scopes it
  leaves, and outs per `E065`'s rule), `HirStmt::Assign::old` says what
  happens to the old value (an out's first assignment is `HirOld::Empty`),
  `HirArm::moves` says a capture moves the payload, and `HirFunc::flags`
  are the drop flags of places that may be empty where they drop.
  Lowering sets a place's flags (and those inside it) when it is
  initialized and clears them when it moves (`Lower::mark`), and never
  decides a drop itself; it only drops statement temporaries.
  `Checker::is_copyable`/`needs_drop` are the copy and drop rules
  (`Param` copies, so templates rarely fail). The state (`Flow`) also
  holds what may be pointed at (`places/borrows.rs`): `Flow::held`, the
  variables each local may point into, wider than `sources` (it follows
  `ref unknown`s and handles, `Checker::is_handle`: an address in no part
  with an RAII hook). An implicit move, a by-value read or a moving capture
  (`Pass::move_borrowed`), marks the holders of the local `Flow::dangling`,
  and a later use of one (`check_dangling`, from `require_full`, a drop that
  runs its own `@on_drop`, and a full out at a return) is `E079`, with a
  `@move` fix where nothing tracks the holder (else that is `E099`), so no liveness is computed. Two holders are no local: an
  argument waiting for its call (`Pass::waiting`) and what a global or C
  keeps (`Flow::kept`); both are `E079` at once. A scoped holder tracked by
  `sources` is left to `E080`. `crates/lilac-cli/tests/references.rs` has
  the cases. `Flow::borrowed` (a `RefOf` but one lent for the call,
  `Pass::lent_params`) only keeps a last use copying to the end of the
  scope. An emptied place's `Moved` says whether
  the move was implicit, so `E063` says why one happened: the type that
  stopped the copy (`Checker::copy_blocker`, `Pass::moved_here`). A
  copyable local's last by-value use moves instead of copying when it is
  unborrowed and copying would run a hook (`Pass::last_use`, over
  `liveness::last_uses`, a backward walk run before the pass, which names
  reads by `HirExpr::id`: `HirBlock::number` numbers the finished body
  first, since a desugaring gives several nodes one span). `E063`/`E064`/`E079` go through
  `emit_requirement` (`Requirement::Ownership`), so a failing generic
  instance folds them into `E042`; `E065` is plain.
  `@panic`, `@trap`, `@compile_error` and a call that never returns end a
  path, as a statement or
  a value (`HirExpr::ends_path`, the one rule, which the last-use walk,
  the unreachable hints and a guard's `else` (`HirBlock::never_finishes`,
  `E059`) read too), and a `match`
  naming every variant has no `else` path. `@discard(x)` makes `x`
  `Own::Discarded`: per field like `Parts`, but its `@on_drop` does not
  run and its fields may move out; a path that joins one without
  discarding it makes it `torn` (`E066`, reported where it drops).
  A method whose first parameter is `self: T` (named `self`, of the
  owner's type) takes its receiver by value (`Checker::method_call`);
  bare `self` is `ref T` (`lilac_ast::Param::is_receiver`).
- Reference captures (`docs/ref-captures-plan.md`): `-> v: ref P` on a
  `P` payload (typeck's `check_pattern`) sets
  `HirArm::by_ref`/`HirValueArm::by_ref`: the capture holds the payload
  slot's address. The ownership pass skips it (`arm.moves` stays false,
  the either stays full), lowering binds it with `Binding::Address`
  (`control.rs`, through `Lower::address_of`, which `ref_value` shares),
  and the constant evaluator refuses it. A scrutinee that is not a place
  is `E086` through `emit_requirement` (`check_ref_capture`,
  `Requirement::Ownership`), so it is dependent in templates and `E042`
  in instances.
- `ref` variables (SPEC "A `ref` variable stands for what it points
  at"): a `ref` local, parameter,
  field, global, capture, call result or stand-in names its value
  wherever it is read (`Checker::implicit_deref`, run by `check_expr`
  after `check_named`, never under `Expr::RefOf`: it wraps the
  expression in a `HirExprKind::Deref`), so `r + 1`, `r.method()` and
  `$"{r}"` read through it. `ref r` takes the `Deref` off again
  (`check_ref_of`; `readonly::borrow`), so it is the held reference,
  never a double one, and is how a `ref` slot is given one: a bare `r`
  for a `ref` parameter is `E010` "expected `ref T`, found `T`" with a
  fix inserting `ref ` (`Checker::ref_mismatch`, at a place of the
  type), and a `ref` local, structure literal field or `=>` out set from
  a value is `E010` "a `ref` variable is set with `ref`"
  (`Checker::hold`, `readonly::Slot`; the fix only at a place, else a
  help to name the value first). Assigning to a named `ref` variable
  writes through it, unless the value is itself a reference: then it
  rebinds (`assign_checked`, `is_variable`: `r = ref other`,
  `slot = ref list.get(i)`). Opaque references (`ref unknown`,
  function references) are the reference itself: never dereferenced,
  passed and assigned bare. A generic argument is never a reference
  (`E087`, `Checker::generic_argument` and the arguments of
  `resolve_named`, for `ref`s of every kind, opaque ones too), so a
  generic parameter is always a by-value type and a `ref T` always one
  reference: `@size_of(T)` slots and `@write` through a `ref T` agree in
  every instance. A reference goes in a generic through a structure with
  a `ref` field (`CPointer`, `Heap`'s private `Link`), or the value is
  owned through `Shared`. Intrinsics' `ref` results (`@array_at`,
  `@byte_buffer_ptr`) read through like any call's, so passing or
  holding one is `ref @array_at(ref a, i)`.
- C strings: the backend follows every `LirData` with a zero byte outside
  its length (`define_data`), so `CString`'s `@conversion` from a
  `@byte_buffer` needs no `\x00` (it panics for run-time bytes with none
  after them). A `String` always keeps a zero byte after its text: inline
  it is the byte after `count` (`StringInline.terminate`, so `SIZE` is 22
  of the 23-byte buffer), and on the heap the one after `length` (`StringHeap.terminate`). `@conversion: function (from: readonly String) to:
  CString` points into the string. A `@conversion` may take a `readonly`
  source (`signature_shape_problem`); `try_convert` prefers a by-value
  overload, else borrows the source (`readonly::borrow`).
- Stored references (`lilac-typeck/src/stored.rs`, SPEC §5 "Where a
  reference may live", `docs/memory-safety-plan.md` rule 1): a `ref`
  field of an ordinary structure, a `ref` payload and a `ref` global are
  `E072` (`Checker::stored_ref`, called where `compute_layout` and
  `union_layout` resolve fields and payloads, by `check_types` for a
  generic type's template, and by `const_type` for a global; reported at
  once, `Sink::report_now`, deduplicated by the type's span in
  `TypeLayouts::stored_refs`), with a fix inserting `unsafe `. `unsafe
  ref T` (`AstType::is_unsafe`, `Parser::parse_unsafe_type`; `unsafe` is
  contextual, only before `ref` on its line) is only a permission written
  at the declaration: it resolves to the same `TypeRef` as `ref T`, so it
  reads, passes and compares as one (symbols and diagnostics say `ref`;
  the editor's hover renders the syntax). An array element is no
  reference, `unsafe` or not (`E087`: `TypeKind::Array` keeps only the
  element's `TypeId`). Opaque
  references (`ref unknown`, function references) may be stored anywhere.
  `lilac-bindgen` writes pointer fields as `unsafe ref` (`Ty::stored`).
- Readonly references (`lilac-typeck/src/readonly.rs`, SPEC §5
  "Readonly parameters"): `readonly T` (a contextual word, parsed by
  `parse_readonly_type`: `AstType::is_readonly`, which sets `is_ref`
  too) is `TypeRef::is_readonly`, always with `is_ref`, so lowering,
  LIR and the C ABI see a plain pointer; only the symbol differs (`O`
  for `R`, `mangle.rs`; the demangler prints `readonly `). Nothing is
  readonly unless written so: a slot that declares a reference
  resolves it (`resolve_slot_syntax`/`resolve_slot_type`: parameters,
  outs, locals, captures, function types' slots, a scoped structure's
  fields); `resolve_syntax` elsewhere (an ordinary field, a payload, a
  global) is `E082` (`readonly_misplaced`), and on an opaque `ref`
  too. The bare `self` is a `ref`; a reading method opts in with
  `self: readonly T`. Only a parameter takes its argument with no
  `ref` (`readonly_arg`): a `ref` of the type passes as it is, a place
  is borrowed in place and any other value becomes a statement
  temporary (`borrow`), after converting. Every other readonly slot is
  set with `ref` as a `ref` one is (`Checker::hold`: a `ref` or readonly
  of the type, else `E010` "a `readonly` variable is set with `ref`"
  with a fix inserting `ref `), and assigning one rebinds it to a
  reference or writes through it (`assign_checked`), which is `E082`.
  A call's outs are what they declare, never inherited from its
  arguments, so `Standard`'s accessors pair `get` (bare `self`, a
  `ref T`) with `read` (`self: readonly …`, a `readonly T`). A place
  is readonly when reached through one (`is_readonly_place`, through
  fields and `Deref`s; `@array_at` of a readonly array hands back a
  readonly element), and `ref` of it is readonly (`expr.rs`). `E082`
  sinks: assignment (`readonly_assign`), anything declared `ref`
  (`readonly_as_ref`: a `ref` parameter; `readonly_into_ref`: a `ref`
  out, local or scoped field, and a cast to its own `ref` type;
  `readonly_capture`: a `ref` capture of a readonly scrutinee), a
  bare-`self` method (`readonly_receiver`), a hook whose operand is a
  plain `ref` (`readonly_operand`: operators, `@format` holes; hooks
  opt in), `@write`/`@read`/`@drop` and non-load atomics
  (`readonly_write`); each names the parameter it came from
  (`readonly_origin`). A cast through `ref unknown` drops it (the
  explicit way out). `function_fits`/`slots_fit`/`outs_fit` let a
  function whose parameter is `readonly T` stand where a `ref T` one
  is stated, and one whose out is a `ref T` where a `readonly T` one
  is (function-value coercion, reflection's stated types). The
  ownership pass treats a readonly like a `ref` (no sources, never
  moved out of).
- Fixed locals (`name: T => value` in a body; `Stmt::Let::fixed`,
  `LetBinding::fixed`): `FnCx::fixed` holds them, `FnCx::named` marks each
  name of one (`HirExpr::fixed`), and `is_readonly_place` takes a place
  inside one as readonly (`is_in_fixed`), so every `E082` sink refuses it
  (`readonly_origin` names the declaration). It stops at a `ref`: what one
  in a fixed value points at may change (`is_through_readonly`). Moves are
  not stopped. An expression rebuilt around a local must keep the mark.
- Values without names (`lilac-typeck/src/listed.rs`, SPEC "Values without names"):
  `Type { a, b }` is `Expr::Listed`: an array `HirExprKind::Struct` of the values, handed
  to the type's `@from_values`. That is a static function (`DefKind::Func`), not a hook in the
  table, so it may have a generic parameter, how many there are (`check_maker` checks its shape).
  Moving the elements on leaves the array empty, which `@discard` of an array says.
- Values as generic arguments (`lilac-typeck/src/value_args.rs`, SPEC §7,
  `docs/generic-values-plan.md`): `[N: Int]` is `Def::generic_types`, by the parameter's
  place. What is given is a type of its own in the list of arguments,
  `TypeKind::Value` (its type, a `ConstValue`, and its text, which symbols and messages
  show; equal values are one `TypeId`), so what handles generic types needs no
  case for it. The parser reads a lone name as a type (`value_argument_follows`), and
  `Checker::argument_syntax` decides by the parameter. `lengths.rs`'s `constant_of` works one out,
  for an array's length too. In a template `N` reads as `Unanswered`, and what is worked out
  from it is a parameter nothing replaces (`open_value`; `E093` in a signature, which is
  resolved once). An array's length is a `Length`: a number, or a template's
  parameter; after the checker it is `settled()`.
- Inferred generic arguments (`lilac-typeck/src/infer.rs`): a call with no
  brackets (`func_call`) checks its arguments once, in `infer_arguments`,
  and `Types::unify` matches each declared type with the argument's; one
  that `waits` (a literal, a tag, an f-string) is checked last, against
  its parameter's type. `fit_args` then converts them as for a written
  call. `E044` for one no argument says, `E010` for two answers. Function
  values and a type's own arguments are never inferred.
- A reference keeps its place (`lilac-typeck/src/stays.rs`,
  `stays/walk.rs`, SPEC §5, `E099`): `Checker::check_stays`, run once every
  body has checked, only with no other error. It computes a `Summary` per
  instance over the finished HIR, callees first, to a fixed point (what it
  replaces, `Change`; where its outs point, `OutPoint`; which parameter it
  stores in which, `keeps`), then walks each body: a change marks the
  holders it breaks (`Flow::marks`) and using one is the error. A `Point`
  is a root local, fields and `inside` (memory the place owns, or a
  payload). `Facts::owned` says what a type can own, `Facts::owner` lifts a
  changed address to the value around it with an `@on_drop`, which is how
  `List.add` replaces a list's memory with no type named. `Flow::over`
  keeps what a reference was made through, so a change through it spares
  those. An unseen callee may replace every `ref` it gets
  (`Facts::unseen`). `HirProgram::effects` is what the editor's hover
  shows. `Summary::overlaps` keeps pairs of inputs (parameters or globals)
  where one changes while another lends a reference. Waiting arguments
  count immediately, locals through `Flow::pending` on the next use.
  `Walk::check_overlap` substitutes both roots at each call and carries
  unresolved pairs up to its callers. Both may be one parameter, a closure
  (`may_meet`): `Point::holder` says which field of a scoped value holds a
  reference, so one capture is not taken for another (`held_part`). A pair
  whose change is to a value behind an access hook (`Overlap::shared`) makes
  the caller's access risky. What function values change is known only once
  every summary is, so those calling one that changes something are
  summarized again (`Facts::globals_by_values`, `shared_by_values`: by exact
  type, or every allocation would count). Keep `could_break`: without it the
  pairs are many times as many.
  `crates/lilac-cli/tests/stays.rs` is the table of cases: add new
  ones there. A global is a root of its own (`GLOBAL |
  DefId`), the same in every function: `Summary::globals`,
  `keeps_globals` and `From::Global`. A function value's are those of the
  functions taken as that exact type (`Facts::globals_by_values`), since an
  erased one would be every allocation. Uninstantiated generics are not
  checked.
- `x += y` in place (`lilac-typeck/src/stays/in_place.rs`, SPEC "Operators"):
  an assignment whose value is a two-operand hook's call on its own full place
  is `HirOld::Taken`: the operator gets the value in the place, not a copy, and
  no old one drops (`Lower::assign_taking`; the right side goes first).
  `Search` rules out every other way the operator could see the place, from the
  `Summary`s of `stays.rs` and the globals it reaches; what the types cannot
  rule out (`s += s`) is `may_overlap`, an address test as it runs. A local's
  last use was already a move. Marked before `insert_accesses`, which uses up
  the numbers. `tests/language`'s `compound_in_place` is the table of cases:
  add new ones there.
- Access hooks (`lilac-typeck/src/accesses.rs`, SPEC §5 "Values with several
  owners"): `@on_borrow`, `@on_borrow_end` and `@on_change`
  (`ACCESS_HOOKS`, eager like the RAII ones), which `Shared` has. The walk of
  `stays.rs` gives each access (`Checker::access`: a call handing back one
  reference from such a type) a root of its own beside the ordinary points
  (`ACCESS | index`), so a change through one is compared with references
  from the others by type (`Shared`: the owner and the target;
  `Walk::change_shared`). What a callee does to any such value is
  `Summary::shared`; a function value may be any function whose address is
  taken (`Facts::by_values`). A reference used after such a change makes its
  access `risky`; the change is one of `Accesses::changes`. Then
  `insert_accesses` writes the calls into the HIR, last. An access counts for all that is made from it, a guard
  too, so a change leaves the function's own out unless it breaks a reference that is **used afterwards** (`Asked::breaks`,
  filled in by `Walk::used`). Behind a lock `Shared` adds up a number of each thread (`borrow_mark`), since a thread
  that waits for the lock has a borrow too. `Os.thread_mark` mixes the id, or the sum of two neighbours' would be twice one's own. The calls go at the access and
  the change with `HirExprKind::Then` (a value, then statements the
  expression walks do not see), and at the ends by `liveness::live_at` and
  `Accesses::holders` (`Plan`), over hidden zeroed locals
  (`HirFunc::slots`), and numbers the body again, since the constant walk's
  answers go by `HirExpr::id`. `tests/standard`'s `Memory.shared_access` is the table
  of cases: every test checks that the count is back at zero.
- `lent T` is the old name for a `ref T` parameter (every one lends for the
  call): the parser still reads it (`AstType::is_lent`, beside `is_ref`),
  nothing after the parser tells it apart, and the editor's hint offers
  `ref` (`hints.rs`, `old_reference_words`, `Hint::replacement`). `E084` is
  retired; its page says what replaced it.

Run tests live in `tests/run/` (a file, or a folder with `main.lilac`):
the programs whose checks a `test` cannot make (diagnostics, stderr,
panics and traps, build flags, C sources, the entry and real I/O, and
module paths a project folder would change). One that checks only its
output or exit code belongs in `tests/language` or `tests/standard`
(see Tests, above), which build once for all their programs. See
the header of `crates/lilac-cli/tests/run.rs` for the `// expect-*`
(including `expect-stderr:`), `// build-arg:`, `// c-source:`, `// pending:` and `// lib:`
directives. The harness runs `lilac` in `tests/run` with the program's bare
name, so source locations are machine-independent. Add a run test for every
bug fix that changes generated code.

The examples in `Standard`'s `///` docs are compiled
(`crates/lilac-cli/tests/doc_examples.rs`); what one uses without declaring it
goes in `tests/doc_context/<the library's file>`.

The book is a test too (`crates/lilac-cli/tests/book.rs`): each listing in
`docs/book/` with a `main:` is built and run, and compared with the
` ```text ` block after it. Its fence says what to expect (`lilac`,
`lilac,fails`, `lilac,panics`, `lilac,exits`, `lilac,ignore`), and a
`text,varies` block is not compared.

## Panics and stack traces

- `@panic(msg)` lowers to a call to `.lilac.panic(msg, site)` followed by
  `unreachable`; `site` is the panic's own `"  at <fn> (<file:line:col>)\n"`
  line as a data constant. The handler is LIR in
  `lilac_ir::panic_runtime` (injected beside `build_runtime`, pruned when
  unused). It writes `panic: <msg>` and the trace through `@compiler_print`
  (stderr in `Standard`), then calls `@exit(101)` and traps. A panic is an
  abort: no drops run.
- A panic message is what `@compiler_print` takes (`M`: `@byte_buffer` or
  an `@format_args(W)`, `sigs::platform_hook_shape_ok`; one definition
  whatever its type, `E034`). Typeck checks `@panic`'s argument against
  it with the slot rules (`Checker::check_panic`, `panic_hook_message`;
  `@byte_buffer` with no hook) and records it as
  `HirProgram::panic_message`; lowering builds its generated messages as
  `M` (`Lower::panic_text`: a data constant, or a hole-free template), and
  the driver builds the handler for the hook it finds
  (`lilac_ir::PanicMessage::of`, `panic_runtime(message)`). A format
  handler writes its text as templates and each trace site through a
  `#.lilac.format_line` on its stack. The handler first bumps the
  thread's panic depth (`@panic_depth`, a thread-local slot like the
  trace head's): a second panic writes `panic while writing a panic
  message` and exits 101, a third traps.
- Stack traces are a shadow stack, not native unwinding:
  `lilac_ir::trace::instrument` runs after DCE when `Config::stack_traces` is
  set and links a `#.lilac.frame` record per user function call (but not in
  a function during which nothing can read the trace, or for a call to one:
  `trace.rs`'s `silent`; the head slot comes from `@trace_head`, the only
  backend leaf it adds; the frame is a builtin layout). `lilac build` turns
  it on in debug and `--stack-traces=on|off` overrides; `check`/`emit-*`
  leave it off unless asked, so IR dumps stay readable.
- `E031` and `E078` carry a compile-time trace: `Diagnostic::trace`, a
  `TraceFrame` tree of every call site that reaches the error, built by
  `lilac_ir::CallGraph::trace` from the module after DCE (so only live
  callers), with the compiler's functions (`LirFunc::is_hidden`) spliced out. Each
  function's callers are listed once; a later frame of it is a `repeat`
  (`[see above]`), which also ends recursion. `lilac_error::trace_text` is
  the `reached from:` caller tree (levels past five elided unless
  `--verbose`); the JSON emitter nests it as `trace`. The checks run right
  after DCE, before `trace::instrument`.
- `E037` (a constant `@array_at` index out of bounds) is found by the
  constant walk ("Pipeline") and traced through the full call graph, so it
  fires in functions nothing calls.
- `lilac check`, `lilac test` and the editor (`Config::check_arms`) report `E031` and `E078` in the project's functions
  that nothing calls yet too (`lilac-driver/src/uncalled.rs`, `lilac_ir::uncalled_failures`, before DCE). It starts at each plain
  function that no code names (`Checked::is_named`, from `GenericErrors::origins`: arms never compiled and templates count; the words of
  another build's arms are looked at as text), and at each test, never at a generic instance or a hook that runs unseen. Without a
  target that somebody chose (`Config::has_chosen_target`) it reports nothing: the default has no system.
  A `@compile_error` in a start's own body is for its callers. A new way to name a function must go through
  `request` or `use_hook`, or it is taken as uncalled. `crates/lilac-cli/tests/uncalled.rs` is the table of cases: add new ones there.
- `E031` and `E078` need a root (`main`, the entry, an `export`):
  in a library checked alone, `lilac_ir::drop_unused_failures` drops what
  cannot be compiled and no `export` reaches, with everything naming it.
- Integer division (`@i_div*`/`@i_mod*`) panics: lowering
  (`Lower::check_division`) tests the operands before the `i.div`/`i.mod`
  and branches to `.lilac.panic` with "division by zero", and for the
  signed forms `MIN` with `-1`, "division overflow", sited at the
  intrinsic call. A test the constant operands rule out is not emitted,
  so a backend never sees a zero divisor or the overflow (an `IR_SPEC.md`
  precondition); `branches` counts a division as branching. The constant
  evaluator says why a division is not constant
  (`lilac_const::ConstantPanic`), and a live one that panics is `E085`,
  found by the same walk as `E037`. It is found at the intrinsic (a constant zero divisor alone, or both
  operands for `MIN / -1`), at a `=>` call whose body reaches one with
  the call's constant arguments and the others unknown
  (`Evaluator::inline_call_panic`: `Standard`'s `/` hooks; a body that panics
  with no argument known is its own function's report), and in a global
  initializer. Typeck's literal fold (`1 / 0`) uses the same message.
  A `=>` body that reaches a `@panic` with a literal message (or a
  hole-free format) is the same report with that message
  (`ConstantPanic::Message`, set by `eval_intrinsic`): `Standard`'s
  overflow checks make `Int8.MAX + 1` `E085`.
- `@panic` and `@trap` are values of whatever type is expected
  (`Checker::call_value`; the ownership pass ends the path there, and
  lowering's `never_value` hands back a fresh place after the
  `unreachable`), so a `=>` can be `if c then @panic(m) else x`.
- NaNs (`docs/nan-checks-plan.md`): under `@builtin.Build.nan_checks` (`build.nan-checks`, on in Debug alone) `Standard` panics where a NaN is
  *made*, never where one passes through. The operators ask about what goes in (`no_number` in the script), which is what makes a constant `E085`;
  the elementary functions ask about their result, on the slow way only (`%has_gaps`: those that IEEE 754 says have no answer for some
  number). A new function that has none for some numbers goes in that list and in `tests/standard`'s `Floats/nan_checks.lilac`. Vectors never check,
  so what a lane falls back to is the `_unchecked` one (`%has_lanes`). The elementary functions compute in `PlainFloat` (`plain_float.lilac`),
  whose operators never panic, since a NaN is "not sure" there: **no `Float64` operator belongs in the `float_*` files.**
- Standard's numeric types (`int*.lilac`, `uint*.lilac`,
  `float*.lilac`) and bits types (`bits8.lilac` to `bits64.lilac`) are
  generated by `scripts/numeric_types.pl`: change the script and rerun
  it. A number has no bit operations: those are `BitsN`'s (`union`,
  `intersection`, `difference`, `toggle`, `invert`, shifts that panic
  past the width in Debug, rotates, counts as `Int`, `bit(i)`/`get`/
  `set`/`clear`; `and`/`or`/`not` are keywords), every one a `=>` by
  value, and `to_bits()` on an integer (`Int`/`Uint` give `Bits64`) and
  `to_uintN()`/`to_intN()` convert. `@format` writes every bit after
  `0b` (`format.lilac`'s `write_bits`); tests are
  `tests/standard/src/Bits`. Integer `+`/`-`/`*`/negation check
  `@i_*_overflows_*` under `@builtin.Build.overflow_checks` (a constant
  condition, so a build without lowers only the wrap; `build.overflow-checks`,
  `Config::checks_overflow`, on in every mode but `release-unsafe`) and panic with
  "attempt to add with overflow" and so on; the four overflow families
  (`checked_*`, `wrapping_*`, `saturating_*`, `overflowing_*` for
  `add`/`subtract`/`multiply`/`negate`/`pow`), division/root/wide
  methods, float constants/classification (`FloatClass` in
  `float_class.lilac`), exact/bit/ULP/comparison/interpolation methods,
  `fixed`/`scientific`/`@format`/`parse` (`float_format.lilac`,
  `float_decimal.lilac`, `ParseError`)
  and `compare` (`Ordering` in `ordering.lilac`) take `self` by
  value so the `=>` ones fold as constants, and `Standard` code that
  means to wrap (address arithmetic in `Heap`) uses `wrapping_*`. A `@conversion` exists only where exact,
  and every other pair of number types has a `@cast` (`cast_hook` in the
  script, each with a doc whose example `tests/standard`'s
  `Numbers/casts.lilac` checks); the methods
  are `to_X()` (fails), `to_X_wrapping()`, `to_X_truncated()` and
  `to_floatN_rounded()`. Typeck's `E043` for a missing conversion lists
  such methods (`Checker::conversion_methods`: public, only `self`, one
  out of the target type) and, on an `as` after a postfix operand,
  offers each that cannot fail as a fix. `-` before a number literal
  folds into a negative literal (`fold_negative`, floats too), refused
  with `E043` for a numeric structure with no `@negate`.
- Typeck emits through `Checker::diags`, a `Sink` (`sink.rs`): while an
  instance body is checked it holds each diagnostic as a `Pending` (with
  its `Requirement` and whether it is `dependent` on a parameter), and
  `check_instance` hands them to `settle` when the body is done, which
  reports them, folds a failed generic instance's requirements into `E042`
  (`instance_failure`), or filters a template's (`template_failure`). A
  body failed when what it held has an error. `Diags` keeps every
  diagnostic; only the terminal shows the first `SHOWN_ERRORS` (10), and
  the summary counts the rest (`Session::hidden_errors`).
- One error must not hide another. An instance whose body failed is
  `State::BodyFailed`, and its callers are still checked against its
  declared signature; only `State::Unusable` (a signature type that failed,
  the `E051` recursion limit, the `E068` instance budget, a dropped
  `@entry`; it keeps the error, which later requests return) makes
  `request` fail. When a callee cannot be found or used,
  `Checker::callee_failed` (or `callee`, for a `Result`) still checks
  every argument against the error type, so errors inside them are
  reported. A silent `Err(ErrorGuaranteed::new())`
  carries a comment naming the diagnostic that covers it.
- Nor may one lead to others. A body that uses what failed elsewhere (a poisoned value,
  a call that isn't found, a local of a failed type) says so with `Sink::note_poison`,
  and fails like one with an error of its own: no ownership pass, no lowering. And an error may never be
  lost: a look at code whose own errors are dropped ends with `Sink::release_outside`, since a type may be laid out
  for the first time there. `robustness.rs`'s `unknown_field_type_*` have the cases.
- Generic limits (`request`, `ensure_type`): recursion is counted per
  definition, as rustc does. `Instance::recursion` counts each generic
  definition on the instance's first-origin chain; one appearing past
  `MAX_RECURSION` (64) is `E051` (`recursion_error`), and so is a
  definition laid out inside itself past 64 times (`TypeLayouts::type_counts`
  over `type_stack`). Chains of distinct generics are unlimited; types
  nest at most `MAX_TYPE_NESTING` (1,024) deep, a native-stack bound (also
  `E051`). A recursive request (its definition already on the chain) goes
  to the front of the queue (`Worklist::front`), so recursion runs depth
  first and branching recursion meets `E051` after 64 bodies; then every
  later recursive request of that definition fails with it
  (`recursion_limited`, `type_recursion_limited`), so it ends in linear
  time. When the arguments grew (each contains the one it replaced,
  `Checker::grew`), a note shows the first two instances. Each pass (the
  program, then the templates) builds at most `MAX_INSTANCES` (50,000)
  generic instances; the next request is `E068` (`instance_budget`),
  reported at once (`Sink::report_now`, never folded or dropped), naming
  the busiest definitions; later new instances fail with it. Types in
  typeck's diagnostics go through `Checker::show` (`Types::display_bounded`,
  200 characters): a type nested `n` deep can be `2^n` long, so
  `Types::contains_param` is decided once per type at interning.
- `E042` traces every site that requested the failing instance
  (`GenericErrors::origins`, recorded on every `request`, cached or not), through
  generic requesters down to plain functions. A failed instance's
  requirements wait in `GenericErrors::failures` (`generics::Failure`): its
  callers are taken when the worklist drains (`close_failures`), so origins
  requested later are included and a template's are not, and it is reported
  at the end of the check (`emit_failures`), after `check_failed_templates`
  has checked the template of every generic with one. A requirement the
  template also fails where no arguments could make it pass (same code and
  primary span, `GenericErrors::template_errors`; `Pending::varies`, narrower
  than `dependent`: `Checker::could_vary` says a mismatch or conversion
  between types that can never become one, `Memory[T]` and `UnsafeSlice[T]`,
  does not vary) is the body's own error, not its arguments': it is reported as the template words it (`T`, not
  `@bit8`), once for all instances, and only the rest fold into `E042`
  (`tests/run/FAILS_generic_body_own_error.lilac`). `E051` keeps its
  first-origin `instantiation chain:` note.
- Hooks in an `if` in a type (`lilac-typeck/src/conditional_hooks.rs`, SPEC
  "Hooks with a condition"): the parser makes an `ItemKind::Conditional`, the
  resolver sets `Def::condition` on each hook. `register_conditional` puts one in
  the hook table as if its condition held, and `decide_hooks`, once no type is
  half laid out and every hook is known, takes out those whose condition does not,
  until none is left to take, so a type that holds a list of itself copies unless
  something else says no. A template has them all, and its body assumes the
  condition (`assume_condition`). `check_hook_condition` runs with the templates,
  since it may ask for template instances. `CopyRules::copy_blocker` looks past a
  copy hook that is not there, to the argument in the way.
- A generic instance's member hooks register with the type
  (`register_instance_hooks`) but their bodies are `State::Parked`
  (`Checker::park`) until a use (`Checker::use_hook`: a hook call, an
  operator, a conversion) queues them and becomes their origin, so a hook
  that fails for some `T` is `E042` only where it is used with that `T`.
  `@on_drop`/`@on_copy`/`@on_override` stay eager (glue uses them).
  A parked instance does not count as instantiated, so a member hook no
  instance used is checked as a template.
- Every compile checks each uninstantiated generic as a template
  (`Checker::check_templates`: its own parameters as abstract `T`s, never
  lowered). Diagnostics emitted through `emit_requirement`/`emit_involving`
  with a type that `contains_param` are held as `dependent`;
  `template_failure` drops those and reports the rest plainly (never
  `E042`), but only for the template instance of a generic with no concrete
  instance (`reports_template`), so nothing is reported twice; a template
  instance always records its other errors in `template_errors`. A new error
  site whose cause can be `T` must go through `emit_involving`, or unused
  generics in `lib/Standard` start failing. Templates also get `E037` and
  `E085` (`check_template_constants`), skipping arms whose condition has no
  value and reads no local.
- Drops carry real spans so both traces can place them: a scope-end drop is
  at the block's closing `}` (`end_of`), an early exit's drops at the
  `return`/`break`/`continue`, and statement temporaries at the statement's expression
  (`stmt_span`, in `lilac-lower`). Only compiler-generated glue and runtime
  code use `Span::dummy()`; a `LirBlock`'s span is its terminator's.
- `SourceMap::location` (`file:line:col`) and `trace::site_text` (the `at`
  line) are the only formatters. Source-map file names are namespace display
  paths (`Checks/checks.lilac`, `Standard/Io/io.lilac`); a root-namespace
  file keeps its bare (or given) name. Function names in traces come from
  `lilac_lower::Lowered::names` (`Holder[@bit32].make`, not the mangled
  symbol).

## Diagnostics

- An ICE is `lilac_error::bug!(span, …)`, at the most specific span in
  scope. The LLVM backend points each at the LIR instruction or
  terminator it is lowering (`Lower::at`, set per instruction in
  `lower_func`); only declarations and the glue it writes itself
  (`runtime.rs`, `threads.rs`) use `Span::dummy()`.
- Codes live in one registry, `lilac_error::codes`: each `Code` is listed
  once with its page `docs/errors/<code>.md` (`include_str!`), and
  `Diagnostic::error` takes a `Code`, so a new code needs its page to
  compile (a unit test checks each page starts with `# <code>: `).
- `ErrorGuaranteed` is earned: only `Diags::emit` makes one, or
  `Diags::already_reported` (debug-asserts an error was recorded) for
  poison passed along. Typeck uses `Sink::already_reported`, which also
  accepts an error it holds (`ErrorGuaranteed::held`).
- A fix says whether it is sure (`Suggestion::is_sure`), since `lilac fix` makes
  the sure ones unasked. `Diagnostic::fix` is sure: the one thing anyone would write there,
  confirmed by a type or the grammar. `offer` is for a person to choose: one of several ways
  out, or one that gives something up or that nothing confirms (`as`, `@move`, `unsafe`, the `ref` of
  `@write(x, v)`). `suggest` is a guess. `readonly::write_ref` is the one place that offers a
  missing `ref`, and `missing_using` is sure when one namespace has the name and what
  it has can stand there. A new fix needs that decision, and a case in
  `crates/lilac-cli/tests/fix.rs`.
- `lilac fix` (`lilac-cli/src/fix.rs`): rounds in memory (`EditedFs`) over tolerant
  compiles (`Keep::Partial`, arms checked), then each file written beside itself and renamed. `Session::sure_fixes`
  (`lilac-driver/src/fixes.rs`) says what may be made: own files only, only syntax while
  a file does not parse (what it declares is missing), and nothing where an error without a fix is too.
  `lilac_error::edits` says what goes together and where (line endings, comments, one
  `using` asked for twice). `Rounds::judge` keeps the last state with no more errors than the
  first. The language server's `source.fixAll.lilac` (`actions::fix_all`) is one round of the same.
  `lent` is no error, so the parser lists it (`Program::old_words`).
- Renamed names (`[renamed."0.3"]` in a `lilac.toml`; `lilac_module::renames`): the driver puts the project's
  list and each mounted library's together (`lilac-driver/src/renames.rs`), the loader reads it for a missing
  `using`, and typeck for a missing name (`renamed.rs`), before any other guess. **When a public name of a library here
  is renamed, `Standard` among them, add its entry**; `check_renames` finds one that is wrong, under
  `Config::check_arms` (so in `check`, `test` and the editor, never in `build`). A new place that looks a member up
  by name calls `suggest_member` or `renamed_member`. Reflection tests (`@has_field`) report nothing, so nothing follows a name in one.
- `lilac fmt` (`lilac-cli/src/fmt.rs`: which files; the editor's "Format Document" is `actions::format`)
  lays out with `lilac-format`, which has no settings. It works on tokens and comments
  (`page.rs`: a `Piece` each, an f-string one whole), and `lilac-tree` says where statements start and what
  each `{` opens (`page::Role`): **a new node that holds statements, items or arms goes there**,
  and one with new spacing in `page::spaces`. `arrange.rs` gives lines and
  blank lines, `wrap.rs` breaks long ones, until a round changes nothing. `check.rs` then
  wants the same tokens but for commas, the same comments and the same tree, places counted in tokens; what fails
  is a bug there and the file stays. `tests/style.rs` is the style as cases, and `tests/corpus.rs` runs it on every
  file here, on the same scrambled, and on made-up programs. A file that a program writes starts with
  `// Generated by ` and is left alone, so a generator's output need not follow the style.
- A did-you-mean is a fix, not prose: `Diagnostic::suggest(span, name)`
  adds the `help: did you mean ...?` line and the `Suggestion` the editor
  applies (and the JSON emitter's `suggestions`). `span` must cover just
  the misspelled name. Typeck's `suggest.rs` has the candidate lists
  (`value_names`, `type_names`, `member_names`); the matcher is
  `lilac_error::closest`, which the CLI also uses for misspelled commands,
  flags and `lilac explain` codes. A dotted
  path is walked to its first segment that names nothing
  (`suggest_path`), and that segment alone is matched against what the
  previous namespace holds, or at the head against the file's aliases,
  the namespaces within reach and its visible types (`head_names`); so a
  path's span must start at its head. Before any did-you-mean, a name (or a
  path's head) that some loaded namespace holds publicly is said to be there
  (`missing_using`), with a fix inserting the `using` at
  `FileScope::using_site`.
- Parse errors say what they found: `Parser::expected` writes "expected
  {what}, found {token}" (`Token::describe`: "`function`", "a string",
  "end of file"). A delimiter the file ends inside is `Parser::unclosed`:
  the error is at the opening `{`/`(`, with the end of file as a
  secondary label. `object`/`enum` opening a body (the keywords before
  `structure`/`either`, now plain names) is an `E001` whose fix is the new
  keyword (`Parser::old_type_keyword`); the body still parses.
- After a mistake the parser goes on as near to it as it can (32.8), since what it drops is gone from every tool. **One mistake is one
  error**: `Parser::recover` counts them, and whoever would say another compares with the count at its own beginning.
  - `braces.rs` finds missing and extra braces before the parse, by how far in lines begin (`Token::indent`), and only in a file with more of
    one kind. **Nothing else may look at `indent` unless there was an error**: a program that parses never goes by it (`mistakes.rs`
    scrambles every file). A missing brace is a token that `peek` gives and `step` takes; an extra one is a
    `StrayBrace`, which `step` passes over. So move on by `step` or `bump`, never by `pos += 1`.
  - A head that can't be read (`parse_head`) or a pattern (`skip_pattern`) costs itself: the block behind it is read. `pass_extra`
    is for one token too many. `back_to_line` goes back when a mistake only shows on a later line.
  - What begins with its `:` has no name (`lacks_name`), and the mark is its own: `name_is_missing`.
  - A declaration whose header is wrong has all its nodes, and is an `ItemKind::Error` (`wrong_header`), so
    that nobody goes by its types.
  - The way back is `last_read` and `read_before`, never `pos - 1`, which may be a brace that was passed over. `peek_at` counts
    missing braces as `peek` does.
  - `LILAC_SEED=<number>` and `LILAC_ROUNDS=<number>` have the tests with made-up code (`mistakes.rs`, and those of `lilac-lex`, `lilac-tree`
    and `lilac-format`) make other code, and more: run them so for some minutes after a change here. `fuzz.rs` has `LILAC_FUZZ_FIRST` for that, and
    `LILAC_FUZZ_THREADS`, since on a full computer its limit of time is soon over.
  - After a change, run `LILAC_MISTAKES=<file> cargo test -p lilac-parse --test mistakes -- --nocapture` before and after
    it and compare the two files: 47,000 made-up mistakes, each with what it cost. `recovery.rs` has the cases to read.
- Lex errors (`E000`) never stop the lexer, and one typo is one error.
  `Lexer` yields `Err` only for bytes that form no token (an unexpected
  character, named as "`#`" or by code point "U+FEFF", or a lone `$`); an
  error inside a token (a bad escape, a lone `}` in f-string text, a
  literal its line ends inside, a malformed number) is side output
  (`Lexer::take_diagnostics`, merged in source order by `lex_all`) and
  the token is still yielded, so the parser sees no hole (a malformed
  number keeps the well-formed part it read as its text). Every item
  consumes input, except the end of file and the zero-width `FStrEnd`
  closing an f-string its line ends inside: `Lexer::progressed` is a
  `debug_assert!`, and a release build skips a character with an
  internal `E000` (`force_progress`). `lilac-lex/tests/progress.rs`
  checks the property on random input. A byte-order mark at offset 0 is
  trivia, and `SourceFile` starts line 1 after it, so columns match the
  editor's.
- Comments are trivia kept as side output (`Lexer::take_comments`: each
  `Comment`'s span and `CommentKind`). A run of `///` lines starting their
  lines, ending on the line before a token, is that token's `Token::doc`
  (a `lilac_span::Doc`: the Markdown text and its span); the parser gives
  it to the declaration the token starts (`Item::doc`,
  `EnumVariant::doc`) and drops it anywhere else, and the resolver keeps
  it as `Def::doc`. `Standard` is documented this way; a comment over a
  group of declarations stays `//`, and
  `lilac-parse/tests/standard_docs.rs` checks every `///` in it is
  attached.
- `lilac calls <from> <to>` (`lilac-cli/src/calls.rs`) prints
  `CallGraph::paths`, the caller tree of `to` within what `from` reaches,
  over the module after DCE; `Session::names` has the source names.
  `--timings` ends with `weights.rs`: the generics and functions with the
  most LIR instructions.
- `lilac report` (`lilac-cli/src/report.rs`, the findings in
  `lilac-driver/src/report.rs`, over `Keep::Analysis`) lists incomplete matches, unsafe
  places, and copies and moves. `Values` walks a body as lowering reads it, a place that
  gets a new owner against one only looked at: when lowering copies somewhere new,
  change both. A new intrinsic that reads or writes where it is told goes in `raw_memory`.
  The language server uses the same findings for `lilac.copyHints`
  (off by default). A check finds them only when it is on (`Job::copy_hints`), so
  turning it on begins one. Each decoration
  gets the report range and `Finding.ownership`. The extension keeps its
  underlines on a null reply (stale version) and asks again on
  `lilac/copiesChanged`.
- A successful `release-unsafe` build ends with a reminder about omitted
  runtime checks (`Plan::finish`, including cached builds). It goes
  through the progress reporter so quiet builds stay quiet.
- The CLI never dumps the usage on a usage error: it prints the problem,
  a did-you-mean when one is close, and "run `lilac help` for all
  options". `lilac explain <code>` prints the code's page
  (`codes::lookup`). `--timings` and `-q` are common flags
  (`Common::progress`), so `check` and `emit-*` take them too.

## Gates

Run before committing:

```
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
bash scripts/test.sh
```

Code under a `cfg` for another system is checked here too, with no linker, by `cargo clippy --workspace --exclude lilac-codegen-llvm
--exclude lilac-cli --exclude lilac-bindgen --all-targets --target x86_64-unknown-linux-musl -- -D warnings`, and with
`aarch64-apple-darwin`. A block for `target_env = "gnu"` isn't seen that way: take the condition away for a moment.

The last is `cargo test --workspace` in four groups at once, which takes a third of the time.
When one group takes much longer than the others, move a test file to another. What the tests
write goes to `target/test-temp`, which each run empties first.
The `dev` profile is lightly optimized (`Cargo.toml`), since the tests mostly wait for `lilac`.

`.github/workflows/ci.yml` runs them on Windows, Linux and macOS with
every tool installed, and fails when a test prints a line starting with
`skipping`, so print exactly that when a tool is missing. When it fails,
`scripts/ci/report_failures.py` puts the failing tests and their output on the
run's page, where no sign-in is needed. `scripts/ci/run_tests.py` ends a test that runs for over 40
minutes and names it as failed, with the programs it was waiting for. The workflow also links
`examples/ios` for a device and starts it in the Simulator.
