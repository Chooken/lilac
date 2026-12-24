//! A new thread's `thread_local` memory, for a program that starts its
//! threads itself: how much it needs (`@thread_local_size`) and laying it
//! out (`@thread_local_setup`).
//!
//! An ELF file says what its thread-locals start as in the program header
//! `PT_TLS`, which [`Leaf::ImageHeader`] leads to. The processor's ABI says
//! where the block sits from the thread pointer: before it on x86-64
//! ("variant II"), after it on `AArch64` ("variant I").
//!
//! Where the system lays a thread's memory out by itself, and on a machine
//! with no system, there is nothing to do: the size is 0 and the thread
//! pointer null.
//!
//! None of this may use a thread-local, a panic included: the main thread's
//! are set up with it.

use lilac_target::{Arch, Os, Target};

use super::{
    alloca, arith, block, branch, branch_if, call, call_builtin, constant, convert, copy_place,
    copy_reg, lir_func, load, ret, store,
};
use crate::{ArithOp, ConvertOp, Entry, Leaf, LirConst, LirFunc, LirInst, LirOperand, LirTy};

/// Finds the program's thread-local block.
const BLOCK: &str = ".lilac.thread_local_block";

/// Lays out a thread's block. The entry calls it for the main thread.
pub const THREAD_LOCAL_SETUP: &str = ".lilac.thread_local_setup";

/// How many bytes a thread's block needs.
const SIZE: &str = ".lilac.thread_local_size";

/// The program header that says where the program headers themselves are.
const PT_PHDR: u64 = 6;

/// The program header of the thread-locals.
const PT_TLS: u64 = 7;

/// Room for the words around a thread pointer.
const THREAD_POINTER_ROOM: u64 = 64;

/// The bytes `AArch64` keeps between the thread pointer and the block.
const AARCH64_HEADER: u64 = 16;

/// Whether a program for `target` lays out its threads' memory itself.
fn is_laid_out_here(target: Target) -> bool {
    target.os == Os::Linux && matches!(target.arch, Arch::X86_64 | Arch::Aarch64)
}

/// The runtime functions a program entered by `entry` starts from.
#[must_use]
pub fn entry_roots(entry: Entry, target: Target) -> Vec<&'static str> {
    let mut roots = vec![".lilac.start"];

    if entry == Entry::Native && is_laid_out_here(target) {
        roots.push(THREAD_LOCAL_SETUP);
    }

    roots
}

/// The functions behind `@thread_local_size` and `@thread_local_setup`.
pub(super) fn functions(target: Target) -> Vec<LirFunc> {
    if !is_laid_out_here(target) {
        return vec![no_size(), no_setup()];
    }

    vec![find_block(), size(), setup(target.arch)]
}

/// What a step computes with: a `#bit_native` place, or a number.
#[derive(Clone, Copy)]
enum Value<'a> {
    Place(&'a str),
    Number(u64),
}

use Value::{Number, Place};

/// Instructions over `#bit_native` places, each step with registers of its
/// own.
#[derive(Default)]
struct Steps {
    insts: Vec<LirInst>,
    registers: usize,
}

impl Steps {
    fn register(&mut self) -> String {
        self.registers += 1;

        format!("r{}", self.registers)
    }

    /// Declares each of `places` as a `#bit_native`.
    fn declare(&mut self, places: &[&str]) {
        for place in places {
            self.insts.push(alloca(LirTy::BitNative, place));
        }
    }

    /// Declares a reference for each type [`Self::read`] reads.
    fn declare_readers(&mut self) {
        for ty in [LirTy::Bit(16), LirTy::Bit(32), LirTy::BitNative] {
            self.insts.push(alloca(ty.clone().to_ref(), reader(&ty)));
        }
    }

    /// `value` in a register.
    fn value(&mut self, value: Value<'_>) -> String {
        let register = self.register();

        self.insts.push(match value {
            Place(place) => copy_reg(LirOperand::Place(place.into()), &register, LirTy::BitNative),
            Number(number) => constant(&register, LirConst::Int(number), LirTy::BitNative),
        });

        register
    }

    fn set(&mut self, place: &str, value: Value<'_>) {
        let register = self.value(value);

        self.insts
            .push(copy_place(LirOperand::Reg(register.into()), place));
    }

