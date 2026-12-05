// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
#include "fidl.h"
extern int zx_channel_write(unsigned, unsigned, const void *, unsigned,
                            const unsigned *, unsigned);
static int sendmsg1(unsigned chan, unsigned h) {
  return zx_channel_write(chan, 0, msg, used, &h, 1);
}
static int request(unsigned chan, unsigned *reply, size_t cap, unsigned *len) {
  struct call req = {msg, 0, reply, 0, used, 0, cap, 0};
  unsigned nh;
  return zx_channel_call(chan, 0, INT64_MAX, &req, len, &nh);
}
extern int zx_handle_close(unsigned);
static void close_handle(unsigned *handle) {
  if (*handle)
    zx_handle_close(*handle);
}
#define LOCAL_HANDLE(name)                                                     \
  unsigned name __attribute__((cleanup(close_handle))) = 0
static int exposed(const char *moniker, const char *protocol,
                   unsigned *client) {
  LOCAL_HANDLE(q);
  LOCAL_HANDLE(dir);
  unsigned server;
  int status;
  if ((status = zx_channel_create(0, &q, &server)) ||
      (status = fdio_service_connect(
           "/svc/fuchsia.sys2.LifecycleController.root", server)))
    return status;
  // LifecycleController.ResolveInstance
  hdr(0x426ab8dd53d8e737ull, 32, 0);
  str(16, moniker);
  if (call(q, 0, 0, 0))
    return -1;
  zx_handle_close(q);
  q = 0;
  if ((status = zx_channel_create(0, &q, &server)) ||
      (status =
           fdio_service_connect("/svc/fuchsia.sys2.RealmQuery.root", server)) ||
      (status = zx_channel_create(0, &dir, &server)))
    return status;
  // RealmQuery.OpenDirectory(EXPOSED_DIR)
  hdr(0x333d68f1deecec85ull, 40, 0);
  str(16, moniker);
  word(32, 0xffffffff00000004ull);
  if (call(q, &server, 1, 0))
    return -1;
  if ((status = zx_channel_create(0, client, &server)))
    return status;
  return fdio_service_connect_at(dir, protocol, server);
}
#define TRY(x)                                                                 \
  do {                                                                         \
    int status_ = (x);                                                         \
    if (status_)                                                               \
      return status_;                                                          \
  } while (0)
#define INLINE(n) (0x1000000000000ull | (n))
static void vector(size_t off, unsigned count) {
  word(off, count);
  word(off + 8, UINT64_MAX);
}

struct network_page {
  uint32_t tx_len, rx_len;
  uint8_t mac[6], reserved[2];
  uint8_t tx[2000], rx[2000];
};
static struct network_page *page;
extern int snprintf(char *, size_t, const char *, ...);
extern int usleep(unsigned);
extern int zx_vmo_create(uint64_t, unsigned, unsigned *);
extern int zx_vmar_map(unsigned, unsigned, uintptr_t, unsigned, uint64_t,
                       size_t, uintptr_t *);
