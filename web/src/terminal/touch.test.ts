import { expect, test } from "vitest";
import { rowsOf } from "./touch";

test("scrolls whole rows and keeps the rest for the next movement", () => {
  expect(rowsOf(40, 16)).toEqual({ rows: 2, rest: 8 });
  expect(rowsOf(-40, 16)).toEqual({ rows: -2, rest: -8 });
  expect(rowsOf(5, 16)).toEqual({ rows: 0, rest: 5 });
});
