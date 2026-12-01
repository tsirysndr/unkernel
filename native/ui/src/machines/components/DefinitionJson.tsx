// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef } from "react";
import {
  EditorView,
  keymap,
  lineNumbers,
  drawSelection,
} from "@codemirror/view";
import { EditorState } from "@codemirror/state";
import { json } from "@codemirror/lang-json";
import {
  autocompletion,
  completionKeymap,
  type CompletionContext,
} from "@codemirror/autocomplete";
import {
  syntaxTree,
  syntaxHighlighting,
  HighlightStyle,
  indentOnInput,
} from "@codemirror/language";
import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { tags } from "@lezer/highlight";
import type { SyntaxNode } from "@lezer/common";
import { commandOptions, values } from "./definition";

function complete(ctx: CompletionContext) {
  const { state, pos } = ctx;
  const tree = syntaxTree(state);
  let object: SyntaxNode | null = tree.resolveInner(pos, -1);
  while (object && object.name !== "Object") object = object.parent;
  if (!object) return null;
  const text = (node: SyntaxNode | null | undefined) =>
    node ? state.sliceDoc(node.from, node.to) : "";
  const key = (node: SyntaxNode) =>
    text(node.getChild("PropertyName")).slice(1, -1);
  const container = object.parent;
  const options =
    container?.name === "Property" && key(container) === "options";
  if (!options && container?.name !== "JsonText") return null;
  const props = object.getChildren("Property");
  const token = ctx.matchBefore(/"?[\w-]*$/)!;
  const before = state.sliceDoc(object.from, token.from).trimEnd();
  let names: string[];
  let isKey = false;
  if (before.endsWith("{") || before.endsWith(",")) {
    isKey = true;
    if (options) {
      const root = container!.parent!;
      const command = root
        .getChildren("Property")
        .find((p) => key(p) === "command");
      const name = text(command?.getChild("String")).slice(1, -1) || "boot";
      names = Object.hasOwn(commandOptions, name) ? commandOptions[name] : [];
    } else names = ["command", "args", "cwd", "options"];
    const existing = props.filter((p) => pos < p.from || pos > p.to).map(key);
    names = names.filter((name) => !existing.includes(name));
  } else if (before.endsWith(":")) {
    const prop = props.filter((p) => p.from < pos).at(-1);
    names = prop && Object.hasOwn(values, key(prop)) ? values[key(prop)] : [];
  } else return null;
  if (!names.length || (!ctx.explicit && !token.text)) return null;
  const tail = state.sliceDoc(pos);
  const suffix = tail.match(/^[\w-]*"/)?.[0] ?? "";
  const colon =
    isKey && !tail.slice(suffix.length).trimStart().startsWith(":") ? ": " : "";
  return {
    from: token.from,
    to: pos + suffix.length,
    options: names.map((name) => ({
      label: JSON.stringify(name),
      displayLabel: name,
      apply: JSON.stringify(name) + colon,
      type: isKey ? "property" : "enum",
    })),
  };
}
const colors = HighlightStyle.define([
  { tag: tags.propertyName, color: "#95c9ed" },
  { tag: tags.string, color: "#85d7af" },
  { tag: [tags.number, tags.bool, tags.null], color: "#e4bb67" },
  { tag: tags.invalid, color: "#ff968c" },
]);

export function DefinitionJson({
  initial,
  change,
}: {
  initial: string;
  change: (value: string) => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const start = useRef(initial);
  useEffect(() => {
    const view = new EditorView({
      parent: host.current!,
      state: EditorState.create({
        doc: start.current,
        extensions: [
          json(),
          history(),
          lineNumbers(),
          drawSelection(),
          indentOnInput(),
          EditorView.lineWrapping,
          EditorView.theme({}, { dark: true }),
          syntaxHighlighting(colors),
          autocompletion({ override: [complete] }),
          keymap.of([...completionKeymap, ...historyKeymap, ...defaultKeymap]),
          EditorView.contentAttributes.of({
            "aria-label": "Machine definition JSON",
            role: "textbox",
            "aria-multiline": "true",
            spellcheck: "false",
          }),
          EditorView.updateListener.of((update) => {
            if (update.docChanged) change(update.state.doc.toString());
          }),
        ],
      }),
    });
    return () => view.destroy();
  }, [change]);
  return <div className="definition-json" ref={host} />;
}
