//! Builds the runtime functions as ordinary LIR.
//!
//! The functions are not injected here; the driver appends `build_runtime` to
//! a module between lowering and dead-code pruning, where DCE keeps
//! only the ones a program reaches.
//!
//! Besides the byte-buffer and format-args helpers, the runtime holds the
//! process entry stub `.lilac.start` (see [`entry_point`]) and the panic
//! handler `.lilac.panic` (see [`panic_runtime`]). Neither calls the OS: they
//! go through the program's platform hooks (`.lilac.entry`, `.lilac.exit`,
//! `.lilac.compiler_print`), which a runtime library such as `Standard`
//! defines.
//!
//! Every place is addressed (the pointer place ABI), so the bodies only need
//! `alloca`/`field`/`field.addr`, `copy`/`store`, `convert`, `arith`,
//! `branch`, and the `@ptr_add` and `@lilac_abort` leaves. Registers are
//! block-local in the verifier, so each block re-materializes the values it
//! uses.

mod thread_locals;

pub use thread_locals::{entry_roots, THREAD_LOCAL_SETUP};

use lilac_span::Span;
use lilac_target::{Scalar, Target};

use crate::{
    builtin_layout, format_template_layout, ArithOp, ConvertOp, Leaf, LirAbi, LirBlock, LirCallee,
    LirConst, LirData, LirFormat, LirFunc, LirInst, LirModule, LirOperand, LirOrigin, LirTerm,
    LirTy, PlaceName, Reg, Symbol,
};

/// How a program enters: which symbol calls the entry stub `.lilac.start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Entry {
    /// A C `i32 main()` that calls `.lilac.start`, entered through the C
    /// runtime's startup code (`--libc` builds, `check` and `emit-llvm`).
    #[default]
    CMain,
    /// `.lilac.start` ([`entry_point`]) is the process entry, with no C
    /// runtime.
    Native,
}

/// Builds the runtime prelude for `target`.
///
/// The functions are returned in call-dependency order: `byte_buffer_from`,
/// `byte_buffer_ptr`, `byte_buffer_len`, `load_u8`, `store_u8`, then the
/// f-string readers `format_args_holes`, `format_args_piece` and
/// `format_args_hole`, which find a template's parts at the target's
/// offsets ([`format_template_layout`]), the trace reader, and what lays
/// out a thread's `thread_local` memory (`thread_locals`).
#[must_use]
pub fn build_runtime(target: &Target) -> Vec<LirFunc> {
    let shape = TemplateShape::of(*target);
    let (pointer, _) = target.scalar_layout(Scalar::Pointer);
    let mut functions = vec![
        byte_buffer_from(),
        byte_buffer_ptr(),
        byte_buffer_len(),
        load_u8(),
        store_u8(),
        format_args_holes(),
        format_args_piece(shape),
        format_args_hole(shape, pointer),
        trace_site(),
    ];
    functions.extend(thread_locals::functions(*target));

    functions
}

/// The process entry stub `.lilac.start(count, arguments, environment)`:
/// calls the program's `@entry` hook (`.lilac.entry`) with the process's
/// argument count, argument vector and environment vector (C's `argc`,
/// `argv` and `envp`; zero and null where the OS passes none), then
/// `@exit(0)` (`.lilac.exit`), then traps, so an `@exit` that returns stops
/// rather than running on. It makes no OS call itself. The backend's entry
/// wrapper (the C `main`, or the native entry) calls it.
#[must_use]
pub fn entry_point() -> LirFunc {
    start_calling(ENTRY_HOOK)
}

/// The entry stub of a test build: [`entry_point`], calling the
/// `@test_entry` hook (`.lilac.test_entry`), which runs the tests, in
/// place of `@entry`.
#[must_use]
pub fn test_entry_point() -> LirFunc {
    start_calling(TEST_ENTRY_HOOK)
}

/// `.lilac.start`, calling `hook` with the process's arguments.
fn start_calling(hook: &str) -> LirFunc {
    let mut insts = vec![call(hook, &ENTRY_PARAMS.map(|(name, _)| name), &[])];
    insts.extend(const_place("code", 0, LirTy::Bit(32)));
    insts.push(call(EXIT_HOOK, &["code"], &[]));
    insts.push(call_builtin(Leaf::Abort, &[], &[]));
    lir_func(
        ".lilac.start",
        &entry_params(),
        &[],
        vec![block("entry", insts, unreachable())],
    )
}

/// The parameters of `.lilac.start` and `@entry`, as `(name, is a ref)`:
/// the count is a `#bit_native`, the vectors `ref #unknown`.
const ENTRY_PARAMS: [(&str, bool); 3] =
    [("count", false), ("arguments", true), ("environment", true)];

/// [`ENTRY_PARAMS`] typed.
fn entry_params() -> Vec<(&'static str, LirTy)> {
    ENTRY_PARAMS
        .iter()
        .map(|(name, is_ref)| {
            let ty = if *is_ref {
                LirTy::opaque_ref()
            } else {
                LirTy::BitNative
            };
            (*name, ty)
        })
        .collect()
}

/// The platform hooks' fixed symbols (`lilac_hir::PLATFORM_HOOKS`).
const ENTRY_HOOK: &str = ".lilac.entry";
const TEST_ENTRY_HOOK: &str = ".lilac.test_entry";
const EXIT_HOOK: &str = ".lilac.exit";
const PRINT_HOOK: &str = ".lilac.compiler_print";
const HEAD_HOOK: &str = ".lilac.panic_head";

