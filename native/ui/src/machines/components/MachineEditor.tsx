// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useState } from "react";
import { useForm } from "react-hook-form";
import { Link, useNavigate } from "@tanstack/react-router";
import { useMutation } from "@tanstack/react-query";
import { json, queries, request } from "../../shared/client";
import { machines, type Machine } from "../api";
import { DefinitionForm, formValues, readForm } from "./DefinitionForm";
import { DefinitionJson } from "./DefinitionJson";
import { parseDefinition, type Definition } from "./definition";

const initial = JSON.stringify(
  { command: "boot", options: { os: "linux", branchable: true } },
  null,
  2,
);

export function MachineEditor({
  id,
  value = initial,
  close,
}: {
  id?: string;
  value?: string;
  close?: () => void;
}) {
  const [mode, setMode] = useState<"Form" | "JSON">(id ? "JSON" : "Form");
  const [draft, setDraft] = useState(value);
  const [base, setBase] = useState(() => parseDefinition(value));
  const [error, setError] = useState("");
  const form = useForm({ defaultValues: formValues(base) });
  const { dirtyFields } = form.formState;
  const navigate = useNavigate();
  const save = useMutation({
    mutationFn: async (spec: Definition) => {
      const response = await request(
        id ? "/" + id : "",
        json(id ? "PUT" : "POST", spec),
      );
      return (await response.json()) as Machine;
    },
    onSuccess: async (m) => {
      await queries.invalidateQueries({ queryKey: machines.queryKey });
      await queries.invalidateQueries({ queryKey: ["config", String(m.id)] });
      await navigate({ to: "/machines/$id", params: { id: String(m.id) } });
      close?.();
    },
  });
  function switchMode(next: typeof mode) {
    if (next === mode) return;
    try {
      if (next === "Form") {
        const spec = parseDefinition(draft);
        form.reset(formValues(spec));
        setBase(spec);
      } else if (Object.keys(dirtyFields).length) {
        setDraft(
          JSON.stringify(
            readForm(base, form.getValues(), dirtyFields),
            null,
            2,
          ),
        );
      }
      setError("");
      setMode(next);
    } catch (e) {
      setError((e as Error).message);
    }
  }
  return (
    <form
      className="panel editor"
      onSubmit={form.handleSubmit((fields) => {
        try {
          const spec =
            mode === "Form"
              ? readForm(base, fields, dirtyFields)
              : parseDefinition(draft);
          setError("");
          save.mutate(spec);
        } catch (e) {
          setError((e as Error).message);
        }
      })}
    >
      <div className="panelbar">
        <h2>Machine definition</h2>
        <div
          className="definition-modes"
          role="group"
          aria-label="Definition editor mode"
        >
          {(["Form", "JSON"] as const).map((m) => (
            <button
              type="button"
              key={m}
              aria-pressed={mode === m}
              onClick={() => switchMode(m)}
            >
              {m}
            </button>
          ))}
        </div>
      </div>
      <div className="p-5">
        {mode === "Form" ? (
          <DefinitionForm form={form} spec={base} />
        ) : (
          <>
            <DefinitionJson initial={draft} change={setDraft} />
            <p className="hint">
              Press Ctrl+Space for suggestions. Use CLI long names in{" "}
              <code>options</code> or pass ordered <code>args</code>.
            </p>
          </>
        )}
        {(error || save.error) && (
          <p role="alert">{error || save.error?.message}</p>
        )}
        <div className="flex flex-wrap gap-2 mt-5">
          <button disabled={save.isPending} className="primary">
            {id ? "Save changes" : "Create machine"} →
          </button>
          {close ? (
            <button type="button" onClick={close}>
              Cancel
            </button>
          ) : (
            <Link className="button" to="/">
              Cancel
            </Link>
          )}
        </div>
      </div>
    </form>
  );
}
