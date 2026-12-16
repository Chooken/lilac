//! The C library headers the generator reads headers with. libclang is run
//! with `-nostdinc`, so no installed C library (or its absence) changes
//! the bindings: these stand in for the standard headers, written from
//! Clang's predefined macros so they suit every target.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const STDDEF: &str = "\
#ifndef LILAC_STDDEF_H
#define LILAC_STDDEF_H
typedef __SIZE_TYPE__ size_t;
typedef __PTRDIFF_TYPE__ ptrdiff_t;
#ifdef __cplusplus
#define NULL nullptr
#else
typedef __WCHAR_TYPE__ wchar_t;
#define NULL ((void *)0)
#endif
#define offsetof(type, member) __builtin_offsetof(type, member)
#endif
";

const STDINT: &str = "\
#ifndef LILAC_STDINT_H
#define LILAC_STDINT_H
typedef __INT8_TYPE__ int8_t;
typedef __INT16_TYPE__ int16_t;
typedef __INT32_TYPE__ int32_t;
typedef __INT64_TYPE__ int64_t;
typedef __UINT8_TYPE__ uint8_t;
typedef __UINT16_TYPE__ uint16_t;
typedef __UINT32_TYPE__ uint32_t;
typedef __UINT64_TYPE__ uint64_t;
typedef __INT_LEAST8_TYPE__ int_least8_t;
typedef __INT_LEAST16_TYPE__ int_least16_t;
typedef __INT_LEAST32_TYPE__ int_least32_t;
typedef __INT_LEAST64_TYPE__ int_least64_t;
typedef __UINT_LEAST8_TYPE__ uint_least8_t;
typedef __UINT_LEAST16_TYPE__ uint_least16_t;
typedef __UINT_LEAST32_TYPE__ uint_least32_t;
typedef __UINT_LEAST64_TYPE__ uint_least64_t;
typedef __INT_FAST8_TYPE__ int_fast8_t;
typedef __INT_FAST16_TYPE__ int_fast16_t;
typedef __INT_FAST32_TYPE__ int_fast32_t;
typedef __INT_FAST64_TYPE__ int_fast64_t;
typedef __UINT_FAST8_TYPE__ uint_fast8_t;
typedef __UINT_FAST16_TYPE__ uint_fast16_t;
typedef __UINT_FAST32_TYPE__ uint_fast32_t;
typedef __UINT_FAST64_TYPE__ uint_fast64_t;
typedef __INTPTR_TYPE__ intptr_t;
typedef __UINTPTR_TYPE__ uintptr_t;
typedef __INTMAX_TYPE__ intmax_t;
typedef __UINTMAX_TYPE__ uintmax_t;
#define INT8_MAX __INT8_MAX__
#define INT16_MAX __INT16_MAX__
#define INT32_MAX __INT32_MAX__
#define INT64_MAX __INT64_MAX__
#define INT8_MIN (-INT8_MAX - 1)
#define INT16_MIN (-INT16_MAX - 1)
#define INT32_MIN (-INT32_MAX - 1)
#define INT64_MIN (-INT64_MAX - 1)
#define UINT8_MAX __UINT8_MAX__
#define UINT16_MAX __UINT16_MAX__
#define UINT32_MAX __UINT32_MAX__
#define UINT64_MAX __UINT64_MAX__
#define INTPTR_MAX __INTPTR_MAX__
#define INTPTR_MIN (-INTPTR_MAX - 1)
#define UINTPTR_MAX __UINTPTR_MAX__
#define INTMAX_MAX __INTMAX_MAX__
#define INTMAX_MIN (-INTMAX_MAX - 1)
#define UINTMAX_MAX __UINTMAX_MAX__
#define SIZE_MAX __SIZE_MAX__
#define PTRDIFF_MAX __PTRDIFF_MAX__
#define PTRDIFF_MIN (-PTRDIFF_MAX - 1)
#define LILAC_PASTE2(a, b) a##b
#define LILAC_PASTE(a, b) LILAC_PASTE2(a, b)
#define INT8_C(c) c
#define INT16_C(c) c
#define INT32_C(c) c
#define INT64_C(c) LILAC_PASTE(c, __INT64_C_SUFFIX__)
#define UINT8_C(c) c
#define UINT16_C(c) c
#define UINT32_C(c) LILAC_PASTE(c, __UINT32_C_SUFFIX__)
#define UINT64_C(c) LILAC_PASTE(c, __UINT64_C_SUFFIX__)
#define INTMAX_C(c) LILAC_PASTE(c, __INTMAX_C_SUFFIX__)
#define UINTMAX_C(c) LILAC_PASTE(c, __UINTMAX_C_SUFFIX__)
#endif
";

