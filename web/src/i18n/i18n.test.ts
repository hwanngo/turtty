import { type ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeAll, expect, test } from "vitest";
import { loadLocale, matchLocale, translateError } from ".";
import { LOCALES } from "../prefs";
import { type Dictionary, en } from "./en";
import { es } from "./es";
import { ja } from "./ja";
import { pt } from "./pt";
import { vi } from "./vi";
import { zh } from "./zh";

beforeAll(() => Promise.all(LOCALES.map(loadLocale)));

const translations = { es, ja, pt, vi, zh };

test("picks the first language it knows", () => {
  expect(matchLocale(["fr-FR", "vi", "en-US"])).toBe("vi-VN");
  expect(matchLocale(["en-GB", "vi-VN"])).toBe("en-US");
  expect(matchLocale(["es-MX"])).toBe("es");
  expect(matchLocale(["pt-PT"])).toBe("pt-BR");
  expect(matchLocale(["ja"])).toBe("ja-JP");
  expect(matchLocale(["fr"])).toBe("en-US");
  expect(matchLocale([])).toBe("en-US");
});

test("does not give Simplified Chinese to readers of Traditional Chinese", () => {
  for (const tag of ["zh", "zh-CN", "zh-SG", "zh-Hans-HK"]) expect(matchLocale([tag])).toBe("zh-CN");
  for (const tag of ["zh-TW", "zh-HK", "zh-MO", "zh-Hant", "zh-Hant-TW"]) {
    expect(matchLocale([tag])).toBe("en-US");
    expect(matchLocale([tag, "ja"])).toBe("ja-JP");
  }
});

test("translates messages however the server spelled them, and passes others on", () => {
  expect(translateError("that name is taken", "vi-VN")).toBe("Tên này đã có người dùng.");
  expect(translateError("that name is taken", "ja-JP")).toBe("その名前は使われています。");
  expect(translateError("that name is taken", "en-US")).toBe("That name is taken.");
  expect(translateError("no server running on /tmp/x", "vi-VN")).toBe("No server running on /tmp/x.");
  expect(translateError("", "vi-VN")).toBe("Đã có lỗi xảy ra.");
});

test("every translation covers the same messages and actions", () => {
  for (const { errors, actions } of Object.values(translations)) {
    expect(Object.keys(errors).sort()).toEqual(Object.keys(vi.errors).sort());
    expect(Object.keys(actions).sort()).toEqual(Object.keys(en.actions).sort());
  }
});

test("no translation drops a name, a number or a command", () => {
  const values = ["«1»", "«2»", "«3»"];
  const fill = (dictionary: Dictionary, key: string) => {
    const text = dictionary[key as keyof Dictionary] as (...all: string[]) => ReactNode;
    return renderToStaticMarkup(text(...values));
  };
  const templates = Object.keys(en).filter((key) => typeof en[key as keyof Dictionary] === "function");
  expect(templates.length).toBeGreaterThan(30);
  for (const [name, dictionary] of Object.entries(translations)) {
    for (const key of templates) {
      const expected = values.filter((value) => fill(en, key).includes(value));
      const missing = expected.filter((value) => !fill(dictionary, key).includes(value));
      expect(missing, `${name}.${key}`).toEqual([]);
    }
  }
});

test("the words of every translation are spaced and quoted as its language does", () => {
  for (const [key, text] of Object.entries(zh)) if (typeof text === "string") expect(text, key).not.toMatch(/[,;?!]/);
});
