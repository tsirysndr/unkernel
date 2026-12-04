# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Lay out F25's counter VMOs as in zircon/kernel/kernel.ld."""
import re
import subprocess


def assembly(nm, objects, cpus=1):
    symbols = subprocess.check_output([nm, "--undefined-only", "--format=posix", *objects], text=True)
    counters = {}
    types = {"Sum": 1, "Min": 2, "Max": 3}
    for kind, name in re.findall(r"^wasm_counter\.(Sum|Min|Max)\.([\w.-]+) U", symbols, re.M):
        if len(name.encode("ascii")) >= 56 or counters.setdefault(name, kind) != kind:
            raise ValueError(f"invalid F25 counter descriptor {name}")
    if not counters:
        raise ValueError("no counter references in the kernel objects")

    def label(name, size):
        return [f'.globl "{name}"', f'"{name}":', f'.size "{name}", {size}']

    size = len(counters) * 64
    lines = ['.section .rodata.zircon_counters,"",@', ".p2align 12"]
    lines += label("k_counter_desc_vmo_begin", size + 24)
    lines += [".int64 1547273975", f".int64 {cpus}", f".int64 {size}"]  # F25 magic, CPU slots, table bytes
    lines += label("kcountdesc_begin", size)
    for name, kind in sorted(counters.items()):
        lines += label(f"wasm_counter.{kind}.{name}", 64)
        lines += [f'.ascii "{name}"', f".zero {56 - len(name)}", f".int64 {types[kind]}"]
    lines += label("kcountdesc_end", 0) + [".p2align 12"] + label("k_counter_desc_vmo_end", 0)
    lines += ['.section .bss.zircon_counters,"",@', ".p2align 12"]
    lines += label("kcounters_arena", len(counters) * cpus * 8) + [f".zero {len(counters) * cpus * 8}"]
    lines += label("kcounters_arena_end", 0) + [".p2align 12"] + label("kcounters_arena_page_end", 0)
    return "\n".join(lines) + "\n"
