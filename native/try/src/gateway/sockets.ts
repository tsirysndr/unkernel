// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The WebSockets a tab worker serves over the tunnel (PROTOCOL.md), as
// js/workerd/dashboard.js guestSocket(), rex.js and herdr.js serve them,
// against the kernel handle (machine.ts ready(): the upgrade completes at
// once, the guest service is waited for):
// - /v1/machines/{id}/terminals?rows&cols: the default user's login shell on
//   a pty (vm.spawn()). Binary frames are its input and output; a text frame
//   {rows, cols} resizes; ?mode=sdk adds {type:"ready"} and the end as JSON.
// - /tcp/{port}: a raw stream to the guest's port (vm.connect()): "ready",
//   binary both ways, "eof" half-closes either way.
// - /rex/{status|dial}: `rex --timeout 120s __internal autostart-status |
//   dial-stdio` on pipes: "ready", stdout binary, "stderr:" text, "exit:N".
// - /herdr?op=connect|version|platform|locate[&session=]: herdr-core on
//   pipes: frames prefixed with 0 (stdout) or 1 (stderr), "exit:N".
// Every open must carry the bearer token (401), else a bad path is 400 or
// 404. Guest input is queued in order and capped at 1 MiB.
import type { GuestSocket, KernelHandle, Pty, Subprocess } from "../../../../js/core/index.ts";
import { spawnLoginPty, connectRex } from "../../../../js/core/tty.ts";
import { openBsdHerdr } from "../sandbox/bsdHerdr.ts";
import { authorized, failure, isMachine } from "./api.ts";
import type { Machine } from "./machine.ts";
import type { TunnelReply, TunnelSocket } from "./tunnel.ts";

const encoder = new TextEncoder();
const decoder = new TextDecoder();
const QUEUE_MAX = 1 << 20;

const size = (v: string | null, fallback: number) => Math.min(1000, Math.max(1, Number(v) || fallback));

const errText = (e: unknown) => String((e as Error)?.message ?? e).slice(0, 512);

/** Guest input in order, bounded; `write` runs once the session is up. */
function inputQueue(
    sock: TunnelSocket,
    write: (data: Uint8Array | string) => Promise<void>,
    onFull: () => void,
): (data: Uint8Array | string) => void {
    let pending = Promise.resolve(),
        queued = 0;
    return (data) => {
        const n = typeof data === "string" ? data.length * 2 : data.byteLength;
        if (queued + n > QUEUE_MAX) {
            onFull();
            return;
        }
        queued += n;
        pending = pending
            .then(() => write(data))
            .catch(() => sock.close(1011, "guest input closed"))
            .finally(() => {
                queued -= n;
            });
    };
}

/** Pipe `readable` to the socket as binary frames (or through `frame`). */
const pump = (readable: ReadableStream<Uint8Array>, send: (b: Uint8Array) => void) =>
    readable.pipeTo(new WritableStream({ write: (b) => send(b) }));

export function handleOpen(box: Machine, sock: TunnelSocket): TunnelReply | null {
    if (!authorized(sock.headers, box.info.token)) return failure(401, "worker authentication required");
    const url = new URL(sock.path, "http://tab");
    const m = /^\/v1\/machines\/([a-f0-9]{32}|[a-f0-9]{64})\/(terminals|herdr|tcp\/(\d{1,5})|rex\/(status|dial))$/.exec(
        url.pathname,
    );
    if (!m) return failure(404, "unknown worker endpoint");
    if (!isMachine(box, m[1]!)) return failure(404, "unknown instance");
    const op = m[2]!;
    if (op === "terminals") return terminal(box, sock, url);
    if (op === "herdr") return herdr(box, sock, url);
    if (op.startsWith("tcp/")) {
        const port = Number(m[3]);
        if (!port || port > 65535) return failure(400, "invalid port");
        return tcp(box, sock, port);
    }
    if (box.info.system === "freebsd") return tcp(box, sock, 0, m[4] === "dial");
    if (box.info.system) return failure(404, "Rex Server is unavailable for this OS");
    return rex(box, sock, m[4] === "dial");
}

/** The kernel handle, or a rejection once the gateway's side closed (nothing waits forever). */
function readyOr(box: Machine, sock: TunnelSocket): Promise<KernelHandle> {
    return new Promise((resolve, reject) => {
        const onAbort = () => reject(new Error("connection closed"));

        if (sock.signal.aborted) return onAbort();
        sock.signal.addEventListener("abort", onAbort, { once: true });
        void box.ready().then((vm) => {
            sock.signal.removeEventListener("abort", onAbort);
            resolve(vm);
        });
    });
}