/// `extern` declarations of the `@exit` and `@compiler_print` hooks, for a
/// program that defines neither (outside an executable): its panics then
/// resolve against the hooks of whatever it is linked into.
#[must_use]
pub fn hook_externs() -> [LirFunc; 2] {
    [
        extern_func(EXIT_HOOK, &[("code", LirTy::Bit(32))], &[]),
        extern_func(PRINT_HOOK, &[("text", LirTy::byte_buffer())], &[]),
    ]
}

/// What a panic message is: the type the `@compiler_print` hook takes,
/// which `@panic` takes too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PanicMessage {
    /// A `#byte_buffer`, also when the program defines no hook
    /// ([`hook_externs`] declares it so).
    #[default]
    Bytes,
    /// A `#format_args`: the handler writes each line as a format.
    Format,
}

impl PanicMessage {
    /// The message type of `module`'s `@compiler_print` hook: `Format` when
    /// it takes a `#format_args`, else (no hook too) `Bytes`.
    #[must_use]
    pub fn of(module: &LirModule) -> Self {
        let hook = module.funcs.iter().find(|func| func.name == PRINT_HOOK);
        match hook.and_then(|func| func.ins.first()) {
            Some((_, ty)) if *ty == LirTy::format_args() => Self::Format,
            _ => Self::Bytes,
        }
    }

    /// The message's LIR type.
    #[must_use]
    pub fn ty(self) -> LirTy {
        match self {
            Self::Bytes => LirTy::byte_buffer(),
            Self::Format => LirTy::format_args(),
        }
    }
}

/// Text written around a panic message.
const PANIC_HEAD: &str = ".lilac.panic.head";
const PANIC_NEWLINE: &str = ".lilac.panic.newline";
const PANIC_ELIDED: &str = ".lilac.panic.elided";
const PANIC_NO_TRACE: &str = ".lilac.panic.no_trace";
const PANIC_NESTED: &str = ".lilac.panic.nested";
/// Each panic text and its bytes.
const PANIC_TEXT: [(&str, &str); 5] = [
    (PANIC_HEAD, "panic: "),
    (PANIC_NEWLINE, "\n"),
    (PANIC_ELIDED, "  ...\n"),
    (
        PANIC_NO_TRACE,
        "  (stack trace disabled; build with --stack-traces=on)\n",
    ),
    (PANIC_NESTED, "\npanic while writing a panic message\n"),
];
/// Frames written before a trace is cut short (deep recursion).
const PANIC_MAX_FRAMES: u64 = 128;
/// A panicking process's exit code (101, Rust's convention).
const PANIC_EXIT_CODE: u64 = 101;

/// The panic handler and the constants it writes: data for a
/// [`PanicMessage::Bytes`] handler, hole-free templates for a
/// [`PanicMessage::Format`] one.
#[derive(Debug, Clone)]
pub struct PanicRuntime {
    /// `.lilac.panic`.
    pub handler: LirFunc,
    /// Its text as data constants.
    pub data: Vec<LirData>,
    /// Its text as templates.
    pub formats: Vec<LirFormat>,
}

impl PanicRuntime {
    /// Appends the handler and its constants to `module`.
    pub fn add_to(self, module: &mut LirModule) {
        module.funcs.push(self.handler);
        module.data.extend(self.data);
        module.formats.extend(self.formats);
    }
}

/// The panic handler `.lilac.panic(M %msg, #byte_buffer %site)`, where `M`
/// is `message`'s type, and the text it writes through the
/// `@compiler_print` hook: `panic: <msg>`, then the stack trace. It then
/// calls `@exit(101)` and traps, so it never returns. Each line is written
/// as an `M`: a data constant, or a template with no holes; a trace site,
/// a `#byte_buffer` known only at run time, as the one piece of a template
/// on the handler's stack (`#.lilac.format_line`).
///
/// The trace walks the shadow stack `@trace_head` points at (see
/// [`crate::trace`]), writing each frame's `site` line, innermost first, and
/// `  ...` after 128 frames. With no frame pushed (a build without stack
/// traces) it writes the panic's own `site` and a hint instead. Every line
/// already ends in a newline.
///
/// A panic while the message is written (a formatter, or the hook, that
/// panics) must not recurse forever: the thread's panic depth
/// (`@panic_depth`) makes a second panic write the fixed `panic while
/// writing a panic message` and exit 101, and a third trap at once.
///
/// When `head`, the program defines the optional `@panic_head` hook, which
/// writes what the message starts with in place of `panic: `.
///
/// It is kept apart from [`build_runtime`] because it carries constants;
/// DCE drops them from a program that never panics.
#[must_use]
pub fn panic_runtime(message: PanicMessage, head: bool) -> PanicRuntime {
    let (mut data, mut formats) = (Vec::new(), Vec::new());
    for (name, text) in PANIC_TEXT {
        match message {
            PanicMessage::Bytes => data.push(LirData {
                name: name.into(),
                bytes: text.as_bytes().to_vec(),
                span: span(),
            }),
            PanicMessage::Format => formats.push(LirFormat {
                name: name.into(),
                pieces: vec![text.as_bytes().to_vec()],
                formats: Vec::new(),
                span: span(),
            }),
        }
    }
    PanicRuntime {
        handler: panic_handler(message, head),
        data,
        formats,
    }
}

