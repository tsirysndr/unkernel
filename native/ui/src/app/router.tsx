// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import {
  createHashHistory,
  createRootRoute,
  createRoute,
  createRouter,
} from "@tanstack/react-router";
import { ClusterWorkspace } from "../cluster/ClusterWorkspace";
import { Shell } from "./Shell";
import { Inventory } from "../machines/Inventory";
import { NewMachine } from "../machines/NewMachine";
import { MachineDetails } from "../machines/MachineDetails";

const rootRoute = createRootRoute({
  component: ["/cluster", "/admin", "/admin/"].includes(location.pathname)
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
  routeTree: rootRoute.addChildren([indexRoute, newRoute, detailRoute]),
  history: createHashHistory(),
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
