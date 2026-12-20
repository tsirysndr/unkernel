<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->

# Direct Tern connections

Each systemd instance publishes one UDP port for one sandbox. Tern clients connect to the public host and port. The guest's Tern daemon authenticates the client and supplies the same host key it uses on the relay. SSH continues to serve interactive sessions and setup requests.

The service creates a private network namespace, enrolls a dedicated Tailscale node under the sandbox owner's Headscale identity, and forwards UDP to the owner-only Tern listener on port 18377 in the guest. Before refreshing the forwarding rule, the gateway reuses the enrollment broker to validate the SSH account, worker slot and live instance. The enrolled hostname, controller user, stable node ID and IP must also match the peer. Check both before configuring the service. A recreated sandbox may need a new mapping and a newly verified Tern host key.

## Gateway configuration

The Linux gateway needs systemd, bash, Python 3.12 or newer with os.setns, iproute2, nftables, util-linux, slirp4netns with TAP descriptor and seccomp support, Tailscale, and a system user and group named uk-tern-slirp. Install serve at /usr/local/libexec/unkernel-tern-udp and the template unit in /etc/systemd/system.

In the enrolled guest, provision the owning SSH public key in ~/.config/unkernel-tern-owner/authorized_keys and an access.toml in that directory containing a single ssh-key allow rule for its SHA256 fingerprint and the guest login account. Keep this directory private and exclusive to that guest. The start-tern boot helper applies this policy to both its regular listener and the direct listener.

For instance alpine, configure /etc/unkernel/tern-udp/alpine.conf with PUBLIC_IP, PUBLIC_PORT, GUEST_IP, GUEST_ID, CONTROLLER, OWNER_FINGERPRINT, SSH_ACCOUNT, WORKER_SLOT and INSTANCE_ID. Install check-peer.py at /usr/local/libexec/unkernel-tern-check-peer.py alongside the forwarding script. Use a dedicated public IPv4 UDP port. Set the controller to its reachable HTTPS URL. Supply the namespace resolver in /etc/netns/tern-alpine/resolv.conf (nameserver 10.0.2.3 for slirp). Before first start, provision a short-lived Headscale enrollment key for the correct owner in /var/lib/unkernel-tern-udp-alpine/authkey. Restrict that directory and file to root. The service removes the enrollment key after login and reuses its node state on restart.

Run systemctl daemon-reload and systemctl enable --now unkernel-tern-udp@alpine. Verify the peer and allow the assigned UDP port on the public interface. On the client, run the following with the host key independently verified for this guest.

```sh
tern remote trust HOST:PORT SHA256:FINGERPRINT
tern remote doctor root@HOST:PORT
tern remote windows root@HOST:PORT
tern remote attach root@HOST:PORT WINDOW
```

To withdraw public access, close the firewall rule and run systemctl disable --now unkernel-tern-udp@alpine. The guest and its Tern windows keep running. Revoke the dedicated ingress node in Headscale when permanently removing the mapping.