fn panic_handler(message: PanicMessage, head: bool) -> LirFunc {
    let frame_ref = LirTy::trace_frame().to_ref();
    let mut entry = vec![
        alloca(LirTy::byte_buffer(), "text"),
        alloca(frame_ref.clone().to_ref(), "head"),
        alloca(frame_ref.clone(), "frame"),
        alloca(LirTy::BitNative, "count"),
        alloca(LirTy::byte_buffer().to_ref(), "frame.site"),
        alloca(LirTy::BitNative.to_ref(), "depth"),
    ];
    if message == PanicMessage::Format {
        entry.extend([
            alloca(LirTy::format_args(), "line"),
            alloca(LirTy::format_line(), "site.template"),
            alloca(LirTy::format_args(), "site.line"),
        ]);
    }
    entry.extend([
        call_builtin(Leaf::PanicDepth, &[], &["depth"]),
        load("depth", "d", LirTy::BitNative),
        constant("one", LirConst::Int(1), LirTy::BitNative),
        arith(ArithOp::IAdd, "d", "one", "deeper", LirTy::BitNative),
        store(LirOperand::Reg("deeper".into()), "depth"),
        constant("zero", LirConst::Int(0), LirTy::BitNative),
        arith(ArithOp::Eq, "d", "zero", "first", LirTy::Bit(8)),
    ]);

    // The depth already counts this panic: 2 is the second.
    let again = vec![
        load("depth", "d", LirTy::BitNative),
        constant("two", LirConst::Int(2), LirTy::BitNative),
        arith(ArithOp::Eq, "d", "two", "second", LirTy::Bit(8)),
    ];
    let broken = vec![call_builtin(Leaf::Abort, &[], &[])];

    let mut start = if head {
        vec![call(HEAD_HOOK, &[], &[])]
    } else {
        write_text(message, PANIC_HEAD, "a")
    };
    start.push(call(PRINT_HOOK, &["msg"], &[]));
    start.extend(write_text(message, PANIC_NEWLINE, "c"));
    start.extend([
        call_builtin(Leaf::TraceHead, &[], &["head"]),
        load("head", "top", frame_ref.clone()),
        copy_place(LirOperand::Reg("top".into()), "frame"),
    ]);
    start.extend(is_null("top", "untraced"));

    let mut untraced = write_site(message, "site");
    untraced.extend(write_text(message, PANIC_NO_TRACE, "b"));

    let mut walk = vec![copy_reg(
        LirOperand::Place("frame".into()),
        "cur",
        frame_ref.clone(),
    )];
    walk.extend(is_null("cur", "done"));

    let check = vec![
        copy_reg(LirOperand::Place("count".into()), "n", LirTy::BitNative),
        constant("max", LirConst::Int(PANIC_MAX_FRAMES), LirTy::BitNative),
        arith(ArithOp::Eq, "n", "max", "full", LirTy::Bit(8)),
    ];

    let mut print = vec![
        field_addr("frame", "site", 1, "site.at", LirTy::byte_buffer().to_ref()),
        copy_place(LirOperand::Reg("site.at".into()), "frame.site"),
        copy_deref("frame.site", "text"),
    ];
    print.extend(write_site(message, "text"));
    print.extend([
        field("frame", "prev", 0, "prev", frame_ref),
        copy_place(LirOperand::Reg("prev".into()), "frame"),
        copy_reg(LirOperand::Place("count".into()), "n", LirTy::BitNative),
        constant("one", LirConst::Int(1), LirTy::BitNative),
        arith(ArithOp::IAdd, "n", "one", "next", LirTy::BitNative),
        copy_place(LirOperand::Reg("next".into()), "count"),
    ]);

    let mut exit = const_place("code", PANIC_EXIT_CODE, LirTy::Bit(32)).to_vec();
    exit.push(call(EXIT_HOOK, &["code"], &[]));
    exit.push(call_builtin(Leaf::Abort, &[], &[]));

    lir_func(
        ".lilac.panic",
        &[("msg", message.ty()), ("site", LirTy::byte_buffer())],
        &[],
        vec![
            block("entry", entry, branch_if("first", "start", "again")),
            block("again", again, branch_if("second", "nested", "broken")),
            block(
                "nested",
                write_text(message, PANIC_NESTED, "a"),
                branch("exit"),
            ),
            block("broken", broken, unreachable()),
            block("start", start, branch_if("untraced", "untraced", "walk")),
            block("untraced", untraced, branch("exit")),
            block("walk", walk, branch_if("done", "exit", "check")),
            block("check", check, branch_if("full", "elided", "print")),
            block("print", print, branch("walk")),
            block(
                "elided",
                write_text(message, PANIC_ELIDED, "a"),
                branch("exit"),
            ),
            block("exit", exit, unreachable()),
        ],
    )
}

