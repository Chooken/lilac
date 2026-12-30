//! What a native object (no C runtime) defines for itself.
//!
//! LLVM lowers `llvm.memcpy`, `llvm.memmove`, `llvm.memset` and large copies
//! to calls to the C library's `memcpy`, `memmove` and `memset`, and
//! aggregate `==` calls `memcmp`, which the optimizer turns into `bcmp`
//! where only equality matters and the system has one. On Windows
//! it also references `_fltused` from any function that uses floats, and
//! calls `__chkstk` to probe stack frames larger than a page. With no C
//! runtime linked, the object defines all of them itself, as Rust's
//! `compiler-builtins` does. Each definition is weak, so a static library
//! that brings its own (a freestanding one such as SDL built with
//! `SDL_LIBC=OFF`) links without a duplicate symbol, and its copy wins.
//!
//! On Linux it also defines the process entry `.lilac.native_entry` in
//! assembly: only assembly can read the arguments the kernel leaves on the
//! stack. On Windows, a module with thread-locals gets the TLS directory a C
//! runtime would define.
//!
//! macOS needs none of the above: its system interface is `libSystem`, which a
//! native program links anyway, and which already defines the memory
//! functions.
//!
//! On x86-64 (macOS too) it also defines the half-precision conversions
//! LLVM calls (`float::HALF`).

use inkwell::context::Context;
use inkwell::module::{Linkage, Module};
use inkwell::types::IntType;

use lilac_target::{Arch, Os, Target};

use crate::float::HALF;
use crate::threads::{append_assembly, append_ir, has_thread_locals, windows_tls_directory};

/// `__chkstk` for x86-64 Windows: probes each page from the stack pointer
/// down to `rsp - rax`, preserving every register. From compiler-rt's
/// `chkstk.S`.
const CHKSTK_X86_64: &str = "\
.text
.weak __chkstk
.p2align 4
__chkstk:
    pushq %rcx
    pushq %rax
    cmpq $0x1000, %rax
    leaq 24(%rsp), %rcx
    jb 1f
2:
    subq $0x1000, %rcx
    testq %rcx, (%rcx)
    subq $0x1000, %rax
    cmpq $0x1000, %rax
    ja 2b
1:
    subq %rax, %rcx
    testq %rcx, (%rcx)
    popq %rax
    popq %rcx
    retq
";

/// `__chkstk` for 64-bit Arm Windows: `x15` holds the frame size in 16-byte
/// units; only `x16` and `x17` may be clobbered. From compiler-rt's
/// `chkstk.S`.
const CHKSTK_AARCH64: &str = "\
.text
.weak __chkstk
.p2align 2
__chkstk:
    lsl x16, x15, #4
    mov x17, sp
1:
    sub x17, x17, #4096
    subs x16, x16, #4096
    ldr xzr, [x17]
    b.gt 1b
    ret
";

/// The Linux x86-64 process entry: the kernel leaves `argc`, then the
/// `argv` pointers and a null, then the `envp` pointers on the stack, with
/// no return address. It passes them to `.lilac.native_main` (the C-ABI
/// wrapper of `.lilac.start`) after aligning the stack for a call, and
/// clears the frame pointer so a stack walk ends here.
const ENTRY_X86_64: &str = r#"
.text
.globl ".lilac.native_entry"
.type ".lilac.native_entry",@function
.p2align 4
".lilac.native_entry":
    xorl %ebp, %ebp
    movq (%rsp), %rdi
    leaq 8(%rsp), %rsi
    leaq 16(%rsp,%rdi,8), %rdx
    andq $-16, %rsp
    callq ".lilac.native_main"
    ud2
"#;

/// The Linux 64-bit Arm process entry, as [`ENTRY_X86_64`] (the stack
/// pointer is already aligned).
const ENTRY_AARCH64: &str = r#"
.text
.globl ".lilac.native_entry"
.type ".lilac.native_entry",%function
.p2align 2
".lilac.native_entry":
    mov x29, #0
    mov x30, #0
    ldr x0, [sp]
    add x1, sp, #8
    add x2, x1, x0, lsl #3
    add x2, x2, #8
    bl ".lilac.native_main"
    brk #0
"#;

/// Marks every function `module` defines `noredzone`: with no OS, an
/// interrupt runs on the stack it lands on and would overwrite the 128
/// bytes below the stack pointer that x86-64 code may otherwise use.
pub(crate) fn no_red_zone<'ctx>(context: &'ctx Context, module: &Module<'ctx>) {
    let kind = inkwell::attributes::Attribute::get_named_enum_kind_id("noredzone");
    mark_all(module, context.create_enum_attribute(kind, 0));
}

