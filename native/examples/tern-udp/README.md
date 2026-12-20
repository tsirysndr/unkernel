<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->

# Direct Tern connections

The gateway publishes one IPv6 address per enrolled VM. All VM addresses listen on UDP 8376. One systemd service, network namespace, Headscale node and NGINX stream listener serve the VMs belonging to one SSH fingerprint. The address selects the VM. Tern authenticates the SSH key inside that VM. IPv4-only clients can use the guest’s Tern relay endpoint ID.

## Shared IPv6 listener

The public interface must have a provider-assigned IPv6 /64 that permits additional addresses. The service creates an IPvlan L2 interface in the owner's namespace, with a dedicated link-local address and an IPv6 default route. nftables restricts public UDP to the verified VM addresses and port. NGINX selects the private guest endpoint using the destination address of each datagram. Each guest's direct listener runs on UDP 18377 inside its private network.

Set the following in the instance's root-owned environment file.

| Setting | Value |
| --- | --- |
| OWNER_FINGERPRINT | Full SSH fingerprint in the gateway database's hex format |
| OWNER_ROUTES | Absolute path to a root-owned JSON array. Each entry provides INSTANCE_ID, SSH_ACCOUNT, WORKER_SLOT, GUEST_ID and GUEST_IP |
| PUBLIC_PREFIX | Assigned public IPv6 /64 |
| PUBLIC_INTERFACE and PUBLIC_ROUTER | Uplink interface and its IPv6 next hop |
| CONTROLLER | HTTPS URL of the sandbox Headscale controller |
| NGINX_BINARY and NGINX_STREAM_MODULE | Absolute paths to NGINX and its matching stream module |

Install ipv6.py as /usr/local/libexec/unkernel-tern-ipv6.py. The public address combines the prefix and the low 64 bits of the immutable VM instance ID. Duplicate addresses or target IPs within the route list prevent startup. Each refresh checks the authoritative placement, running VM ID, SSH owner, enrollment record, online node ID, controller user, hostname and private IP. Rules expire within 30 seconds of their last successful refresh. A stopped VM keeps its assigned address and becomes unreachable through that route. Replacing a VM requires updating the mapping and checking its new Tern host key.

On an IPv6 client, use `tern remote doctor 'root@[VM_ADDRESS]:8376'` to verify both the host key and owner login. A client on the owner's UDP-capable private network can use the guest's private address directly. The relay remains available by endpoint ID. A raw public IPv4 connection to one shared port does not carry the SSH account name.

## Automatic SSH enrollment

Install enroll.py as the root-owned executable /usr/local/libexec/unkernel-tern-enroll and enable unkernel-tern-enroll.socket with the matching service template. The socket accepts requests from the unkernel-gw group. In /etc/unkernel/tern-udp/shared.env set PUBLIC_PREFIX, PUBLIC_INTERFACE, PUBLIC_ROUTER, CONTROLLER, NGINX_BINARY and NGINX_STREAM_MODULE as described above.

During Tern's Linux SSH setup the gateway requests a route for the authenticated key, placement and live instance. The enrollment service verifies ownership and the online Headscale node, then provisions or updates that owner's ingress. The guest configures a direct listener for its SSH owner. The setup report advertises the VM's public IPv6 address for the client to probe and save. Adding a route restarts that owner's ingress. Existing connections may briefly reconnect.

## Single-port IPv4 configuration

The forwarding service also supports a dedicated public IPv4 UDP port per VM for installations without a routed IPv6 prefix. The same owner and instance checks apply.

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