extern int zx_vmar_unmap(unsigned, uintptr_t, size_t);
extern unsigned zx_vmar_root_self(void);
extern int zx_debug_send_command(unsigned, const char *, size_t);
extern int zx_handle_close(unsigned);
int attach_board(const char *name, struct network_page **result) {
  LOCAL_HANDLE(channel);
  LOCAL_HANDLE(resource);
  LOCAL_HANDLE(vmo);
  unsigned server, bytes, count;
  uint64_t reply[4];
  TRY(zx_channel_create(0, &channel, &server));
  TRY(fdio_service_connect("/svc/fuchsia.kernel.DebugResource", server));
  // fuchsia.kernel/DebugResource.Get
  hdr(0x1d79d77ea12a6474ull, 16, 0);
  struct call req = {msg, 0, reply, &resource, 16, 0, sizeof(reply), 1};
  TRY(zx_channel_call(channel, 0, INT64_MAX, &req, &bytes, &count));
  if (count != 1)
    return -1;
  TRY(zx_vmo_create(4096, 0, &vmo));
  uintptr_t addr;
  TRY(zx_vmar_map(zx_vmar_root_self(), 3, 0, vmo, 0, 4096, &addr));

  char command[64];
  int length = snprintf(command, sizeof(command), "%s %u", name, vmo);
  int status = zx_debug_send_command(resource, command, length);

  if (!status)
    *result = (struct network_page *)addr;
  else
    zx_vmar_unmap(zx_vmar_root_self(), addr, 4096);
  return status;
}
static int frame_call(unsigned device, uint64_t *packet, size_t request_size,
                      unsigned *size) {
  unsigned handles;
  struct call req = {packet, 0, packet, 0, request_size, 0, 4096, 0};
  return zx_channel_call(device, 0, INT64_MAX, &req, size, &handles);
}
static void *forward_frames(void *arg) {
  unsigned device = (uintptr_t)arg;
  uint64_t packet[512];
  for (;;) {
    unsigned bytes;
    if (!__atomic_load_n(&page->tx_len, __ATOMIC_ACQUIRE)) {
      // Device.ReadFrame returns a result union containing a Frame table.
      packet[0] = 0x0100000200000000ull;
      packet[1] = 0x6ebc56b8427e1571ull;
      if (frame_call(device, packet, 16, &bytes))
        break;
      if (bytes >= 64 && packet[2] == 1 && packet[4] >= 2 && packet[4] <= 4) {
        unsigned vec = 6 + packet[4];
        if (bytes >= (vec + 2) * 8 && packet[vec] >= 14 &&
            packet[vec] <= sizeof(page->tx) &&
            bytes >= (vec + 2) * 8 + packet[vec]) {
          memcpy(page->tx, packet + vec + 2, packet[vec]);
          __atomic_store_n(&page->tx_len, packet[vec], __ATOMIC_RELEASE);
        }
      }
    }
    unsigned n = __atomic_load_n(&page->rx_len, __ATOMIC_ACQUIRE);
    if (n && n <= sizeof(page->rx)) {
      unsigned padded = (n + 7) & ~7u;
      // Device.WriteFrame: Ethernet type, byte vector, and base port 1.
      memset(packet, 0, 80 + padded);
      packet[0] = 0x0100000200000000ull;
      packet[1] = 0x2d19e24e149bf6dbull;
      packet[2] = 4;
      packet[3] = UINT64_MAX;
      packet[4] = INLINE(1);
      packet[5] = 16 + padded;
      packet[7] = INLINE(1);
      packet[8] = n;
      packet[9] = UINT64_MAX;
      memcpy(packet + 10, page->rx, n);
      if (frame_call(device, packet, 80 + padded, &bytes))
        break;
      if (bytes == 32 && (packet[2] == 1 || (int)packet[3] != -22))
        __atomic_store_n(&page->rx_len, 0, __ATOMIC_RELEASE);
    }
    usleep(1000);
  }
  printf("Ethernet device channel closed\n");
  return 0;
}

