import { expect, test } from "vitest";
import { readPrefs } from "./prefs";

test("falls back to the defaults for anything it does not understand", () => {
  const standard = { theme: "system", fontSize: 14, sidebar: true };
  for (const stored of [null, "", "null", "[]", "{", '{"theme":"pink","fontSize":900}']) {
    expect(readPrefs(stored)).toEqual(standard);
  }
  expect(readPrefs('{"theme":"dark","fontSize":18,"sidebar":false}')).toEqual({
    theme: "dark",
    fontSize: 18,
    sidebar: false,
  });
});