const STDBOOL: &str = "\
#ifndef LILAC_STDBOOL_H
#define LILAC_STDBOOL_H
#ifndef __cplusplus
#define bool _Bool
#define true 1
#define false 0
#endif
#define __bool_true_false_are_defined 1
#endif
";

const STDARG: &str = "\
#ifndef LILAC_STDARG_H
#define LILAC_STDARG_H
typedef __builtin_va_list va_list;
#define va_start(ap, param) __builtin_va_start(ap, param)
#define va_end(ap) __builtin_va_end(ap)
#define va_arg(ap, type) __builtin_va_arg(ap, type)
#define va_copy(dest, src) __builtin_va_copy(dest, src)
#endif
";

const LIMITS: &str = "\
#ifndef LILAC_LIMITS_H
#define LILAC_LIMITS_H
#define CHAR_BIT __CHAR_BIT__
#define SCHAR_MAX __SCHAR_MAX__
#define SCHAR_MIN (-SCHAR_MAX - 1)
#define UCHAR_MAX (SCHAR_MAX * 2 + 1)
#ifdef __CHAR_UNSIGNED__
#define CHAR_MIN 0
#define CHAR_MAX UCHAR_MAX
#else
#define CHAR_MIN SCHAR_MIN
#define CHAR_MAX SCHAR_MAX
#endif
#define SHRT_MAX __SHRT_MAX__
#define SHRT_MIN (-SHRT_MAX - 1)
#define USHRT_MAX (SHRT_MAX * 2 + 1)
#define INT_MAX __INT_MAX__
#define INT_MIN (-INT_MAX - 1)
#define UINT_MAX (INT_MAX * 2U + 1U)
#define LONG_MAX __LONG_MAX__
#define LONG_MIN (-LONG_MAX - 1L)
#define ULONG_MAX (LONG_MAX * 2UL + 1UL)
#define LLONG_MAX __LONG_LONG_MAX__
#define LLONG_MIN (-LLONG_MAX - 1LL)
#define ULLONG_MAX (LLONG_MAX * 2ULL + 1ULL)
#endif
";

const FLOAT: &str = "\
#ifndef LILAC_FLOAT_H
#define LILAC_FLOAT_H
#define FLT_RADIX __FLT_RADIX__
#define FLT_MANT_DIG __FLT_MANT_DIG__
#define DBL_MANT_DIG __DBL_MANT_DIG__
#define FLT_DIG __FLT_DIG__
#define DBL_DIG __DBL_DIG__
#define FLT_EPSILON __FLT_EPSILON__
#define DBL_EPSILON __DBL_EPSILON__
#define FLT_MIN __FLT_MIN__
#define DBL_MIN __DBL_MIN__
#define FLT_MAX __FLT_MAX__
#define DBL_MAX __DBL_MAX__
#endif
";

const STRING: &str = "\
#ifndef LILAC_STRING_H
#define LILAC_STRING_H
#include <stddef.h>
void *memcpy(void *dest, const void *src, size_t count);
void *memmove(void *dest, const void *src, size_t count);
void *memset(void *dest, int value, size_t count);
int memcmp(const void *a, const void *b, size_t count);
size_t strlen(const char *text);
int strcmp(const char *a, const char *b);
#endif
";

const WCHAR: &str = "\
#ifndef LILAC_WCHAR_H
#define LILAC_WCHAR_H
#include <stddef.h>
size_t wcslen(const wchar_t *text);
#endif
";

const INTTYPES: &str = "\
#ifndef LILAC_INTTYPES_H
#define LILAC_INTTYPES_H
#include <stdint.h>
#endif
";

const STDIO: &str = "\
#ifndef LILAC_STDIO_H
#define LILAC_STDIO_H
#include <stddef.h>
#include <stdarg.h>
typedef struct lilac_FILE FILE;
int printf(const char *format, ...);
int snprintf(char *buffer, size_t size, const char *format, ...);
int vsnprintf(char *buffer, size_t size, const char *format, va_list arguments);
#endif
";

