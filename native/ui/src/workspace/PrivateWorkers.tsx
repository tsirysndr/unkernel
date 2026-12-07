// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useState, type ReactNode } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { IconX } from "@tabler/icons-react";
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

export function PrivateWorkers({ request, command }: Props) {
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
    onSuccess: async data => { setIssued(data); setSlot(data.slot); setName(""); await list.refetch(); },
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
  return <section className="ws-guide ws-private-workers">
    <div>
      <h2>Connect a worker</h2>
      <p>Run sandboxes on your own machine. Only this workspace can place sandboxes on it.</p>
      <form className="ws-enrollment-form" onSubmit={e => { e.preventDefault(); register.mutate(); }}>
        <label htmlFor="ws-worker-name">Worker name</label>
        <input id="ws-worker-name" required maxLength={64} value={name} onChange={e => setName(e.target.value)} placeholder="Home server" />
        <button type="button" disabled={!list.data || register.isPending}
          onClick={() => { if (list.data) setName(suggestName(list.data, name)); }}>Generate name</button>
        <button type="submit" disabled={!name.trim() || register.isPending}>Get enrollment token</button>
      </form>
      {register.error && <p role="alert">{register.error.message.includes("409") ? "That worker name is already in use. Choose another name." : register.error.message}</p>}
      {ticket && <><p>On the worker, run this from the directory containing your Unkernel guest images. Install the native unkernel CLI, Python 3, and OpenSSH first.</p>
        {command("curl -fsS " + location.origin + "/v1/workspaces/private-worker/agent.py -o unkernel-worker.py && python3 unkernel-worker.py")}
        <label>Paste this one-time token at the prompt within 10 minutes.</label>{command(ticket)}
        <p>Keep the agent running. To reconnect, run <code>python3 unkernel-worker.py</code> again.</p></>}
      {list.error && <p role="alert">{list.error.message}</p>}
      {cancel.error && <p role="alert">{cancel.error.message.includes("404") ? "This enrollment is no longer pending." : cancel.error.message}</p>}
      {list.data?.map(w => <p key={w.slot} className="ws-worker-row">
        <span>{w.name} · {w.enrolled ? "Enrolled" : "Awaiting enrollment"}</span>
        {!w.enrolled && <button type="button" aria-label={"Cancel enrollment for " + w.name} title="Cancel enrollment"
          disabled={cancel.isPending} onClick={() => cancel.mutate(w)}><IconX size={16} /></button>}
      </p>)}
    </div>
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
  </section>;
}
