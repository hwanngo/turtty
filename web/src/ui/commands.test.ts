import { expect, test } from "vitest";
import { type Command, matching } from "./commands";

const command = (name: string, detail?: string): Command => ({
  id: name,
  name,
  detail,
  icon: "terminal",
  run: () => undefined,
});
const commands = [command("api", "Máy ở nhà"), command("web api", "studio"), command("Đồ án", "studio")];
const names = (query: string) => matching(commands, query).map((found) => found.name);

test("matches every word in the name or the detail", () => {
  expect(names("")).toEqual(["api", "web api", "Đồ án"]);
  expect(names("api studio")).toEqual(["web api"]);
  expect(names("nothing")).toEqual([]);
});

test("puts names that start with the text first", () => {
  expect(names("web")).toEqual(["web api"]);
  expect(matching([command("my api"), command("api")], "api").map((found) => found.name)).toEqual(["api", "my api"]);
});

test("ignores case and accents", () => {
  expect(names("MAY o")).toEqual(["api"]);
  expect(names("do an")).toEqual(["Đồ án"]);
});
