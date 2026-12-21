<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->

# bsdkrun worker pilot

`unkernel serve --bsdkrun` exposes the authenticated worker API using
bsdkrun/libkrun for `alpine-vm`, `debian-vm`, `ubuntu-vm`, `claude-vm`,
`codex-vm`, `arch-vm`, `nixos-vm`, `fedora-vm`, `opensuse-vm`, `gentoo-vm`,
`slackware-vm`, `freebsd-vm`, `netbsd-vm`, and `openbsd-vm`. The Ubuntu XPS is the intended host. Use a dedicated state
directory, an account with access to `/dev/kvm`, host `mkfs.ext4`, libkrun with virtio-net
support, and a bsdkrun build with the external-network and writable-root
overlay hooks from the sibling checkout. `UNKERNEL_BSDKRUN` can point to the
bsdkrun executable.

For Linux guests, apply `patches/libkrun-virtiofs-unknown-ioctl.patch` to
libkrun before building it. The fix lets OverlayFS copy files up from the
virtio-fs lower layer when it asks for unsupported file attributes. Pair
bsdkrun with a Linux guest agent from the same build. When testing local
builds, set `BSDKRUN_AGENT_LINUX` to the static Linux guest agent binary.

On the XPS, build the amd64 tool images and point the worker at their rootfs
directories. The Claude and Codex profiles use the Debian tool image. The
builder accepts individual profile names after the output directory.

```sh
native/examples/bsdkrun/images/build.sh "$HOME/.local/share/unkernel-bsdkrun/roots"
export UNKERNEL_BSDKRUN_ROOTS="$HOME/.local/share/unkernel-bsdkrun/roots"
native/examples/bsdkrun/images/build.sh "$UNKERNEL_BSDKRUN_ROOTS" \
  arch-vm fedora-vm opensuse-vm gentoo-vm slackware-vm
native/examples/bsdkrun/images/build-nixos.sh "$UNKERNEL_BSDKRUN_ROOTS" ./nixos.wsl
```

Use the amd64 `nixos.wsl` archive from the NixOS-WSL 2605.7.2 release and
a host with Nix installed. The NixOS VM boots through the bsdkrun init
and uses the archive's Nix store and system profile.

The Slackware builder fetches the pinned amd64 Linux Containers archive.
Set `SLACKWARE_VM_ROOTFS` to reuse a local copy of that archive.

For FreeBSD and NetBSD on Linux amd64, set `UNKERNEL_BSDKRUN_PVH_LIBS` to
the directory holding the PVH build of libkrun. Use the bsdkrun amd64
agent-enabled base images. Run `images/install-bsd.sh` as root inside a
disposable guest for each OS. If you copy the provisioner out of the
checkout, copy `guest/bsd/install-crush.sh` and `guest/bsd/install-pi.sh`
and the `guest/tools/neovim/` directory. Pass the paths to `install-crush.sh`,
`install-pi.sh` and `neovim/install.sh` as the three arguments.
Shut the guest down cleanly, then copy its disk to
`$UNKERNEL_BSDKRUN_ROOTS/freebsd-vm.img` or
`$UNKERNEL_BSDKRUN_ROOTS/netbsd-vm.img`. FreeBSD includes Rex. NetBSD
supports SSH and the dashboard terminal.

For `openbsd-vm`, decompress the **terminal** OpenBSD 8.0 amd64 PVH kernel
to `$UNKERNEL_BSDKRUN_ROOTS/openbsd-vm.elf` and install its matching compressed
terminal FFS image at `$UNKERNEL_BSDKRUN_ROOTS/openbsd-vm.img.gz`. The worker
expands the template once per sandbox into a private sparse 4 GiB disk.
Set `UNKERNEL_BSDKRUN_PVH_LIBS` as above and pin the profile to the XPS worker.
Connect with `ssh openbsd-vm@ssh.tsiry-sandratraina.com`.

Run the pilot on loopback first. Set `UNKERNEL_API_TOKEN` through the service's
private environment file.

```sh
bsdkrun probe
unkernel serve --bsdkrun --database /path/to/private/bsdkrun-worker.sqlite3 --listen 127.0.0.1:7782
```

