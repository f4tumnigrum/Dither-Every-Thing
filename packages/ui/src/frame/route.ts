import { useMemo, useSyncExternalStore } from "react";

export const settingsPages = ["general", "appearance", "about"] as const;

export type SettingsPage = (typeof settingsPages)[number];

export type Route =
  | { readonly kind: "home" }
  | { readonly kind: "work"; readonly id: string }
  | { readonly kind: "settings"; readonly page: SettingsPage };

const workId = /^[A-Za-z0-9-]{1,64}$/;

export function parseRoute(pathname: string): Route {
  const [first, second] = pathname.split("/").filter((part) => part !== "");
  if (first === "work" && second !== undefined && workId.test(second)) {
    return { kind: "work", id: second };
  }
  if (first !== "settings") {
    return { kind: "home" };
  }
  return { kind: "settings", page: settingsPages.find((page) => page === second) ?? "general" };
}

export function pathOf(route: Route): string {
  switch (route.kind) {
    case "settings":
      return `/settings/${route.page}`;
    case "work":
      return `/work/${route.id}`;
    case "home":
      return "/";
  }
}

const navigated = "dither:navigate";

function subscribe(listener: () => void): () => void {
  window.addEventListener("popstate", listener);
  window.addEventListener(navigated, listener);
  return () => {
    window.removeEventListener("popstate", listener);
    window.removeEventListener(navigated, listener);
  };
}

export function navigate(route: Route): void {
  const path = pathOf(route);
  if (path !== window.location.pathname) {
    window.history.pushState(null, "", path);
    window.dispatchEvent(new Event(navigated));
  }
}

export function canonicalize(): void {
  const path = pathOf(parseRoute(window.location.pathname));
  if (path !== window.location.pathname) {
    window.history.replaceState(null, "", path);
  }
}

export function useRoute(): Route {
  const pathname = useSyncExternalStore(
    subscribe,
    () => window.location.pathname,
    () => "/",
  );
  return useMemo(() => parseRoute(pathname), [pathname]);
}
