# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
FROM ghcr.io/drizzle-team/gateway@sha256:aa4043b95d7668905415db777c20f7255eb80e469fc07d6c4a5a176eb6f572bb AS gateway18
FROM ghcr.io/drizzle-team/gateway@sha256:3f09490584ad97cb5fa6d2a7335b405b8ac96e3b17a427830930f4ff70fe3993 AS gateway17
FROM node@sha256:115c0283a4266dd3efe6c0cd3841738842d8fd66fb8b4fd2eebbaee2ff7d27b8 AS build
WORKDIR /opt/unkernel-studios
COPY package.json package-lock.json prisma/
RUN npm ci --prefix prisma --omit=dev --no-audit --no-fund --ignore-scripts
COPY --from=gateway18 /usr/local/bin/bun bin/bun
COPY --from=gateway18 /entry gateway-1.8.0/
COPY --from=gateway17 /entry gateway-1.7.0/
RUN mkdir -p bin && cp /usr/local/bin/node bin/node && bin/bun --version && bin/node prisma/node_modules/prisma/build/index.js studio --help
FROM scratch
COPY --from=build /opt/unkernel-studios /opt/unkernel-studios
