// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
self.addEventListener("fetch", event => {
  const request = event.request;
  if (request.mode !== "navigate" || request.url !== self.location.origin + "/") return;
  event.respondWith(fetch(request).catch(() => new Response(
    '<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="dark"><title>Unkernel Sandbox · Offline</title><main><h1>You’re offline</h1><p>Reconnect to open Unkernel Sandbox.</p><a href="/">Try again</a></main></html>',
    { headers: { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" } }
  )));
});
