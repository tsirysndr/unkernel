// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useId, useRef, useState } from "react";
import type { KernelHandle } from "../../../../js/core/index.ts";
import { try$, tryGuestReady } from "../gateway/session.ts";
import { finishServiceStart, followServiceLogs, stopFollowingLogs, tabService } from "./startup.ts";
import { FilterPicker } from "../app/FilterPicker.tsx";
import { services, unavailableServices } from "./catalog.ts";
import drizzlePreload from "./drizzle-preload.cjs?raw";
import managerScript from "./manage.sh?raw";
import studioManager from "./studio.sh?raw";
import garage from "./garage.sh?raw";
import seedSQLite from "./seed-sqlite.js?raw";
import demoSql from "./demo.sql?raw";
import databaseScript from "./studio-database.sh?raw";
import registerDrizzle from "./register-drizzle.js?raw";
import imageTags from "./image-tags.json";

const serviceNames = [...services.map(service => service.name), ...Object.keys(unavailableServices)].sort();
const manager = garage + "\n" + managerScript.replace("# STUDIO_MANAGER_SOURCE", () => studioManager).replace("# DRIZZLE_PRELOAD_SOURCE", () => drizzlePreload);

function terminalOutput(text: string) {
    document.dispatchEvent(new CustomEvent("try-terminal-notice", { detail: text }));
}

type ServiceState = "unknown" | "stopped" | "starting" | "running";
type ServiceReport = { key: string; state: ServiceState };

function stateFromOutput(output: string): ServiceState {
    const line = output.trimEnd().split("\n").pop()?.trim();
    if (line === "Running") return "running";
    if (line === "Started; waiting for listener" || line === "restarting") return "starting";
    if (line && /^(Stopped(?: \(exit \d+\))?|Docker offline|Not created|created|dead|exited)$/.test(line)) return "stopped";
    return "unknown";
}

type ServicesProps = { vm: KernelHandle | null; visible: boolean; close: () => void };
const databaseServices = ["PostgreSQL", "MySQL", "MariaDB"];

export function Services(props: ServicesProps) {
    const database = tabService && databaseServices.includes(tabService.name) ? tabService.name : "";
    const [active, setActive] = useState(database);
    const [visited, setVisited] = useState([database]);
    function switchPanel(name: string) {
        setVisited(previous => previous.includes(name) ? previous : [...previous, name]);
        setActive(name);
    }
    useEffect(() => {
        if (!database) return;
        const selectDatabase = () => setActive(database);
        document.addEventListener("try-service-action", selectDatabase);
        return () => document.removeEventListener("try-service-action", selectDatabase);
    }, [database]);
    return visited.map(name => <ServicePanel key={name} {...props} panel={name} switchPanel={switchPanel}
        visible={props.visible && active === name} />);
}

