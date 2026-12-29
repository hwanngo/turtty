import { expect, test } from "vitest";
import { MOST_MATCHES, find } from "./find";

test("finds text in every page, whatever its case and signs", () => {
  expect(find(["Error a\n", "no error.*\nERROR"], "error")).toEqual([
    [0, 0, 5],
    [1, 3, 8],
    [1, 11, 16],
  ]);
  expect(find(["a.*b", "axxb"], ".*")).toEqual([[0, 1, 3]]);
  for (const sign of "\\^$.*+?()[]{}|/-#&~'\"") expect(find([`a${sign}b`], sign), sign).toEqual([[0, 1, 2]]);
  expect(find(["lỗi LỖI"], "lỗi")).toHaveLength(2);
  expect(find(["text"], "")).toEqual([]);
});

test("keeps the newest matches when there are too many", () => {
  const found = find(["x".repeat(MOST_MATCHES), "x".repeat(10)], "x");
  expect(found).toHaveLength(MOST_MATCHES);
  expect(found.at(-1)).toEqual([1, 9, 10]);
  expect(found[0]).toEqual([0, 10, 11]);
});
