// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
#include <zircon/errors.h>

.text
.global _start
.type _start, %function
.hidden probe_call, zx_status_get_string
_start:
    // Check the launcher's vDSO base against the independently linked layout.
    adrp x3, _end
    add x3, x3, :lo12:_end
    add x3, x3, #4095
    and x3, x3, #-4096
    cmp x1, x3
    b.ne failed
    ldr w3, [x1]
    mov w4, #0x457f
    movk w4, #0x464c, lsl #16
    cmp w3, w4
    b.ne failed
    mov w0, #ZX_ERR_BAD_HANDLE
    bl zx_status_get_string
    adr x2, expected
1:  ldrb w3, [x0], #1
    ldrb w4, [x2], #1
    cmp w3, w4
    b.ne failed
    cbnz w3, 1b
    mov x0, #41
    str x0, [sp, #-16]!
    bl probe_call
    ldr x4, [sp], #16
    add x4, x4, #1
    cmp x0, x4
    b.ne failed
    brk #1
failed:
    brk #2

.section .rodata
expected: .asciz "ZX_ERR_BAD_HANDLE"
