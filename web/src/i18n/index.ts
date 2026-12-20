import { type Locale, usePrefs } from "../prefs";
import { type Dictionary, en } from "./en";
import { vi } from "./vi";

export type { Dictionary } from "./en";

/** To add a language, add its tag to LOCALES and its dictionary here; the compiler finds what is missing. */
export const dictionaries: Record<Locale, Dictionary> = { "en-US": en, "vi-VN": vi };

/** The first of the browser's languages that has a translation. */
export function matchLocale(wanted: readonly string[]): Locale {
  const known = Object.keys(dictionaries) as Locale[];
  for (const tag of wanted) {
    const language = tag.toLowerCase().split("-")[0];
    const found = known.find((locale) => locale.split("-")[0] === language);
    if (found) return found;
  }
  return "en-US";
}

export const currentLocale = (): Locale => usePrefs.getState().locale ?? matchLocale(navigator.languages);

export function useLocale(): Locale {
  return usePrefs((prefs) => prefs.locale) ?? matchLocale(navigator.languages);
}

export function useT(): Dictionary {
  return dictionaries[useLocale()];
}

/** Hubs and machines answer in English; what has no translation is shown as it came. */
export function translateError(message: string, locale = currentLocale()): string {
  const text = message.trim() || "Something went wrong.";
  const sentence = text.charAt(0).toUpperCase() + text.slice(1) + (/[.!?…]$/.test(text) ? "" : ".");
  return dictionaries[locale].errors[sentence] ?? sentence;
}