/// Has every function `module` defines say how to find its caller, as each of
/// Windows' does. The backend's own (`memset`) are `nounwind`, and a debugger
/// or a profiler could go no further than those.
pub(crate) fn say_how_to_unwind<'ctx>(context: &'ctx Context, module: &Module<'ctx>) {
    let kind = inkwell::attributes::Attribute::get_named_enum_kind_id("uwtable");
    // `sync`: where a function calls another, which is all that Windows knows.
    mark_all(module, context.create_enum_attribute(kind, 1));
}

/// Has every function `module` defines keep a frame pointer, those that call
/// nothing too.
pub(crate) fn keep_frame_pointers<'ctx>(context: &'ctx Context, module: &Module<'ctx>) {
    mark_all(
        module,
        context.create_string_attribute("frame-pointer", "all"),
    );
}

/// Has every function `module` defines set its frame before anything else, once
/// all passes are over. LLVM would put that behind a quick way out ("shrink
/// wrapping"), and nowhere at all in a loop that calls nothing, so a profiler would miss
/// who called it. It leaves that alone in functions that a memory
/// checker is to change, and after the passes the mark means nothing else.
pub(crate) fn set_frames_first<'ctx>(
    context: inkwell::context::ContextRef<'ctx>,
    module: &Module<'ctx>,
) {
    let kind = inkwell::attributes::Attribute::get_named_enum_kind_id("sanitize_memory");
    mark_all(module, context.create_enum_attribute(kind, 0));
}

fn mark_all(module: &Module<'_>, attribute: inkwell::attributes::Attribute) {
    let mut function = module.get_first_function();
    while let Some(current) = function {
        if current.count_basic_blocks() > 0 {
            current.add_attribute(inkwell::attributes::AttributeLoc::Function, attribute);
        }
        function = current.get_next_function();
    }
}

/// Defines the native support symbols in `module` for `target`.
pub(crate) fn define<'ctx>(
    context: &'ctx Context,
    module: &Module<'ctx>,
    target: Target,
    native: IntType<'ctx>,
) {
    // x86-64 converts half-precision floats by calling compiler-rt's
    // routines, which no native program links (`libSystem` exports them,
    // but its stub lists only what `Standard` declares).
    if target.arch == Arch::X86_64 {
        append_ir(module, "half", HALF);
    }
    if target.os.is_apple() {
        return;
    }
    let width = format!("i{}", native.get_bit_width());
    append_ir(module, "memory", &MEMORY.replace("INATIVE", &width));
    if target.os == Os::Windows {
        let fltused = module.add_global(context.i32_type(), None, "_fltused");
        fltused.set_initializer(&context.i32_type().const_zero());
        fltused.set_linkage(Linkage::WeakAny);
        if target.arch == Arch::X86_64 {
            append_assembly(module, "__chkstk", CHKSTK_X86_64);
        } else if target.arch == Arch::Aarch64 {
            append_assembly(module, "__chkstk", CHKSTK_AARCH64);
        }
        if has_thread_locals(module) {
            windows_tls_directory(module);
        }
    }
    // Linux enters a process with its arguments on the stack, which only
    // assembly can read: the entry passes them to `.lilac.native_main`.
    if target.os == Os::Linux && module.get_function(".lilac.native_main").is_some() {
        if target.arch == Arch::X86_64 {
            append_assembly(module, ".lilac.native_entry", ENTRY_X86_64);
        } else if target.arch == Arch::Aarch64 {
            append_assembly(module, ".lilac.native_entry", ENTRY_AARCH64);
        }
    }
}

/// `memcpy`, `memmove`, `memset`, `memcmp` and `bcmp`, as C declares them.
/// They are marked `no-builtins` so the optimizer cannot turn a loop back into
/// a call to itself. `INATIVE` stands for the pointer-sized integer.
///
/// Each takes 32 bytes at a time in two halves of 16, which every baseline
/// CPU has registers for (elsewhere LLVM splits them), and needs no
/// alignment. A length that is not a multiple ends with one more piece that
/// overlaps the last, so there is no loop over single bytes:
///
/// - `memmove` reads both ends of the range before it writes anything, so an
///   overlap is no matter below 32 bytes. Above, it goes forward or backward,
///   whichever reads each byte first, and writes the end it read early last.
///   `memcpy` is the same function: which way to go is one comparison.
/// - `memcmp` skips equal pieces of 32 bytes, then finds the first byte that
///   differs in words of 8, whose bytes it reverses to compare as numbers (every
///   target is little-endian).
const MEMORY: &str = r#"
define weak ptr @memcpy(ptr %dest, ptr %src, INATIVE %len) #0 {
entry:
  %out = tail call ptr @.lilac.move(ptr %dest, ptr %src, INATIVE %len)
  ret ptr %dest
}

