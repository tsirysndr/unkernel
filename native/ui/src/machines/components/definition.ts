// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
export const systems = ["linux", "freebsd", "netbsd", "openbsd", "xnu"];
export const networks = ["user", "qemu", "gvproxy", "none"];
export const distros = ["alpine", "debian", "nixos", "none"];
const shared =
  "tailscale tailscale-authkey tailscale-state tailscale-login-server tailscale-hostname tailscale-accept-routes tailscale-exit-node net-wisp mount no-vsock forward forward-loopback control vsock-forward net-mtu profile profile-root profile-hz profile-insns stats save restore branchable snapshot persist-disks data data-template timeout input input-delay display serial camera sound sound-wav sound-in sound-in-wav size cpus mem net jit".split(
    " ",
  );
export const commandOptions: Record<string, string[]> = {
  boot: [...shared, "os", "distro", "user"],
  run: [...shared, "no-jit", "append", "initrd", "disk", "net-socket"],
  prepare: ["output", "smp-checkpoint"],
  precompile: [],
  exec: ["socket", "user", "cwd", "pty", "session", "attach"],
  fetch: ["socket"],
};
export const values: Record<string, string[]> = {
  command: Object.keys(commandOptions),
  os: systems,
  distro: distros,
  net: networks,
};
export type Definition = {
  command?: string;
  args?: string[];
  cwd?: string | null;
  options?: Record<string, unknown>;
};

export function parseDefinition(text: string): Definition {
  const spec = JSON.parse(text);
  if (!spec || typeof spec !== "object" || Array.isArray(spec))
    throw new Error("The definition must be a JSON object.");
  if (spec.command !== undefined && typeof spec.command !== "string")
    throw new Error("command must be a string.");
  if (spec.cwd != null && typeof spec.cwd !== "string")
    throw new Error("cwd must be a path.");
  if (
    spec.args !== undefined &&
    !(
      Array.isArray(spec.args) &&
      spec.args.every((v: unknown) => typeof v === "string")
    )
  )
    throw new Error("args must be an array of strings.");
  if (
    spec.options !== undefined &&
    (!spec.options ||
      typeof spec.options !== "object" ||
      Array.isArray(spec.options))
  )
    throw new Error("options must be an object.");
  return spec;
}
