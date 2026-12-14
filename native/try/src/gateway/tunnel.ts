// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The tab side of the tunnel mux (native/examples/try/PROTOCOL.md, Tunnel):
// one WebSocket to the gateway, over which the gateway sends HTTP requests
// and opens WebSockets, each a stream with an id the gateway chooses (odd
// for requests, even for WebSockets, never reused). Control frames are JSON
// text; payload frames are binary with a 4-byte big-endian stream id in
// front. The gateway pings every 30 s and three missed pongs close the
// tunnel; a tunnel without a ping for PING_TIMEOUT_MS is taken as dead
// here too. The handlers (api.ts, sockets.ts) see a TunnelRequest (its body
// once `end` came) and answer with a TunnelReply whose body may stream
// (the monitor's event stream, the log's follow), or a TunnelSocket (send,
// close, onMessage, onClose). A closed tunnel is reopened with backoff
// (RECONNECT_MS); the owner (session.ts) decides when a slot is given up
// (onState's `refused`: the socket closed before it ever opened, as a
// gateway refusing the ticket does).

export type TunnelState = "connecting" | "online" | "offline";

/** An HTTP request the gateway forwards. */
export interface TunnelRequest {
    method: string;
    /** Path and query, as the gateway got them (/v1/...). */
    path: string;
    /** Header names in lower case. */
    headers: Record<string, string>;
    /** The body, once the gateway's `end` came (empty without one). */
    body(): Promise<Uint8Array>;
    /** The gateway aborted the stream, or the tunnel closed. */
    signal: AbortSignal;
}

export interface TunnelReply {
    status: number;
    headers?: Record<string, string>;
    /** Bytes, text (UTF-8), a stream (sent as it comes, cancelled on abort), or nothing. */
    body?: Uint8Array | string | ReadableStream<Uint8Array> | null;
}

/** A WebSocket the gateway opened through the tunnel. */
export interface TunnelSocket {
    readonly id: number;
    readonly path: string;
    readonly headers: Record<string, string>;
    /** The gateway's side closed, or the tunnel did. */
    readonly signal: AbortSignal;
    readonly closed: boolean;
    /** A binary frame (bytes) or a text frame (a string). */
    send(data: Uint8Array | string): void;
    close(code?: number, reason?: string): void;
    onMessage: ((data: Uint8Array | string) => void) | null;
    onClose: ((code: number, reason: string) => void) | null;
}

export interface TunnelHandlers {
    request(req: TunnelRequest): Promise<TunnelReply>;
    /** Refuse with a reply (a non-101 status), or take the socket (null: `opened` is sent at once). */
    open(sock: TunnelSocket): TunnelReply | null;
}

export interface TunnelOptions {
    onState?: (state: TunnelState, detail: { refused: boolean; attempt: number }) => void;
    log?: (msg: string) => void;
}

/** Payload frames are sent in pieces of at most this many bytes. */
const CHUNK = 65536;
/** While this much is buffered on the socket, a streaming body waits. */
const HIGH_WATER = 1 << 20;
/** No ping from the gateway for this long: the tunnel is dead. */
const PING_TIMEOUT_MS = 95_000;
/** The reconnect waits, the last repeated. */
const RECONNECT_MS = [1000, 2000, 4000, 8000, 15000];
/** A socket closed within this long of connecting, without opening, counts as refused. */
const REFUSED_MS = 5000;

const encoder = new TextEncoder();
const decoder = new TextDecoder();

interface Control {
    type: string;
    id?: number;
    method?: string;
    path?: string;
    headers?: Record<string, string>;
    status?: number;
    data?: string;
    code?: number;
    reason?: string;
}

interface HttpStream {
    kind: "http";
    chunks: Uint8Array[];
    end: (b: Uint8Array) => void;
    abort: AbortController;
}

interface WsStream {
    kind: "ws";
    sock: SocketImpl;
}

const lower = (h: Record<string, unknown> | undefined): Record<string, string> => {
    const out: Record<string, string> = {};
    for (const [k, v] of Object.entries(h ?? {})) if (typeof v === "string") out[k.toLowerCase()] = v;
    return out;
};

