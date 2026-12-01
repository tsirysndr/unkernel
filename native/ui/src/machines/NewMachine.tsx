// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { MachineEditor } from "./components/MachineEditor";
import { InventoryLink } from "./components/InventoryLink";

export function NewMachine() {
  return (
    <div className="page">
      <InventoryLink />
      <h1>New machine</h1>
      <MachineEditor />
    </div>
  );
}