function terminal(box: Machine, sock: TunnelSocket, url: URL): null {
    const sdk = url.searchParams.get("mode") === "sdk";
    const cols = size(url.searchParams.get("cols"), 80),
        rows = size(url.searchParams.get("rows"), 24);
    let session: Pty | undefined;
    const opening = (async () => {
        const vm = await readyOr(box, sock);
        const options = { cols, rows, timeout: 120000, signal: sock.signal };
        session = box.info.system ? await spawnLoginPty(vm.vsock!, options) : await vm.spawn(undefined, [], options);
        if (sock.signal.aborted) {
            await session.close().catch(() => {});
            throw new Error("connection closed");
        }
        if (sdk) sock.send(JSON.stringify({ type: "ready" }));
        return session;
    })();
    opening.catch(() => {});
    sock.onMessage = inputQueue(
        sock,
        async (data) => {
            const s = await opening;
            if (typeof data !== "string") return s.write(data);
            let r: { cols?: unknown; rows?: unknown } = {};
            try {
                r = JSON.parse(data) as typeof r;
            } catch {}
            if (Number.isInteger(r.cols) && Number.isInteger(r.rows))
                s.resize(size(String(r.cols), 80), size(String(r.rows), 24));
        },
        () => sock.close(1009, "guest input buffer full"),
    );
    sock.onClose = () => {
        void session?.close().catch(() => {});
    };
    void (async () => {
        try {
            const s = await opening;
            await pump(s.output, (b) => sock.send(b));
            if (sdk) sock.send(JSON.stringify(await s.ended));
            sock.close(1000);
        } catch (e) {
            if (sock.signal.aborted) return;
            sock.send(errText(e));
            sock.close(1011, "guest connection unavailable");
        } finally {
            void session?.close().catch(() => {});
        }
    })();
    return null;
}

function tcp(box: Machine, sock: TunnelSocket, port: number, rexDial?: boolean): null {
    let conn: GuestSocket | undefined, writer: WritableStreamDefaultWriter<Uint8Array> | undefined;
    const opening = (async () => {
        const vm = await readyOr(box, sock);
        conn =
            rexDial !== undefined
                ? await connectRex(vm.vsock!, rexDial, { timeout: 120000, signal: sock.signal })
                : await vm.connect(port, { timeout: 10000, signal: sock.signal });
        if (sock.signal.aborted) {
            await conn.close().catch(() => {});
            throw new Error("connection closed");
        }
        writer = conn.writable.getWriter();
        sock.send("ready");
        return conn;
    })();
    opening.catch(() => {});
    sock.onMessage = inputQueue(
        sock,
        async (data) => {
            await opening;
            if (typeof data !== "string") await writer!.write(data);
            else if (data === "eof") await writer!.close();
        },
        () => sock.close(1009, "guest input buffer full"),
    );
    sock.onClose = () => {
        void conn?.close().catch(() => {});
    };
    void (async () => {
        try {
            const c = await opening;
            let received = false;
            await pump(c.readable, (b) => {
                received ||= b.length > 0;
                sock.send(b);
            });
            sock.send(rexDial === undefined ? "eof" : rexDial || received ? "exit:0" : "exit:1");
            if (rexDial !== undefined) sock.close(1000);
        } catch (e) {
            if (sock.signal.aborted) return;
            sock.send(errText(e));
            sock.close(1011, "guest connection unavailable");
        }
    })();
    return null;
}

/** A program on pipes once the kernel runs; its stdin is the socket's binary frames, "eof" closes it. */
function piped(box: Machine, sock: TunnelSocket, start: (vm: KernelHandle) => Promise<Subprocess>) {
    let child: Subprocess | undefined, stdin: WritableStreamDefaultWriter<Uint8Array | string> | undefined;
    const opening = (async () => {
        const vm = await readyOr(box, sock);
        child = await start(vm);
        if (sock.signal.aborted) {
            await child.close().catch(() => {});
            throw new Error("connection closed");
        }
        stdin = child.stdin.getWriter();
        return child;
    })();
    opening.catch(() => {});
    sock.onClose = () => {
        void child?.close().catch(() => {});
    };
    const input = inputQueue(
        sock,
        async (data) => {
            await opening;
            if (typeof data !== "string") await stdin!.write(data);
            else if (data === "eof") await stdin!.close();
        },
        () => sock.close(1009, "guest input buffer full"),
    );
    return { opening, input, closeChild: () => child?.close().catch(() => {}) };
}