define weak ptr @memmove(ptr %dest, ptr %src, INATIVE %len) #0 {
entry:
  %out = tail call ptr @.lilac.move(ptr %dest, ptr %src, INATIVE %len)
  ret ptr %dest
}

define internal ptr @.lilac.move(ptr %dest, ptr %src, INATIVE %len) #0 {
entry:
  %src.end = getelementptr i8, ptr %src, INATIVE %len
  %dest.end = getelementptr i8, ptr %dest, INATIVE %len
  %long = icmp ugt INATIVE %len, 32
  br i1 %long, label %large, label %small

small:
  %has16 = icmp uge INATIVE %len, 16
  br i1 %has16, label %by16, label %under16
by16:
  %s16.last = getelementptr i8, ptr %src.end, INATIVE -16
  %d16.last = getelementptr i8, ptr %dest.end, INATIVE -16
  %a16 = load <2 x i64>, ptr %src, align 1
  %b16 = load <2 x i64>, ptr %s16.last, align 1
  store <2 x i64> %a16, ptr %dest, align 1
  store <2 x i64> %b16, ptr %d16.last, align 1
  ret ptr %dest
under16:
  %has8 = icmp uge INATIVE %len, 8
  br i1 %has8, label %by8, label %under8
by8:
  %s8.last = getelementptr i8, ptr %src.end, INATIVE -8
  %d8.last = getelementptr i8, ptr %dest.end, INATIVE -8
  %a8 = load i64, ptr %src, align 1
  %b8 = load i64, ptr %s8.last, align 1
  store i64 %a8, ptr %dest, align 1
  store i64 %b8, ptr %d8.last, align 1
  ret ptr %dest
under8:
  %has4 = icmp uge INATIVE %len, 4
  br i1 %has4, label %by4, label %under4
by4:
  %s4.last = getelementptr i8, ptr %src.end, INATIVE -4
  %d4.last = getelementptr i8, ptr %dest.end, INATIVE -4
  %a4 = load i32, ptr %src, align 1
  %b4 = load i32, ptr %s4.last, align 1
  store i32 %a4, ptr %dest, align 1
  store i32 %b4, ptr %d4.last, align 1
  ret ptr %dest
under4:
  %none = icmp eq INATIVE %len, 0
  br i1 %none, label %done, label %by1
by1:
  ; One to three bytes: the first, the middle and the last.
  %half = lshr INATIVE %len, 1
  %s1.middle = getelementptr i8, ptr %src, INATIVE %half
  %d1.middle = getelementptr i8, ptr %dest, INATIVE %half
  %s1.last = getelementptr i8, ptr %src.end, INATIVE -1
  %d1.last = getelementptr i8, ptr %dest.end, INATIVE -1
  %a1 = load i8, ptr %src, align 1
  %b1 = load i8, ptr %s1.middle, align 1
  %c1 = load i8, ptr %s1.last, align 1
  store i8 %a1, ptr %dest, align 1
  store i8 %b1, ptr %d1.middle, align 1
  store i8 %c1, ptr %d1.last, align 1
  ret ptr %dest

large:
  %src.at = ptrtoint ptr %src to INATIVE
  %dest.at = ptrtoint ptr %dest to INATIVE
  ; Below `src` this wraps to a large number, so it is the forward way too.
  %ahead = sub INATIVE %dest.at, %src.at
  %forward = icmp uge INATIVE %ahead, %len
  br i1 %forward, label %up, label %down

up:
  %up.s0 = getelementptr i8, ptr %src.end, INATIVE -32
  %up.s1 = getelementptr i8, ptr %src.end, INATIVE -16
  %up.tail0 = load <2 x i64>, ptr %up.s0, align 1
  %up.tail1 = load <2 x i64>, ptr %up.s1, align 1
  %up.stop = sub INATIVE %len, 32
  br label %up.step
