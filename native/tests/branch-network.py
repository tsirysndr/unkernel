# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Exercise a four-CPU NetBSD live branch with an established TCP connection."""
from pathlib import Path
from socketserver import StreamRequestHandler, ThreadingTCPServer
from tempfile import TemporaryDirectory
from threading import Thread
from api import Server


class Echo(StreamRequestHandler):
    def handle(self):
        for line in self.rfile:
            self.wfile.write(b"echo:" + line)
            self.wfile.flush()
            if line == b"fresh\n":
                return


def check(api, port):
    def send(machine, command):
        api.call("POST", machine + "/stdin", command.encode() + b"\n")

    def expect(machine, value):
        api.wait(machine + "/logs", lambda data: value in data, timeout=180)

    parent = "/" + api.call("POST", body={"args": [
        "--branchable", "--cpus=4", "--os=netbsd"
    ]}, status=201)["id"]
    api.call("POST", parent + "/start")
    expect(parent, b"login:")
    send(parent, "root")
    expect(parent, b"netbsd#")
    send(parent, "until ping -nc 1 10.0.2.2 >/dev/null 2>&1; do sleep 1; done")
    send(parent, "mkfifo /tmp/input; exec 3<>/tmp/input")
    send(parent, f"(nc 10.0.2.2 {port} </tmp/input; echo STREAM_'CLOSED') &")
    send(parent, "echo before >&3")
    expect(parent, b"echo:before")
    established = f"netstat -an -f inet | grep -q '10[.]0[.]2[.]2[.]{port} .*ESTABLISHED'"
    send(parent, f"{established} && echo SOCKET_'OPEN'")
    expect(parent, b"SOCKET_OPEN")
    child = "/" + api.call("POST", parent + "/branch", status=201, timeout=180)["id"]
    api.call("POST", child + "/start")
    # The socket must already be gone before the child writes to it.
    send(child, f"if ! {established}; then echo SOCKET_'GONE'; fi")
    expect(child, b"SOCKET_GONE")
    # NetBSD nc also polls the FIFO. Wake that input so it can exit.
    send(child, "echo child >&3")
    expect(child, b"STREAM_CLOSED")
    send(parent, "echo after >&3")
    expect(parent, b"echo:after")
    send(child, f"echo fresh | nc 10.0.2.2 {port}")
    expect(child, b"echo:fresh")
    send(child, "ping -nc 1 10.0.2.2 && sysctl hw.ncpu")
    expect(child, b"hw.ncpu = 4")


if __name__ == "__main__":
    with ThreadingTCPServer(("127.0.0.1", 0), Echo) as host, TemporaryDirectory() as temp:
        host.daemon_threads = True
        Thread(target=host.serve_forever, daemon=True).start()
        api = Server(Path(temp) / "machines.db")
        try:
            check(api, host.server_address[1])
        finally:
            api.close()
            host.shutdown()
    print("NetBSD: child reset inherited TCP, parent kept its socket, child opened a new connection")