    /// Sets `place` to `lhs op rhs`.
    fn compute(&mut self, place: &str, lhs: Value<'_>, op: ArithOp, rhs: Value<'_>) {
        let result = self.operate(lhs, op, rhs, LirTy::BitNative);

        self.insts
            .push(copy_place(LirOperand::Reg(result.into()), place));
    }

    /// The register that says whether `lhs op rhs` holds.
    fn test(&mut self, lhs: Value<'_>, op: ArithOp, rhs: Value<'_>) -> String {
        self.operate(lhs, op, rhs, LirTy::Bit(8))
    }

    fn operate(&mut self, lhs: Value<'_>, op: ArithOp, rhs: Value<'_>, ty: LirTy) -> String {
        let left = self.value(lhs);
        let right = self.value(rhs);
        let result = self.register();

        self.insts.push(arith(op, &left, &right, &result, ty));

        result
    }

    /// Sets `place`, a reference to a `ty`, to `address`.
    fn point(&mut self, place: &str, address: Value<'_>, ty: LirTy) {
        let address = self.value(address);
        let pointer = self.register();

        self.insts.extend([
            convert(ConvertOp::Bitcast, &address, &pointer, ty.to_ref()),
            copy_place(LirOperand::Reg(pointer.into()), place),
        ]);
    }

    /// Sets `place` to the address the reference `pointer` holds.
    fn address_of(&mut self, place: &str, pointer: &str, ty: LirTy) {
        let held = self.register();
        let address = self.register();

        self.insts.extend([
            copy_reg(LirOperand::Place(pointer.into()), &held, ty),
            convert(ConvertOp::Bitcast, &held, &address, LirTy::BitNative),
            copy_place(LirOperand::Reg(address.into()), place),
        ]);
    }

    /// Sets `place` to the `ty` at `offset` past the address `base` holds.
    fn read(&mut self, place: &str, base: &str, offset: u64, ty: &LirTy) {
        let address = self.operate(Place(base), ArithOp::IAdd, Number(offset), LirTy::BitNative);
        let pointer = self.register();
        let read = self.register();
        let slot = reader(ty);

        self.insts.extend([
            convert(ConvertOp::Bitcast, &address, &pointer, ty.clone().to_ref()),
            copy_place(LirOperand::Reg(pointer.into()), slot),
            load(slot, &read, ty.clone()),
        ]);

        let value = if *ty == LirTy::BitNative {
            read
        } else {
            let wide = self.register();
            self.insts.push(convert(
                ConvertOp::ExtendZero,
                &read,
                &wide,
                LirTy::BitNative,
            ));

            wide
        };

        self.insts
            .push(copy_place(LirOperand::Reg(value.into()), place));
    }
}

/// The place [`Steps::read`] reads a `ty` through.
fn reader(ty: &LirTy) -> &'static str {
    match ty {
        LirTy::Bit(16) => "half.at",
        LirTy::Bit(32) => "word.at",
        _ => "native.at",
    }
}

