// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useState, type ReactNode } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { IconChevronLeft, IconChevronRight, IconPlus, IconSearch, IconX } from "@tabler/icons-react";
import { workspace } from "./session";

type Worker = { slot: string; name: string; enrolled: boolean };
type Props = {
  request: (path: string, init?: RequestInit) => Promise<Response>;
  command: (value: string) => ReactNode;
};
const systems = "alpine debian nixos ubuntu fedora alma rocky arch gentoo opensuse slackware freebsd netbsd openbsd zircon xnu codex claude opencode kiro hermes openclaw".split(" ");

const colors = ["amber", "coral", "golden", "indigo", "jade", "silver", "violet", "cobalt"];
const birds = ["falcon", "heron", "kestrel", "lark", "oriole", "osprey", "raven", "wren"];

function suggestName(workers: Worker[], current: string) {
  const seed = crypto.getRandomValues(new Uint32Array(1))[0];
  const taken = new Set(workers.map(worker => worker.name.toLowerCase()));
  taken.add(current.trim().toLowerCase());
  for (let offset = 0; offset < colors.length * birds.length; offset++) {
    const index = (seed + offset) % (colors.length * birds.length);
    const candidate = colors[Math.floor(index / birds.length)] + "-" + birds[index % birds.length];
    if (!taken.has(candidate)) return candidate;
  }
  return "";
}

type Resources = { cpus: number; memory_bytes: number; disk_bytes: number; cpu_overcommit: boolean };

function resourceSize(bytes: number) {
  const units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
  const index = Math.min(units.length - 1, Math.floor(Math.log2(Math.max(1, bytes)) / 10));
  return (bytes / 1024 ** index).toLocaleString(undefined, { maximumFractionDigits: 1 }) + " " + units[index];
}

function CapacityCells({ worker, request }: { worker: Worker; request: Props["request"] }) {
  const report = useQuery<Resources>({
    queryKey: ["worker-resources", workspace, worker.slot],
    queryFn: async ({ signal }) => (await request("/workers/" + worker.slot + "/resources", { signal })).json(),
    enabled: worker.enrolled,
    staleTime: 15000,
    refetchInterval: 30000,
    retry: false,
  });
  if (!worker.enrolled) return <td colSpan={3}>Awaiting enrollment</td>;
  if (report.isError) return <td colSpan={3}>Resources unavailable</td>;
  if (!report.data) return <td colSpan={3}>Loading resources…</td>;
  const r = report.data;
  return <><td>{r.cpus}{r.cpu_overcommit && " · overcommit"}</td><td>{resourceSize(r.memory_bytes)}</td><td>{resourceSize(r.disk_bytes)}</td></>;
}

const pageSize = 5;

