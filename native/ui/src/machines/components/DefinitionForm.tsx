// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useFieldArray, type UseFormReturn } from "react-hook-form";
import { systems, distros, networks, type Definition } from "./definition";

const optionFields = ["os", "distro", "net", "cpus", "mem"] as const;
export function formValues(spec: Definition) {
  const option = (name: string) => {
    const value = spec.options?.[name];
    return typeof value === "number" || typeof value === "string"
      ? String(value)
      : "";
  };
  return {
    branchable: spec.options?.branchable === true,
    cwd: spec.cwd ?? "",
    os: option("os"),
    distro: option("distro"),
    net: option("net"),
    diskWrites:
      spec.options?.["persist-disks"] === true ? "persistent" : "ephemeral",
    cpus: option("cpus"),
    mem: option("mem"),
    args: (spec.args ?? []).map((value) => ({ value })),
  };
}
export type Fields = ReturnType<typeof formValues>;

export function readForm(
  spec: Definition,
  fields: Fields,
  dirty: UseFormReturn<Fields>["formState"]["dirtyFields"],
) {
  const next = { ...spec };
  if (dirty.cwd) {
    if (fields.cwd) next.cwd = fields.cwd;
    else delete next.cwd;
  }
  if (dirty.args) next.args = fields.args.map((a) => a.value);
  const opts = { ...spec.options };
  for (const key of optionFields) {
    if (!dirty[key]) continue;
    if (fields[key] === "") delete opts[key];
    else
      opts[key] =
        key === "cpus" || key === "mem" ? Number(fields[key]) : fields[key];
  }
  if (dirty.branchable) {
    if (fields.branchable) opts.branchable = true;
    else delete opts.branchable;
  }
  if (dirty.diskWrites) {
    delete opts.snapshot;
    delete opts["persist-disks"];
    if (fields.diskWrites === "persistent") opts["persist-disks"] = true;
  }
  if (Object.keys(opts).length) next.options = opts;
  else delete next.options;
  return next;
}

export function DefinitionForm({
  form,
  spec,
}: {
  form: UseFormReturn<Fields>;
  spec: Definition;
}) {
  const { register, control } = form;
  const args = useFieldArray({ control, name: "args" });
  const command = spec.command ?? "boot";
  const boot = command === "boot";
  const diskFlagInArgs = form
    .watch("args")
    .some((arg) => ["--snapshot", "--persist-disks"].includes(arg.value));
  const runtime = boot || command === "run";
  return (
    <>
      <div className="definition-fields">
        {boot && (
          <label>
            Guest OS
            <select {...register("os")}>
              <option value="">Auto-detect</option>
              {systems.map((os) => (
                <option key={os}>{os}</option>
              ))}
            </select>
          </label>
        )}
        {boot && (
          <label>
            Linux distribution
            <select {...register("distro")}>
              <option value="">Default</option>
              {distros.map((d) => (
                <option key={d}>{d}</option>
              ))}
            </select>
          </label>
        )}
        {runtime && (
          <>
            <label>
              CPU cores
              <input
                type="number"
                min="1"
                step="1"
                placeholder="Default"
                {...register("cpus")}
              />
            </label>
            <label>
              Memory (MiB)
              <input
                type="number"
                min="1"
                step="1"
                placeholder="Default"
                {...register("mem")}
              />
            </label>
            <label>
              Live branching
              <select
                {...register("branchable", {
                  setValueAs: (v) => v === true || v === "true",
                })}
              >
                <option value="false">Disabled</option>
                <option value="true">
                  Enabled · offline, 1 interpreter CPU
                </option>
              </select>
            </label>
            <label>
              Disk writes
              {diskFlagInArgs ? (
                <span>Set in ordered arguments</span>
              ) : (
                <select {...register("diskWrites")}>
                  <option value="ephemeral">
                    Discard at shutdown (default)
                  </option>
                  <option value="persistent">Save to local images</option>
                </select>
              )}
            </label>
            <label>
              Network
              <select {...register("net")}>
                <option value="">Default</option>
                {networks.map((n) => (
                  <option key={n}>{n}</option>
                ))}
              </select>
            </label>
          </>
        )}
        <label>
          Working directory
          <input placeholder="Server working directory" {...register("cwd")} />
        </label>
      </div>
      <fieldset className="definition-args">
        <legend>Ordered arguments · {command}</legend>
        {args.fields.map((arg, i) => (
          <div key={arg.id}>
            <input
              aria-label={`Argument ${i + 1}`}
              placeholder={
                boot && i < 2
                  ? ["Kernel WASM path", "Root filesystem path"][i]
                  : "Argument"
              }
              {...register(`args.${i}.value`)}
            />
            <button
              type="button"
              aria-label={`Remove argument ${i + 1}`}
              onClick={() => args.remove(i)}
            >
              Remove
            </button>
          </div>
        ))}
        <button type="button" onClick={() => args.append({ value: "" })}>
          Add argument
        </button>
      </fieldset>
    </>
  );
}
