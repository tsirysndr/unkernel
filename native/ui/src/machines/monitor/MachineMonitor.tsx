// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useCallback } from "react";
import { MonitorDialog, type MonitorProps, type Subscribe } from "./MonitorDialog";
import { connect } from "./connection";

export function MachineMonitor({ machine, close, endpoint }: MonitorProps & { endpoint?: string }) {
  const subscribe = useCallback<Subscribe>((update, fail) => connect(machine.id, update, fail, endpoint), [machine.id, endpoint]);
  return <MonitorDialog machine={machine} close={close} subscribe={subscribe} />;
}
