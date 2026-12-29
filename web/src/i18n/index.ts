import { type Locale, usePrefs } from "../prefs";
import { type Dictionary, en } from "./en";

export type { Dictionary } from "./en";

/** Each language's own name for itself. To add one, see "Languages" in docs/compatibility.md. */
export const LANGUAGES: Record<Locale, string> = {
  "en-US": "English",
  es: "Español",
  "pt-BR": "Português (Brasil)",
  "vi-VN": "Tiếng Việt",
  "zh-CN": "简体中文",
  "ja-JP": "日本語",
};

/** English is always there; browsers fetch another language only when it is used. */
const loaders: Record<Locale, () => Promise<Dictionary>> = {
  "en-US": () => Promise.resolve(en),
  es: () => import("./es").then((file) => file.es),
  "pt-BR": () => import("./pt").then((file) => file.pt),
  "vi-VN": () => import("./vi").then((file) => file.vi),
  "zh-CN": () => import("./zh").then((file) => file.zh),
  "ja-JP": () => import("./ja").then((file) => file.ja),
};

const loaded: Partial<Record<Locale, Dictionary>> = { "en-US": en };

/** What to show while the wanted language is not there. */
let latest: Locale = "en-US";

/** Has to be done before a language is shown. If it fails, the one before stays. */
export async function loadLocale(locale: Locale) {
  try {
    loaded[locale] ??= await loaders[locale]();
    latest = locale;
  } catch (cause) {
    throw new Error("Cannot reach the hub. Check your connection.", { cause });
  }
}

/** Readers of Traditional Chinese get their next language instead of the Simplified script. */
const isTraditional = (tag: string) => /^zh\b(?!.*-hans\b).*-(hant|tw|hk|mo)\b/.test(tag);

/** The first of the browser's languages that has a translation. */
export function matchLocale(wanted: readonly string[]): Locale {
  const known = Object.keys(LANGUAGES) as Locale[];
  for (const tag of wanted.map((each) => each.toLowerCase())) {
    if (isTraditional(tag)) continue;
    const found = known.find((locale) => locale.split("-")[0] === tag.split("-")[0]);
    if (found) return found;
  }
  return "en-US";
}

export const wantedLocale = ({ locale } = usePrefs.getState()): Locale => locale ?? matchLocale(navigator.languages);

const shown = (locale: Locale): Locale => (loaded[locale] ? locale : latest);

/** The one before, or English, if the wanted language could not be loaded. */
export const currentLocale = (): Locale => shown(wantedLocale());

export function useLocale(): Locale {
  return shown(usePrefs((prefs) => prefs.locale) ?? matchLocale(navigator.languages));
}

export function useT(): Dictionary {
  return loaded[useLocale()] ?? en;
}

/** Hubs and machines answer in English; what has no translation is shown as it came. */
export function translateError(message: string, locale = currentLocale()): string {
  const text = message.trim() || "Something went wrong.";
  const sentence = text.charAt(0).toUpperCase() + text.slice(1) + (/[.!?…]$/.test(text) ? "" : ".");
  return loaded[locale]?.errors[sentence] ?? sentence;
}