export function PrivateWorkers({ request, command }: Props) {
  const [adding, setAdding] = useState(false);
  const [search, setSearch] = useState("");
  const [status, setStatus] = useState("all");
  const [page, setPage] = useState(1);
  const [name, setName] = useState("");
  const [slot, setSlot] = useState("");
  const [os, setOs] = useState("alpine");
  const [issued, setIssued] = useState<{ slot: string; ticket: string } | null>(null);
  const [login, setLogin] = useState("");
  const list = useQuery<Worker[]>({
    queryKey: ["private-workers", workspace],
    queryFn: async () => (await request("/workers")).json(),
    refetchInterval: 5000,
  });
  const ticket = issued && list.data?.some(w => w.slot === issued.slot && !w.enrolled) ? issued.ticket : null;
  const post = (path: string, value: unknown) => request(path, {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(value),
  });
  const register = useMutation({
    mutationFn: async () => (await post("/workers", { name })).json(),
    onSuccess: async data => { setIssued(data); setAdding(true); setSlot(data.slot); setName(""); await list.refetch(); },
    onError: () => { void list.refetch(); },
  });
  const cancel = useMutation({
    mutationFn: (worker: Worker) => request("/workers/" + worker.slot, { method: "DELETE" }),
    onSuccess: (_, worker) => {
      if (issued?.slot === worker.slot) setIssued(null);
      if (slot === worker.slot) { setSlot(""); setLogin(""); }
    },
    onSettled: () => list.refetch(),
  });
  const place = useMutation({
    mutationFn: async () => {
      if (slot) await post("/workers/" + slot + "/placement", { os });
      return "ssh " + os + "@" + location.hostname;
    },
    onSuccess: setLogin,
  });
  if (!list.data) return <p role="status">{list.error?.message ?? "Loading private workers…"}</p>;
  const hasWorkers = list.data.length > 0;
  const filtered = list.data.filter(w => w.name.toLowerCase().includes(search.trim().toLowerCase())
    && (status === "all" || (w.enrolled ? "enrolled" : "pending") === status));
  const pages = Math.max(1, Math.ceil(filtered.length / pageSize));
  const currentPage = Math.min(page, pages);
  const first = (currentPage - 1) * pageSize;
  const showForm = !hasWorkers || adding;
  return <>
    {hasWorkers && <section className="ws-worker-list" aria-label="Private worker inventory">
      <div className="ws-worker-toolbar">
        <label className="ws-search"><IconSearch size={16}/><input aria-label="Filter workers by name" placeholder="Search workers"
          value={search} onChange={e => { setSearch(e.target.value); setPage(1); }} /></label>
        <select aria-label="Filter workers by status" value={status} onChange={e => { setStatus(e.target.value); setPage(1); }}>
          <option value="all">All statuses</option><option value="pending">Pending</option><option value="enrolled">Enrolled</option>
        </select>
        <button className="ws-add-worker" aria-expanded={adding} aria-controls="worker-enrollment"
          onClick={() => setAdding(!adding)}>{adding ? <IconX size={16}/> : <IconPlus size={16}/>} {adding ? "Close form" : "Add worker"}</button>
      </div>
      <div className="ws-worker-scroll"><table aria-label="Private workers">
        <thead><tr><th>Worker</th><th>Status</th><th>Available vCPUs</th><th>Available memory</th><th>Available disk</th><th aria-label="Actions"/></tr></thead>
        <tbody>{filtered.slice(first, first + pageSize).map(w => <tr key={w.slot}>
          <th scope="row">{w.name}</th><td>{w.enrolled ? "Enrolled" : "Pending"}</td>
          <CapacityCells worker={w} request={request}/>
          <td>{!w.enrolled && <button type="button" aria-label={"Cancel enrollment for " + w.name} title="Cancel enrollment"
            disabled={cancel.isPending} onClick={() => cancel.mutate(w)}><IconX size={16}/></button>}</td>
        </tr>)}{!filtered.length && <tr><td colSpan={6}>No matching workers.</td></tr>}</tbody>
      </table></div>
      <nav className="ws-pagination" aria-label="Worker pages">
        <span aria-live="polite">{filtered.length ? first + 1 : 0}–{Math.min(first + pageSize, filtered.length)} of {filtered.length}</span>
        <button aria-label="Previous worker page" disabled={currentPage === 1} onClick={() => setPage(currentPage - 1)}><IconChevronLeft/></button>
        <span>Page {currentPage} of {pages}</span>
        <button aria-label="Next worker page" disabled={currentPage === pages} onClick={() => setPage(currentPage + 1)}><IconChevronRight/></button>
      </nav>
    </section>}
    {list.error && <p role="alert">{list.error.message}</p>}
    {cancel.error && <p role="alert">{cancel.error.message.includes("404") ? "This enrollment is no longer pending." : cancel.error.message}</p>}
    <section className={"ws-guide ws-private-workers" + (showForm ? "" : " ws-placement-only")}>
    {showForm && <div id="worker-enrollment">
      <h2>Connect a worker</h2>
      <p>Run sandboxes on your own machine. Only this workspace can place sandboxes on it.</p>
      <h3>Before enrollment</h3>
      <p>On a 64-bit Linux or macOS worker, install Python 3, curl and the OpenSSH client (including <code>ssh-keygen</code>). The agent connects outbound to the gateway on TCP ports 443 and 22022.</p>
      <p>Install both Unkernel CLIs. The worker agent uses <code>unkernel-native</code> to serve sandboxes.</p>
      {command("curl -fsSL https://raw.githubusercontent.com/tsirysndr/unkernel-assets/main/install.sh | sh")}
      <p>To prepare raw kernels for boot or precompilation, install <a className="underline" href="https://github.com/WebAssembly/binaryen/releases/tag/version_133" target="_blank" rel="noopener noreferrer">Binaryen 133</a>. Download and extract the archive for your OS and CPU, then add its <code>bin</code> directory to your PATH. On macOS you can also run <code>brew install binaryen</code>.</p>
      <p>Add the default install directory to your PATH and check the worker tools:</p>
      {command('export PATH="$HOME/.local/bin:$PATH" && command -v python3 && command -v ssh && command -v ssh-keygen && wasm-opt --version && unkernel-native serve --help')}
      <p>Guest images are needed when you start sandboxes. Get images from <a className="underline" href="https://github.com/tsirysndr/unkernel-assets" target="_blank" rel="noopener noreferrer">Unkernel assets</a>. Linux sandboxes also need the writable disk template at <code>vendor/build/disk/kwdata.kwsparse.gz</code> under the worker directory.</p>
      <form className="ws-enrollment-form" onSubmit={e => { e.preventDefault(); register.mutate(); }}>
        <label htmlFor="ws-worker-name">Worker name</label>
        <input id="ws-worker-name" required maxLength={64} value={name} onChange={e => setName(e.target.value)} placeholder="Home server" />
        <button type="button" disabled={!list.data || register.isPending}
          onClick={() => { if (list.data) setName(suggestName(list.data, name)); }}>Generate name</button>
        <button type="submit" disabled={!name.trim() || register.isPending}>Get enrollment token</button>
      </form>
      {register.error && <p role="alert">{register.error.message.includes("409") ? "That worker name is already in use. Choose another name." : register.error.message}</p>}
      {ticket && <><p>From the worker directory, download and start the enrollment agent:</p>
        {command("curl -fsS " + location.origin + "/v1/workspaces/private-worker/agent.py -o unkernel-worker.py && python3 unkernel-worker.py")}
        <label>Paste this one-time token at the prompt within 10 minutes.</label>{command(ticket)}
        <p>Keep the agent running. To reconnect, run <code>python3 unkernel-worker.py</code> again.</p></>}
    </div>}
    <div><h2>Place a new sandbox</h2><p>Select where to run a new OS for this SSH key. Existing sandboxes keep their worker.</p>
      <form onSubmit={e => { e.preventDefault(); place.mutate(); }}>
        <label>Worker<select value={slot} onChange={e => {setSlot(e.target.value);setLogin("");}}>
          <option value="">Shared cluster</option>
          {list.data?.map(w => <option key={w.slot} value={w.slot} disabled={!w.enrolled}>{w.name}</option>)}
        </select></label>
        <label>Operating system<select value={os} onChange={e => {setOs(e.target.value);setLogin("");}}>
          {systems.map(system => <option key={system}>{system}</option>)}
        </select></label>
        <button disabled={place.isPending || (!!slot && !list.data?.some(w => w.slot === slot && w.enrolled))}>Get SSH command</button>
      </form>
      {place.error && <p role="alert">{place.error.message.includes("409") ? "This OS is already assigned to another worker." : place.error.message.includes("503") ? "The worker could not accept this OS. Check the agent, images, and capacity." : place.error.message}</p>}
      {login && command(login)}
    </div>
  </section></>;
}
