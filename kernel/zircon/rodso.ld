/* SPDX-License-Identifier: GPL-2.0-or-later */
/* Copyright (C) 2026 Tsiry Sandratraina */
/* F25 userboot and the vDSO use read-only, relocation-free load images. */
PHDRS {
  ro PT_LOAD FILEHDR PHDRS FLAGS(4);
  rx PT_LOAD FLAGS(5);
}
SECTIONS {
  . = SIZEOF_HEADERS;
  .dynsym : { *(.dynsym) } :ro
  .dynstr : { *(.dynstr) } :ro
  .hash : { *(.hash) } :ro
  .gnu.hash : { *(.gnu.hash) } :ro
  .rodata : { *(.rodata*) } :ro
  . = ALIGN(4096);
  .text : { *(.text*) } :rx
  _end = .;
  .relocs : { *(.rela.*) *(.rel.*) *(.relr.*) }
  ASSERT(SIZEOF(.relocs) == 0, "bootstrap images must be relocation-free")
  .writable : { *(.data*) *(.bss*) *(.got*) }
  ASSERT(SIZEOF(.writable) == 0, "bootstrap images must be read-only")
  /DISCARD/ : { *(.dynamic) *(.comment) }
}
