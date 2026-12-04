// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
#include "zircon-syscall-arm64.S"

// Private test selector, deliberately outside the Fuchsia syscall table.
.equ probe_call, 0x7ffe

.text
.global _start
.type _start, %function
_start:
    ldr x3, =counter
    ldr x4, [x3]
    cbnz x4, failed
    ldr x4, =seed
    ldr x0, [x4]
    str x0, [x3]
    str x0, [sp, #-16]!
    bl probe
    ldr x4, [sp], #16
    add x4, x4, #1
    cmp x0, x4
    b.ne failed
    brk #1
failed:
    brk #2

probe:
    zircon_syscall probe_call, probe, probe
    ret

.data
.balign 8
seed: .quad 41
.bss
.balign 8
counter: .skip 8
