//! The thread-local storage a native program sets up for itself.
//!
//! With no C library, nothing gives the main thread its block: a native
//! Linux program with thread-locals calls `.lilac.main_tls` before
//! `.lilac.start`, which has the runtime lay one out in a static area
//! (`lilac_ir::runtime::thread_locals`, which a library starting a thread
//! uses too) unless the thread pointer is already set (a dynamic loader set
//! it). Native Windows defines the TLS directory a C runtime would
//! ([`windows_tls_directory`]).
//!
//! These are written as LLVM IR text and linked into the module, which also
//! appends their module assembly rather than replacing what is there.

use inkwell::memory_buffer::MemoryBuffer;
use inkwell::module::Module;

use lilac_error::bug;
use lilac_ir::THREAD_LOCAL_SETUP;
use lilac_span::Span;
use lilac_target::Arch;

/// Bytes of the static area the main thread's TLS block is built in, beside
/// what the program's own `thread_local` globals take: room for the
/// runtime's slots and those of the C objects it links.
const MAIN_TLS_BYTES: u64 = 4096;

/// Links LLVM IR `text` into `module`, giving it the module's triple and data
/// layout first. The text is the compiler's own, so a parse or link failure
/// is an internal error.
pub(crate) fn append_ir(module: &Module<'_>, name: &str, text: &str) {
    let buffer = MemoryBuffer::create_from_memory_range_copy(text.as_bytes(), name);
    let extra = match module.get_context().create_module_from_ir(buffer) {
        Ok(extra) => extra,
        Err(error) => bug!(Span::dummy(), "`{name}` does not parse: {error}"),
    };
    extra.set_triple(&module.get_triple());
    extra.set_data_layout(&module.get_data_layout());
    if let Err(error) = module.link_in_module(extra) {
        bug!(Span::dummy(), "`{name}` does not link: {error}");
    }
}

/// Appends `assembly` to `module`'s module-level assembly, keeping what is
/// already there (`Module::set_inline_assembly` replaces it).
pub(crate) fn append_assembly(module: &Module<'_>, name: &str, assembly: &str) {
    let mut text = String::new();
    for line in assembly.lines() {
        text.push_str("module asm \"");
        for ch in line.chars() {
            match ch {
                '"' => text.push_str("\\22"),
                '\\' => text.push_str("\\5C"),
                other => text.push(other),
            }
        }
        text.push_str("\"\n");
    }
    append_ir(module, name, &text);
}

/// Defines `.lilac.main_tls()`, which gives the main thread a TLS block
/// unless it has one, and returns it. `own` is how many bytes the program's
/// `thread_local` globals take.
pub(crate) fn main_tls<'ctx>(
    module: &Module<'ctx>,
    arch: Arch,
    own: u64,
) -> inkwell::values::FunctionValue<'ctx> {
    if module.get_function(THREAD_LOCAL_SETUP).is_none() {
        bug!(Span::dummy(), "`{THREAD_LOCAL_SETUP}` was pruned");
    }
    let (read, write) = match arch {
        Arch::X86_64 => (
            // `arch_prctl(ARCH_GET_FS, &slot)`.
            "%slot = alloca i64\n  store i64 0, ptr %slot\n  \
             %got = call i64 asm sideeffect \"syscall\", \"={rax},{rax},{rdi},{rsi},~{rcx},~{r11},~{memory}\"(i64 158, i64 4099, ptr %slot)\n  \
             %current = load i64, ptr %slot",
            // `arch_prctl(ARCH_SET_FS, tp)`.
            "%address = ptrtoint ptr %tp to i64\n  \
             %set = call i64 asm sideeffect \"syscall\", \"={rax},{rax},{rdi},{rsi},~{rcx},~{r11},~{memory}\"(i64 158, i64 4098, i64 %address)",
        ),
        Arch::Aarch64 => (
            "%current = call i64 asm sideeffect \"mrs $0, tpidr_el0\", \"=r\"()",
            "call void asm sideeffect \"msr tpidr_el0, $0\", \"r\"(ptr %tp)",
        ),
        other => bug!(Span::dummy(), "no thread pointer for {other:?}"),
    };
    let area = MAIN_TLS_BYTES.saturating_add(own);
    let text = format!(
        "@.lilac.main_tls.area = internal global [{area} x i8] zeroinitializer, align 64\n\
         declare void @{THREAD_LOCAL_SETUP}(ptr, ptr, ptr)\n\
         declare void @llvm.trap()\n\
         define void @.lilac.main_tls() {{\n\
         entry:\n  {read}\n  \
         %ready = icmp ne i64 %current, 0\n  \
         br i1 %ready, label %done, label %build\n\
         build:\n  \
         %area.at = alloca ptr\n  \
         %bytes.at = alloca i64\n  \
         %tp.at = alloca ptr\n  \
         store ptr @.lilac.main_tls.area, ptr %area.at\n  \
         store i64 {area}, ptr %bytes.at\n  \
         call void @{THREAD_LOCAL_SETUP}(ptr %area.at, ptr %bytes.at, ptr %tp.at)\n  \
         %tp = load ptr, ptr %tp.at\n  \
         %small = icmp eq ptr %tp, null\n  \
         br i1 %small, label %fail, label %install\n\
         install:\n  {write}\n  \
         br label %done\n\
         fail:\n  \
         call void @llvm.trap()\n  \
         unreachable\n\
         done:\n  \
         ret void\n\
         }}\n"
    );
    append_ir(module, ".lilac.main_tls", &text);
    match module.get_function(".lilac.main_tls") {
        Some(function) => function,
        None => bug!(Span::dummy(), "`.lilac.main_tls` was not defined"),
    }
}

/// Defines on native Windows what a C runtime would for thread-locals: the
/// `_tls_used` directory the linker points the image at, bracketing the
/// `.tls` section, and the `_tls_index` slot the loader fills.
pub(crate) fn windows_tls_directory(module: &Module<'_>) {
    append_ir(module, "_tls_used", WINDOWS_TLS);
}

/// Whether `module` declares a thread-local global.
pub(crate) fn has_thread_locals(module: &Module<'_>) -> bool {
    module
        .get_globals()
        .any(inkwell::values::GlobalValue::is_thread_local)
}

/// The image TLS directory (`IMAGE_TLS_DIRECTORY64`) and its symbols, as the
/// MSVC runtime's `tlssup.c` defines them: the `.tls` contributions sort
/// between `_tls_start` and `_tls_end`.
const WINDOWS_TLS: &str = r#"
@_tls_index = global i32 0
@_tls_start = global i8 0, section ".tls"
@_tls_end = global i8 0, section ".tls$ZZZ"
@.lilac.tls_callbacks = internal constant [1 x ptr] zeroinitializer
@_tls_used = constant { ptr, ptr, ptr, ptr, i32, i32 } { ptr @_tls_start, ptr @_tls_end, ptr @_tls_index, ptr @.lilac.tls_callbacks, i32 0, i32 0 }, section ".rdata$T"
"#;
