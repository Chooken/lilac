# A program with no operating system

`bare` runs on QEMU's `virt` machine with a 64-bit Arm processor, with
nothing underneath it: no operating system, no firmware services, no C
library. It writes a line to the serial port and turns the machine off.

```
lilac build examples/bare
qemu-system-aarch64 -machine virt -cpu cortex-a53 -nographic \
    -kernel examples/bare/build/aarch64-unknown-none/debug/bare
```

QEMU prints:

```
Hello from Lilac, on a machine with no operating system.
123
```

then exits, since the program powers the machine off when it ends.

## The pieces

- `lilac.toml` sets the target (`aarch64-unknown-none`), the linker
  script and the entry symbol, and mounts `Machine` instead of
  `Standard`.
- `virt.ld` places the program at 0x40080000, in the machine's memory,
  and reserves 64 KiB of stack after it.
- `Machine` is the library a program for this machine needs. It is about
  a hundred lines.
- `src/main.lilac` is the program, which knows nothing about any of
  this.

## What a library for a new system provides

`Standard` is one library among others, so a new system, whether a
board, a kernel or a console, gets its own library. `Machine` shows what
it has to provide:

1. **Boot code** (`boot`, an `assembly function`): the first code that
   runs, named by `link.entry`. It sets up a stack, turns on whatever
   compiled code expects (here the floating-point and SIMD registers;
   on x86-64, SSE), then calls `.lilac.native_entry`, which never
   returns.
2. **`@entry`**: called with a count of 0 and null arguments, since a
   bare machine has no command line. It starts the program, here by
   calling `@root.main()`.
3. **`@exit`**: what ending means. Here it powers the machine off
   (PSCI's `SYSTEM_OFF`); on a board it might halt or loop. It must not
   return.
4. **`@compiler_print`**: where a panic's message and stack trace go.
   Here it is the serial port; it may also do nothing.
5. **A linker script** that puts the program where the machine runs
   code, with room for the stack.

Beyond those, the library offers what programs on that system use: here
only `print_line` and `write_byte`. If an interrupt handler is added, it
must save the floating-point registers too. Stack traces have one head
per program, so a library that starts other cores or threads builds with
stack traces off.
