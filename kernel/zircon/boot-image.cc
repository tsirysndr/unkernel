// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
#include "boot-image.h"
#include <lib/zbi-format/internal/bootfs.h>
#include <lib/zbi-format/internal/storage.h>

namespace {
template<typename T>
bool take(BootFile& src, T& value) {
  if (src.size < sizeof(T)) return false;
  __builtin_memcpy(&value, src.bytes, sizeof(T));
  src.bytes += sizeof(T);
  src.size -= sizeof(T);
  return true;
}

bool header(BootFile& src, zbi_header_t& h) {
  return take(src, h) && h.magic == ZBI_ITEM_MAGIC && (h.flags & ZBI_FLAGS_VERSION) &&
         !h.reserved0 && !h.reserved1 && h.length <= src.size;
}

uint32_t update_crc32(uint32_t crc, BootFile src) {
  for (size_t i = 0; i < src.size; ++i) {
    crc ^= src.bytes[i];
    for (int j = 0; j < 8; ++j)
      crc = (crc >> 1) ^ ((0u - (crc & 1)) & 0xedb88320u);
  }
  return crc;
}

bool checksum(BootFile src, zbi_header_t h) {
  if (!(h.flags & ZBI_FLAGS_CRC32)) return h.crc32 == ZBI_ITEM_NO_CRC32;
  const auto expected = h.crc32;
  h.crc32 = 0;
  const auto crc = update_crc32(~0u, {reinterpret_cast<const uint8_t*>(&h), sizeof(h)});
  return ~update_crc32(crc, src) == expected;
}

bool lookup(BootFile fs, const char* name, BootFile& file) {
  BootFile dir = fs;
  zbi_bootfs_header_t h;
  if (!take(dir, h) || h.magic != ZBI_BOOTFS_MAGIC || h.dirsize > dir.size ||
      h.reserved0 || h.reserved1) return false;
  const size_t first_data = sizeof(h) + h.dirsize;
  dir.size = h.dirsize;
  while (dir.size) {
    zbi_bootfs_dirent_t entry;
    if (!take(dir, entry) || entry.name_len < 2 || entry.name_len > ZBI_BOOTFS_MAX_NAME_LEN)
      return false;
    const size_t chunk = ZBI_BOOTFS_DIRENT_SIZE(entry.name_len) - sizeof(entry);
    if (chunk > dir.size || dir.bytes[entry.name_len - 1] || dir.bytes[0] == '/' ||
        entry.data_off % ZBI_BOOTFS_PAGE_SIZE || entry.data_off < first_data ||
        entry.data_off > fs.size || entry.data_len > fs.size - entry.data_off) return false;
    bool match = true;
    for (size_t i = 0; i < entry.name_len - 1; ++i) {
      if (!dir.bytes[i]) return false;
      if (match && dir.bytes[i] != static_cast<unsigned char>(name[i])) match = false;
    }
    if (match && !name[entry.name_len - 1]) {
      if (file.bytes) return false;
      file = {fs.bytes + entry.data_off, entry.data_len};
    }
    dir.bytes += chunk;
    dir.size -= chunk;
  }
  return file.bytes != nullptr;
}
}

bool boot_file(const uint8_t* image, size_t size, const char* name, BootFile& file) {
  BootFile src{image, size}, result{};
  zbi_header_t container;
  if (!header(src, container) || container.type != ZBI_TYPE_CONTAINER ||
      container.extra != ZBI_CONTAINER_MAGIC || container.flags != ZBI_FLAGS_VERSION ||
      container.crc32 != ZBI_ITEM_NO_CRC32 || container.length != src.size) return false;
  while (src.size) {
    zbi_header_t h;
    if (!header(src, h)) return false;
    const size_t padded = (size_t(h.length) + ZBI_ALIGNMENT - 1) & ~size_t(ZBI_ALIGNMENT - 1);
    BootFile payload{src.bytes, h.length};
    if (padded > src.size || !checksum(payload, h)) return false;
    if (h.type == ZBI_TYPE_STORAGE_BOOTFS && !result.bytes) {
      if ((h.flags & ZBI_FLAGS_STORAGE_COMPRESSED) || h.length != h.extra ||
          !lookup(payload, name, result)) return false;
    }
    src.bytes += padded;
    src.size -= padded;
  }
  if (!result.bytes) return false;
  file = result;
  return true;
}
