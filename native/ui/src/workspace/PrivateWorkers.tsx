// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useState, type ReactNode } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { workspace } from "./session";

type Worker = { slot: string; name: string; enrolled: boolean };
type Props = {
  request: (path: string, init?: RequestInit) => Promise<Response>;
  command: (value: string) => ReactNode;
};
const systems = "alpine debian nixos ubuntu fedora alma rocky arch gentoo opensuse slackware freebsd netbsd openbsd zircon xnu codex claude opencode kiro hermes openclaw".split(" ");

export function PrivateWorkers({ request, command }: Props) {
  const [name, setName] = useState("");
  const [slot, setSlot] = useState("");
  const [os, setOs] = useState("alpine");
  const [ticket, setTicket] = useState("");
  const [login, setLogin] = useState("");
  const list = useQuery<Worker[]>({
    queryKey: ["private-workers", workspace],
    queryFn: async () => (await request("/workers")).json(),
    refetchInterval: 5000,
  });
  const post = (path: string, value: unknown) => request(path, {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(value),
  });
  const register = useMutation({
    mutationFn: async () => (await post("/workers", { name })).json(),
    onSuccess: data => { setTicket(data.ticket); setSlot(data.slot); setName(""); void list.refetch(); },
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
      <form onSubmit={e => { e.preventDefault(); register.mutate(); }}>
        <label>Worker name<input required maxLength={64} value={name} onChange={e => setName(e.target.value)} placeholder="Home server" /></label>
        <button disabled={!name.trim() || register.isPending}>Get enrollment token</button>
      </form>
      {register.error && <p role="alert">{register.error.message}</p>}
      {ticket && <><p>On the worker, run this from the directory containing your Unkernel guest images. Install the native unkernel CLI, Python 3, and OpenSSH first.</p>
        {command("curl -fsS " + location.origin + "/v1/workspaces/private-worker/agent.py -o unkernel-worker.py && python3 unkernel-worker.py")}
        <label>Paste this one-time token at the prompt within 10 minutes.</label>{command(ticket)}
        <p>Keep the agent running. To reconnect, run <code>python3 unkernel-worker.py</code> again.</p></>}
      {list.error && <p role="alert">{list.error.message}</p>}
      {list.data?.map(w => <p key={w.slot}>{w.name} · {w.enrolled ? "Enrolled" : "Awaiting enrollment"}</p>)}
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