up.step:
  %up.at = phi INATIVE [ 0, %up ], [ %up.next, %up.step ]
  %up.from0 = getelementptr i8, ptr %src, INATIVE %up.at
  %up.from1 = getelementptr i8, ptr %up.from0, INATIVE 16
  %up.to0 = getelementptr i8, ptr %dest, INATIVE %up.at
  %up.to1 = getelementptr i8, ptr %up.to0, INATIVE 16
  %up.a = load <2 x i64>, ptr %up.from0, align 1
  %up.b = load <2 x i64>, ptr %up.from1, align 1
  store <2 x i64> %up.a, ptr %up.to0, align 1
  store <2 x i64> %up.b, ptr %up.to1, align 1
  %up.next = add INATIVE %up.at, 32
  %up.more = icmp ult INATIVE %up.next, %up.stop
  br i1 %up.more, label %up.step, label %up.end
up.end:
  %up.d0 = getelementptr i8, ptr %dest.end, INATIVE -32
  %up.d1 = getelementptr i8, ptr %dest.end, INATIVE -16
  store <2 x i64> %up.tail0, ptr %up.d0, align 1
  store <2 x i64> %up.tail1, ptr %up.d1, align 1
  ret ptr %dest

down:
  %down.s1 = getelementptr i8, ptr %src, INATIVE 16
  %down.head0 = load <2 x i64>, ptr %src, align 1
  %down.head1 = load <2 x i64>, ptr %down.s1, align 1
  br label %down.step
down.step:
  %down.left = phi INATIVE [ %len, %down ], [ %down.next, %down.step ]
  %down.next = sub INATIVE %down.left, 32
  %down.from0 = getelementptr i8, ptr %src, INATIVE %down.next
  %down.from1 = getelementptr i8, ptr %down.from0, INATIVE 16
  %down.to0 = getelementptr i8, ptr %dest, INATIVE %down.next
  %down.to1 = getelementptr i8, ptr %down.to0, INATIVE 16
  %down.a = load <2 x i64>, ptr %down.from0, align 1
  %down.b = load <2 x i64>, ptr %down.from1, align 1
  store <2 x i64> %down.a, ptr %down.to0, align 1
  store <2 x i64> %down.b, ptr %down.to1, align 1
  %down.more = icmp ugt INATIVE %down.next, 32
  br i1 %down.more, label %down.step, label %down.end
down.end:
  %down.d1 = getelementptr i8, ptr %dest, INATIVE 16
  store <2 x i64> %down.head0, ptr %dest, align 1
  store <2 x i64> %down.head1, ptr %down.d1, align 1
  ret ptr %dest

done:
  ret ptr %dest
}

define weak ptr @memset(ptr %dest, i32 %value, INATIVE %len) #0 {
entry:
  %byte = trunc i32 %value to i8
  %wide = zext i8 %byte to i64
  %word = mul i64 %wide, 72340172838076673
  %one = insertelement <2 x i64> poison, i64 %word, i32 0
  %pair = insertelement <2 x i64> %one, i64 %word, i32 1
  %end = getelementptr i8, ptr %dest, INATIVE %len
  %has16 = icmp uge INATIVE %len, 16
  br i1 %has16, label %by16, label %under16

by16:
  ; The last 16 bytes first, then whole pieces up to them.
  %last16 = getelementptr i8, ptr %end, INATIVE -16
  store <2 x i64> %pair, ptr %last16, align 1
  %stop = sub INATIVE %len, 16
  br label %check
check:
  %at = phi INATIVE [ 0, %by16 ], [ %next, %step ]
  %more = icmp ult INATIVE %at, %stop
  br i1 %more, label %step, label %done
step:
  %to = getelementptr i8, ptr %dest, INATIVE %at
  store <2 x i64> %pair, ptr %to, align 1
  %next = add INATIVE %at, 16
  br label %check

under16:
  %has8 = icmp uge INATIVE %len, 8
  br i1 %has8, label %by8, label %under8
by8:
  %last8 = getelementptr i8, ptr %end, INATIVE -8
  store i64 %word, ptr %dest, align 1
  store i64 %word, ptr %last8, align 1
  ret ptr %dest
under8:
  %has4 = icmp uge INATIVE %len, 4
  br i1 %has4, label %by4, label %under4
by4:
  %last4 = getelementptr i8, ptr %end, INATIVE -4
  %word32 = trunc i64 %word to i32
  store i32 %word32, ptr %dest, align 1
  store i32 %word32, ptr %last4, align 1
  ret ptr %dest
under4:
  %none = icmp eq INATIVE %len, 0
  br i1 %none, label %done, label %by1
