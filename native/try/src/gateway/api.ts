// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The machine API a tab worker serves over the tunnel (PROTOCOL.md, What the
// tab serves): the HTTP endpoints of js/workerd/worker.js and sandbox.js for
// one machine. Every request must carry the registration's bearer token
// (401 otherwise). GET /v1/ssh-node (the node and its one owner key), POST
// /v1/ssh-node (the node id), GET /v1/ssh-node/resources (this tab's CPUs,
// memory and disk), PUT and GET /v1/ssh-machines/{owner} (claim: the
// instance id; status), GET /v1/machines/{id} (status) and /logs (the
// console buffer, machine.ts), POST .../{start|stop|restart} (no-ops: the
// tab is the lifecycle), POST .../herder (501), GET /v1/events?monitor={id}
// (monitor.ts). The WebSocket paths are sockets.ts's.
import type { Machine } from "./machine.ts";
import { monitorStream } from "../monitoring/monitor.ts";
import { bodyText, type TunnelReply, type TunnelRequest } from "./tunnel.ts";

const JSON_H = { "content-type": "application/json" };

export const json = (status: number, v: unknown): TunnelReply => ({ status, headers: JSON_H, body: JSON.stringify(v) });

export const failure = (status: number, error: string): TunnelReply => json(status, { error });

/** The request carries the machine's bearer token. */
export function authorized(headers: Record<string, string>, token: string): boolean {
    const h = headers.authorization ?? "";
    return h.length === token.length + 7 && h.toLowerCase().startsWith("bearer ") && h.slice(7) === token;
}

/** The instance a path names is this machine. */
export const isMachine = (box: Machine, key: string): boolean => key === box.info.instance || key === box.info.node;

export async function handleRequest(box: Machine, req: TunnelRequest): Promise<TunnelReply> {
    if (!authorized(req.headers, box.info.token)) return failure(401, "worker authentication required");
    const url = new URL(req.path, "http://tab");
    const path = url.pathname;
    const { method } = req;
    const pinned = req.headers["x-unkernel-node"];
    if (pinned && pinned !== box.info.node) return failure(409, "worker identity changed");
    const usage = /^\/v1\/ssh-machines\/([a-f0-9]{64})$/.exec(path);
    if (path === "/v1/ssh-node/resources" && method === "GET") {
        const i = box.info;
        return json(200, {
            cpus: i.cpus,
            cpu_overcommit: false,
            memory_bytes: i.memoryMiB * 1048576,
            disk_bytes: i.diskBytes,
        });
    }
    if (path === "/v1/ssh-node" && method === "GET")
        return json(200, { id: box.info.node, keys: [box.info.owner], relocation: 0 });
    if ((path === "/v1/ssh-node" && method === "POST") || (usage && method === "PUT")) {
        let spec: unknown = null;
        try {
            spec = JSON.parse(bodyText(await req.body()));
        } catch {}
        if (!spec || typeof spec !== "object") return failure(400, "missing machine configuration");
        if (!usage) return json(200, box.info.node);
        if (usage[1] !== box.info.owner) return failure(429, "this tab serves one machine");
        return json(200, { id: box.info.instance });
    }
    if (usage && method === "GET") {
        if (usage[1] !== box.info.owner) return failure(404, "unknown owner");
        return json(200, box.status());
    }
    if (path === "/v1/events" && method === "GET") {
        const id = url.searchParams.get("monitor");
        if (!id || !isMachine(box, id)) return failure(404, "unknown instance");
        return {
            status: 200,
            headers: { "content-type": "text/event-stream", "cache-control": "no-store" },
            body: monitorStream(box, req.signal),
        };
    }
    const target = /^\/v1\/machines\/([a-f0-9]{32}|[a-f0-9]{64})(?:\/(herder|logs|start|stop|restart))?$/.exec(path);
    if (target) {
        const [, key, op] = target;
        if (!isMachine(box, key!)) return failure(404, "unknown instance");
        if (method === "GET" && !op) return json(200, box.status());
        if (method === "POST" && op === "herder")
            return {
                status: 501,
                headers: JSON_H,
                body: JSON.stringify({ error: "Herder is not available on a tab worker" }),
            };
        if (method === "POST" && op === "stop") return { status: 204 };
        if (method === "POST" && (op === "start" || op === "restart")) return json(200, { started: true });
        if (method === "GET" && op === "logs") {
            const l = await box.logs(
                url.searchParams.get("run"),
                url.searchParams.get("offset"),
                url.searchParams.has("follow"),
            );
            return {
                status: 200,
                headers: {
                    "content-type": "application/octet-stream",
                    "x-log-run": l.run,
                    "x-log-offset": String(l.offset),
                },
                body: l.bytes,
            };
        }
    }
    return failure(404, "unknown worker endpoint");
}
