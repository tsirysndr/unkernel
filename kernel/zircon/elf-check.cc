// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
// Load an arm64 bootstrap image and its optional adjacent vDSO.
// The bring-up address space covers 2 MiB, with a guard below its stack.
#include <kw_emu.h>
#include "boot-image.h"
#include <stddef.h>
#ifndef KW_USERBOOT_ENTRY
#include <lib/userabi/vdso-arm64.h>
#endif

namespace {
constexpr size_t page = 4096;
constexpr size_t stack_page = 511;
constexpr size_t image_limit = 1024 * 1024;
constexpr uint32_t read = 4, write = 2, exec = 1;

struct Elf {
  uint8_t ident[16];
  uint16_t type, machine;
  uint32_t version;
  uint64_t entry, phoff, shoff;
  uint32_t flags;
  uint16_t ehsize, phentsize, phnum, shentsize, shnum, shstrndx;
};
struct Phdr {
  uint32_t type, flags;
  uint64_t offset, vaddr, paddr, filesz, memsz, align;
};
static_assert(sizeof(Elf) == 64 && sizeof(Phdr) == 56);

alignas(page) uint64_t tables[4][512];
alignas(page) unsigned char pages[512][page];
alignas(16) unsigned char cpu_storage[KW_CPU_SIZE];
alignas(8) unsigned char image[image_limit];
kw_regs regs;
#ifdef KW_USERBOOT_ENTRY
constexpr uint8_t userboot[] = {
#embed "userboot.load"
};
#endif
constexpr uint8_t kernel_vdso[] = {
#ifdef KW_USERBOOT_ENTRY
#embed "vdso.load"
#else
#embed "probe-vdso"
#endif
};
uint64_t vdso_base;
struct Mapping {
  uint64_t entry;
  uint64_t end;
};

bool map_page(size_t index, uint32_t flags) {
  auto& leaf = tables[3][index];
  if (leaf) return false;
  const uint64_t perms = ((flags & read) ? 2 : 0) | ((flags & write) ? 0x84 : 0) |
                         ((flags & exec) ? 8 : 0);
  leaf = (reinterpret_cast<uintptr_t>(pages[index]) >> 12 << 10) | perms | 0x51;
  return true;
}

bool load_elf(const uint8_t* elf_bytes, size_t len, uint64_t base, Mapping& mapping) {
  if (len < sizeof(Elf)) return false;
  Elf elf;
  __builtin_memcpy(&elf, elf_bytes, sizeof(elf));
  if (elf.ident[0] != 0x7f || elf.ident[1] != 'E' || elf.ident[2] != 'L' ||
      elf.ident[3] != 'F' || elf.ident[4] != 2 || elf.ident[5] != 1 || elf.ident[6] != 1 ||
      elf.type != (base ? 3 : 2) || elf.machine != 183 || elf.version != 1 || elf.ehsize != sizeof(Elf) ||
      elf.phentsize != sizeof(Phdr) || elf.phoff > len ||
      elf.phnum > (len - elf.phoff) / sizeof(Phdr) || (elf.entry & 3)) return false;

  bool executable_entry = false;
  bool mapped_header = false;
  for (size_t i = 0; i < elf.phnum; ++i) {
    Phdr ph;
    __builtin_memcpy(&ph, elf_bytes + elf.phoff + i * sizeof(ph), sizeof(ph));
#ifndef KW_USERBOOT_ENTRY
    if (ph.type == 2 || ph.type == 3) return false;
#endif
    // The digest-pinned kernel RoDSOs have direct PC-relative bindings.
    // Like Zircon's RoDso::Map, map their LOAD headers without running ld.so.
    if (ph.type != 1) continue;
    constexpr size_t limit = (stack_page - 1) * page;
    if (base >= limit || ph.vaddr >= limit - base) return false;
    if (!ph.offset && !ph.vaddr && ph.filesz >= sizeof(Elf) && (ph.flags & read))
      mapped_header = true;
    ph.vaddr += base;
    if (ph.filesz > ph.memsz || ph.offset > len || ph.filesz > len - ph.offset ||
        ph.vaddr < page || ph.vaddr >= limit || ph.memsz > limit - ph.vaddr ||
        (ph.align > 1 && ((ph.align & (ph.align - 1)) ||
                          ((ph.vaddr ^ ph.offset) & (ph.align - 1)))) ||
        (!ph.flags || (ph.flags & ~7u) || (base && (ph.flags & write))) ||
        ((ph.flags & write) && (!(ph.flags & read) || (ph.flags & exec)))) return false;
    if (!ph.memsz) continue;
    for (size_t n = ph.vaddr / page; n <= (ph.vaddr + ph.memsz - 1) / page; ++n)
      if (!map_page(n, ph.flags)) return false;
    // Each leaf has private, initially zeroed storage, including the BSS tail.
    auto* memory = reinterpret_cast<unsigned char*>(&pages);
    for (size_t j = 0; j < ph.filesz; ++j) memory[ph.vaddr + j] = elf_bytes[ph.offset + j];
    const uint64_t end = (ph.vaddr + ph.memsz + page - 1) & ~(page - 1);
    if (end > mapping.end) mapping.end = end;
    const uint64_t start_rva = ph.vaddr - base;
    if ((ph.flags & exec) && elf.entry >= start_rva && elf.entry - start_rva < ph.filesz &&
        ph.filesz - (elf.entry - start_rva) >= 4) executable_entry = true;
  }
  if (!executable_entry || (base && !mapped_header)) return false;
  mapping.entry = base + elf.entry;
  return true;
}

bool start_image(BootFile file) {
  if (file.size < sizeof(Elf)) return false;
  Elf elf;
  __builtin_memcpy(&elf, file.bytes, sizeof(elf));
  Mapping program{};
  constexpr uint64_t process_base = 0x10000;
  if (!load_elf(file.bytes, file.size, elf.type == 3 ? process_base : 0, program)) return false;
  if (elf.type == 3) {
    Mapping vdso{};
    vdso_base = program.end;
    if (!load_elf(kernel_vdso, sizeof(kernel_vdso), vdso_base, vdso)) return false;
    regs.x[1] = vdso_base;
  }
  if (!map_page(stack_page, read | write)) return false;
  for (unsigned i = 0; i < 3; ++i)
    tables[i][0] = (reinterpret_cast<uintptr_t>(tables[i + 1]) >> 12 << 10) | 1;
  regs.pc = program.entry;
  regs.sp = (stack_page + 1) * page;
  return true;
}

#ifndef KW_USERBOOT_ENTRY
extern "C" {
#define WASI(name) __attribute__((import_module("wasi_snapshot_preview1"), import_name(#name)))
WASI(path_open) uint32_t path_open(uint32_t, uint32_t, uint32_t, uint32_t, uint32_t,
                                  uint64_t, uint64_t, uint32_t, uint32_t);
WASI(fd_read) uint32_t fd_read(uint32_t, uint32_t, uint32_t, uint32_t);
WASI(fd_close) uint32_t fd_close(uint32_t);
WASI(fd_filestat_get) uint32_t fd_filestat_get(uint32_t, uint32_t);
}

uint32_t address(const void* p) {
  uintptr_t value = reinterpret_cast<uintptr_t>(p);
  if (value > UINT32_MAX) __builtin_trap();
  return static_cast<uint32_t>(value);
}

bool read_image(uint32_t fd) {
  uint64_t stat[8] = {};
  if (fd_filestat_get(fd, address(stat)) || stat[4] > sizeof(image)) return false;
  const uint32_t size = static_cast<uint32_t>(stat[4]);
  for (uint32_t pos = 0; pos < size;) {
    uint32_t got, iov[] = {address(image + pos), size - pos};
    if (fd_read(fd, address(iov), 1, address(&got)) || !got || got > size - pos) return false;
    pos += got;
  }
  BootFile file{};
  return boot_file(image, size, "bin/elf-probe", file) && start_image(file);
}
#endif
}

