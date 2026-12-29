import { useSyncExternalStore } from "react";
import { create } from "zustand";
import { persist } from "zustand/middleware";

export type Theme = "system" | "light" | "dark";
export type TerminalTheme = "app" | "light" | "dark";
export const LOCALES = ["en-US", "es", "pt-BR", "vi-VN", "zh-CN", "ja-JP"] as const;
export type Locale = (typeof LOCALES)[number];
export const FONT_SIZES = [10, 12, 13, 14, 16, 18];

/** Choices kept in this browser. */
export interface Prefs {
  theme: Theme;
  terminalTheme: TerminalTheme;
  /** Null until somebody chooses; the browser's own language applies. */
  locale: Locale | null;
  fontSize: number;
  sidebar: boolean;
  /** Keeps the text of the terminal in front readable for screen readers. */
  screenReader: boolean;
}

const standard: Prefs = {
  theme: "system",
  terminalTheme: "app",
  locale: null,
  fontSize: 14,
  sidebar: true,
  screenReader: false,
};

/** Storage may hold anything, also from another version. */
export function validPrefs(stored: unknown): Prefs {
  const found = (typeof stored === "object" && stored ? stored : {}) as Partial<Record<keyof Prefs, unknown>>;
  return {
    theme: found.theme === "light" || found.theme === "dark" ? found.theme : "system",
    terminalTheme:
      found.terminalTheme === "light" || found.terminalTheme === "dark" ? found.terminalTheme : "app",
    locale: LOCALES.find((locale) => locale === found.locale) ?? null,
    fontSize: FONT_SIZES.find((size) => size === found.fontSize) ?? standard.fontSize,
    sidebar: found.sidebar !== false,
    screenReader: found.screenReader === true,
  };
}

export const usePrefs = create<Prefs>()(
  persist(() => standard, { name: "prefs", version: 1, merge: (stored) => validPrefs(stored) }),
);

export function setPrefs(change: Partial<Prefs>) {
  // Another tab may have changed something else, and all of them are stored as one.
  void usePrefs.persist.rehydrate();
  usePrefs.setState(change);
}

/** Takes over what another tab has changed. `prepare` runs before the new choices are shown. */
export function followPrefs(prepare: (next: Prefs) => Promise<unknown>) {
  addEventListener("storage", ({ key, newValue }) => {
    // Without a key, everything was deleted.
    if (key !== "prefs" && key !== null) return;
    let stored: unknown;
    try {
      stored = (JSON.parse(newValue ?? "null") as { state?: unknown } | null)?.state;
    } catch {
      return;
    }
    void prepare(validPrefs(stored))
      .catch(() => undefined)
      .then(() => usePrefs.persist.rehydrate());
  });
}

/** Whether terminals are dark now: by choice, or because the app or the device is. */
export function useDarkTerminal(): boolean {
  const { theme, terminalTheme } = usePrefs();
  const system = useSyncExternalStore(
    (changed) => {
      const query = matchMedia("(prefers-color-scheme: dark)");
      query.addEventListener("change", changed);
      return () => query.removeEventListener("change", changed);
    },
    () => matchMedia("(prefers-color-scheme: dark)").matches,
  );
  const chosen = terminalTheme === "app" ? theme : terminalTheme;
  return chosen === "system" ? system : chosen === "dark";
}
