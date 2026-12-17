// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
export default {
    fetch(request) {
        if (new URL(request.url).pathname === "/api") {
            return Response.json({ runtime: "workerd", method: request.method });
        }
        return new Response("<h1>Your Worker is running</h1><p>Edit worker.js and restart the server.</p>", {
            headers: { "content-type": "text/html; charset=utf-8" },
        });
    },
};