bool elf_check() {
#ifdef KW_USERBOOT_ENTRY
  constexpr uint32_t bootstrap_handle = 3;
  if (!start_image({userboot, sizeof(userboot)})) return false;
  regs.x[0] = bootstrap_handle;
#else
  uint32_t fd;
  if (path_open(3, 0, address("initrd"), 6, 0, (1uLL << 21) | 2, 0, 0, address(&fd)))
    return false;
  const bool loaded = read_image(fd);
  if (fd_close(fd) || !loaded) return false;
#endif
  if (kw_abi_version() != KW_ABI_VERSION) return false;
  auto* cpu = reinterpret_cast<kw_cpu*>(cpu_storage);
  kw_cpu_init(cpu);
  kw_set_pgd(cpu, reinterpret_cast<uintptr_t>(tables));
  cpu->budget = 1024;
  if (kw_run(cpu, &regs) != KW_EV_SYSCALL) return false;
#ifdef KW_USERBOOT_ENTRY
  // The pinned vDSO's zx_channel_read stub loads syscall 8 at RVA 0xb0c0.
  // Userboot reads the handles-only bootstrap message into its stack.
  return regs.pc == vdso_base + 0xb0c8 && regs.x[16] == 8 &&
         regs.x[0] == bootstrap_handle && !regs.x[1] && !regs.x[2] && !regs.x[4] &&
         regs.x[5] == 29 && !regs.x[6] && regs.x[3] >= regs.sp &&
         regs.x[3] <= sizeof(pages) - 29 * sizeof(uint32_t) && regs.x[7] >= regs.sp &&
         regs.x[7] <= sizeof(pages) - sizeof(uint32_t);
#else
  if (regs.x[16] != 0x7ffe || regs.x[0] != 41) return false;
  if (vdso_base && regs.pc != vdso_base + PROBE_SYSRET_OFFSET) return false;
  regs.x[0] += 1;
  regs.pc += ARM64_SYSCALL_SPECULATION_BARRIER_SIZE;
  kw_clear_reservation(cpu);
  return kw_run(cpu, &regs) == KW_EV_BREAKPOINT && cpu->ev.insn == 0xd4200020;
#endif
}
