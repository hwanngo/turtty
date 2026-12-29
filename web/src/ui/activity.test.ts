import { expect, test } from "vitest";
import { vi } from "../i18n/vi";
import { activityDetail } from "./activity";

test("activity says who changed a role in the reader's language", () => {
  const detail = (action: string, text: string) =>
    activityDetail({ at: 0, action, detail: text, user: null, machine: null }, vi);
  expect(detail("change_role", "operator, by Bob, by the sea")).toBe("Điều khiển, bởi Bob, by the sea");
  expect(detail("leave", "by Alice")).toBe("bởi Alice");
  // Entries from before this was noted, and those of other kinds.
  expect(detail("change_role", "viewer")).toBe("Chỉ xem");
  expect(detail("leave", "")).toBe("");
  expect(detail("remove_user", "by Alice")).toBe("by Alice");
});
