import { useSyncExternalStore } from "react";
import { create } from "zustand";
import { persist } from "zustand/middleware";

export type Theme = "system" | "light" | "dark";
export const LOCALES = ["en-US", "es", "pt-BR", "vi-VN", "zh-CN", "ja-JP"] as const;
export type Locale = (typeof LOCALES)[number];
export const FONT_SIZES = [10, 12, 13, 14, 16, 18];

/** Choices kept in this browser. */
export interface Prefs {
  theme: Theme;
  /** Null until somebody chooses; the browser's own language applies. */
  locale: Locale | null;
  fontSize: number;
  sidebar: boolean;
}

const standard: Prefs = { theme: "system", locale: null, fontSize: 14, sidebar: true };

/** Storage may hold anything, also from another version. */
export function validPrefs(stored: unknown): Prefs {
  const found = (typeof stored === "object" && stored ? stored : {}) as Partial<Record<keyof Prefs, unknown>>;
  return {
    theme: found.theme === "light" || found.theme === "dark" ? found.theme : "system",
    locale: LOCALES.find((locale) => locale === found.locale) ?? null,
    fontSize: FONT_SIZES.find((size) => size === found.fontSize) ?? standard.fontSize,
    sidebar: found.sidebar !== false,
  };
}

export const usePrefs = create<Prefs>()(
  persist(() => standard, { name: "prefs", version: 1, merge: (stored) => validPrefs(stored) }),
);

export const setPrefs = (change: Partial<Prefs>) => usePrefs.setState(change);

/** Whether the page is dark now: by choice, or because the device is. */
export function useDark(): boolean {
  const { theme } = usePrefs();
  const system = useSyncExternalStore(
    (changed) => {
      const query = matchMedia("(prefers-color-scheme: dark)");
      query.addEventListener("change", changed);
      return () => query.removeEventListener("change", changed);
    },
    () => matchMedia("(prefers-color-scheme: dark)").matches,
  );
  return theme === "system" ? system : theme === "dark";
}
