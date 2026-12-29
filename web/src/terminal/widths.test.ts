import type { IUnicodeVersionProvider, Terminal } from "@xterm/xterm";
import { expect, test, vi } from "vitest";
import { matchTmuxWidths } from "./widths";

// Where there is a `Buffer`, unlike in browsers, the addon reads its table from the start of the
// memory that small buffers share. Without sharing, that is the right place.
vi.hoisted(() => {
  Buffer.poolSize = 0;
});

// Measured with tmux 3.8a.
test.each([
  ["🇻🇳", 2],
  ["🇻🇳🇯🇵", 4],
  ["1️⃣", 2],
  ["❤️", 2],
  ["☺", 1],
  ["😀", 2],
  ["👍🏽", 2],
  ["🧑‍💻", 2],
  ["👨‍👩‍👧", 2],
  ["🏴‍☠️", 2],
  ["🥹🫠🫨🫡", 8],
  ["🫱🏽‍🫲🏻", 2],
  ["日本", 4],
  ["tiếng Việt", 10],
  ["e\u0301", 1],
  ["กำ", 2],
  ["ไทย", 3],
  ["\ue0b0│…", 3],
])("%s takes %i columns, as in tmux", (text, columns) => {
  const providers: Record<string, IUnicodeVersionProvider> = {};
  const unicode = {
    activeVersion: "",
    register: (provider: IUnicodeVersionProvider) => (providers[provider.version] = provider),
  };
  matchTmuxWidths({ unicode } as unknown as Terminal);
  let [total, before] = [0, 0];
  for (const character of text) {
    // As xterm.js packs them: whether it joins the last one, the width, and what the next one needs.
    const next = providers[unicode.activeVersion]?.charProperties(character.codePointAt(0) ?? 0, before) ?? 0;
    const width = (properties: number) => (properties >> 1) & 3;
    total += width(next) - (next & 1 ? width(before) : 0);
    before = next;
  }
  expect(total).toBe(columns);
});
