// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import {
  createHashHistory,
  createBrowserHistory,
  createRootRoute,
  createRoute,
  createRouter,
} from "@tanstack/react-router";
import { ClusterWorkspace } from "../cluster/ClusterWorkspace";
import { Shell } from "./Shell";
import { Inventory } from "../machines/Inventory";
import { NewMachine } from "../machines/NewMachine";
import { MachineDetails } from "../machines/MachineDetails";

import { Workspace } from "../workspace/Workspace";
const workspacePage = /^\/[a-f0-9]{32}$/.test(location.pathname);
const rootRoute = createRootRoute({
  component: workspacePage
    ? Workspace
    : ["/cluster", "/admin", "/admin/"].includes(location.pathname)
      ? ClusterWorkspace
      : Shell,
});
const indexRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/",
  component: Inventory,
});
const newRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "new",
  component: NewMachine,
});
const detailRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "machines/$id",
  component: DetailPage,
});
export const router = createRouter({
  routeTree: rootRoute.addChildren([
    indexRoute,
    newRoute,
    detailRoute,
    createRoute({ getParentRoute: () => rootRoute, path: "$workspace" }),
  ]),
  history: workspacePage ? createBrowserHistory() : createHashHistory(),
});
declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}
function DetailPage() {
  const { id } = detailRoute.useParams();
  return <MachineDetails key={id} id={id} />;
}