/// `.lilac.thread_local_block() -> image, vaddr, file_size, size, align`:
/// where the thread-locals' first values are, the address the linker gave
/// them (only its place within `align` matters), how many bytes the file
/// holds and how many there are with the zeros after those. The size is 0
/// without thread-locals.
///
/// The offsets are those of `Elf64_Ehdr` and `Elf64_Phdr`.
fn find_block() -> LirFunc {
    let mut entry = Steps::default();
    entry.declare_readers();
    entry.declare(&[
        "file",
        "headers",
        "header",
        "header.size",
        "left",
        "kind",
        "bias",
    ]);
    entry.insts.extend([
        alloca(LirTy::opaque_ref(), "file.at"),
        call_builtin(Leaf::ImageHeader, &[], &["file.at"]),
    ]);
    entry.address_of("file", "file.at", LirTy::opaque_ref());
    entry.read("headers", "file", 32, &LirTy::BitNative);
    entry.compute("headers", Place("headers"), ArithOp::IAdd, Place("file"));
    entry.read("header.size", "file", 54, &LirTy::Bit(16));
    entry.read("left", "file", 56, &LirTy::Bit(16));
    entry.set("header", Place("headers"));
    for zeroed in ["bias", "image", "vaddr", "file_size", "size"] {
        entry.set(zeroed, Number(0));
    }
    entry.set("align", Number(1));

    let mut scan = Steps::default();
    let is_end = scan.test(Place("left"), ArithOp::Eq, Number(0));

    let mut look = Steps::default();
    look.read("kind", "header", 0, &LirTy::Bit(32));
    let is_headers = look.test(Place("kind"), ArithOp::Eq, Number(PT_PHDR));

    // The program may be loaded elsewhere than it was linked for.
    let mut headers = Steps::default();
    headers.read("bias", "header", 16, &LirTy::BitNative);
    headers.compute("bias", Place("headers"), ArithOp::ISub, Place("bias"));

    let mut other = Steps::default();
    let is_thread_locals = other.test(Place("kind"), ArithOp::Eq, Number(PT_TLS));

    let mut found = Steps::default();
    found.read("vaddr", "header", 16, &LirTy::BitNative);
    found.read("file_size", "header", 32, &LirTy::BitNative);
    found.read("size", "header", 40, &LirTy::BitNative);
    found.read("align", "header", 48, &LirTy::BitNative);
    let is_unaligned = found.test(Place("align"), ArithOp::Eq, Number(0));

    let mut unaligned = Steps::default();
    unaligned.set("align", Number(1));

    let mut next = Steps::default();
    next.compute(
        "header",
        Place("header"),
        ArithOp::IAdd,
        Place("header.size"),
    );
    next.compute("left", Place("left"), ArithOp::ISub, Number(1));

    let mut done = Steps::default();
    done.compute("image", Place("vaddr"), ArithOp::IAdd, Place("bias"));

    lir_func(
        BLOCK,
        &[],
        &BLOCK_PARTS.map(|part| (part, LirTy::BitNative)),
        vec![
            block("entry", entry.insts, branch("scan")),
            block("scan", scan.insts, branch_if(&is_end, "done", "look")),
            block(
                "look",
                look.insts,
                branch_if(&is_headers, "headers", "other"),
            ),
            block("headers", headers.insts, branch("next")),
            block(
                "other",
                other.insts,
                branch_if(&is_thread_locals, "found", "next"),
            ),
            block(
                "found",
                found.insts,
                branch_if(&is_unaligned, "unaligned", "next"),
            ),
            block("unaligned", unaligned.insts, branch("next")),
            block("next", next.insts, branch("scan")),
            block("done", done.insts, ret()),
        ],
    )
}

/// What [`find_block`] says, in order.
const BLOCK_PARTS: [&str; 5] = ["image", "vaddr", "file_size", "size", "align"];

/// `.lilac.thread_local_size() -> #bit_native`: enough wherever the area
/// starts, so the alignment counts twice (the area's start and the thread
/// pointer).
fn size() -> LirFunc {
    let mut steps = Steps::default();
    steps.declare(&BLOCK_PARTS);
    steps.insts.push(call(BLOCK, &[], &BLOCK_PARTS));
    steps.compute("bytes", Place("size"), ArithOp::IAdd, Place("align"));
    steps.compute("bytes", Place("bytes"), ArithOp::IAdd, Place("align"));
    steps.compute(
        "bytes",
        Place("bytes"),
        ArithOp::IAdd,
        Number(THREAD_POINTER_ROOM),
    );

    lir_func(
        SIZE,
        &[],
        &[("bytes", LirTy::BitNative)],
        vec![block("entry", steps.insts, ret())],
    )
}

