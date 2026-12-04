// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
#include <stdint.h>
#include "lk/init.h"

extern "C" {
alignas(128) volatile uint32_t wasm_host_irqs;
__attribute__((import_module("wasi_snapshot_preview1"), import_name("fd_write")))
uint32_t fd_write(uint32_t, uint32_t, uint32_t, uint32_t);
__attribute__((import_module("wasi_snapshot_preview1"), import_name("proc_exit"), noreturn))
void proc_exit(uint32_t);

void ret_from_fork(void*, void*) { __builtin_trap(); }
}

static uint32_t wasi_address(const void* ptr) {
  uintptr_t address = reinterpret_cast<uintptr_t>(ptr);
  if (address > UINT32_MAX) __builtin_trap();
  return static_cast<uint32_t>(address);
}

#ifdef KW_RESTRICTED_CHECK
bool restricted_check();
#elif defined(KW_ELF_CHECK) || defined(KW_USERBOOT_ENTRY)
bool elf_check();
#endif
template<unsigned N>
static void console_line(const char (&message)[N]) {
  uint32_t iov[] = {wasi_address(message), N - 1};
  uint32_t written;
  if (fd_write(1, wasi_address(iov), 1, wasi_address(&written)) || written != iov[1])
    proc_exit(253);
}

static bool console_ready;
static void early_console(uint) {
  console_line("zircon: early platform init on wasm64\n");
  console_ready = true;
}
LK_INIT_HOOK(wasm_console, early_console, LK_INIT_LEVEL_PLATFORM_EARLY)

extern "C" void _start() {
  lk_primary_cpu_init_level(LK_INIT_LEVEL_EARLIEST, LK_INIT_LEVEL_PLATFORM_EARLY);
#ifdef KW_RESTRICTED_CHECK
  if (!restricted_check()) proc_exit(253);
#elif defined(KW_ELF_CHECK) || defined(KW_USERBOOT_ENTRY)
  if (!elf_check()) {
    console_line("zircon: boot image or arm64 ELF check failed\n");
    proc_exit(253);
  }
#ifdef KW_USERBOOT_ENTRY
  console_line("zircon: F25 userboot entered zx_channel_read on the bootstrap handle\n");
#else
  console_line("zircon: BOOTFS arm64 ELF returned through the F25 syscall stub\n");
#endif
#endif
  proc_exit(console_ready ? 0 : 253);
}