/// Writes the panic text `name` through `@compiler_print`: the data
/// constant through `%text`, or the template through `%line`.
fn write_text(message: PanicMessage, name: &str, tag: &str) -> Vec<LirInst> {
    let Some((_, text)) = PANIC_TEXT.iter().find(|(data, _)| *data == name) else {
        lilac_error::bug!(span(), "`{name}` is not panic text");
    };
    match message {
        PanicMessage::Bytes => {
            let mut insts = fill_byte_buffer(
                &"text".into(),
                name.into(),
                u64::try_from(text.len()).unwrap_or(u64::MAX),
                (format!("{tag}.text").into(), format!("{tag}.len").into()),
                span(),
            )
            .to_vec();
            insts.push(call(PRINT_HOOK, &["text"], &[]));
            insts
        }
        PanicMessage::Format => vec![
            LirInst::Format {
                template: name.into(),
                holes: Vec::new(),
                dst: "line".into(),
                span: span(),
            },
            call(PRINT_HOOK, &["line"], &[]),
        ],
    }
}

/// Writes the `#byte_buffer` place `buffer` through `@compiler_print`: as
/// it is, or as the one piece of the template `%site.template` (zeroed, so
/// it has no holes and no formatter), which `%site.line` points at.
fn write_site(message: PanicMessage, buffer: &str) -> Vec<LirInst> {
    match message {
        PanicMessage::Bytes => vec![call(PRINT_HOOK, &[buffer], &[])],
        PanicMessage::Format => vec![
            field(buffer, "len", 0, "site.len", LirTy::BitNative),
            store_field(
                LirOperand::Reg("site.len".into()),
                "site.template",
                "len",
                1,
            ),
            field(buffer, "data", 1, "site.data", LirTy::byte_ref()),
            store_field(
                LirOperand::Reg("site.data".into()),
                "site.template",
                "data",
                2,
            ),
            LirInst::Addr {
                place: "site.template".into(),
                dst: "site.address".into(),
                ty: LirTy::opaque_ref(),
                span: span(),
            },
            store_field(
                LirOperand::Reg("site.address".into()),
                "site.line",
                "template",
                0,
            ),
            call(PRINT_HOOK, &["site.line"], &[]),
        ],
    }
}

/// Makes the `#byte_buffer` place `buffer` (or the one the `ref
/// #byte_buffer` place `buffer` points to) span the `len` bytes of the data
/// constant `data`: its address goes in `.data` through the register
/// `address`, and `len` in `.len` through `count`. A buffer is an
/// aggregate, so it is built in its place, never in a register.
#[must_use]
pub fn fill_byte_buffer(
    buffer: &PlaceName,
    data: Symbol,
    len: u64,
    (address, count): (Reg, Reg),
    span: Span,
) -> [LirInst; 4] {
    [
        LirInst::Const {
            dst: address.clone(),
            value: LirConst::Data(data),
            ty: LirTy::byte_ref(),
            span,
        },
        LirInst::StoreField {
            value: LirOperand::Reg(address),
            obj: buffer.clone(),
            name: "data".to_owned(),
            idx: 1,
            span,
        },
        LirInst::Const {
            dst: count.clone(),
            value: LirConst::Int(len),
            ty: LirTy::BitNative,
            span,
        },
        LirInst::StoreField {
            value: LirOperand::Reg(count),
            obj: buffer.clone(),
            name: "len".to_owned(),
            idx: 0,
            span,
        },
    ]
}

/// `&out = (&ptr as address) == 0`.
fn is_null(ptr: &str, out: &str) -> [LirInst; 3] {
    let (address, zero) = (format!("{out}.address"), format!("{out}.zero"));
    [
        convert(ConvertOp::Bitcast, ptr, &address, LirTy::BitNative),
        constant(&zero, LirConst::Int(0), LirTy::BitNative),
        arith(ArithOp::Eq, &address, &zero, out, LirTy::Bit(8)),
    ]
}

fn span() -> Span {
    Span::dummy()
}

fn alloca(ty: LirTy, place: &str) -> LirInst {
    LirInst::Alloca {
        ty,
        place: place.into(),
        span: span(),
    }
}

fn field(obj: &str, name: &str, idx: u32, dst: &str, ty: LirTy) -> LirInst {
    LirInst::Field {
        obj: obj.into(),
        name: name.to_owned(),
        idx,
        dst: dst.into(),
        ty,
        span: span(),
    }
}

fn field_addr(obj: &str, name: &str, idx: u32, dst: &str, ty: LirTy) -> LirInst {
    LirInst::FieldAddr {
        obj: obj.into(),
        name: name.to_owned(),
        idx,
        dst: dst.into(),
        ty,
        span: span(),
    }
}

fn store_field(value: LirOperand, obj: &str, name: &str, idx: u32) -> LirInst {
    LirInst::StoreField {
        value,
        obj: obj.into(),
        name: name.to_owned(),
        idx,
        span: span(),
    }
}

fn store(src: LirOperand, dst: &str) -> LirInst {
    LirInst::Store {
        src,
        dst: dst.into(),
        span: span(),
    }
}

fn copy_place(src: LirOperand, dst: &str) -> LirInst {
    LirInst::CopyPlace {
        src,
        dst: dst.into(),
        span: span(),
    }
}

fn copy_deref(src: &str, dst: &str) -> LirInst {
    LirInst::CopyDeref {
        src: src.into(),
        dst: dst.into(),
        span: span(),
    }
}

fn copy_reg(src: LirOperand, dst: &str, ty: LirTy) -> LirInst {
    LirInst::CopyReg {
        src,
        dst: dst.into(),
        ty,
        span: span(),
    }
}

fn load(src: &str, dst: &str, ty: LirTy) -> LirInst {
    LirInst::Load {
        src: src.into(),
        dst: dst.into(),
        ty,
        span: span(),
    }
}