The worker keeps the bsdkrun state next to its SQLite database under
`<database>.workers/bsdkrun`. Each gateway owner scope has a persistent VM
and volume. Linux guests write to a sparse ext4 layer over their existing
virtio-fs root, so ownership changes stay inside the guest. At each boot,
bsdkrun drops old virtio-fs inode references from fully copied-up files in
the ext4 layer and mounts the lower root read-only. Publish base updates as
separate prepared root directories and retain each existing VM's base.
At boot, bsdkrun also
bind-mounts Atuin's data directory directly from that ext4 disk and copies any
existing data on first use. The prepared images use a separate sparse ext4 disk
for persistent Docker data. Start,
stop, restart, logs, quota accounting and WebSocket
terminals use the same routes as the Wasmtime worker. The gateway can also
forward an SSH TCP connection to a service on the guest's loopback interface.

After validating enrollment and cross-key isolation, register the worker API on
the coordinator's private network. Add a `guest-worker` pin for each published
VM username and enable `guest-username` on the public SSH listener. Pin each profile to the XPS worker API that serves it. Get that ID through the authenticated
`GET /v1/ssh-node` endpoint. The existing usernames still use their normal
placement rules.

```sh
ssh alpine-vm@ssh.tsiry-sandratraina.com
```

After a Linux VM restart, check Tern from a client that has already run
`tern remote setup` for the sandbox. The check retries for up to 90 seconds
and succeeds when the client can authenticate and list windows through the
saved relay endpoint. It also succeeds for a host with no windows.

```sh
native/scripts/tern-reconnect alpine-vm@ssh.tsiry-sandratraina.com
```

To reopen window 1 after a detected connection loss, run the watcher on the
client. It reattaches only if it last observed that window open and finds
the same window closed on reconnect. Ctrl-C stops the watcher. The guest
records its own listener and HTTPS relay diagnostics in
`~/.local/state/unkernel-tern/doctor.log`.

```sh
native/scripts/tern-reconnect --watch-window 1 alpine-vm@ssh.tsiry-sandratraina.com
```

The VM's virtio-net device sends Ethernet frames directly to Unkernel's
in-process network stack. For private DNS and cross-worker access, configure
`UNKERNEL_SSH_TAILNET_BROKER` with the same sandbox enrollment broker used by
the other workers. Enrollment credentials stay on the host. A local test
without the broker can use public egress, with host and private IP access
filtered.

The worker checks for the bsdkrun external-network hook at startup. To build
bsdkrun from the sibling checkout on Linux, run `cargo build --release -p
bsdkrun` there. On macOS use `make release` so the binary has the hypervisor
entitlement.

The dashboard Monitor reads CPU, memory, process, and network usage from the
guest, plus Docker disk usage on Linux and root disk usage on BSD. Stop a VM
before selecting **Branch disks**. Start the resulting branch to cold-boot an
independent copy of the VM's disks. Each branch consumes additional space on
filesystems without reflinks.

Relocation and dashboard Herder setup require backend-specific integration.

### Dashboard disk attachments

Install the managed-disk build of bsdkrun and `unkernel-disk-mount` on the worker PATH, with working FUSE support. Run a dedicated volume manager under the worker account. Its parent supervisor should keep its state directory across restarts and create its socket directory with mode 0700.

```sh
export UNKERNEL_WORKERD_VOLUME_PROVIDER=/absolute/path/to/unkernel-remote-disk
export UNKERNEL_BSDKRUN_VOLUME_SOCKET="$state_dir/manager.sock"
mkdir -p -m 700 "$state_dir/state"
bun native/examples/workerd/runtime/host.js resources "$UNKERNEL_BSDKRUN_VOLUME_SOCKET" "$state_dir/state" "$$"
```

Set the same `UNKERNEL_BSDKRUN_VOLUME_SOCKET` on the bsdkrun API service. Use a separate state directory per worker identity. Stop a sandbox before choosing its volume in **Disks**. A clean shutdown releases its writer lease. The guest sees a separate raw virtio block device and its filesystem remains on the selected storage worker when the VM is deleted.
