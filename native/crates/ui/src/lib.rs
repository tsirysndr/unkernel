// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use axum::{
    Router,
    http::header,
    routing::{MethodRouter, get},
};

// The checked-in production bundle keeps Cargo builds independent of Bun.
fn asset(content_type: &'static str, body: &'static [u8]) -> MethodRouter {
    get(move || async move {
        (
            [
                (header::CONTENT_TYPE, content_type),
                (header::CACHE_CONTROL, "no-cache"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (
                    header::CONTENT_SECURITY_POLICY,
                    "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'",
                ),
            ],
            body,
        )
    })
}

pub fn routes(index: &'static str) -> Router {
    Router::new()
        .route(
            "/favicon.svg",
            asset(
                "image/svg+xml",
                include_bytes!("../../../ui/bundle/favicon.svg"),
            ),
        )
        .route(
            "/ui/logo.svg",
            asset(
                "image/svg+xml",
                include_bytes!("../../../ui/bundle/logo.svg"),
            ),
        )
        .route(
            index,
            asset(
                "text/html; charset=utf-8",
                include_bytes!("../../../ui/bundle/index.html"),
            ),
        )
        .route(
            "/ui/app.js",
            asset(
                "text/javascript; charset=utf-8",
                include_bytes!("../../../ui/bundle/ui/app.js"),
            ),
        )
        .route(
            "/ui/index.css",
            asset(
                "text/css; charset=utf-8",
                include_bytes!("../../../ui/bundle/ui/index.css"),
            ),
        )
        .route(
            "/ui/mount-managed-volume.sh",
            asset("text/plain; charset=utf-8", include_bytes!("../../../scripts/mount-managed-volume")),
        )
        .route(
            "/ui/licenses",
            asset(
                "text/plain; charset=utf-8",
                include_bytes!("../../../ui/bundle/licenses.md"),
            ),
        )
}