fn constant(dst: &str, value: LirConst, ty: LirTy) -> LirInst {
    LirInst::Const {
        dst: dst.into(),
        value,
        ty,
        span: span(),
    }
}

fn arith(op: ArithOp, lhs: &str, rhs: &str, dst: &str, ty: LirTy) -> LirInst {
    LirInst::Arith {
        op,
        lhs: lhs.into(),
        rhs: rhs.into(),
        dst: dst.into(),
        ty,
        span: span(),
    }
}

fn call(name: &str, ins: &[&str], outs: &[&str]) -> LirInst {
    LirInst::Call {
        func: LirCallee::Func(name.into()),
        ins: ins.iter().map(|place| (*place).into()).collect(),
        outs: outs.iter().map(|place| (*place).into()).collect(),
        span: span(),
    }
}

fn call_builtin(leaf: Leaf, ins: &[&str], outs: &[&str]) -> LirInst {
    LirInst::Call {
        func: LirCallee::Builtin(leaf),
        ins: ins.iter().map(|place| (*place).into()).collect(),
        outs: outs.iter().map(|place| (*place).into()).collect(),
        span: span(),
    }
}

fn block(label: &str, insts: Vec<LirInst>, term: LirTerm) -> LirBlock {
    LirBlock {
        label: label.into(),
        insts,
        term,
        span: span(),
    }
}

fn ret() -> LirTerm {
    LirTerm::Return { span: span() }
}

fn unreachable() -> LirTerm {
    LirTerm::Unreachable { span: span() }
}

fn branch(target: &str) -> LirTerm {
    LirTerm::Branch {
        target: target.into(),
        span: span(),
    }
}

fn branch_if(cond: &str, then: &str, els: &str) -> LirTerm {
    LirTerm::BranchIf {
        cond: cond.into(),
        then: then.into(),
        els: Some(els.into()),
        span: span(),
    }
}

fn lir_func(
    name: &str,
    ins: &[(&str, LirTy)],
    outs: &[(&str, LirTy)],
    blocks: Vec<LirBlock>,
) -> LirFunc {
    LirFunc {
        name: name.into(),
        ins: ins
            .iter()
            .map(|(place, ty)| ((*place).into(), ty.clone()))
            .collect(),
        outs: outs
            .iter()
            .map(|(place, ty)| ((*place).into(), ty.clone()))
            .collect(),
        is_extern: false,
        abi: LirAbi::Places,
        origin: LirOrigin::Compiler,
        export: None,
        variadic: false,
        inline: false,
        blocks,
    }
}

fn extern_func(name: &str, ins: &[(&str, LirTy)], outs: &[(&str, LirTy)]) -> LirFunc {
    LirFunc {
        is_extern: true,
        abi: LirAbi::Places,
        origin: LirOrigin::Compiler,
        export: None,
        variadic: false,
        ..lir_func(name, ins, outs, Vec::new())
    }
}

/// A place holding the integer `value`.
fn const_place(place: &str, value: u64, ty: LirTy) -> [LirInst; 3] {
    let reg = format!("{place}.value");
    [
        alloca(ty.clone(), place),
        constant(&reg, LirConst::Int(value), ty),
        copy_place(LirOperand::Reg(reg.into()), place),
    ]
}

fn convert(op: ConvertOp, src: &str, dst: &str, ty: LirTy) -> LirInst {
    LirInst::Convert {
        op,
        src: src.into(),
        dst: dst.into(),
        ty,
        span: span(),
    }
}

/// A `#bit_native` place `place` holding register `reg` (of type `from`)
/// converted with `op`.
/// `.lilac.byte_buffer_from(ref #bit8 %data, #bit_native %len) -> #byte_buffer`.
fn byte_buffer_from() -> LirFunc {
    lir_func(
        ".lilac.byte_buffer_from",
        &[("data", LirTy::byte_ref()), ("len", LirTy::BitNative)],
        &[("out", LirTy::byte_buffer())],
        vec![block(
            "entry",
            vec![
                alloca(LirTy::byte_buffer(), "tmp"),
                store_field(LirOperand::Place("len".into()), "tmp", "len", 0),
                store_field(LirOperand::Place("data".into()), "tmp", "data", 1),
                copy_place(LirOperand::Place("tmp".into()), "out"),
            ],
            ret(),
        )],
    )
}

/// `.lilac.byte_buffer_ptr(#byte_buffer %buffer) -> ref #bit8`.
fn byte_buffer_ptr() -> LirFunc {
    lir_func(
        ".lilac.byte_buffer_ptr",
        &[("buffer", LirTy::byte_buffer())],
        &[("out", LirTy::byte_ref())],
        vec![block(
            "entry",
            vec![
                field("buffer", "data", 1, "r", LirTy::byte_ref()),
                copy_place(LirOperand::Reg("r".into()), "out"),
            ],
            ret(),
        )],
    )
}

/// `.lilac.byte_buffer_len(#byte_buffer %buffer) -> #bit_native`.
fn byte_buffer_len() -> LirFunc {
    lir_func(
        ".lilac.byte_buffer_len",
        &[("buffer", LirTy::byte_buffer())],
        &[("out", LirTy::BitNative)],
        vec![block(
            "entry",
            vec![
                field("buffer", "len", 0, "r", LirTy::BitNative),
                copy_place(LirOperand::Reg("r".into()), "out"),
            ],
            ret(),
        )],
    )
}

