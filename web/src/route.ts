import { useSyncExternalStore } from "react";

export type Route =
  | { page: "home" }
  | { page: "settings" }
  | { page: "join"; code: string }
  | { page: "machine"; machine: string; session: string | null };

/** Routes live in the fragment, which browsers never send, so codes in links stay out of server logs. */
export function parseRoute(hash: string): Route {
  const parts = hash.replace(/^#\/?/, "").split("/").map(decode);
  const [page, first, second] = parts;
  if (page === "settings") return { page };
  if (page === "join" && first) return { page, code: first };
  if (page === "m" && first) return { page: "machine", machine: first, session: second || null };
  return { page: "home" };
}

function decode(part: string): string {
  try {
    return decodeURIComponent(part);
  } catch {
    return "";
  }
}

export function machineLink(machine: string, session?: string): string {
  const id = encodeURIComponent(machine);
  return session === undefined ? `#/m/${id}` : `#/m/${id}/${encodeURIComponent(session)}`;
}

function subscribe(callback: () => void) {
  addEventListener("hashchange", callback);
  return () => removeEventListener("hashchange", callback);
}

export function useHash(): string {
  return useSyncExternalStore(subscribe, () => location.hash);
}

export function go(hash: string, replace = false) {
  if (replace) location.replace(hash);
  else location.hash = hash;
}
