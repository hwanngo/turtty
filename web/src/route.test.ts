import { expect, test } from "vitest";
import { machineLink, parseRoute } from "./route";

test("links lead back to the same session", () => {
  const session = "tmux:$3@1700000000";
  expect(parseRoute(machineLink("id-1", session))).toEqual({ page: "machine", machine: "id-1", session });
  expect(parseRoute(machineLink("id-1"))).toEqual({ page: "machine", machine: "id-1", session: null });
});

test("broken links lead home", () => {
  for (const hash of ["", "#", "#/nope", "#/m", "#/join/", "#/m/%E0%A4%A"]) {
    expect(parseRoute(hash)).toEqual({ page: "home" });
  }
  expect(parseRoute("#/join/abc")).toEqual({ page: "join", code: "abc" });
});