by1:
  %half = lshr INATIVE %len, 1
  %middle1 = getelementptr i8, ptr %dest, INATIVE %half
  %last1 = getelementptr i8, ptr %end, INATIVE -1
  store i8 %byte, ptr %dest, align 1
  store i8 %byte, ptr %middle1, align 1
  store i8 %byte, ptr %last1, align 1
  ret ptr %dest

done:
  ret ptr %dest
}

define weak i32 @memcmp(ptr %left, ptr %right, INATIVE %len) #0 {
entry:
  br label %skip
skip:
  %at = phi INATIVE [ 0, %entry ], [ %skip.next, %skip.same ]
  %rest = sub INATIVE %len, %at
  %whole = icmp uge INATIVE %rest, 32
  br i1 %whole, label %skip.step, label %words
skip.step:
  %l0 = getelementptr i8, ptr %left, INATIVE %at
  %l1 = getelementptr i8, ptr %l0, INATIVE 8
  %l2 = getelementptr i8, ptr %l0, INATIVE 16
  %l3 = getelementptr i8, ptr %l0, INATIVE 24
  %r0 = getelementptr i8, ptr %right, INATIVE %at
  %r1 = getelementptr i8, ptr %r0, INATIVE 8
  %r2 = getelementptr i8, ptr %r0, INATIVE 16
  %r3 = getelementptr i8, ptr %r0, INATIVE 24
  %lv0 = load i64, ptr %l0, align 1
  %lv1 = load i64, ptr %l1, align 1
  %lv2 = load i64, ptr %l2, align 1
  %lv3 = load i64, ptr %l3, align 1
  %rv0 = load i64, ptr %r0, align 1
  %rv1 = load i64, ptr %r1, align 1
  %rv2 = load i64, ptr %r2, align 1
  %rv3 = load i64, ptr %r3, align 1
  %x0 = xor i64 %lv0, %rv0
  %x1 = xor i64 %lv1, %rv1
  %x2 = xor i64 %lv2, %rv2
  %x3 = xor i64 %lv3, %rv3
  %x01 = or i64 %x0, %x1
  %x23 = or i64 %x2, %x3
  %any = or i64 %x01, %x23
  %equal = icmp eq i64 %any, 0
  br i1 %equal, label %skip.same, label %words
skip.same:
  %skip.next = add INATIVE %at, 32
  br label %skip

words:
  %w = phi INATIVE [ %at, %skip ], [ %at, %skip.step ], [ %w.next, %words.same ]
  %w.rest = sub INATIVE %len, %w
  %w.whole = icmp uge INATIVE %w.rest, 8
  br i1 %w.whole, label %words.step, label %bytes
words.step:
  %wl = getelementptr i8, ptr %left, INATIVE %w
  %wr = getelementptr i8, ptr %right, INATIVE %w
  %wlv = load i64, ptr %wl, align 1
  %wrv = load i64, ptr %wr, align 1
  %w.equal = icmp eq i64 %wlv, %wrv
  br i1 %w.equal, label %words.same, label %words.differ
words.same:
  %w.next = add INATIVE %w, 8
  br label %words
words.differ:
  %wl.number = call i64 @llvm.bswap.i64(i64 %wlv)
  %wr.number = call i64 @llvm.bswap.i64(i64 %wrv)
  %w.less = icmp ult i64 %wl.number, %wr.number
  %w.order = select i1 %w.less, i32 -1, i32 1
  ret i32 %w.order

bytes:
  %b = phi INATIVE [ %w, %words ], [ %b.next, %bytes.same ]
  %b.more = icmp ult INATIVE %b, %len
  br i1 %b.more, label %bytes.step, label %same
bytes.step:
  %bl = getelementptr i8, ptr %left, INATIVE %b
  %br = getelementptr i8, ptr %right, INATIVE %b
  %blv = load i8, ptr %bl, align 1
  %brv = load i8, ptr %br, align 1
  %b.equal = icmp eq i8 %blv, %brv
  br i1 %b.equal, label %bytes.same, label %bytes.differ
bytes.same:
  %b.next = add INATIVE %b, 1
  br label %bytes
bytes.differ:
  %bl.wide = zext i8 %blv to i32
  %br.wide = zext i8 %brv to i32
  %b.order = sub i32 %bl.wide, %br.wide
  ret i32 %b.order

same:
  ret i32 0
}

define weak i32 @bcmp(ptr %left, ptr %right, INATIVE %len) #0 {
entry:
  %order = call i32 @memcmp(ptr %left, ptr %right, INATIVE %len)
  ret i32 %order
}

declare i64 @llvm.bswap.i64(i64)

attributes #0 = { nounwind "no-builtins" }
"#;