function rex(box: Machine, sock: TunnelSocket, dial: boolean): null {
    const p = piped(box, sock, (vm) =>
        vm.spawn("/usr/local/bin/rex", ["--timeout", "120s", "__internal", dial ? "dial-stdio" : "autostart-status"], {
            pty: false,
            timeout: 120000,
            signal: sock.signal,
        }),
    );
    sock.onMessage = p.input;
    void (async () => {
        try {
            const child = await p.opening;
            sock.send("ready");
            await Promise.all([
                pump(child.stdout, (b) => sock.send(b)),
                pump(child.stderr, (b) => sock.send(`stderr:${decoder.decode(b)}`)),
            ]);
            const end = await child.ended;
            sock.send(`exit:${end.type === "exit" ? end.code : 1}`);
        } catch (e) {
            if (!sock.signal.aborted) sock.send(errText(e));
        } finally {
            sock.close(1000);
            void p.closeChild();
        }
    })();
    return null;
}

const HERDR = "/usr/local/bin/herdr-core";
/** Where herdr-core is: the system's, else the user's own install (js/workerd/herdr.js). */
const LOCATE = [
    'if [ -x "$1" ]; then printf "%s" "$1"; exit; fi',
    "p=$HOME/.local/bin/herdr-core",
    'if [ -x "$p" ]; then printf "%s" "$p"; else exit 127; fi',
].join("\n");

function herdr(box: Machine, sock: TunnelSocket, url: URL): TunnelReply | null {
    const op = url.searchParams.get("op");
    const session = url.searchParams.get("session");
    if (session !== null && (op !== "connect" || !/^[a-z0-9][a-z0-9_.-]{0,31}$/.test(session))) return { status: 400 };
    let command = HERDR,
        args: string[];
    switch (op) {
        case "connect":
            args = session === null ? ["connect"] : ["connect", "--session", session];
            break;
        case "version":
            args = ["--version"];
            break;
        case "platform":
            command = "uname";
            args = ["-sm"];
            break;
        case "locate":
            args = [];
            break;
        default:
            return { status: 400 };
    }
    if (box.info.system) return openBsdHerdr(sock, readyOr(box, sock), op!, session);

    const frame = (stream: 0 | 1, bytes: Uint8Array) => {
        const f = new Uint8Array(bytes.length + 1);
        f[0] = stream;
        f.set(bytes, 1);
        sock.send(f);
    };

    const p = piped(box, sock, async (vm) => {
        if (op !== "platform") {
            const found = await vm.exec("/bin/sh", ["-c", LOCATE, "herdr-locate", HERDR], {
                timeout: 120000,
                signal: sock.signal,
                maxBuffer: 65536,
            });
            if (found.exitCode === 0 && found.stdout) command = found.stdout;
        }
        if (op === "locate") {
            args = ["-c", 'if [ -x "$1" ]; then printf "%s\\n" "$1"; else exit 127; fi', "herdr-locate", command];
            command = "/bin/sh";
        }
        return vm.spawn(command, args, { pty: false, timeout: 120000, signal: sock.signal });
    });
    let eof = false;
    sock.onMessage = (data) => {
        if (eof || (typeof data === "string" && data !== "eof")) {
            sock.close(1008, "invalid Herdr input");
            return;
        }
        if (data === "eof") eof = true;
        p.input(data);
    };
    void (async () => {
        try {
            const child = await p.opening;
            await Promise.all([pump(child.stdout, (b) => frame(0, b)), pump(child.stderr, (b) => frame(1, b))]);
            const end = await child.ended;
            sock.send(`exit:${end.type === "exit" ? end.code : end.type === "signal" ? 128 + end.signal : 1}`);
            sock.close(1000);
        } catch (e) {
            if (sock.signal.aborted) return;
            const err = e as { code?: string; message?: string };
            const missing = err.code === "EREMOTE" && /ENOENT/.test(err.message ?? "");
            frame(
                1,
                encoder.encode(
                    missing ? "herdr-core is not installed here\n" : "unkernel: Herdr guest process unavailable\n",
                ),
            );
            sock.send(`exit:${missing ? 127 : 1}`);
            sock.close(1000);
        } finally {
            void p.closeChild();
        }
    })();
    return null;
}
