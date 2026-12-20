import { expect, test } from "vitest";
import { validPrefs } from "./prefs";

test("falls back to the defaults for anything it does not understand", () => {
  const standard = { theme: "system", locale: null, fontSize: 14, sidebar: true };
  for (const stored of [undefined, null, "", [], { theme: "pink", locale: "xx", fontSize: 900 }]) {
    expect(validPrefs(stored)).toEqual(standard);
  }
  const chosen = { theme: "dark", locale: "vi-VN", fontSize: 18, sidebar: false };
  expect(validPrefs(chosen)).toEqual(chosen);
});