static int start_net(void) {

  LOCAL_HANDLE(tun);
  LOCAL_HANDLE(device);
  LOCAL_HANDLE(port);
  LOCAL_HANDLE(hw);
  LOCAL_HANDLE(install);
  LOCAL_HANDLE(devctrl);
  LOCAL_HANDLE(iface);
  LOCAL_HANDLE(remote_hw);
  unsigned server;
  _Alignas(8) unsigned reply[256], len;

  TRY(exposed("./core/network-tun", "fuchsia.net.tun.Control", &tun));
  TRY(exposed("./core/network/netstack",
              "fuchsia.net.interfaces.admin.Installer", &install));
  TRY(zx_channel_create(0, &device, &server));
  // fuchsia.net.tun/Control.CreateDevice (default, nonblocking)
  hdr(0x2aace38c0c1cd187ull, 40, 0);
  vector(16, 0);
  word(32, 0xffffffff);
  TRY(sendmsg1(tun, server));
  TRY(zx_channel_create(0, &port, &server));
  // Device.AddPort: Ethernet frames, 1514-byte MTU, online, host MAC.
  hdr(0x6b56b238f04ee3d4ull, 40, 0);
  vector(16, 3);
  word(32, 0xffffffff);
  word(40, 104);
  word(48, INLINE(1));
  word(56, 8);
  vector(64, 4);
  word(80, INLINE(1));
  word(88, INLINE(1514));
  word(96, 24);
  word(104, 32);
  vector(112, 1);
  word(128, 1);
  vector(136, 1);
  word(152, 0x100000001ull);
  word(160, 0);
  memcpy(msg + 168, page->mac, 6);
  used = 176;
  TRY(sendmsg1(device, server));
  TRY(zx_channel_create(0, &hw, &server));
  // Port.GetPort
  hdr(0x1998638c1d97eed2ull, 24, 0);
  word(16, 0xffffffff);
  TRY(sendmsg1(port, server));
  // fuchsia.hardware.network/Port.GetInfo (returns the salted port ID)
  hdr(0x276cf65feb554ebdull, 16, 0);
  TRY(request(hw, reply, sizeof(reply), &len));
  if (len < 40)
    return -1;
  unsigned port_id = reply[8] & 65535;
  TRY(zx_channel_create(0, &remote_hw, &server));
  // Device.GetDevice
  hdr(0x2e8c81fdcdd99d26ull, 24, 0);
  word(16, 0xffffffff);
  TRY(sendmsg1(device, server));
  TRY(zx_channel_create(0, &devctrl, &server));
  // fuchsia.net.interfaces.admin/Installer.InstallDevice
  hdr(0x3e84524dcecab23aull, 24, 0);
  word(16, UINT64_MAX);
  unsigned handles[] = {remote_hw, server};
  remote_hw = 0;
  TRY(zx_channel_write(install, 0, msg, used, handles, 2));
  TRY(zx_channel_create(0, &iface, &server));
  // DeviceControl.CreateInterface
  hdr(0x4ff8be7351d12f86ull, 40, 0);
  word(16, 0xffffffff00000000ull | port_id);
  vector(24, 1);
  word(40, 24);
  used = 64;
  str(48, "eth0");
  TRY(sendmsg1(devctrl, server));
  // Control.Enable
  hdr(0x15c983d3a8ac0b98ull, 16, 0);
  TRY(request(iface, reply, sizeof(reply), &len));
  if (len != 32 || reply[4] != 1)
    return -1;

  // Control.GetId
  hdr(0x2a2459768d9ecc6full, 16, 0);
  TRY(request(iface, reply, sizeof(reply), &len));
  LOCAL_HANDLE(stack);
  if (len != 24)
    return -1;
  uint64_t id;
  memcpy(&id, reply + 4, sizeof(id));
  TRY(exposed("./core/network/netstack", "fuchsia.net.stack.Stack", &stack));
  // fuchsia.net.stack/Stack.SetDhcpClientEnabled
  hdr(0x6dead3a6025b0543ull, 32, 0);
  word(16, id);
  word(24, 1);
  TRY(request(stack, reply, sizeof(reply), &len));
  if (len != 32 || reply[4] != 1)
    return -1;
  unsigned long worker;
  TRY(pthread_create(&worker, 0, forward_frames, (void *)(uintptr_t)device));
  // These four channels own the interface for the lifetime of the console.
  device = port = devctrl = iface = 0;
  return 0;
}

extern unsigned sleep(unsigned);
void start_network(void) {
  int status = attach_board("kwnet", &page);
  if (status) {
    printf("Host Ethernet unavailable (%d)\n", status);
    return;
  }
  // The full package resolver comes online shortly after /bin is published.
  for (unsigned tries = 0; tries < 6; tries++) {
    status = start_net();
    if (!status)
      return;
    sleep(1);
  }
  printf("Could not install eth0 (%d)\n", status);
}
