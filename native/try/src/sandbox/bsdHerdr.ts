// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import type { KernelHandle } from "../../../../js/core/instance.ts";
import { spawnLoginPty } from "../../../../js/core/tty.ts";
import bridge from "../../../crates/ssh/src/herdr/bridge.pl?raw";
import type { TunnelSocket } from "../gateway/tunnel.ts";

async function login(vm: KernelHandle, lifetime: AbortSignal, sessionTimeout = 180000) {
    const signal = AbortSignal.any([lifetime, AbortSignal.timeout(sessionTimeout)]);
    const pty = await spawnLoginPty(vm.vsock!, { cols: 240, rows: 30, timeout: 180000, signal });

    const close = () => {
        void pty.close().catch(() => {});
    };

    signal.addEventListener("abort", close, { once: true });
    const reader = pty.output.getReader();
    let pending: Uint8Array = new Uint8Array();

    async function read() {
        const { value, done } = await reader.read();
        if (done) throw new Error("BSD Herdr terminal closed");
        const next = new Uint8Array(pending.length + value.length);
        next.set(pending);
        next.set(value, pending.length);
        pending = next;
    }

    async function until(pattern: RegExp) {
        for (;;) {
            const text = new TextDecoder("latin1").decode(pending);
            const match = pattern.exec(text);
            if (match) {
                pending = pending.subarray(match.index + match[0].length);
                return match[0];
            }
            if (pending.length > 65536) throw new Error("BSD login response exceeded limit");
            await read();
        }
    }

    try {
        signal.throwIfAborted();

        async function prompt() {
            for (;;) {
                const text = new TextDecoder().decode(pending).replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "");
                const match = /(?:login:|[$#%⇒])\s*$/.exec(text);
                if (match) {
                    pending = new Uint8Array();
                    return match[0];
                }
                if (pending.length > 65536) throw new Error("BSD login response exceeded limit");
                await read();
            }
        }
        if ((await prompt()).startsWith("login:")) {
            await pty.write("unkernel\r");
            await prompt();
        }
        return {
            pty,
            until,
            close,
            signal,
            buffer: {
                get bytes() {
                    return pending;
                },
                set bytes(v) {
                    pending = v;
                },
            },
            read,
        };
    } catch (error) {
        close();
        throw error;
    }
}

/** Run a maintenance script in a disposable guest using the base image's login. */
export async function runBsdMaintenance(vm: KernelHandle, script: string, signal: AbortSignal) {
    const {pty, until, close} = await login(vm, signal, 1200000);
    try {
        await pty.write("stty -echo; exec /bin/sh\r");
        await pty.write("sudo -n /bin/sh -c '" + script.replaceAll("'", "'\\''").replaceAll("\n", "\r") +
            "'; printf '\\036RESIZED=%s\\037' $?\r");
        const output = await until(/[\s\S]*?\x1eRESIZED=\d+\x1f/);
        if (!output.endsWith("\x1eRESIZED=0\x1f")) throw Error(output.replace(/[\x00-\x08\x0e-\x1f]/g, "").slice(-1200));
    } finally {
        close();
    }
}

export async function syncBsd(vm: KernelHandle) {
    const { pty, until, close } = await login(vm, AbortSignal.timeout(120000));
    try {
        await pty.write("sync && printf '\\036SYNCED\\037'\r");
        await until(/\x1eSYNCED\x1f/);
    } finally {
        close();
    }
}

/** A dedicated sampler PTY; closing the modal aborts any pending read. */
export async function bsdSampler(vm: KernelHandle, lifetime: AbortSignal, script: string) {
    const { pty, until, close, signal } = await login(vm, lifetime);
    try {
        await pty.write("stty -echo; printf '\\036MONSHELL\\037'; exec /bin/sh\r");
        await until(/\x1eMONSHELL\x1f/);
        await pty.write("exec /bin/sh -c '" + script.replaceAll("'", "'\\''").replaceAll("\n", "\r") + "'\r");
        await until(/UKMON_READY\r*\n/);
        signal.removeEventListener("abort", close);
        lifetime.addEventListener("abort", close, { once: true });
        lifetime.throwIfAborted();
        return async () => {
            await pty.write("sample\r");
            const result = await until(/UKMON_BEGIN\r*\n[\s\S]*?UKMON_END\r*\n/);
            return result.trim().split(/\r*\n/).slice(1, -1);
        };
    } catch (error) {
        close();
        throw error;
    }
}

async function prepare(vm: KernelHandle, op: string, session: string | null, lifetime: AbortSignal) {
    const { pty, until, close, signal, buffer, read } = await login(vm, lifetime);
    try {
        // op and session have been validated by the route before reaching the shell.
        await pty.write(
            `exec /bin/sh -c 'stty raw -echo || exit 1; printf "\\036HC_BOOT\\037"; exec perl - ${op} ${session ?? ""}'\r`,
        );
        await until(/\x1eHC_BOOT\x1f/);
        await pty.write(bridge);
        await until(/\x1eHC_READY\x1f/);
        signal.removeEventListener("abort", close);
        lifetime.addEventListener("abort", close, { once: true });
        return {
            pty,
            close,
            async output(sock: TunnelSocket) {
                for (;;) {
                    while (buffer.bytes.length < 5) await read();
                    const header = new DataView(buffer.bytes.buffer, buffer.bytes.byteOffset, buffer.bytes.length);
                    const type = buffer.bytes[0],
                        n = header.getUint32(1);
                    if (n > 16384 || type === undefined || type > 2 || (type === 2 && n !== 4))
                        throw new Error("Invalid BSD Herdr frame");
                    while (buffer.bytes.length < n + 5) await read();
                    if (type === 2) {
                        sock.send(
                            "exit:" + new DataView(buffer.bytes.buffer, buffer.bytes.byteOffset + 5, 4).getUint32(0),
                        );
                        return;
                    }
                    const frame = buffer.bytes.slice(4, n + 5);
                    frame[0] = type;
                    sock.send(frame);
                    buffer.bytes = buffer.bytes.subarray(n + 5);
                }
            },
        };
    } catch (error) {
        close();
        throw error;
    }
}

// hc allows 20 seconds for the first reply. Start the guest's default bridge
// while it boots, so an arriving client can use an already logged-in PTY.
const lifetimes = new WeakMap<KernelHandle, AbortSignal>();
const waiting = new WeakMap<KernelHandle, ReturnType<typeof prepare>[]>();

export function warmHerdr(vm: KernelHandle, lifetime: AbortSignal) {
    if (lifetime.aborted) return;
    lifetimes.set(vm, lifetime);
    let pool = waiting.get(vm);
    if (!pool) {
        pool = [];
        waiting.set(vm, pool);
    }
    // Adding a host and immediately executing a command opens two SSH channels.
    while (pool.length < 2) {
        const opening = prepare(vm, "connect", null, lifetime);
        pool.push(opening);
        void opening.catch(() => {
            const i = pool.indexOf(opening);
            if (i >= 0) pool.splice(i, 1);
        });
    }
    return Promise.all(pool);
}

export function openBsdHerdr(
    sock: TunnelSocket,
    kernel: Promise<KernelHandle>,
    op: string,
    session: string | null,
): null {
    const ready = kernel.then(async (vm) => {
        sock.signal.throwIfAborted();
        const existing = op === "connect" && (session === null || session === "default") && waiting.get(vm)?.shift();
        if (!existing) return prepare(vm, op, session, sock.signal);
        const lifetime = lifetimes.get(vm);
        if (lifetime) warmHerdr(vm, lifetime);
        const connection = await existing;
        sock.signal.addEventListener("abort", connection.close, { once: true });
        if (sock.signal.aborted) connection.close();
        return connection;
    });
    let writing = Promise.resolve(),
        queued = 0,
        eof = false;
    sock.onMessage = (data) => {
        if (eof || (typeof data === "string" && data !== "eof")) {
            sock.close(1008, "invalid Herdr input");
            return;
        }
        const bytes = typeof data === "string" ? new Uint8Array() : data;
        eof = typeof data === "string";
        if ((queued += bytes.length + 4) > 1048576) {
            sock.close(1009, "guest input buffer full");
            return;
        }
        writing = writing
            .then(async () => {
                const { pty } = await ready;
                for (let offset = 0; offset < bytes.length || offset === 0; offset += 65536) {
                    const chunk = bytes.subarray(offset, offset + 65536);
                    const frame = new Uint8Array(4 + chunk.length);
                    new DataView(frame.buffer).setUint32(0, chunk.length);
                    frame.set(chunk, 4);
                    await pty.write(frame);
                }
            })
            .catch(() => sock.close(1011, "guest input closed"))
            .finally(() => {
                queued -= bytes.length + 4;
            });
    };
    void ready
        .then(async (connection) => {
            try {
                await connection.output(sock);
            } finally {
                connection.close();
            }
        })
        .catch(() => {
            if (!sock.signal.aborted) sock.send("exit:1");
        })
        .finally(() => sock.close(1000));
    return null;
}
