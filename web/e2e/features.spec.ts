import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { devices } from "@playwright/test";
import { becomeOwner, expect, newSession, rows, terminal, test, type, withPasskeys } from "./hub";

const binary = process.env.TURTTY ?? resolve(import.meta.dirname, "../../target/debug/turtty");

test("renames a session, and its tab with it", async ({ owner, hub }) => {
  await newSession(owner, "first");
  await newSession(owner, "second");
  const sidebar = owner.getByRole("navigation");
  await sidebar.getByRole("link", { name: "second" }).hover();
  await owner.getByRole("button", { name: "Rename second" }).click();
  const name = owner.getByLabel("Name", { exact: true });
  await expect(name).toBeFocused();
  await name.fill("first");
  await owner.getByRole("button", { name: "Save", exact: true }).click();
  await expect(owner.getByRole("alert")).toContainText("already exists");
  await name.fill("third");
  await name.press("Enter");
  await expect(owner.getByRole("dialog")).toHaveCount(0);
  await expect(owner.locator("main li").getByRole("link", { name: "third" })).toHaveAttribute("aria-current", "page");
  await expect(sidebar.getByRole("link", { name: "third" })).toBeVisible();
  expect(hub.tmux("list-sessions", "-F", "#{session_name}").split("\n")).toEqual(["first", "third"]);
});

test("reads and searches what has scrolled away", async ({ owner }) => {
  await newSession(owner, "log");
  await type(owner, "clear; seq -f 'line %05g' 9000; echo Thư mục");
  await expect(rows(owner)).toContainText("Thư mục");
  await owner.getByRole("button", { name: "Read and search" }).click();
  const text = owner.getByRole("dialog").getByRole("document");
  // tmux keeps 2000 lines unless told otherwise.
  await expect(text).toHaveAttribute("aria-busy", "false");
  await expect(text).toContainText("line 07500\nline 07501");
  const scrolled = () => text.evaluate((box) => box.scrollHeight - box.clientHeight - box.scrollTop);
  expect(await scrolled()).toBeLessThan(2);

  await owner.keyboard.type("LINE 0800");
  const status = owner.getByRole("dialog").getByRole("status");
  await expect(status).toHaveText("10/10");
  const seen = () =>
    text.evaluate((box) => {
      const [range] = CSS.highlights.get("found-current") as unknown as Iterable<Range>;
      const [at, frame] = [range?.getBoundingClientRect(), box.getBoundingClientRect()];
      const line = range?.startContainer.nodeValue?.slice(range.startOffset, range.startOffset + 10);
      return { line, visible: !!at && at.top >= frame.top && at.bottom <= frame.bottom };
    });
  expect(await seen()).toEqual({ line: "line 08009", visible: true });
  await owner.keyboard.press("Enter");
  await expect(status).toHaveText("9/10");
  expect(await seen()).toEqual({ line: "line 08008", visible: true });
  await owner.keyboard.press("Shift+Enter");
  await owner.keyboard.press("Shift+Enter");
  await expect(status).toHaveText("1/10");
  expect(await seen()).toEqual({ line: "line 08000", visible: true });
  await owner.getByLabel("Search this text").fill("no such thing");
  await expect(status).toHaveText("0/0");
  // The first one empties the field.
  await owner.keyboard.press("Escape");
  await owner.keyboard.press("Escape");
  await expect(owner.getByRole("dialog")).toHaveCount(0);
  await type(owner, "echo ba''ck");
  await expect(rows(owner)).toContainText("back");
});

test("goes to another window of the session", async ({ owner, hub }) => {
  await newSession(owner, "many");
  hub.tmux("new-window", "-d", "-t", "=many:", "-n", "logs", "sh");
  await owner.getByRole("button", { name: "Windows" }).click();
  const entries = owner.getByRole("dialog").getByRole("listitem").getByRole("button");
  await expect(entries).toHaveCount(2);
  await expect(entries.first()).toHaveAttribute("aria-current", "true");
  await entries.filter({ hasText: "logs" }).click();
  await expect(owner.getByRole("dialog")).toHaveCount(0);
  const active = () => hub.tmux("display-message", "-p", "-t", "=many:", "#{window_name}");
  expect(active()).toBe("logs");
});

test("keeps commands for every device, and types them", async ({ owner }) => {
  await newSession(owner, "commands");
  const open = () => owner.getByRole("button", { name: "Saved commands" }).click();
  await open();
  await owner.getByRole("button", { name: "Save a command" }).click();
  await owner.getByLabel("Name", { exact: true }).fill("Greet");
  await owner.getByLabel("Command", { exact: true }).fill("echo hel''lo");
  await owner.getByRole("button", { name: "Save", exact: true }).click();
  await owner.getByRole("button", { name: /^Greet/ }).click();
  await expect(rows(owner)).toContainText("hello");

  await owner.reload();
  await expect(terminal(owner)).toHaveAttribute("data-state", "live");
  await open();
  await owner.getByRole("button", { name: "Edit Greet" }).click();
  await owner.getByLabel("Command", { exact: true }).fill("echo wai''ting");
  await owner.getByLabel("Press Enter after it").uncheck();
  await owner.getByRole("button", { name: "Save", exact: true }).click();
  await owner.getByRole("button", { name: /^Greet/ }).click();
  await expect(rows(owner)).toContainText("echo wai''ting");
  await expect(rows(owner)).not.toContainText("waiting");
  await owner.keyboard.press("Enter");
  await expect(rows(owner)).toContainText("waiting");

  // The line end is not typed, and the page says what several lines may do.
  await open();
  await owner.getByRole("button", { name: "Edit Greet" }).click();
  await owner.getByLabel("Command", { exact: true }).fill("echo o''ne\necho two");
  await expect(owner.getByText("Older shells run every line")).toBeVisible();
  await owner.getByLabel("Command", { exact: true }).fill("echo o''ne\n");
  await expect(owner.getByText("Older shells run every line")).toHaveCount(0);
  await owner.getByRole("button", { name: "Save", exact: true }).click();
  await owner.getByRole("button", { name: /^Greet/ }).click();
  await expect(rows(owner)).toContainText("echo o''ne");
  await expect(rows(owner)).not.toContainText("one");
  await owner.keyboard.press("Enter");
  await expect(rows(owner)).toContainText("one");

  await open();
  await owner.getByRole("button", { name: "Edit Greet" }).click();
  await owner.getByRole("button", { name: "Remove" }).click();
  await expect(owner.getByText("Commands you save here")).toBeVisible();
});