/// `.lilac.trace_site(#bit_native %depth) -> #byte_buffer`: the `site`
/// line of the stack-trace frame `depth` links below the head (0 is the
/// calling function's own: the line of this call), or an empty buffer past
/// the last frame or in a build without stack traces. A site is a data
/// constant, so the buffer stays valid for the whole program.
fn trace_site() -> LirFunc {
    let frame_ref = LirTy::trace_frame().to_ref();
    let entry = vec![
        alloca(frame_ref.clone().to_ref(), "head"),
        alloca(frame_ref.clone(), "frame"),
        alloca(LirTy::BitNative, "left"),
        alloca(LirTy::byte_buffer().to_ref(), "frame.site"),
        alloca(LirTy::byte_buffer(), "text"),
        call_builtin(Leaf::TraceHead, &[], &["head"]),
        load("head", "top", frame_ref.clone()),
        copy_place(LirOperand::Reg("top".into()), "frame"),
        copy_place(LirOperand::Place("depth".into()), "left"),
    ];
    let mut walk = vec![copy_reg(
        LirOperand::Place("frame".into()),
        "cur",
        frame_ref.clone(),
    )];
    walk.extend(is_null("cur", "done"));
    let step = vec![
        copy_reg(LirOperand::Place("left".into()), "n", LirTy::BitNative),
        constant("zero", LirConst::Int(0), LirTy::BitNative),
        arith(ArithOp::Eq, "n", "zero", "here", LirTy::Bit(8)),
    ];
    let next = vec![
        field("frame", "prev", 0, "prev", frame_ref),
        copy_place(LirOperand::Reg("prev".into()), "frame"),
        copy_reg(LirOperand::Place("left".into()), "n", LirTy::BitNative),
        constant("one", LirConst::Int(1), LirTy::BitNative),
        arith(ArithOp::ISub, "n", "one", "fewer", LirTy::BitNative),
        copy_place(LirOperand::Reg("fewer".into()), "left"),
    ];
    let found = vec![
        field_addr("frame", "site", 1, "site.at", LirTy::byte_buffer().to_ref()),
        copy_place(LirOperand::Reg("site.at".into()), "frame.site"),
        copy_deref("frame.site", "text"),
        copy_place(LirOperand::Place("text".into()), "out"),
    ];
    lir_func(
        ".lilac.trace_site",
        &[("depth", LirTy::BitNative)],
        &[("out", LirTy::byte_buffer())],
        vec![
            block("entry", entry, branch("walk")),
            block("walk", walk, branch_if("done", "none", "step")),
            block("step", step, branch_if("here", "found", "next")),
            block("next", next, branch("walk")),
            block("found", found, ret()),
            // The caller's out place may hold an earlier call's site.
            block(
                "none",
                vec![LirInst::Zero {
                    place: "out".into(),
                    span: span(),
                }],
                ret(),
            ),
        ],
    )
}

/// `.lilac.load_u8(ref #bit8 %base, #bit_native %index) -> #bit8`.
///
/// Addresses `base + index` with `@ptr_add`, then loads the byte through the
/// resulting `ref #bit8` place.
fn load_u8() -> LirFunc {
    lir_func(
        ".lilac.load_u8",
        &[("base", LirTy::byte_ref()), ("index", LirTy::BitNative)],
        &[("out", LirTy::Bit(8))],
        vec![block(
            "entry",
            vec![
                alloca(LirTy::byte_ref(), "slot"),
                call_builtin(Leaf::PtrAdd, &["base", "index"], &["slot"]),
                load("slot", "r", LirTy::Bit(8)),
                copy_place(LirOperand::Reg("r".into()), "out"),
            ],
            ret(),
        )],
    )
}

/// `.lilac.store_u8(ref #bit8 %base, #bit_native %index, #bit8 %value)`.
///
/// Addresses `base + index` with `@ptr_add`, then stores the byte through the
/// resulting `ref #bit8` place.
fn store_u8() -> LirFunc {
    lir_func(
        ".lilac.store_u8",
        &[
            ("base", LirTy::byte_ref()),
            ("index", LirTy::BitNative),
            ("value", LirTy::Bit(8)),
        ],
        &[],
        vec![block(
            "entry",
            vec![
                alloca(LirTy::byte_ref(), "slot"),
                call_builtin(Leaf::PtrAdd, &["base", "index"], &["slot"]),
                store(LirOperand::Place("value".into()), "slot"),
            ],
            ret(),
        )],
    )
}

/// Where a template's parts are on a target: the offset of `parts`
/// ([`format_template_layout`]), one part's size, and the offset of a
/// part's `format` (its `text` is at 0).
#[derive(Debug, Clone, Copy)]
struct TemplateShape {
    parts: u64,
    part_size: u64,
    format: u64,
}

impl TemplateShape {
    fn of(target: Target) -> Self {
        let (Some(template), Some(part)) = (
            format_template_layout(0, &target),
            builtin_layout(&LirTy::format_part(), &target),
        ) else {
            lilac_error::bug!(span(), "no template layout on `{}`", target.to_triple());
        };
        Self {
            parts: template.fields[1].offset,
            part_size: part.size,
            format: part.fields[1].offset,
        }
    }
}

