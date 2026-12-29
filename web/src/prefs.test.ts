import { expect, test } from "vitest";
import { validPrefs } from "./prefs";

test("falls back to the defaults for anything it does not understand", () => {
  const standard = { theme: "system", terminalTheme: "app", locale: null, fontSize: 14, sidebar: true, screenReader: false };
  for (const stored of [undefined, null, "", [], { theme: "pink", terminalTheme: "system", locale: "xx", fontSize: 900 }]) {
    expect(validPrefs(stored)).toEqual(standard);
  }
  const chosen = {
    theme: "dark",
    terminalTheme: "light",
    locale: "vi-VN",
    fontSize: 18,
    sidebar: false,
    screenReader: true,
  };
  expect(validPrefs(chosen)).toEqual(chosen);
});
