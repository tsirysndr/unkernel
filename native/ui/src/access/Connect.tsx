// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { ArrowRight, Terminal } from "lucide-react";
import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { queries, request, store, tokenAtom } from "../shared/client";
import { machines } from "../machines/api";

export function Connect() {
  const [value, setValue] = useState("");
  const login = useMutation({
    mutationFn: async (key: string) => {
      const rows = await (await request("", {}, key)).json();
      queries.setQueryData(machines.queryKey, rows);
      store.set(tokenAtom, key);
    },
  });
  return (
    <div className="access">
      <div className="connection-art" aria-hidden="true">
        <div className="chip">
          <span>
            <Terminal />
          </span>
        </div>
        <i className="wire" />
        <div className="rack">
          {[1, 2, 3].map((i) => (
            <div key={i}>
              <b />
              <b />
              <em />
            </div>
          ))}
        </div>
      </div>
      <div className="eyebrow">HOST ACCESS</div>
      <h1>
        Connect to host<span className="accent">.</span>
      </h1>
      <p className="sub">
        Enter the bearer token for <strong>{location.host}</strong>.
      </p>
      <form
        className="accessform"
        onSubmit={(e) => {
          e.preventDefault();
          login.mutate(value.trim());
        }}
      >
        <label htmlFor="token">API token</label>
        <input
          id="token"
          type="password"
          autoComplete="off"
          placeholder="Paste your token"
          required
          value={value}
          onChange={(e) => setValue(e.target.value)}
        />
        {login.error && <p role="alert">{login.error.message}</p>}
        <button className="primary" disabled={!value.trim() || login.isPending}>
          {login.isPending ? "Connecting…" : "Connect"} <ArrowRight />
        </button>
      </form>
      <p className="hint">
        A generated token appears in the terminal running{" "}
        <code>unkernel serve</code>.
      </p>
    </div>
  );
}