test("sends files and types where they are", async ({ owner, hub }) => {
  await newSession(owner, "files");
  const content = Buffer.alloc(700_000, "0123456789abcdef-");
  await type(owner, "clear; cksum \\");
  const choosing = owner.waitForEvent("filechooser");
  await owner.getByRole("button", { name: "Send files" }).click();
  await (await choosing).setFiles([
    { name: "ảnh màn hình.png", mimeType: "image/png", buffer: content },
    { name: "b.txt", mimeType: "text/plain", buffer: Buffer.from("b") },
  ]);
  await expect(rows(owner)).toContainText("-b.txt");
  await owner.keyboard.press("Enter");
  await expect(rows(owner)).toContainText(` ${content.length} ${join(hub.dir, "uploads")}`);
  const names = readdirSync(join(hub.dir, "uploads")).map((name) => name.slice(9));
  expect(names.sort()).toEqual(["b.txt", "ảnh-màn-hình.png"]);
  const picture = readdirSync(join(hub.dir, "uploads")).find((name) => name.endsWith(".png")) ?? "";
  expect(readFileSync(join(hub.dir, "uploads", picture)).equals(content)).toBe(true);

  // Pasted, as a screenshot is, and dropped.
  await type(owner, "clear");
  await terminal(owner).locator("textarea").evaluate((field) => {
    const clipboardData = new DataTransfer();
    clipboardData.items.add(new File(["png"], "image.png", { type: "image/png" }));
    field.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  });
  await expect(rows(owner)).toContainText("-image.png");
  const drop = await owner.evaluateHandle(() => {
    const data = new DataTransfer();
    data.items.add(new File(["x"], "dropped.txt"));
    return data;
  });
  await terminal(owner).dispatchEvent("dragover", { dataTransfer: drop });
  await expect(owner.getByText("Drop files to send them")).toBeVisible();
  await terminal(owner).dispatchEvent("drop", { dataTransfer: drop });
  await expect(rows(owner)).toContainText("-dropped.txt");
  await expect(owner.getByText("Drop files to send them")).toHaveCount(0);

  await terminal(owner).locator("textarea").evaluate((field) => {
    const clipboardData = new DataTransfer();
    clipboardData.items.add(new File([new Uint8Array(21 * 1024 * 1024)], "film.mp4"));
    field.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  });
  await expect(owner.getByRole("alert")).toContainText("up to 20 MB");
});

test("notify leaves its words with the session it runs in", async ({ owner, hub }) => {
  await newSession(owner, "agent");
  await type(owner, `clear; '${binary}' --config-dir '${join(hub.dir, "config")}' notify Tests passed; echo do''ne`);
  await expect(rows(owner)).toContainText("done");
  const notice = () => hub.tmux("show-options", "-v", "-t", "=agent:", "@turtty_notice").split(".")[1] ?? "";
  expect(Buffer.from(notice(), "base64url").toString()).toBe("Tests passed");
  const run = (...args: string[]) =>
    execFileSync(binary, ["--config-dir", join(hub.dir, "config"), "notify", ...args], {
      env: { ...process.env, TMUX: "", TMUX_PANE: undefined, TMUX_TMPDIR: hub.dir },
      stdio: "pipe",
    });
  run("--session", "agent", "From outside");
  expect(Buffer.from(notice(), "base64url").toString()).toBe("From outside");
  expect(() => run("--session", "nobody", "x")).toThrow(/session not found/);
  expect(() => run("x")).toThrow(/inside tmux/);
});

test("a phone has all of it among its keys, and swipes between windows", async ({ hub, browser }) => {
  const context = await browser.newContext(devices["Pixel 7"]);
  const phone = await withPasskeys(context);
  await becomeOwner(phone, hub);
  await newSession(phone, "phone");
  hub.tmux("new-window", "-d", "-t", "=phone:", "-n", "logs", "sh");
  for (const name of ["Read and search", "Windows", "Saved commands", "Send files"]) {
    await expect(phone.getByRole("toolbar").getByRole("button", { name })).toHaveCount(1);
    await expect(phone.getByRole("button", { name })).toHaveCount(1);
  }
  const cdp = await context.newCDPSession(phone);
  const swipe = async (from: number, to: number) => {
    const touch = (type: string, x?: number) =>
      cdp.send("Input.dispatchTouchEvent", {
        type: type as "touchStart",
        touchPoints: x === undefined ? [] : [{ x, y: 300 }],
      });
    await touch("touchStart", from);
    for (let step = 1; step <= 5; step += 1) await touch("touchMove", from + ((to - from) * step) / 5);
    await touch("touchEnd");
  };
  const active = () => hub.tmux("display-message", "-p", "-t", "=phone:", "#{window_index}");
  expect(active()).toBe("0");
  await swipe(300, 100);
  await expect.poll(active).toBe("1");
  await swipe(100, 300);
  await expect.poll(active).toBe("0");
  await context.close();
});
