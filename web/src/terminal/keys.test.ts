import { expect, test } from "vitest";
import { arrowKey, cleanPaste, clipboardOffer, isReport, safeLink, tellsAddress, visible, withControl } from "./keys";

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

test("control works when the keyboard adds a space, but not on words", () => {
  expect(["c ", "ls ", "  "].map(withControl)).toEqual(["\x03 ", "ls ", "  "]);
});

test("only a link that shows where it leads is opened at once", () => {
  const address = "https://a.example/a/long/path";
  expect(tellsAddress(address, address, false)).toBe(true);
  expect(tellsAddress("https://a.example/a/lo", address, true)).toBe(true);
  expect(tellsAddress("https://a.example/a/lo", address, false)).toBe(false);
  for (const text of ["https://a.exam", "https://b.example/", "ng/path", "documentation", ""]) {
    expect(tellsAddress(text, address, true), text).toBe(false);
  }
  expect(tellsAddress("https://github.com", "https://github.com.evil.example/", true)).toBe(false);
  expect(tellsAddress("https://github.com", "https://github.com@evil.example/", true)).toBe(false);
});

test("control works with arrows in both cursor key modes", () => {
  expect(["\x1b[A", "\x1bOD"].map(withControl)).toEqual(["\x1b[1;5A", "\x1b[1;5D"]);
});

test("tells what the terminal reports from what somebody typed", () => {
  for (const report of ["\x1b[<0;5;7M", "\x1b[I", "\x1b[O", "\x1b[?1;2c"]) expect(isReport(report)).toBe(true);
  for (const typed of ["c", "\x1b", "\x1b[A", "\x1bOC", "tiếng"]) expect(isReport(typed)).toBe(false);
});

test("pasted text loses control characters and nothing else", () => {
  expect(cleanPaste("a\x1b[201~\rb\x9b201~\x00\x7f")).toBe("a[201~\rb201~");
  const text = "\tif x:\r\n  tiếng Việt 日本語 👩‍💻\n";
  expect(cleanPaste(text)).toBe(text);
});

test("shows hidden characters", () => {
  expect(visible("a\tb\r\n\x1b[201~\x9b\u202e\x7f")).toBe("a\tb␍↵\n␛[201~<U+009B><U+202E>␡");
  expect(visible("tiếng Việt 日本語")).toBe("tiếng Việt 日本語");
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