export class Tunnel {
    readonly url: string;
    #handlers: TunnelHandlers;
    #opts: TunnelOptions;
    #ws: WebSocket | null = null;
    #streams = new Map<number, HttpStream | WsStream>();
    #state: TunnelState = "offline";
    #stopped = false;
    #attempt = 0;
    #timer: ReturnType<typeof setTimeout> | undefined;
    #pingTimer: ReturnType<typeof setTimeout> | undefined;

    constructor(url: string, handlers: TunnelHandlers, opts: TunnelOptions = {}) {
        this.url = url;
        this.#handlers = handlers;
        this.#opts = opts;
    }

    get state(): TunnelState {
        return this.#state;
    }

    start(): void {
        this.#stopped = false;
        this.#connect();
    }

    /** Close the tunnel for good; a normal tab close lets the gateway release its slot. */
    stop(code = 1000, reason = "tab closing"): void {
        this.#stopped = true;
        clearTimeout(this.#timer);
        clearTimeout(this.#pingTimer);
        const ws = this.#ws;
        this.#ws = null;
        this.#dropStreams();
        try {
            ws?.close(code, reason);
        } catch {}
        this.#setState("offline", false);
    }

    #setState(s: TunnelState, refused: boolean): void {
        if (this.#state === s && s !== "offline") return;
        this.#state = s;
        this.#opts.onState?.(s, { refused, attempt: this.#attempt });
    }

    #connect(): void {
        if (this.#stopped) return;
        this.#setState("connecting", false);
        const since = Date.now();
        let opened = false;
        let ws: WebSocket;
        try {
            ws = new WebSocket(this.url);
        } catch (e) {
            this.#opts.log?.(`[try] tunnel: ${(e as Error).message}`);
            this.#retry(true);
            return;
        }
        ws.binaryType = "arraybuffer";
        this.#ws = ws;
        ws.onopen = () => {
            if (this.#ws !== ws) return;
            opened = true;
            this.#attempt = 0;
            this.#armPing();
            this.#setState("online", false);
        };
        ws.onmessage = (e) => {
            if (this.#ws === ws) this.#onMessage(e.data as string | ArrayBuffer);
        };
        ws.onclose = (e) => {
            if (this.#ws !== ws) return;
            this.#ws = null;
            clearTimeout(this.#pingTimer);
            this.#dropStreams();
            this.#opts.log?.(`[try] tunnel closed (${e.code}${e.reason ? ` ${e.reason}` : ""})`);
            this.#retry(!opened && Date.now() - since < REFUSED_MS);
        };
        ws.onerror = () => {
            /* onclose follows */
        };
    }

    #retry(refused: boolean): void {
        if (this.#stopped) return;
        this.#setState("offline", refused);
        const wait = RECONNECT_MS[Math.min(this.#attempt, RECONNECT_MS.length - 1)]!;
        this.#attempt++;
        clearTimeout(this.#timer);
        this.#timer = setTimeout(() => this.#connect(), wait);
    }

    #armPing(): void {
        clearTimeout(this.#pingTimer);
        this.#pingTimer = setTimeout(() => {
            this.#opts.log?.("[try] tunnel: no ping from the gateway; reconnecting");
            const ws = this.#ws;
            this.#ws = null;
            this.#dropStreams();
            try {
                ws?.close(4000, "ping timeout");
            } catch {}
            this.#retry(false);
        }, PING_TIMEOUT_MS);
    }

    #dropStreams(): void {
        for (const s of this.#streams.values()) {
            if (s.kind === "http") s.abort.abort(new Error("tunnel closed"));
            else s.sock.gone(1006, "tunnel closed");
        }
        this.#streams.clear();
    }

    // ---- frames ----

    #sendControl(c: Control): void {
        const ws = this.#ws;
        if (!ws || ws.readyState !== WebSocket.OPEN) return;
        ws.send(JSON.stringify(c));
    }

    #sendPayload(id: number, data: Uint8Array): void {
        const ws = this.#ws;
        if (!ws || ws.readyState !== WebSocket.OPEN) return;
        for (let off = 0; off < data.length || off === 0; off += CHUNK) {
            const part = data.subarray(off, Math.min(data.length, off + CHUNK));
            const frame = new Uint8Array(4 + part.length);
            new DataView(frame.buffer).setUint32(0, id);
            frame.set(part, 4);
            ws.send(frame);
            if (data.length === 0) break;
        }
    }

    /** Wait while the socket has too much buffered (a streaming body). */
    async #drain(signal: AbortSignal): Promise<void> {
        while (this.#ws && this.#ws.bufferedAmount > HIGH_WATER && !signal.aborted)
            await new Promise((r) => setTimeout(r, 20));
    }

    #onMessage(data: string | ArrayBuffer): void {
        if (typeof data !== "string") {
            const bytes = new Uint8Array(data);
            if (bytes.length < 4) return;
            const id = new DataView(bytes.buffer, bytes.byteOffset).getUint32(0);
            const s = this.#streams.get(id);
            const payload = bytes.subarray(4);
            if (!s) return;
            if (s.kind === "http") s.chunks.push(payload);
            else s.sock.deliver(payload);
            return;
        }
        let c: Control;
        try {
            c = JSON.parse(data) as Control;
        } catch {
            return;
        }
        switch (c.type) {
            case "ping":
                this.#armPing();
                this.#sendControl({ type: "pong" });
                return;
            case "pong":
                return;
            case "request":
                if (typeof c.id === "number") this.#onRequest(c.id, c);
                return;
            case "end": {
                const s = typeof c.id === "number" ? this.#streams.get(c.id) : undefined;
                if (s?.kind === "http") s.end(concat(s.chunks));
                return;
            }
            case "abort": {
                const s = typeof c.id === "number" ? this.#streams.get(c.id) : undefined;
                if (!s) return;
                this.#streams.delete(c.id!);
                if (s.kind === "http") s.abort.abort(new Error("aborted by the gateway"));
                else s.sock.gone(1006, "aborted");
                return;
            }
            case "open":
                if (typeof c.id === "number") this.#onOpen(c.id, c);
                return;
            case "text": {
                const s = typeof c.id === "number" ? this.#streams.get(c.id) : undefined;
                if (s?.kind === "ws" && typeof c.data === "string") s.sock.deliver(c.data);
                return;
            }
            case "close": {
                const s = typeof c.id === "number" ? this.#streams.get(c.id) : undefined;
                if (s?.kind === "ws") {
                    this.#streams.delete(c.id!);
                    s.sock.gone(c.code ?? 1005, c.reason ?? "");
                }
                return;
            }
            default:
                return;
        }
    }

    // ---- HTTP ----

    #onRequest(id: number, c: Control): void {
        const abort = new AbortController();
        let end: (b: Uint8Array) => void = () => {};
        const body = new Promise<Uint8Array>((resolve) => {
            end = resolve;
        });
        abort.signal.addEventListener("abort", () => end(new Uint8Array()), { once: true });
        const stream: HttpStream = { kind: "http", chunks: [], end, abort };
        this.#streams.set(id, stream);
        const req: TunnelRequest = {
            method: String(c.method ?? "GET").toUpperCase(),
            path: String(c.path ?? "/"),
            headers: lower(c.headers),
            body: () => body,
            signal: abort.signal,
        };
        void this.#answer(id, stream, req);
    }

    async #answer(id: number, stream: HttpStream, req: TunnelRequest): Promise<void> {
        let reply: TunnelReply;
        try {
            reply = await this.#handlers.request(req);
        } catch (e) {
            this.#opts.log?.(`[try] ${req.method} ${req.path}: ${(e as Error)?.message ?? e}`);
            reply = {
                status: 500,
                headers: { "content-type": "application/json" },
                body: JSON.stringify({ error: "tab worker error" }),
            };
        }
        if (stream.abort.signal.aborted || this.#streams.get(id) !== stream) return;
        const body = reply.body;
        const headers = { ...(reply.headers ?? {}) };
        if (typeof body === "string" && !Object.keys(headers).some((k) => k.toLowerCase() === "content-type"))
            headers["content-type"] = "text/plain; charset=utf-8";
        this.#sendControl({ type: "response", id, status: reply.status, headers });
        try {
            if (body instanceof ReadableStream) {
                const reader = body.getReader();

                const cancel = () => {
                    void reader.cancel().catch(() => {});
                };

                stream.abort.signal.addEventListener("abort", cancel, { once: true });
                try {
                    for (;;) {
                        const { done, value } = await reader.read();
                        if (done || stream.abort.signal.aborted) break;
                        this.#sendPayload(id, value);
                        await this.#drain(stream.abort.signal);
                    }
                } finally {
                    stream.abort.signal.removeEventListener("abort", cancel);
                    cancel();
                }
            } else if (body) {
                this.#sendPayload(id, typeof body === "string" ? encoder.encode(body) : body);
            }
        } catch (e) {
            this.#opts.log?.(`[try] ${req.method} ${req.path}: body: ${(e as Error)?.message ?? e}`);
        }
        if (this.#streams.get(id) === stream) {
            this.#streams.delete(id);
            if (!stream.abort.signal.aborted) this.#sendControl({ type: "end", id });
        }
    }

    // ---- WebSockets ----

    #onOpen(id: number, c: Control): void {
        const sock = new SocketImpl(id, String(c.path ?? "/"), lower(c.headers), {
            send: (data) => {
                if (typeof data === "string") this.#sendControl({ type: "text", id, data });
                else this.#sendPayload(id, data);
            },
            close: (code, reason) => {
                if (this.#streams.get(id)?.kind === "ws") this.#streams.delete(id);
                this.#sendControl({ type: "close", id, code, reason });
            },
        });
        this.#streams.set(id, { kind: "ws", sock });
        let refuse: TunnelReply | null;
        try {
            refuse = this.#handlers.open(sock);
        } catch (e) {
            this.#opts.log?.(`[try] open ${sock.path}: ${(e as Error)?.message ?? e}`);
            refuse = { status: 500 };
        }
        if (refuse) {
            this.#streams.delete(id);
            sock.gone(1006, "refused");
            const body = refuse.body;
            this.#sendControl({ type: "response", id, status: refuse.status, headers: refuse.headers ?? {} });
            if (body && !(body instanceof ReadableStream))
                this.#sendPayload(id, typeof body === "string" ? encoder.encode(body) : body);
            this.#sendControl({ type: "end", id });
            return;
        }
        this.#sendControl({ type: "opened", id });
    }
}

/** How a socket reaches the tunnel's frames. */
interface SocketIo {
    send(data: Uint8Array | string): void;
    close(code: number, reason: string): void;
}

class SocketImpl implements TunnelSocket {
    readonly id: number;
    readonly path: string;
    readonly headers: Record<string, string>;
    readonly #abort = new AbortController();
    #closed = false;
    #io: SocketIo;
    onMessage: ((data: Uint8Array | string) => void) | null = null;
    onClose: ((code: number, reason: string) => void) | null = null;

    constructor(id: number, path: string, headers: Record<string, string>, io: SocketIo) {
        this.id = id;
        this.path = path;
        this.headers = headers;
        this.#io = io;
    }

    get signal(): AbortSignal {
        return this.#abort.signal;
    }

    get closed(): boolean {
        return this.#closed;
    }

    send(data: Uint8Array | string): void {
        if (this.#closed) return;
        this.#io.send(data);
    }

    close(code = 1000, reason = ""): void {
        if (this.#closed) return;
        this.#closed = true;
        this.#io.close(code, reason);
        this.#abort.abort(new Error(`closed (${code})`));
    }

    /** The gateway's side went (its close, an abort, the tunnel). */
    gone(code: number, reason: string): void {
        if (this.#closed) return;
        this.#closed = true;
        this.#abort.abort(new Error(`closed by the gateway (${code})`));
        try {
            this.onClose?.(code, reason);
        } catch {}
    }

    deliver(data: Uint8Array | string): void {
        if (this.#closed) return;
        try {
            this.onMessage?.(data);
        } catch {}
    }
}

function concat(chunks: Uint8Array[]): Uint8Array {
    if (chunks.length === 1) return chunks[0]!;
    let n = 0;
    for (const c of chunks) n += c.length;
    const out = new Uint8Array(n);
    let off = 0;
    for (const c of chunks) {
        out.set(c, off);
        off += c.length;
    }
    return out;
}

/** Text of a request body. */
export const bodyText = (b: Uint8Array): string => decoder.decode(b);