/// `.lilac.thread_local_setup(ref #unknown %area, #bit_native %bytes) ->
/// ref #unknown`: lays out a thread's block in the zeroed `area` and says
/// what its thread pointer is, or null when `bytes` are too few.
fn setup(arch: Arch) -> LirFunc {
    let mut entry = Steps::default();
    entry.declare(&BLOCK_PARTS);
    entry.declare(&["start", "mask", "block", "end", "pointer", "needed"]);
    entry.insts.extend([
        alloca(LirTy::byte_ref(), "image.at"),
        alloca(LirTy::byte_ref(), "block.at"),
        alloca(LirTy::BitNative.to_ref(), "pointer.at"),
        call(BLOCK, &[], &BLOCK_PARTS),
    ]);
    entry.address_of("start", "area", LirTy::opaque_ref());
    entry.compute("mask", Place("align"), ArithOp::ISub, Number(1));
    if arch == Arch::X86_64 {
        place_before_pointer(&mut entry);
    } else {
        place_after_pointer(&mut entry);
    }
    entry.compute("needed", Place("end"), ArithOp::ISub, Place("start"));
    let fits = entry.test(Place("needed"), ArithOp::ILeU, Place("bytes"));

    let mut copy = Steps::default();
    copy.point("block.at", Place("block"), LirTy::Bit(8));
    copy.point("image.at", Place("image"), LirTy::Bit(8));
    copy.insts.push(call_builtin(
        Leaf::Memcpy,
        &["block.at", "image.at", "file_size"],
        &[],
    ));
    // x86-64 reads the thread pointer from the word it points at.
    copy.point("pointer.at", Place("pointer"), LirTy::BitNative);
    copy.insts
        .push(store(LirOperand::Place("pointer".into()), "pointer.at"));
    copy.insts.push(copy_place(
        LirOperand::Place("pointer.at".into()),
        "thread_pointer",
    ));

    lir_func(
        THREAD_LOCAL_SETUP,
        &setup_ins(),
        &[("thread_pointer", LirTy::opaque_ref())],
        vec![
            block("entry", entry.insts, branch_if(&fits, "copy", "small")),
            block("copy", copy.insts, ret()),
            block("small", null_pointer(), ret()),
        ],
    )
}

/// Variant II: the block ends at the thread pointer, both aligned, and the
/// pointer's own word follows.
fn place_before_pointer(steps: &mut Steps) {
    steps.compute("block", Place("size"), ArithOp::IAdd, Place("mask"));
    round_down(steps, "block");
    // The block's rounded size, until the pointer is known.
    steps.compute("pointer", Place("start"), ArithOp::IAdd, Place("block"));
    steps.compute("pointer", Place("pointer"), ArithOp::IAdd, Place("mask"));
    round_down(steps, "pointer");
    steps.compute("block", Place("pointer"), ArithOp::ISub, Place("block"));
    steps.compute("end", Place("pointer"), ArithOp::IAdd, Number(8));
}

/// Variant I: the thread pointer, a header, then the block, as far into an
/// alignment as the linker put it.
fn place_after_pointer(steps: &mut Steps) {
    steps.compute(
        "block",
        Place("vaddr"),
        ArithOp::ISub,
        Number(AARCH64_HEADER),
    );
    steps.compute("block", Place("block"), ArithOp::And, Place("mask"));
    // The pointer is aligned to the header's size at least.
    steps.compute(
        "mask",
        Place("mask"),
        ArithOp::Or,
        Number(AARCH64_HEADER - 1),
    );
    steps.compute("pointer", Place("start"), ArithOp::IAdd, Place("mask"));
    round_down(steps, "pointer");
    steps.compute("block", Place("block"), ArithOp::IAdd, Place("pointer"));
    steps.compute(
        "block",
        Place("block"),
        ArithOp::IAdd,
        Number(AARCH64_HEADER),
    );
    steps.compute("end", Place("block"), ArithOp::IAdd, Place("size"));
}

/// Clears `mask`'s bits in `place`.
fn round_down(steps: &mut Steps, place: &str) {
    steps.compute("end", Place("mask"), ArithOp::Xor, Number(u64::MAX));
    steps.compute(place, Place(place), ArithOp::And, Place("end"));
}

/// [`setup`]'s parameters.
fn setup_ins() -> [(&'static str, LirTy); 2] {
    [("area", LirTy::opaque_ref()), ("bytes", LirTy::BitNative)]
}

/// Sets `thread_pointer` to null.
fn null_pointer() -> Vec<LirInst> {
    let mut steps = Steps::default();
    steps.point("thread_pointer", Number(0), LirTy::Named("unknown".into()));

    steps.insts
}

/// [`size`] where the system gives a thread its memory.
fn no_size() -> LirFunc {
    let mut steps = Steps::default();
    steps.set("bytes", Number(0));

    lir_func(
        SIZE,
        &[],
        &[("bytes", LirTy::BitNative)],
        vec![block("entry", steps.insts, ret())],
    )
}

/// [`setup`] where the system gives a thread its memory.
fn no_setup() -> LirFunc {
    lir_func(
        THREAD_LOCAL_SETUP,
        &setup_ins(),
        &[("thread_pointer", LirTy::opaque_ref())],
        vec![block("entry", null_pointer(), ret())],
    )
}
