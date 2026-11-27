OUTPUT_FORMAT(elf64-x86-64)
ENTRY(_phantom_entry)

SECTIONS
{
    . = 0x800000;

    .text : {
        *(.text .text.*)
        KEEP(*(.got .got.*))
    }

    . = ALIGN(4096);

    .rodata : {
        *(.rodata .rodata.*)
    }

    . = ALIGN(4096);

    .data : {
        *(.data .data.*)
    }

    . = ALIGN(4096);

    .bss : {
        *(.bss .bss.*)
        *(COMMON)
    }

    /DISCARD/ : {
        *(.eh_frame*)
        *(.note .note.*)
    }
}
