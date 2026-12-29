# The compiler as a library

A program that holds the project `lamp` open, prints what is wrong in it, and asks what stands
behind `lamp.` and where `fill` is declared. `libraries/Lilac` does the work, over the compiler's
shared library.

```
lilac run
```

- It finds the library beside the `lilac` on `PATH`, or at `LILAC_LIBRARY`
  (`cargo build -p lilac-c-api` makes one in `target/debug`). Then `LILAC_LIB_DIR` has to name the folder with
  `Standard`, which is `lib` here.
- On Linux it needs `--libc`, since only the C library's loader loads a shared library while a program runs.

From another language, use the library through `crates/lilac-c-api/include/lilac_compiler.h`.
