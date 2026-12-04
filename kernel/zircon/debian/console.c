// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
#include <stddef.h>
#include <stdint.h>
extern int open(const char *, int, ...);
extern unsigned sleep(unsigned);
extern int printf(const char *, ...);
extern void *memcpy(void *, const void *, size_t);
extern void *memset(void *, int, size_t);
extern size_t strlen(const char *);
extern int zx_channel_create(unsigned, unsigned *, unsigned *);
extern int zx_socket_create(unsigned, unsigned *, unsigned *);
extern int fdio_service_connect(const char *, unsigned);
extern int fdio_service_connect_at(unsigned, const char *, unsigned);
extern int fdio_fd_create(unsigned, int *);
extern int pthread_create(unsigned long *, void *, void *(*)(void *), void *);
extern long read(int, void *, size_t), write(int, const void *, size_t);
extern int pthread_join(unsigned long, void **), close(int);
struct call {
  const void *w, *wh;
  void *r, *rh;
  unsigned nw, nwh, nr, nrh;
};
extern int zx_channel_call(unsigned, unsigned, int64_t, const struct call *,
                           unsigned *, unsigned *);
static uint8_t msg[8192];
static size_t used;
static void word(size_t i, uint64_t n) { memcpy(msg + i, &n, 8); }
static void str(size_t i, const char *s) {
  size_t n = strlen(s);
  word(i, n);
  word(i + 8, UINT64_MAX);
  memcpy(msg + used, s, n);
  used += (n + 7) & ~7ul;
}
static void hdr(uint64_t ord, size_t start, int flex) {
  memset(msg, 0, sizeof(msg));
  msg[4] = 2;
  msg[6] = flex ? 128 : 0;
  msg[7] = 1;
  word(8, ord);
  used = start;
}
static int call(unsigned ch, unsigned *handles, unsigned count,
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
// LifecycleController.CreateInstance starts a single-run child automatically.
static int start_container(void) {
  unsigned chan, remote;
  if (zx_channel_create(0, &chan, &remote) ||
      fdio_service_connect("/svc/fuchsia.sys2.LifecycleController.root",
                           remote))
    return -1;
  hdr(0x48d17ae777e4f9ull, 80, 0);
  str(16, "./core/starnix_runner");
  str(32, "playground");
  word(48, 3);
  word(56, UINT64_MAX);
  word(72, UINT64_MAX);
  size_t env = used;
  used += 24;
  const char *fields[] = {"debian", "fuchsia-boot:///debian#meta/debian.cm"};
  for (int i = 0; i < 2; i++) {
    size_t start = used;
    used += 16;
    str(start, fields[i]);
    word(env + i * 8, used - start);
  }
  word(env + 16, 1ull << 48);
  return call(chan, 0, 0, 1);
}
struct stream {
  int src, dst;
};
static void *pump(void *v) {
  struct stream *s = v;
  char buf[4096];
  long n;
  while ((n = read(s->src, buf, sizeof(buf))) > 0) {
    long i = 0;
    while (i < n) {
      long w = write(s->dst, buf + i, n - i);
      if (w <= 0)
        return 0;
      i += w;
    }
  }
  close(s->dst);
  return 0;
}
static int login(void) {
  const char *argv[] = {"/usr/bin/perl", "/usr/lib/starnix-console-login"};
  size_t argc = sizeof(argv) / sizeof(argv[0]);

  unsigned query, server, dir, ctrl;
  int s = zx_channel_create(0, &query, &server);
  if (!s)
    s = fdio_service_connect("/svc/fuchsia.sys2.RealmQuery.root", server);
  if (!s)
    s = zx_channel_create(0, &dir, &server);
  if (s)
    return 1;
  // RealmQuery.OpenDirectory(EXPOSED_DIR)
  hdr(0x333d68f1deecec85ull, 40, 0);
  str(16, "./core/starnix_runner/playground:debian");
  word(32, 0xffffffff00000004ull);
  if (call(query, &server, 1, 0))
    return 1;
  if (zx_channel_create(0, &ctrl, &server) ||
      fdio_service_connect_at(dir, "fuchsia.starnix.container.Controller",
                              server))
    return 1;
  unsigned remote[2], local;
  struct stream io[2] = {{0, -1}, {-1, 1}};
  for (int i = 0; i < 2; i++) {
    if (zx_socket_create(0, &local, &remote[i]) ||
        fdio_fd_create(local, i ? &io[1].src : &io[0].dst))
      return 1;
  }
  // Controller.SpawnConsole connects Linux stdin and stdout to the serial PTY.
  hdr(0x76eb46fdc63aa8b8ull, 80, 1);
  word(16, 6);
  word(24, UINT64_MAX);
  word(32, 0x00010001ffffffffull);
  word(40, 0x00010001ffffffffull);
  size_t start = used;
  used += 16;
  str(start, argv[0]);
  word(48, used - start);
  start = used;
  used += 16;
  word(start, argc);
  word(start + 8, UINT64_MAX);
  size_t arr = used;
  used += 16 * argc;
  for (size_t i = 0; i < argc; i++)
    str(arr + 16 * i, argv[i]);
  word(56, used - start);
  start = used;
  used += 32;
  word(start, 1);
  word(start + 8, UINT64_MAX);
  str(start + 16, "PATH=/usr/sbin:/usr/bin:/sbin:/bin");
  word(64, used - start);
  word(72, 8);
  word(used, 24 | (80ul << 16));
  used += 8;
  unsigned long in, out;
  if (pthread_create(&in, 0, pump, io) || pthread_create(&out, 0, pump, io + 1))
    return 1;
  int result = call(ctrl, remote, 2, 0);
  if (result >= 0)
    pthread_join(out, 0);
  return result;
}

int main(void) {
  // console-launcher publishes /bin when the system image becomes available.
  // Its serial shell may have started while only BOOTFS was mounted.
  int bin;
  while ((bin = open("/bin", 0)) < 0)
    sleep(1);
  close(bin);
  if (start_container() == 0 && login() == 0)
    return 0;
  // console-launcher respawns on exit. Back off on startup failures.
  sleep(1);
  return 1;
}
