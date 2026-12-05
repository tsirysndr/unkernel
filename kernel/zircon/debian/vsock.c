// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
// Bridge host-initiated virtio-vsock streams to the Starnix container.
#include "fidl.h"
extern int zx_socket_create(unsigned, unsigned *, unsigned *);
extern int zx_socket_read(unsigned, unsigned, void *, size_t, size_t *);
extern int zx_socket_write(unsigned, unsigned, const void *, size_t, size_t *);
extern int zx_socket_set_disposition(unsigned, unsigned, unsigned);
extern int zx_channel_write(unsigned, unsigned, const void *, unsigned,
                            const unsigned *, unsigned);
extern int zx_handle_close(unsigned);
extern int usleep(unsigned);
extern void *memmove(void *, const void *, size_t);
struct network_page {
  uint32_t tx_len, rx_len;
  uint8_t reserved[8], tx[2000], rx[2000];
};
extern int attach_board(const char *, struct network_page **);
static struct network_page *page;
struct __attribute__((packed)) header {
  uint64_t source, dest;
  uint32_t sport, dport, len;
  uint16_t type, op;
  uint32_t flags, window, consumed;
};
_Static_assert(sizeof(struct header) == 44, "virtio-vsock header");
enum { REQUEST = 1, RESPONSE, RESET, SHUTDOWN, DATA, CREDIT, ASK_CREDIT };
enum { WINDOW = 8192, COUNT = 32, SHOULD_WAIT = -22 };
struct flow {
  unsigned socket;
  uint32_t port, sent, consumed, available, queued;
  int credit, shutdown_write, eof;
  uint8_t pending[WINDOW];
};
static struct flow flows[COUNT];
static void emit(uint32_t port, unsigned op, uint32_t flags, uint32_t consumed,
                 size_t len) {
  struct header h = {3, 2, 1022, port, len, 1, op, flags, WINDOW, consumed};
  memcpy(page->tx, &h, sizeof(h));
  __atomic_store_n(&page->tx_len, sizeof(h) + len, __ATOMIC_RELEASE);
}
static unsigned connect_container(unsigned ctrl) {
  unsigned local, remote;
  if (zx_socket_create(0, &local, &remote))
    return 0;
  // Controller.VsockConnect is one-way. Both table envelopes are inline.
  hdr(0x494a469a8943213bull, 48, 1);
  word(16, 2);
  word(24, UINT64_MAX);
  word(32, (1ull << 48) | 1022);
  word(40, 0x00010001ffffffffull);
  if (!zx_channel_write(ctrl, 0, msg, used, &remote, 1))
    return local;
  zx_handle_close(local);
  return 0;
}
static void discard(struct flow *f) {
  zx_handle_close(f->socket);
  memset(f, 0, sizeof(*f));
}
static void receive(unsigned ctrl, uint32_t n) {
  struct header h;
  if (n < sizeof(h) || n > sizeof(page->rx))
    return;
  memcpy(&h, page->rx, sizeof(h));
  if (h.source != 2 || h.dest != 3 || h.type != 1 || h.len != n - sizeof(h))
    return;
  if (h.dport != 1022)
    return;
  struct flow *f = 0, *empty = 0;
  for (unsigned i = 0; i < COUNT; i++) {
    if (!flows[i].socket)
      empty = &flows[i];
    else if (flows[i].port == h.sport)
      f = &flows[i];
  }
  if (!f && h.op == REQUEST && empty &&
      (empty->socket = connect_container(ctrl))) {
    empty->port = h.sport;
    empty->available = h.window;
    emit(h.sport, RESPONSE, 0, 0, 0);
    return;
  }
  if (!f) {
    if (h.op != RESET)
      emit(h.sport, RESET, 0, 0, 0);
    return;
  }
  uint32_t used = f->sent - h.consumed;
  f->available = h.window > used ? h.window - used : 0;
  switch (h.op) {
  case DATA:
    if (h.len > WINDOW - f->queued || f->shutdown_write)
      break;
    memcpy(f->pending + f->queued, page->rx + sizeof(h), h.len);
    f->queued += h.len;
    return;
  case CREDIT:
    return;
  case ASK_CREDIT:
    f->credit = 1;
    return;
  case SHUTDOWN:
    if (h.flags & 2)
      f->shutdown_write = 1;
    if (h.flags & 1)
      f->eof = 1;
    return;
  case RESET:
    discard(f);
    return;
  }
  emit(f->port, RESET, 0, f->consumed, 0);
  discard(f);
}
static void service(struct flow *f) {
  size_t n = 0;
  if (f->queued) {
    int s = zx_socket_write(f->socket, 0, f->pending, f->queued, &n);
    if (!s && n) {
      f->queued -= n;
      memmove(f->pending, f->pending + n, f->queued);
      f->consumed += n;
      f->credit = 1;
    } else if (s != SHOULD_WAIT)
      goto reset;
  }
  if (!f->queued && f->shutdown_write == 1) {
    zx_socket_set_disposition(f->socket, 1, 0);
    f->shutdown_write = 2;
  }
  if (f->credit) {
    emit(f->port, CREDIT, 0, f->consumed, 0);
    f->credit = 0;
  } else if (!f->eof && f->available) {
    size_t room = sizeof(page->tx) - sizeof(struct header);
    if (room > f->available)
      room = f->available;
    int s = zx_socket_read(f->socket, 0, page->tx + sizeof(struct header), room,
                           &n);
    if (!s && n) {
      f->available -= n;
      f->sent += n;
      emit(f->port, DATA, 0, f->consumed, n);
    } else if (s != SHOULD_WAIT) {
      emit(f->port, SHUTDOWN, 2, f->consumed, 0);
      f->eof = 1;
    }
  } else if (f->eof && f->shutdown_write == 2) {
  reset:
    emit(f->port, RESET, 0, f->consumed, 0);
    discard(f);
  }
}
static void *pump(void *arg) {
  unsigned ctrl = (uintptr_t)arg, next = 0;
  for (;;) {
    if (!__atomic_load_n(&page->tx_len, __ATOMIC_ACQUIRE)) {
      uint32_t n = __atomic_load_n(&page->rx_len, __ATOMIC_ACQUIRE);
      if (n) {
        receive(ctrl, n);
        __atomic_store_n(&page->rx_len, 0, __ATOMIC_RELEASE);
      }
      for (unsigned i = 0;
           i < COUNT && !__atomic_load_n(&page->tx_len, __ATOMIC_ACQUIRE);
           i++) {
        struct flow *f = &flows[next++ % COUNT];
        if (f->socket)
          service(f);
      }
    }
    usleep(1000);
  }
  return 0;
}
void start_vsock(unsigned ctrl) {
  if (!attach_board("kwvsock", &page)) {
    unsigned long thread;
    pthread_create(&thread, 0, pump, (void *)(uintptr_t)ctrl);
  }
}
