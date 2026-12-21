/* QEMU's `virt` machine: memory starts at 0x40000000, and `-kernel`
   loads an ELF file where it says. The stack is 64 KiB after the
   program; `boot` points the stack pointer at its top. */

SECTIONS {
    . = 0x40080000;
    .text : { *(.text*) }
    .rodata : { *(.rodata*) }
    .data : { *(.data*) }
    .bss : { *(.bss*) *(COMMON) }
    . = ALIGN(16);
    . += 0x10000;
    stack_top = .;
}
