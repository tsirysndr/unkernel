// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { createRoot } from "react-dom/client";
import { Provider } from "jotai";
import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider } from "@tanstack/react-router";
import { store, queries } from "./shared/client";
import { router } from "./app/router";
import "./style.css";

createRoot(document.getElementById("root")!).render(
  <Provider store={store}>
    <QueryClientProvider client={queries}>
      <RouterProvider router={router} />
    </QueryClientProvider>
  </Provider>,
);
