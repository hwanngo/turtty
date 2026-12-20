import { expect, test } from "vitest";
import { matchLocale, translateError } from ".";

test("picks the first language it knows", () => {
  expect(matchLocale(["fr-FR", "vi", "en-US"])).toBe("vi-VN");
  expect(matchLocale(["en-GB", "vi-VN"])).toBe("en-US");
  expect(matchLocale(["fr"])).toBe("en-US");
  expect(matchLocale([])).toBe("en-US");
});

test("translates messages however the server spelled them, and passes others on", () => {
  expect(translateError("that name is taken", "vi-VN")).toBe("Tên này đã có người dùng.");
  expect(translateError("that name is taken", "en-US")).toBe("That name is taken.");
  expect(translateError("no server running on /tmp/x", "vi-VN")).toBe("No server running on /tmp/x.");
  expect(translateError("", "vi-VN")).toBe("Đã có lỗi xảy ra.");
});
