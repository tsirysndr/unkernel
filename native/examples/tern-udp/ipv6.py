#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Serve multiple VM addresses on port 8376 through a single owner's tailnet."""
import concurrent.futures
import ipaddress
import json
import os
import re
import runpy
import signal
import subprocess
import sys
import time
from pathlib import Path


def main(namespace):
    def stop(_signal, _frame):
        raise SystemExit(0)

    signal.signal(signal.SIGTERM, stop)
    env = os.environ
    runtime = Path(env["RUNTIME_DIRECTORY"])
    owner = env["OWNER_FINGERPRINT"]
    network = ipaddress.IPv6Network(env["PUBLIC_PREFIX"])
    if network.prefixlen != 64 or not network.network_address.is_global:
        raise ValueError("expected the gateway's assigned public IPv6 /64")
    configs = json.loads(Path(env["OWNER_ROUTES"]).read_text())
    if not configs:
        raise ValueError("empty route list")
    routes = {}
    for config in configs:
        instance = config["INSTANCE_ID"]
        if not re.fullmatch("[0-9a-f]{64}", instance):
            raise ValueError("invalid instance ID")
        address = str(network[int(instance[-16:], 16)])
        target = str(ipaddress.IPv4Address(config["GUEST_IP"]))
        if address in routes or target in (r["GUEST_IP"] for r in routes.values()):
            raise ValueError("duplicate guest address")
        routes[address] = dict(config, GUEST_IP=target, OWNER_FINGERPRINT=owner)

    broker = runpy.run_path("/etc/unkernel-headscale/enroll.py")
    allowed = runpy.run_path("/usr/local/libexec/unkernel-tern-check-peer.py")["allowed"]

    def inside(*args, **options):
        return subprocess.run(["ip", "netns", "exec", namespace, *args], check=True, **options)

    def nft(script):
        inside("nft", "-f", "-", input=script, text=True)

    # Install a default-deny ingress policy before creating the public interface.
    nft("""
table inet tern6 {
 set clients { type ipv6_addr; flags timeout; timeout 30s; }
 set guests { type ipv4_addr; flags timeout; timeout 30s; }
 chain input { type filter hook input priority filter; policy accept;
   iifname "edge6" ip6 hoplimit 255 icmpv6 type { nd-neighbor-solicit, nd-neighbor-advert } accept
   iifname "edge6" meta l4proto ipv6-icmp ct state related accept
   iifname "edge6" ip6 daddr @clients udp dport 8376 accept
   iifname "edge6" drop
   iifname "tailscale0" ct state established,related accept
   iifname "tailscale0" drop
 }
 chain forward { type filter hook forward priority filter; policy drop; }
 chain output { type filter hook output priority filter; policy accept;
   oifname "tailscale0" ip daddr @guests udp dport 18377 accept
   oifname "tailscale0" drop
   oifname "edge6" ip6 hoplimit 255 icmpv6 type { nd-neighbor-solicit, nd-neighbor-advert } accept
   oifname "edge6" ip6 saddr @clients udp sport 8376 accept
   oifname "edge6" drop
 }
}
""")
    subprocess.run(["ip","link","add","link",env["PUBLIC_INTERFACE"],"name","edge6",
                    "netns",namespace,"type","ipvlan","mode","l2"], check=True)
    inside("ip", "link", "set", "edge6", "addrgenmode", "none")
    inside("sysctl", "-qw", "net.ipv6.conf.edge6.accept_ra=0")
    inside("ip", "link", "set", "edge6", "up")
    inside("ip", "-6", "addr", "add", str(ipaddress.IPv6Network("fe80::/64")[int(owner[-16:],16)])+"/64", "dev", "edge6", "nodad")
    for address in routes:
        inside("ip", "-6", "addr", "add", address+"/128", "dev", "edge6", "nodad")
    gateway = str(ipaddress.IPv6Address(env["PUBLIC_ROUTER"]))
    inside("ip","-6","route","replace","default","via",gateway,"dev","edge6","src",next(iter(routes)))

    # Use a single wildcard socket. NGINX obtains the datagram's destination
    # from IPV6_PKTINFO and sends the reply from that same VM address.
    mapping = "\n".join(f'"{address}" {config["GUEST_IP"]}:18377;' for address,config in routes.items())
    nginx_config = runtime/"nginx.conf"
    nginx_config.write_text(f"""
load_module {env["NGINX_STREAM_MODULE"]};
user uk-tern-slirp;
worker_processes 1;
pid {runtime}/nginx.pid;
error_log stderr warn;
events {{ worker_connections 4096; }}
stream {{
 map $server_addr $target {{ {mapping} }}
 server {{
   listen [::]:8376 udp;
   proxy_pass $target;
   proxy_timeout 3m;
 }}
}}
""")
    server = subprocess.Popen(["ip","netns","exec",namespace,env["NGINX_BINARY"],
                               "-e","stderr","-p",str(runtime),"-c",str(nginx_config),"-g","daemon off;"])
    try:
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            while server.poll() is None:
                status = json.loads(inside("tailscale","--socket="+str(runtime/"tailscaled.sock"),
                                           "status","--json", capture_output=True,timeout=5).stdout)
                def check(item):
                    address, config = item
                    try:
                        if allowed(status, config, broker):
                            return address, config["GUEST_IP"]
                    except Exception as error:
                        print(f"route {address} unavailable ({type(error).__name__})",file=sys.stderr)
                    return None
                live = list(filter(None, pool.map(check, routes.items())))
                rules = "flush set inet tern6 clients\nflush set inet tern6 guests\n"
                for address, target in live:
                    rules += f"add element inet tern6 clients {{ {address} timeout 30s }}\n"
                    rules += f"add element inet tern6 guests {{ {target} timeout 30s }}\n"
                nft(rules)
                time.sleep(5)
        raise RuntimeError("shared UDP listener exited")
    finally:
        if server.poll() is None:
            server.terminate()
            server.wait(timeout=5)


if __name__ == "__main__":
    main(sys.argv[1])
