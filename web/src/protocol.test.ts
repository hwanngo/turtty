import { expect, test } from "vitest";
import { MAX_PAYLOAD, decodeOutput, encodeInput } from "./protocol";

test("decodes the layout pinned by the Rust tests", () => {
  const bytes = Uint8Array.from([1, 1, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 5, 0x68, 0x69]);
  const frame = decodeOutput(bytes.buffer);
  expect(frame?.offset).toBe(5);
  expect(new TextDecoder().decode(frame?.payload)).toBe("hi");
});

test("ignores frames it does not understand", () => {
  expect(decodeOutput(new ArrayBuffer(3))).toBeNull();
  expect(decodeOutput(Uint8Array.from([9, 1, ...Array(12).fill(0)]).buffer)).toBeNull();
  expect(decodeOutput(Uint8Array.from([1, 2, ...Array(12).fill(0)]).buffer)).toBeNull();
});

test("splits large input without losing bytes", () => {
  const input = new Uint8Array(MAX_PAYLOAD * 2 + 5).map((_, i) => i % 251);
  const frames = encodeInput(input);
  expect(frames.map((f) => f.length - 14)).toEqual([MAX_PAYLOAD, MAX_PAYLOAD, 5]);
  expect(frames.flatMap((f) => [...f.subarray(14)])).toEqual([...input]);
  expect(encodeInput(new Uint8Array())).toEqual([]);
});