/// `.lilac.format_args_holes(#format_args %args) -> #bit_native`: the
/// hole count, the first word of the template.
fn format_args_holes() -> LirFunc {
    always_inline(lir_func(
        ".lilac.format_args_holes",
        &[("args", LirTy::format_args())],
        &[("out", LirTy::BitNative)],
        vec![block(
            "entry",
            vec![
                alloca(LirTy::opaque_ref(), "template"),
                field("args", "template", 0, "t", LirTy::opaque_ref()),
                copy_place(LirOperand::Reg("t".into()), "template"),
                copy_deref("template", "out"),
            ],
            ret(),
        )],
    ))
}

/// Points the `ref #unknown` place `slot` `offset + index * stride` bytes
/// past the pointer in `args`'s field `name` (`idx`).
fn index_into(name: &str, idx: u32, offset: u64, stride: u64, slot: &str) -> Vec<LirInst> {
    let base = format!("{slot}.base");
    let (index, at) = (format!("{slot}.index"), format!("{slot}.at"));
    vec![
        alloca(LirTy::byte_ref(), &base),
        field(
            "args",
            name,
            idx,
            &format!("{slot}.ptr"),
            LirTy::opaque_ref(),
        ),
        copy_place(LirOperand::Reg(format!("{slot}.ptr").into()), &base),
        copy_reg(LirOperand::Place("index".into()), &index, LirTy::BitNative),
        constant(
            &format!("{slot}.stride"),
            LirConst::Int(stride),
            LirTy::BitNative,
        ),
        arith(
            ArithOp::IMul,
            &index,
            &format!("{slot}.stride"),
            &format!("{slot}.scaled"),
            LirTy::BitNative,
        ),
        constant(
            &format!("{slot}.offset"),
            LirConst::Int(offset),
            LirTy::BitNative,
        ),
        arith(
            ArithOp::IAdd,
            &format!("{slot}.scaled"),
            &format!("{slot}.offset"),
            &format!("{slot}.sum"),
            LirTy::BitNative,
        ),
        alloca(LirTy::BitNative, &at),
        copy_place(LirOperand::Reg(format!("{slot}.sum").into()), &at),
        alloca(LirTy::opaque_ref(), slot),
        call_builtin(Leaf::PtrAdd, &[&base, &at], &[slot]),
    ]
}

/// `.lilac.format_args_piece(#format_args %args, #bit_native %index) ->
/// #byte_buffer`: the text of part `index`. The caller checked
/// `index <= holes`.
fn format_args_piece(shape: TemplateShape) -> LirFunc {
    let mut insts = index_into("template", 0, shape.parts, shape.part_size, "part");
    insts.push(copy_deref("part", "out"));
    always_inline(lir_func(
        ".lilac.format_args_piece",
        &[("args", LirTy::format_args()), ("index", LirTy::BitNative)],
        &[("out", LirTy::byte_buffer())],
        vec![block("entry", insts, ret())],
    ))
}

/// `.lilac.format_args_hole(#format_args %args, #bit_native %index, ref
/// #unknown %out)`: calls hole `index`'s formatter with the hole's address
/// and `out`. The caller checked `index < holes`.
fn format_args_hole(shape: TemplateShape, pointer: u64) -> LirFunc {
    let mut insts = index_into(
        "template",
        0,
        shape.parts + shape.format,
        shape.part_size,
        "part",
    );
    insts.extend(index_into("holes", 1, 0, pointer, "hole"));
    insts.extend([
        alloca(LirTy::opaque_ref(), "format"),
        copy_deref("part", "format"),
        alloca(LirTy::opaque_ref(), "value"),
        copy_deref("hole", "value"),
        copy_reg(LirOperand::Place("format".into()), "f", LirTy::opaque_ref()),
        LirInst::Call {
            func: LirCallee::Reg("f".into()),
            ins: vec!["value".into(), "out".into()],
            outs: Vec::new(),
            span: span(),
        },
    ]);
    always_inline(lir_func(
        ".lilac.format_args_hole",
        &[
            ("args", LirTy::format_args()),
            ("index", LirTy::BitNative),
            ("out", LirTy::opaque_ref()),
        ],
        &[],
        vec![block("entry", insts, ret())],
    ))
}

/// `func`, marked always-inline: a reader is a few loads at its call site.
fn always_inline(mut func: LirFunc) -> LirFunc {
    func.inline = true;
    func
}

#[cfg(test)]
mod tests {
    use super::{build_runtime, entry_point, hook_externs};
    use crate::{verify, LirAbi, LirConst, LirFunc, LirInst, LirModule, LirOrigin};

    /// The panic handler and the entry stub verify against the hooks'
    /// declarations.
    #[test]
    fn panic_handler_and_entry_verify() {
        let mut module =
            LirModule::new(lilac_target::Target::parse("x86_64-pc-windows-msvc").expect("triple"));
        module.funcs = runtime("x86_64-pc-windows-msvc");
        module.funcs.extend(hook_externs());
        module.funcs.push(LirFunc {
            is_extern: true,
            abi: LirAbi::Places,
            origin: LirOrigin::Compiler,
            export: None,
            ..super::lir_func(".lilac.entry", &super::entry_params(), &[], Vec::new())
        });
        module.funcs.push(entry_point());
        super::panic_runtime(super::PanicMessage::Bytes, false).add_to(&mut module);
        let mut diags = lilac_error::Diags::new();
        assert!(
            verify(&module, &mut diags).is_ok(),
            "{:?}",
            diags.diagnostics()
        );
    }