const STDLIB: &str = "\
#ifndef LILAC_STDLIB_H
#define LILAC_STDLIB_H
#include <stddef.h>
void *malloc(size_t size);
void *calloc(size_t count, size_t size);
void *realloc(void *pointer, size_t size);
void free(void *pointer);
void abort(void);
#endif
";

const ALLOCA: &str = "\
#ifndef LILAC_ALLOCA_H
#define LILAC_ALLOCA_H
#include <stddef.h>
#define alloca(size) __builtin_alloca(size)
#endif
";

const MATH: &str = "\
#ifndef LILAC_MATH_H
#define LILAC_MATH_H
#define HUGE_VAL __builtin_huge_val()
#define INFINITY __builtin_inff()
#define NAN __builtin_nanf(\"\")
#endif
";

const SAL: &str = "#ifndef LILAC_SAL_H
#define LILAC_SAL_H
#define _Check_return_
#define _In_bytecount_(size)
#define _Inout_z_cap_(size)
#define _Out_bytecap_(size)
#define _Out_cap_(size)
#define _Out_z_bytecap_(size)
#define _Out_z_cap_(size)
#define _Printf_format_string_
#define _Scanf_format_string_impl_
#endif
";

const PROCESS: &str = "#ifndef LILAC_PROCESS_H
#define LILAC_PROCESS_H
#include <stdint.h>
uintptr_t __stdcall _beginthreadex(void *security, unsigned stack_size,
    unsigned (__stdcall *start)(void *), void *argument, unsigned flags,
    unsigned *thread);
void __stdcall _endthreadex(unsigned code);
#endif
";

const FEATURES: &str = "#ifndef LILAC_FEATURES_H
#define LILAC_FEATURES_H
#define __GLIBC__ 2
#define __GLIBC_MINOR__ 28
#endif
";

const ENDIAN: &str = "#ifndef LILAC_ENDIAN_H
#define LILAC_ENDIAN_H
#define __LITTLE_ENDIAN __ORDER_LITTLE_ENDIAN__
#define __BIG_ENDIAN __ORDER_BIG_ENDIAN__
#define __BYTE_ORDER __BYTE_ORDER__
#define LITTLE_ENDIAN __LITTLE_ENDIAN
#define BIG_ENDIAN __BIG_ENDIAN
#define BYTE_ORDER __BYTE_ORDER
#endif
";

/// The one intrinsic an inline function of SDL's calls on Windows, for
/// the C layout test (the bindings parse no function bodies).
const INTRIN: &str = "#ifndef LILAC_INTRIN_H
#define LILAC_INTRIN_H
unsigned char _BitScanReverse(unsigned long *index, unsigned long mask);
#endif
";

const TARGET_CONDITIONALS: &str = "\
#ifndef LILAC_TARGET_CONDITIONALS_H
#define LILAC_TARGET_CONDITIONALS_H
#undef TARGET_OS_MAC
#undef TARGET_OS_OSX
#undef TARGET_OS_IPHONE
#undef TARGET_OS_IOS
#undef TARGET_OS_TV
#undef TARGET_OS_WATCH
#undef TARGET_OS_VISION
#undef TARGET_OS_SIMULATOR
#undef TARGET_OS_MACCATALYST
#undef TARGET_OS_EMBEDDED
#undef TARGET_CPU_ARM64
#undef TARGET_CPU_X86_64
#undef TARGET_RT_LITTLE_ENDIAN
#undef TARGET_RT_64_BIT
#define TARGET_OS_MAC 1
#ifdef __ENVIRONMENT_IPHONE_OS_VERSION_MIN_REQUIRED__
#define TARGET_OS_OSX 0
#define TARGET_OS_IPHONE 1
#define TARGET_OS_IOS 1
#define TARGET_OS_EMBEDDED 1
#else
#define TARGET_OS_OSX 1
#define TARGET_OS_IPHONE 0
#define TARGET_OS_IOS 0
#define TARGET_OS_EMBEDDED 0
#endif
#ifdef __APPLE_EMBEDDED_SIMULATOR__
#define TARGET_OS_SIMULATOR 1
#else
#define TARGET_OS_SIMULATOR 0
#endif
#define TARGET_OS_TV 0
#define TARGET_OS_WATCH 0
#define TARGET_OS_VISION 0
#define TARGET_OS_MACCATALYST 0
#ifdef __aarch64__
#define TARGET_CPU_ARM64 1
#define TARGET_CPU_X86_64 0
#else
#define TARGET_CPU_ARM64 0
#define TARGET_CPU_X86_64 1
#endif
#define TARGET_RT_LITTLE_ENDIAN 1
#define TARGET_RT_64_BIT 1
#endif
";

