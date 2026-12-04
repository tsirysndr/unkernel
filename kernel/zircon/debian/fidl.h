// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
#pragma once
#include <stddef.h>
#include <stdint.h>
extern void *memcpy(void *, const void *, size_t);
extern void *memset(void *, int, size_t);
extern size_t strlen(const char *);
extern int printf(const char *, ...);
extern int zx_channel_create(unsigned, unsigned *, unsigned *);
extern int fdio_service_connect(const char *, unsigned);
extern int fdio_service_connect_at(unsigned, const char *, unsigned);
extern int pthread_create(unsigned long *, void *, void *(*)(void *), void *);
// FIDL v2 encoding for the protocols in the pinned F25 image. Each client
// builds its synchronous setup requests in its own translation unit.
struct call {
  const void *w, *wh;
  void *r, *rh;
  unsigned nw, nwh, nr, nrh;
};
extern int zx_channel_call(unsigned, unsigned, int64_t, const struct call *,
                           unsigned *, unsigned *);
static uint8_t msg[8192];
static size_t used;
static inline void word(size_t i, uint64_t n) { memcpy(msg + i, &n, 8); }
static inline void str(size_t i, const char *s) {
  size_t n = strlen(s);
  word(i, n);
  word(i + 8, UINT64_MAX);
  memcpy(msg + used, s, n);
  used += (n + 7) & ~7ul;
}
static inline void hdr(uint64_t ord, size_t start, int flex) {
  memset(msg, 0, sizeof(msg));
  msg[4] = 2;
  msg[6] = flex ? 128 : 0;
  msg[7] = 1;
  word(8, ord);
  used = start;
}
static inline int call(unsigned ch, unsigned *handles, unsigned count,
                       int accept_existing) {
  uint64_t reply[12] = {0};
  unsigned bytes = 0, nh = 0;
  struct call req = {msg, handles, reply, 0, used, count, sizeof(reply), 0};
  int status = zx_channel_call(ch, 0, INT64_MAX, &req, &bytes, &nh);
  // CreateInstance returns INSTANCE_ALREADY_EXISTS after a previous logout.
  if (accept_existing && !status && bytes == 32 && reply[2] == 2 &&
      (unsigned)reply[3] == 3)
    return 0;
  if (status || bytes != 32 || reply[2] != 1) {
    printf("channel result %d bytes=%u tag=%lu error=%u\n", status, bytes,
           reply[2], (unsigned)reply[3]);
    return -1;
  }
  return (unsigned)reply[3];
}
