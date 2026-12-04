// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
#pragma once
#include <stddef.h>
#include <stdint.h>

struct BootFile {
  const uint8_t* bytes;
  size_t size;
};

// Return a borrowed file from the primary uncompressed BOOTFS in a ZBI.
bool boot_file(const uint8_t* image, size_t size, const char* name, BootFile& file);
