// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
#include "zircon-syscall-arm64.S"

.text
.global probe_call
.type probe_call, %function
probe_call:
    zircon_syscall 0x7ffe, probe, probe
    ret
.size probe_call, .-probe_call
