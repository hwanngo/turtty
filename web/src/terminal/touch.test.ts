import { expect, test } from "vitest";
import { rowsOf, swipeOf } from "./touch";

test("scrolls whole rows and keeps the rest for the next movement", () => {
  expect(rowsOf(40, 16)).toEqual({ rows: 2, rest: 8 });
  expect(rowsOf(-40, 16)).toEqual({ rows: -2, rest: -8 });
  expect(rowsOf(5, 16)).toEqual({ rows: 0, rest: 5 });
});

test("tells swipes from scrolling, slow drags and the phone's own gestures", () => {
  const swipe = (x: number, y: number, took = 200, from = 200) =>
    swipeOf({ x: from, y: 300 }, { x: from + x, y: 300 + y }, took, 390);
  expect(swipe(-100, 10)).toBe("next");
  expect(swipe(100, -20)).toBe("previous");
  expect(swipe(-50, 0)).toBeNull();
  expect(swipe(-100, 60)).toBeNull();
  expect(swipe(-100, 0, 900)).toBeNull();
  expect(swipe(150, 0, 200, 10)).toBeNull();
  expect(swipe(-150, 0, 200, 380)).toBeNull();
});
