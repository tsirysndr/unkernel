// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { capacity } from "./capacity";
import { diskServerNames } from "./diskServerNames";
import { workspace } from "./session";

type Guest = { key:string; os:string; instance?:string; disk_node?:string; disk_formats?:string[]; mounted_disks?:string[]; state:string; name?:string };
type Disk = { id:string; name:string; size:number; filesystem?:string; instance:string|null; state:string };
type Group = { node:string; name:string; available_bytes?:number|null; formats?:string[]; disks:Disk[]|null };
type Props = {
  guests:Guest[]; initialKey:string;
  request:(path:string, init?:RequestInit)=>Promise<Response>;
};

type Attachment = { key:string; instance:string; node:string; disk:string; guestName:string; diskName:string };
const stopped = (guest?:Guest) => guest?.state === "exited" || guest?.state === "created" || guest?.state === "stopped";

export function Disks({guests, initialKey, request}:Props) {
  const [key,setKey] = useState(initialKey);
  const nonce = () => Array.from(crypto.getRandomValues(new Uint8Array(32)), b => b.toString(16).padStart(2,"0")).join("");
  const [creation,setCreation] = useState(nonce);
  const [server,setServer] = useState("");
  const [name,setName] = useState("");
  const [gib,setGib] = useState(1);
  const [format,setFormat] = useState("btrfs");
  const [confirm,setConfirm] = useState("");
  const targets = guests.filter(g => g.disk_node && g.instance);
  const guest = key ? targets.find(g => g.key === key) : targets[0];
  const queryKey = ["workspace-disks",workspace];
  const client = useQueryClient();
  const inventory = useQuery<Group[]>({queryKey,queryFn:async () => (await request("/disks")).json(),refetchInterval:10000});
  const labels = diskServerNames(inventory.data ?? []);
  const available = inventory.data?.filter(group => group.disks !== null) ?? [];
  const selected = server ? available.find(group=>group.node===server) : available.find(group=>group.node===guest?.disk_node) ?? available[0];
  const formats = (selected?.formats ?? []).filter(f => guest?.disk_formats?.includes(f));
  const filesystem = formats.includes(format) ? format : formats[0];
  const change = useMutation({
    mutationFn: async (body:Record<string,unknown>) => {
      await request("/disks",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify(body)});
    },
    onSettled: () => client.invalidateQueries({queryKey}),
    onSuccess: (_,body) => { setConfirm(""); if ((body.action === "create" || body.action === "create-formatted")) {setName(""); setCreation(nonce());} },
  });
  const attach = useMutation({
    mutationFn: async ({target}: {target:Attachment; stop:boolean}) => {
      const {key,instance,node,disk} = target;
      await request("/disks",{method:"POST",headers:{"Content-Type":"application/json"},
        body:JSON.stringify({action:"attach",key,instance,node,disk})});
    },
    onSettled: () => client.invalidateQueries({queryKey}),
  });
  const copyMount = useMutation({
    mutationFn: (disk:Disk) => {
      if (!/^[0-9a-f]{64}$/.test(disk.id) || !["btrfs","zfs","ufs","ffs"].includes(disk.filesystem ?? "")) throw new Error("Invalid volume");
      // Run only a complete download, even if the connection breaks halfway.
      const url = new URL("/ui/mount-managed-volume.sh", location.origin).href;
      return navigator.clipboard.writeText(`(set -e; f=$(mktemp); trap 'rm -f "$f"' EXIT; curl -fsSL '${url}' -o "$f"; if [ "$(id -u)" = 0 ]; then sh "$f" ${disk.id} ${disk.filesystem}; else sudo sh "$f" ${disk.id} ${disk.filesystem}; fi)`);
    },
  });
  const busy = change.isPending || attach.isPending;
  function attachDisk(disk:Disk) {
    if (!guest?.instance || !selected) return;
    const target = {key:guest.key,instance:guest.instance,node:selected.node,disk:disk.id,guestName:guest.name || guest.os,diskName:disk.name};
    attach.mutate({target,stop:!stopped(guest)});
  }
  const target = {node:selected?.node,key:guest?.key,instance:guest?.instance};
  return <section className="ws-guide ws-disks">
    <label>Sandbox <select disabled={busy} value={guest?.key ?? ""} onChange={e => setKey(e.target.value)}>
      {!guest && <option value="">{targets.length ? "Select a sandbox" : "No disk-capable sandbox"}</option>}
      {targets.map(g => <option key={g.key} value={g.key}>{g.name || g.os}</option>)}
    </select></label>
    <label>Disk server <select disabled={busy} value={selected?.node ?? ""} onChange={e=>setServer(e.target.value)}>
      {!selected && <option value="">{available.length ? "Select a disk server" : "No available disk servers"}</option>}
      {available.map(group=><option key={group.node} value={group.node}>{labels.get(group.node)} · {group.available_bytes == null ? "Space unavailable" : capacity(group.available_bytes) + " available"}</option>)}
    </select></label>
    <p>Attaching a disk starts the sandbox and mounts the filesystem. A running sandbox restarts, ending active sessions.</p>
    <form className="ws-actions" onSubmit={e => {e.preventDefault(); if (!filesystem) return; change.mutate({...target,action:"create-formatted",filesystem,disk:creation,name,gib});}}>
      <input aria-label="Disk name" placeholder="Disk name" required maxLength={80} value={name} onChange={e=>setName(e.target.value)} />
      <label>GiB <input type="number" min={1} max={32} required value={gib} onChange={e=>setGib(e.target.valueAsNumber)} /></label>
      {formats.length > 0 && <label>Filesystem <select value={filesystem} onChange={e=>setFormat(e.target.value)}>{formats.map(f=><option key={f} value={f}>{f === "btrfs" ? "Btrfs" : f.toUpperCase()}</option>)}</select></label>}
      {selected && guest && !inventory.isFetching && !filesystem && <p role="status">Automatic mounting is unavailable for this sandbox and disk server.</p>}
      <button disabled={!selected || !filesystem || !name.trim() || busy}>Create disk</button>
    </form>
    {inventory.isPending && <p role="status">Loading disks…</p>}
    {inventory.error && <p role="alert">{inventory.error.message}</p>}
    {attach.isPending && <p role="status">{attach.variables.stop ? "Restarting and mounting" : "Starting and mounting"} {attach.variables.target.diskName} to {attach.variables.target.guestName}…</p>}
    {attach.error && <p role="alert">{attach.error.message}</p>}
    {attach.isSuccess && <p role="status">Mounted {attach.variables.target.diskName} in {attach.variables.target.guestName}.</p>}
    {change.error && <p role="alert">{change.error.message}</p>}
    {selected?.disks?.length === 0 && <p>No disks on this server yet.</p>}
    {inventory.data?.map(group => group.disks === null
      ? <p role="status" key={group.node}>Disk server {labels.get(group.node)} is unavailable.</p>
      : group.node !== selected?.node ? null : group.disks.map(disk => {
        const attached = disk.instance ? guests.find(g => g.instance === disk.instance) : undefined;

        let diskState = disk.state;
        if (attached && disk.filesystem && disk.filesystem !== "raw" && disk.state !== "recovery required") {
          if (stopped(attached)) diskState = "assigned · sandbox stopped";
          else if (attached.mounted_disks?.includes(disk.id)) diskState = "mounted";
          else diskState = "mount unconfirmed";
        }
        return <article key={disk.id}>
          <h3>{disk.name}</h3>
          <p>{disk.size / 2**30} GiB{disk.filesystem && disk.filesystem !== "raw" && " · " + disk.filesystem} · {diskState}{attached && " · " + (attached.name || attached.os)}</p>
          {attached && disk.filesystem && disk.filesystem !== "raw" &&
            <p>Mounts on startup at <code>/data/uk_{disk.id}</code></p>}
          <div className="ws-actions">
            {disk.filesystem && attached?.disk_formats?.includes(disk.filesystem) &&
              <button onClick={()=>copyMount.mutate(disk)}>{copyMount.isSuccess && copyMount.variables.id === disk.id ? "Copied mount command" : "Copy mount command"}</button>}
            {copyMount.isError && copyMount.variables.id === disk.id && <p role="alert">{copyMount.error.message}</p>}
            {disk.instance ? <button disabled={busy || !stopped(attached) || disk.state !== "attached"}
              onClick={()=>change.mutate({action:"detach",node:group.node,key:attached?.key,instance:disk.instance,disk:disk.id})}>Detach</button> :
              <><button disabled={busy || !disk.filesystem || !guest?.disk_formats?.includes(disk.filesystem) || (!stopped(guest) && guest?.state!=="running")}
                onClick={()=>attachDisk(disk)}>{guest?.state==="running" ? "Stop and attach" : "Attach to sandbox"}</button>
              {confirm === disk.id ? <><button disabled={busy} onClick={()=>change.mutate({node:group.node,action:"delete",disk:disk.id})}>Permanently delete disk</button>
                <button onClick={()=>setConfirm("")}>Cancel</button></> : <button disabled={busy} onClick={()=>setConfirm(disk.id)}>Delete…</button>}</>}
          </div>
        </article>;
      }))}
  </section>;
}
