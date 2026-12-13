import { expect, test } from "vitest";
import { arrowKey, clipboardOffer, safeLink, withControl } from "./keys";

test("control combinations match a keyboard", () => {
  expect(["c", "C", "[", " ", "?", "é", "ls"].map(withControl)).toEqual([
    "\x03",
    "\x03",
    "\x1b",
    "\0",
    "\x7f",
    "é",
    "ls",
  ]);
});

test("arrows follow the cursor key mode", () => {
  expect([arrowKey("up", false), arrowKey("left", true)]).toEqual(["\x1b[A", "\x1bOD"]);
});

test("clipboard offers are decoded, reads are refused", () => {
  const encode = (text: string) => btoa(String.fromCharCode(...new TextEncoder().encode(text)));
  expect(clipboardOffer(`c;${encode("xin chào")}`)).toBe("xin chào");
  expect(clipboardOffer("c;?")).toBeNull();
  expect(clipboardOffer("c;%%%")).toBeNull();
  expect(clipboardOffer("c;")).toBeNull();
});

test("only web links open", () => {
  expect(safeLink("https://example.com/a")).toBe("https://example.com/a");
  for (const bad of ["javascript:alert(1)", "data:text/html,x", "file:///etc/passwd", "nope"]) {
    expect(safeLink(bad)).toBeNull();
  }
});