function ServicePanel({ vm, visible, close, panel, switchPanel }: ServicesProps & {
    panel: string; switchPanel: (name: string) => void;
}) {
    const headingId = useId();
    const dialog = useRef<HTMLDialogElement>(null);
    const provisionBundle = useRef(new URLSearchParams(location.search).get("services") === "clients");
    const frame = (window.frameElement as HTMLIFrameElement | null)?.dataset;
    const dedicated = tabService;
    const [selected, setSelected] = useState(
        panel || dedicated?.name || "PostgreSQL",
    );
    const [version, setVersion] = useState(panel && panel !== dedicated?.name ? services.find(s => s.name === panel)!.versions[0]! : dedicated ? frame!.serviceVersion! : "Debian package");
    const [connection, setConnection] = useState("");
    const [connectionLoaded, setConnectionLoaded] = useState(false);
    const [busy, setBusy] = useState<"status" | "action" | null>(null);
    const [output, setOutput] = useState("");
    const logPane = useRef<HTMLPreElement>(null);
    const [savedConnection, setSavedConnection] = useState("");
    const request = useRef(0);
    const probing = useRef(false);
    const activeAction = useRef<string | null>(null);
    const key = JSON.stringify([selected, version]);
    const [localReport, setLocalReport] = useState<ServiceReport>();
    const [childReport, setChildReport] = useState<ServiceReport>();
    const primary = dedicated?.name === selected;
    const inChild = !dedicated && childReport?.key === key;
    const state = inChild ? childReport.state : localReport?.key === key ? localReport.state : "unknown";
    const started = state === "running" || state === "starting";
    function reportState(state: ServiceState) {
        setLocalReport({ key, state });
        if (primary && frame) {
            frame.serviceReady = String(state === "running");
            frame.serviceState = state;
            window.top!.document.dispatchEvent(new Event("try-service-health"));
        }
    }
    const service = services.find((s) => s.name === selected);
    const unavailable = unavailableServices[selected];
    const studio = selected === "Prisma Studio" || selected === "Drizzle Gateway";
    const studioUrl = studio && service ? `http://localhost:${service.port}` : "";
    const quack = service?.server === "quack";
    const packageVersions = service?.image === "postgres" ? ["17", "18", "19"] : [];
    const postgresPackage = packageVersions.includes(version);
    const dockerTag = version.replace(/^docker:/, "");
    const presetTags = service?.versions.filter(tag => !packageVersions.includes(tag)) ?? [];
    const registryTags = service && !studio ? (imageTags as Record<string, string[]>)[service.image] ?? [] : [];
    const dockerTags = [...new Set([...presetTags, ...registryTags])];
    const native = service?.native && version === "Debian package" ? service.native : undefined;
    const container =
        "try-" +
        (service?.containerId ?? (service?.name || "").toLowerCase().replace(/[^a-z0-9]+/g, "-")) +
        "-" +
        dockerTag;
    const standaloneGateway = primary && selected === "Drizzle Gateway";
    const database = standaloneGateway ? services.find(s => s.name === "PostgreSQL")
        : studio && dedicated && databaseServices.includes(dedicated.name) ? dedicated : undefined;
    const dbVersion = standaloneGateway ? "Debian package" : frame?.serviceVersion ?? "";
    const dbSource = database?.native && (dbVersion === "Debian package" || database.image === "postgres" && ["17", "18", "19"].includes(dbVersion))
        ? "package" : `try-${database?.containerId ?? database?.name.toLowerCase()}-${dbVersion.replace(/^docker:/, "")}`;
    async function databaseCommand(action: "url" | "prepare") {
        const result = await vm!.exec("/bin/bash", ["-c", databaseScript, "database", database!.name, dbSource, action], { user: "root", input: action === "prepare" ? demoSql : undefined });
        if (result.exitCode !== 0) throw Error(`Could not prepare ${database!.name}. Check that the database service is running.`);
        return result.stdout.trim();
    }
    function choose(name: string) {
        const next = services.find((s) => s.name === name);
        setSelected(name);
        setConnection("");
        setSavedConnection("");
        setVersion(name === dedicated?.name ? frame!.serviceVersion! : next?.native ? "Debian package" : (next?.versions[0] ?? ""));
    }
    async function run(action: "start" | "restart" | "stop" | "install" | "status" | "logs", quiet = false) {
        if (!vm) {
            setOutput("Waiting for Debian to boot…");
            return;
        }
        if (activeAction.current) return;
        if (action !== "status") activeAction.current = action;
        const id = ++request.current;
        const kind = action === "install" ? "clients" : quack ? "duckdb-server" : postgresPackage ? "postgres-package" : native ? "native" : "container";
        const args = [action, kind, native?.init || container, String(service?.port ?? 0)];
        if (action !== "install" && service) {
            if (quack || postgresPackage) args.push(version);
            else if (native) args.push(native.pkg);
            else args.push(service.image + ":" + dockerTag, ...(service.env ?? []).flatMap(e => ["--env", e]), ...(service.extraPorts ?? []).flatMap(port => ["--extra-port", String(port)]), ...(service.args ?? []));
        }
        if (!quiet) {
            setBusy(action === "status" ? "status" : "action");
            if (action === "restart") {
                reportState("starting");
                setOutput("Restarting " + selected + "…");
            } else if (action === "install") setOutput("Checking preinstalled database clients…");
            else if (action === "start") {
                reportState("starting");
                setOutput("Waiting for the guest command channel…");
            }
            else setOutput("Checking…");
        }
        let bundled = false;
        const resumeLogs = primary && kind === "container" && action === "restart" && stopFollowingLogs();
        let following = false;
        try {
            await tryGuestReady(vm);
            if (id !== request.current) return;
            if (action === "start") {
                setOutput("");
                if (primary) {
                    terminalOutput("\r\nStarting " + selected + " · " + version + "\r\n");
                    if (studioUrl) terminalOutput("Connection URL after port forwarding: " + studioUrl + "\r\n");
                }
            }
            if (studio && action !== "install") {
                // Keep saved container databases on their original backend.
                const check = await vm.exec("/bin/sh", ["-c", `test -x /opt/unkernel-studios/bin/node || exit 1
case "$1" in
    try-prisma-*) test ! -d /home/user/.config/prisma-studio/tools ;;
    *) test ! -f /var/lib/unkernel-services/drizzle/ipv4.cjs ;;
esac`, "studio", container], { user: "root" });
                bundled = check.exitCode === 0;
                if (bundled) args[1] = "studio";
            }
            let targetUrl = connection;
            if (studio && (action === "start" || action === "restart")) {
                if (database) {
                    const automatic = await databaseCommand("url");
                    if (!targetUrl) targetUrl = automatic;
                    if (!standaloneGateway && targetUrl === automatic) {
                        setOutput("Preparing the " + database.name + " connection…");
                        await databaseCommand("prepare");
                    }
                }
                if (selected === "Prisma Studio" && targetUrl && targetUrl !== savedConnection) {
                    const url = new URL(targetUrl);
                    if (!["postgres:", "postgresql:", "mysql:", "file:"].includes(url.protocol) || /[\r\n]/.test(targetUrl))
                        throw Error("Enter a PostgreSQL, MySQL or SQLite URL.");
                    const save = await vm.exec("/bin/sh", ["-ec",
                        'umask 077; dir="$HOME/.config/prisma-studio"; mkdir -p "$dir"; temp=$(mktemp "$dir/url.XXXXXX"); cat >"$temp"; mv "$temp" "$dir/url"'],
                        { user: "user", input: targetUrl + "\n" });
                    if (save.exitCode !== 0) throw Error("Could not save the database connection.");
                    args[0] = action === "start" ? "apply-prisma-url" : action;
                    setSavedConnection(targetUrl);
                }
            }
            const startLocalPostgres = standaloneGateway && (action === "start" || action === "restart");
            // Stream database setup and launch output through the same shell.
            // Only the seeder consumes stdin. The Gateway retains its own argv.
            const script = startLocalPostgres ? `set -e -o pipefail
echo "Starting PostgreSQL for Drizzle Gateway…"
(set -- start native postgresql 5432 postgresql; ${manager}) </dev/null | sed -u '/^Running$/d'
(set -- PostgreSQL package prepare; ${databaseScript})
${manager}` : manager;
            const process = await vm.spawn("/bin/bash", ["-c", script, "services", ...args], {
                user: "root",
                pty: false,
            });
            const sendInput = async () => {
                const writer = process.stdin.getWriter();
                try {
                    if (startLocalPostgres) await writer.write(new TextEncoder().encode(demoSql));
                    await writer.close();
                } finally { writer.releaseLock(); }
            };
            let log = "";
            async function drain(stream: ReadableStream<Uint8Array>) {
                const reader = stream.getReader();
                const decoder = new TextDecoder();
                try {
                    for (;;) {
                        const { value, done } = await reader.read();
                        if (done) break;
                        let text = decoder.decode(value, { stream: true });
                        if (selected === "Drizzle Gateway" && (action === "start" || action === "restart"))
                            text = text.replace(/^Running$/gm, "Registering the database connection…");
                        if (primary && action === "start") {
                            const printable = text.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g, "");
                            terminalOutput(printable.replaceAll("\n", "\r\n"));
                        }
                        log = (log + text).slice(-4500);
                        if (!quiet && id === request.current) setOutput(log);
                    }
                } finally {
                    reader.releaseLock();
                }
            }
            await Promise.all([sendInput(), drain(process.stdout), drain(process.stderr)]);
            const end = await process.ended;
            if (end.type !== "exit" || end.code !== 0) throw new Error(log.trim() || "Guest command failed.");
            if (studio && (action === "start" || action === "restart")) {
                if (!database && primary) {
                    const runtime = selected === "Drizzle Gateway" ? "bun" : "node";
                    const program = bundled ? "/opt/unkernel-studios/bin/" + runtime : "/usr/bin/docker";
                    const seedArgs = bundled ? ["-e", seedSQLite, "/home/user/.config/prisma-studio"]
                        : ["exec", "-i", container, runtime, "-e", seedSQLite];
                    const seed = await vm.exec(program, seedArgs,
                        { user: bundled ? "user" : "root", input: demoSql });
                    if (seed.exitCode !== 0) throw Error("Could not create the SQLite demo tables: " + seed.stderr.trim());
                }
                if (selected === "Drizzle Gateway" && database) {
                    const registration = await vm.exec("/bin/bash", ["-ec",
                        bundled ? 'set -o pipefail; { cat /etc/drizzle-gateway.pass; cat; } | /opt/unkernel-studios/bin/bun -e "$2"' :
                        'set -o pipefail; { cat /etc/drizzle-gateway.pass; cat; } | /usr/bin/docker exec -i "$1" bun -e "$2"',
                        "register", container, registerDrizzle], { user: "root", input: JSON.stringify({
                            name: database.name, url: targetUrl,
                        }) });
                    if (registration.exitCode !== 0) throw Error("Could not connect through Drizzle Gateway. Check that the database is running and retry Start.");
                    log += "\nRunning";
                    if (id === request.current) setOutput(log);
                    if (primary) terminalOutput("PostgreSQL connection ready.\r\n");
                }
            }
            if (id === request.current && service && action !== "logs") reportState(stateFromOutput(log));
            if (primary && (action === "start" || resumeLogs) && kind === "container" && /(?:Running|Started; waiting for listener)\s*$/.test(log)) {
                followServiceLogs(vm, container, terminalOutput, bundled);
                following = true;
            }
        } catch (err) {
            if (id === request.current) {
                if (!quiet) setOutput(String(err));
                if (action !== "logs") reportState("unknown");
            }
            if (primary && action === "start") {
                terminalOutput("\r\nService startup failed. Open Services for details or to retry.\r\n");
            }
        } finally {
            if (action !== "status") activeAction.current = null;
            if (primary && action === "start" && !following) finishServiceStart();
            if (!quiet && id === request.current) setBusy(null);
        }
    }
    useEffect(() => {
        if (!visible || !dedicated || !vm || !studio) return;
        let active = true;
        void (async () => {
            await tryGuestReady(vm);
            const automatic = database ? await databaseCommand("url") : "";
            let saved = "";
            if (selected === "Prisma Studio") {
                const result = await vm.exec("/bin/sh", ["-c",
                    'p="$HOME/.config/prisma-studio/url"; if [ -f "$p" ]; then cat "$p"; fi'], { user: "user" });
                if (result.exitCode !== 0) throw Error("Could not read Prisma Studio’s saved connection.");
                saved = result.stdout.trimEnd();
            }
            if (active) {
                setConnectionLoaded(true);
                setSavedConnection(saved);
                const fallback = automatic || (selected === "Prisma Studio" ? "file:///studio/sandbox.db" : "");
                setConnection(current => current || (saved && !(database && saved === "file:///studio/sandbox.db") ? saved : fallback));
            }
        })().catch(error => { if (active) setOutput(String(error)); });
        return () => { active = false; };
    }, [vm, dedicated, database, dbSource, selected, visible, studio]);
    useEffect(() => {
        if (busy === "action" && logPane.current) logPane.current.scrollTop = logPane.current.scrollHeight;
    }, [output, busy, visible]);
    useEffect(() => () => { if (primary) stopFollowingLogs(); }, [primary]);
    useEffect(() => {
        if (visible) dialog.current?.showModal();
        else if (dialog.current?.open) dialog.current.close();
    }, [visible]);
    // A parent tab can request a start while this pane is booting, probing
    // status or displaying another service. Consume it once the owner is ready.
    function consumeServiceAction() {
        if (!primary || !dedicated || !frame?.startPending || !vm) return;
        if (activeAction.current) {
            if (primary && frame.startPending === "1" && activeAction.current === "start") delete frame.startPending;
            return;
        }
        if (busy === "status" || probing.current) return;
        const action = frame.startPending === "stop" || frame.startPending === "restart" ? frame.startPending : "start";
        delete frame.startPending;
        void run(action);
    }
    useEffect(() => {
        document.addEventListener("try-service-action", consumeServiceAction);
        if (!busy) consumeServiceAction();
        return () => document.removeEventListener("try-service-action", consumeServiceAction);
    });
    useEffect(() => {
        if (primary && vm && (frame?.startPending || activeAction.current)) {
            consumeServiceAction();
        } else if (vm && provisionBundle.current) {
            provisionBundle.current = false;
            void run("install");
        } else if (!unavailable) void run("status");
        else {
            setOutput("");
            setBusy(null);
        }
        return () => {
            request.current++;
        };
    }, [selected, version, vm]);

    useEffect(() => {
        if (busy || !output.trimEnd().endsWith("Started; waiting for listener")) return;
        const timer = window.setTimeout(() => {
            void run("status");
        }, 5000);
        return () => window.clearTimeout(timer);
    }, [busy, output, selected, version, vm]);

    useEffect(() => {
        if (!vm || !service) return;
        const owner = window.top!.document;
        const childKey = ["kw.try.service", try$.get().link, selected, version].join(":");
        const child = () => Array.from(owner.querySelectorAll<HTMLIFrameElement>("iframe[data-service-key]"))
            .find(pane => pane.dataset.serviceKey === childKey);
        const readChild = () => {
            const data = child()?.dataset;
            const state = data?.serviceState;
            const reported = state === "running" || state === "starting" || state === "stopped" ? state
                : data?.serviceReady === "true" ? "running" : "unknown";
            setChildReport(data ? { key, state: reported } : undefined);
        };
        const probe = () => {
            if (busy || probing.current) return;
            probing.current = true;
            void run("status", true).finally(() => {
                probing.current = false;
                if (frame?.startPending) document.dispatchEvent(new Event("try-service-action"));
            });
        };
        const refresh = () => {
            const pane = dedicated ? undefined : child();
            if (!dedicated) readChild();
            if (pane) {
                pane.contentDocument?.dispatchEvent(new Event("try-check-service"));
            } else probe();
        };
        if (primary) document.addEventListener("try-check-service", probe);
        else owner.addEventListener("try-service-health", readChild);
        readChild();
        const timer = visible ? window.setInterval(refresh, 10000) : undefined;
        return () => {
            window.clearInterval(timer);
            document.removeEventListener("try-check-service", probe);
            owner.removeEventListener("try-service-health", readChild);
        };
    }, [vm, service, selected, version, busy, visible]);

    return (
        <dialog
            className="branch-dialog forward-dialog services-dialog"
            aria-labelledby={headingId}
            ref={dialog}
            onClose={() => { if (visible && !dialog.current?.open) close(); }}
        >
            <header>
                <h2 id={headingId}>Services</h2>
                <button type="button" aria-label="Close services" onClick={close}>
                    ×
                </button>
            </header>
            <div className="forward-content grid gap-3 whitespace-normal px-4 py-4">
                {dedicated ? (
                    <strong>
                        {selected} · {version}
                    </strong>
                ) : (
                    <FilterPicker label="Service" placeholder="Search services…" options={serviceNames} value={selected} disabled={busy === "action"} choose={choose} />
                )}
                {dedicated && databaseServices.includes(dedicated.name) && (
                    <label>Manage in this sandbox <select value={selected} onChange={e => switchPanel(e.target.value)}>
                        {[dedicated.name, "Prisma Studio", "Drizzle Gateway"].map(name => <option key={name}>{name}</option>)}
                    </select></label>
                )}
                {studioUrl && (
                    <label className="grid gap-1">Connection URL (after port forwarding)
                        <input readOnly type="text" value={studioUrl}
                            onFocus={event => event.currentTarget.select()} />
                    </label>
                )}
                {dedicated && (selected === "Prisma Studio" || database && selected === "Drizzle Gateway") && (
                    <label className="grid gap-1">Database connection URL
                        <input type="text" autoComplete="off" spellCheck={false} readOnly={selected === "Drizzle Gateway"} value={connection}
                            placeholder="Keep saved connection" onChange={e => setConnection(e.target.value)} />
                        <small>{selected === "Drizzle Gateway" ? "Start registers this database in Gateway." : "Restart to apply a changed URL."}</small>
                    </label>
                )}
                {!dedicated && service && (
                    <FilterPicker label="Version" placeholder="Search versions…" value={version} disabled={!!busy}
                        options={[...(service.native ? ["Debian package", ...packageVersions] : []),
                            ...dockerTags.map(tag => packageVersions.includes(tag) ? "docker:" + tag : tag)]}
                        display={v => v.startsWith("docker:") ? v.slice(7) + " (Docker)" : packageVersions.includes(v) ? "PostgreSQL " + v + " (Debian)" : v}
                        choose={setVersion} />
                )}
                {unavailable ? (
                    <p>{unavailable}</p>
                ) : (
                    <>
                        {service && !dedicated && (
                            <p>
                                Start opens a Debian tab for this service. Its installation and startup output appear
                                there.
                            </p>
                        )}
                        {service && !studio && !native && !postgresPackage && !quack && (
                            <p>
                                Downloads an ARM64 container image on first start. Large databases can exceed this
                                sandbox’s memory or disk.
                            </p>
                        )}
                        {service && (
                            <p>
                                {(state === "running") && (
                                    <span role="img" aria-label="Service is running" title="Service is running"
                                        className="mr-2 inline-block h-2 w-2 rounded-full bg-green-400 align-middle" />
                                )}
                                Guest endpoint <code>127.0.0.1:{service.port}</code>. {service.extraPorts?.length ? "Additional localhost ports: " + service.extraPorts.join(", ") + ". " : ""} {service.note}
                            </p>
                        )}
                        <div className="flex flex-wrap gap-2">
                            <button
                                disabled={started || (service && !dedicated ? busy === "action" || !try$.get().link : !!busy || !vm || (!!database && !connectionLoaded))}
                                onClick={() => {
                                    if (service && !dedicated) {
                                        window.top!.document.dispatchEvent(
                                            new CustomEvent("try-launch-service", {
                                                detail: { parent: try$.get().link, name: selected, version, memoryMiB: service.memoryMiB, cpus: service.cpus, diskGiB: service.diskGiB },
                                            }),
                                        );
                                        close();
                                    } else {
                                        if (primary && service && !studio && !native && !postgresPackage && !quack) close();
                                        void run("start");
                                    }
                                }}
                            >
                                {activeAction.current === "start" ? "Starting…" : "Start"}
                            </button>
                            {service && (
                                <button disabled={!!busy || !vm || !started} onClick={() => {
                                    if (inChild) {
                                        window.top!.document.dispatchEvent(new CustomEvent("try-launch-service", {
                                            detail: { parent: try$.get().link, name: selected, version, action: "stop" },
                                        }));
                                        close();
                                    } else void run("stop");
                                }}>
                                    {dedicated || inChild ? "Stop" : "Stop here"}
                                </button>
                            )}
                            {service && (
                                <button
                                    disabled={!!busy || !vm || (!!database && !connectionLoaded) || (!dedicated && state !== "running")}
                                    onClick={() => {
                                        if (inChild) {
                                            window.top!.document.dispatchEvent(new CustomEvent("try-launch-service", {
                                                detail: { parent: try$.get().link, name: selected, version, action: "restart" },
                                            }));
                                            close();
                                        } else void run("restart");
                                    }}
                                >
                                    Restart
                                </button>
                            )}
                            <button disabled={!!busy || !vm} onClick={() => void run("status")}>
                                Refresh status
                            </button>
                            {service && !native && (
                                <button disabled={!!busy || !vm} onClick={() => void run("logs")}>
                                    Logs
                                </button>
                            )}
                        </div>
                        <pre ref={logPane} role="status" className="max-h-48 overflow-auto whitespace-pre-wrap">
                            {output}
                        </pre>
                    </>
                )}
            </div>
        </dialog>
    );
}
