// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
// Exercise the kwemu transitions needed by Zircon's arm64 restricted ABI.
// This bootstrap check owns both page tables; it runs before Zircon VM exists.
#include <kw_emu.h>

namespace {
constexpr uint64_t pc = 0x10000;
struct alignas(4096) AddressSpace {
  uint64_t table[4][512];
  uint32_t text[1024];

  void map_text() {
    for (unsigned level = 0; level < 3; ++level)
      table[level][0] = (reinterpret_cast<uintptr_t>(table[level + 1]) >> 12 << 10) | 1;
    table[3][pc >> 12] = (reinterpret_cast<uintptr_t>(text) >> 12 << 10) | 0x5b; // V,R,X,U,A
  }
};

AddressSpace normal, restricted;
alignas(16) unsigned char cpu_storage[KW_CPU_SIZE];
kw_regs regs;
}

bool restricted_check() {
  auto* cpu = reinterpret_cast<kw_cpu*>(cpu_storage);
  if (kw_abi_version() != KW_ABI_VERSION) return false;
  kw_cpu_init(cpu);
  normal.map_text();
  restricted.map_text();
  // The two spaces deliberately map different code at the same virtual PC.
  restricted.text[0] = 0xd4000001; // svc #0
  restricted.text[1] = 0x91000400; // add x0, x0, #1
  restricted.text[2] = 0xf9400043; // ldr x3, [x2] (unmapped)
  normal.text[0] = 0xd53bd042;     // mrs x2, tpidr_el0
  normal.text[1] = 0xd4000001;     // svc #0

  auto enter = [&](AddressSpace& as) {
    kw_set_pgd(cpu, reinterpret_cast<uintptr_t>(as.table));
    cpu->budget = 16;
    return kw_run(cpu, &regs);
  };
  regs.pc = pc;
  regs.x[8] = 172;  // arm64 Linux getpid
  regs.x[2] = 0x40000;
  regs.tpidr_el0 = 0x1234;
  if (enter(restricted) != KW_EV_SYSCALL || regs.pc != pc + 4 || regs.x[8] != 172)
    return false;
  kw_regs suspended = regs;
  regs = {};
  regs.pc = pc;
  regs.tpidr_el0 = 0x5678;
  if (enter(normal) != KW_EV_SYSCALL || regs.x[2] != 0x5678) return false;
  regs = suspended;
  regs.x[0] = 41;
  return enter(restricted) == KW_EV_FAULT && cpu->ev.access == KW_ACCESS_READ &&
         cpu->ev.addr == 0x40000 && regs.pc == pc + 8 && regs.x[0] == 42 &&
         regs.tpidr_el0 == 0x1234;
}