const AVAILABILITY_MACROS: &str = "\
#ifndef LILAC_AVAILABILITY_MACROS_H
#define LILAC_AVAILABILITY_MACROS_H
#define MAC_OS_X_VERSION_10_0 1000
#define MAC_OS_X_VERSION_10_9 1090
#define MAC_OS_X_VERSION_10_13 101300
#define MAC_OS_X_VERSION_10_15 101500
#define MAC_OS_VERSION_11_0 110000
#define MAC_OS_VERSION_12_0 120000
#define MAC_OS_X_VERSION_MIN_REQUIRED MAC_OS_VERSION_11_0
#define MAC_OS_X_VERSION_MAX_ALLOWED MAC_OS_VERSION_12_0
#endif
";

/// Every stub header: its name and text.
const HEADERS: &[(&str, &str)] = &[
    ("stddef.h", STDDEF),
    ("stdint.h", STDINT),
    ("stdbool.h", STDBOOL),
    ("stdarg.h", STDARG),
    ("limits.h", LIMITS),
    ("float.h", FLOAT),
    ("string.h", STRING),
    ("wchar.h", WCHAR),
    ("inttypes.h", INTTYPES),
    ("stdio.h", STDIO),
    ("stdlib.h", STDLIB),
    ("malloc.h", STDLIB),
    ("alloca.h", ALLOCA),
    ("math.h", MATH),
    // Windows: the annotations SDL uses, and the C runtime's threads.
    ("sal.h", SAL),
    ("process.h", PROCESS),
    // Linux: the byte order, and the C library's version (Slang's).
    ("endian.h", ENDIAN),
    ("features.h", FEATURES),
    ("TargetConditionals.h", TARGET_CONDITIONALS),
    ("AvailabilityMacros.h", AVAILABILITY_MACROS),
    // Intrinsics: a binding has no use for them, so they declare nothing
    // an inline function does not call.
    ("immintrin.h", ""),
    ("xmmintrin.h", ""),
    ("emmintrin.h", ""),
    ("pmmintrin.h", ""),
    ("tmmintrin.h", ""),
    ("smmintrin.h", ""),
    ("nmmintrin.h", ""),
    ("mmintrin.h", ""),
    ("intrin.h", INTRIN),
    ("arm_neon.h", ""),
    ("arm64_neon.h", ""),
];

/// Writes the stub C headers into `dir`, made if missing: the C library
/// the headers are read over (`-nostdinc -isystem dir`), so a C layout
/// test compiles over the same declarations the bindings were made from.
pub fn write_stub_headers(dir: &Path) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("cannot write `{}`: {error}", dir.display());
    std::fs::create_dir_all(dir).map_err(failed)?;
    for (name, text) in HEADERS {
        std::fs::write(dir.join(name), text).map_err(failed)?;
    }
    Ok(())
}

/// A scratch folder holding the stub headers and the generator's own C
/// files, removed when dropped.
pub struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    /// Makes a fresh scratch folder and writes the stub headers into its
    /// `include` folder.
    pub fn new() -> Result<Self, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "lilac-bindgen-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let scratch = Self { dir };
        write_stub_headers(&scratch.include())?;
        Ok(scratch)
    }

    /// The folder of stub headers (`-isystem`).
    pub fn include(&self) -> PathBuf {
        self.dir.join("include")
    }

    /// Writes `text` as the scratch file `name`, returning its path.
    pub fn write(&self, name: &str, text: &str) -> Result<PathBuf, String> {
        let path = self.dir.join(name);
        std::fs::write(&path, text).map_err(|error| self.failed(&error))?;
        Ok(path)
    }

    fn failed(&self, error: &std::io::Error) -> String {
        format!(
            "cannot write scratch files in `{}`: {error}",
            self.dir.display()
        )
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
