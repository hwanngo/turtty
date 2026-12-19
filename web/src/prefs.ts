import { useSyncExternalStore } from "react";

export type Theme = "system" | "light" | "dark";

/** Choices kept in this browser. */
export interface Prefs {
  theme: Theme;
  fontSize: number;
  sidebar: boolean;
}

export const FONT_SIZES = [12, 13, 14, 16, 18];
const STORAGE = "prefs";
const standard: Prefs = { theme: "system", fontSize: 14, sidebar: true };

export function readPrefs(stored: string | null): Prefs {
  let found: Partial<Record<keyof Prefs, unknown>>;
  try {
    found = (JSON.parse(stored ?? "{}") ?? {}) as typeof found;
  } catch {
    return standard;
  }
  return {
    theme: found.theme === "light" || found.theme === "dark" ? found.theme : "system",
    fontSize: FONT_SIZES.find((size) => size === found.fontSize) ?? standard.fontSize,
    sidebar: found.sidebar !== false,
  };
}

let prefs: Prefs | null = null;
const listeners = new Set<() => void>();

function current(): Prefs {
  return (prefs ??= readPrefs(localStorage.getItem(STORAGE)));
}

export function setPrefs(change: Partial<Prefs>) {
  prefs = { ...current(), ...change };
  localStorage.setItem(STORAGE, JSON.stringify(prefs));
  applyTheme();
  for (const listener of listeners) listener();
}

/** All colours are defined for both schemes, so choosing one is enough. */
export function applyTheme() {
  const { theme } = current();
  document.documentElement.style.colorScheme = theme === "system" ? "" : theme;
}

export function usePrefs(): Prefs {
  return useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  }, current);
}