    /// A one-piece stack template (`#.lilac.format_line`) is laid out as
    /// a template with no holes, on every target.
    #[test]
    fn format_line_is_a_hole_free_template() {
        for target in lilac_target::Target::supported() {
            let line =
                crate::builtin_layout(&crate::LirTy::format_line(), &target).expect("a line");
            let template = crate::format_template_layout(0, &target).expect("a template");
            let part =
                crate::builtin_layout(&crate::LirTy::format_part(), &target).expect("a part");
            let parts = template.fields[1].offset;
            let offsets: Vec<u64> = line.fields.iter().map(|field| field.offset).collect();
            let pointer = target.scalar_layout(lilac_target::Scalar::Pointer).0;
            assert_eq!(
                offsets,
                [0, parts, parts + pointer, parts + part.fields[1].offset],
                "{}",
                target.to_triple()
            );
            assert_eq!((line.size, line.align), (template.size, template.align));
        }
    }

    /// The entry stub calls `@entry`, then `@exit(0)`, then traps.
    #[test]
    fn entry_stub_calls_the_hooks_then_traps() {
        let start = entry_point();
        let calls: Vec<String> = start.blocks[0]
            .insts
            .iter()
            .filter_map(|inst| match inst {
                LirInst::Call { func, .. } => Some(format!("{func:?}")),
                _ => None,
            })
            .collect();
        assert_eq!(calls.len(), 3, "{calls:?}");
        assert!(calls[0].contains(".lilac.entry"), "{calls:?}");
        assert!(calls[1].contains(".lilac.exit"), "{calls:?}");
        assert!(calls[2].contains("Builtin(Abort)"), "{calls:?}");
    }

    fn runtime(triple: &str) -> Vec<LirFunc> {
        build_runtime(&lilac_target::Target::parse(triple).expect("triple"))
    }

    #[test]
    fn runtime_functions_are_in_order() {
        let funcs = runtime("x86_64-unknown-none");
        let names: Vec<&str> = funcs.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                ".lilac.byte_buffer_from",
                ".lilac.byte_buffer_ptr",
                ".lilac.byte_buffer_len",
                ".lilac.load_u8",
                ".lilac.store_u8",
                ".lilac.format_args_holes",
                ".lilac.format_args_piece",
                ".lilac.format_args_hole",
                ".lilac.trace_site",
                ".lilac.thread_local_size",
                ".lilac.thread_local_setup",
            ]
        );
    }

    /// Only a program that lays out its threads' memory itself looks for
    /// its thread-locals, and keeps the setup for its main thread.
    #[test]
    fn thread_locals_are_laid_out_on_linux() {
        for (triple, is_laid_out) in [
            ("x86_64-unknown-linux-gnu", true),
            ("aarch64-unknown-linux-gnu", true),
            ("x86_64-pc-windows-msvc", false),
            ("aarch64-apple-darwin", false),
            ("aarch64-unknown-none", false),
        ] {
            let target = lilac_target::Target::parse(triple).expect("triple");
            let finds_block = runtime(triple)
                .iter()
                .any(|func| func.name == ".lilac.thread_local_block");
            let keeps_setup = super::entry_roots(super::Entry::Native, target)
                .contains(&super::THREAD_LOCAL_SETUP);

            assert_eq!(finds_block, is_laid_out, "{triple}");
            assert_eq!(keeps_setup, is_laid_out, "{triple}");
            assert!(!super::entry_roots(super::Entry::CMain, target)
                .contains(&super::THREAD_LOCAL_SETUP));
        }
    }

    /// The runtime verifies on every supported target.
    #[test]
    fn runtime_module_verifies() {
        for target in lilac_target::Target::supported() {
            let mut module = LirModule::new(target);
            module.funcs = build_runtime(&target);
            let mut diags = lilac_error::Diags::new();
            assert!(
                verify(&module, &mut diags).is_ok(),
                "{}: {:?}",
                target.to_triple(),
                diags.diagnostics()
            );
        }
    }

    /// The integer constants `name` holds.
    fn constants(funcs: &[LirFunc], name: &str) -> Vec<u64> {
        funcs
            .iter()
            .find(|f| f.name == name)
            .map(|f| {
                f.blocks
                    .iter()
                    .flat_map(|b| &b.insts)
                    .filter_map(|inst| match inst {
                        LirInst::Const {
                            value: LirConst::Int(value),
                            ..
                        } => Some(*value),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A part is a buffer and a pointer after the count: 24 bytes from 8
    /// on a 64-bit target, 12 from 4 on a 32-bit one.
    #[test]
    fn readers_follow_the_target_layout() {
        for (triple, piece, hole) in [
            ("x86_64-unknown-none", vec![24, 8], vec![24, 24, 8, 0]),
            ("i686-pc-windows-msvc", vec![12, 4], vec![12, 12, 4, 0]),
        ] {
            let funcs = runtime(triple);
            assert_eq!(
                constants(&funcs, ".lilac.format_args_piece"),
                piece,
                "{triple}"
            );
            assert_eq!(
                constants(&funcs, ".lilac.format_args_hole"),
                hole,
                "{triple}"
            );
        }
    }
}
