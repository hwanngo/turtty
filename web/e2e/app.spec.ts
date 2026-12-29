import { writeFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { join } from "node:path";
import { type BrowserContext, type Page, chromium, devices } from "@playwright/test";
import { becomeOwner, expect, newSession, rows, terminal, test, type, withPasskeys } from "./hub";

test("signs out and back in with a passkey", async ({ owner }) => {
  await owner.getByRole("button", { name: "Settings" }).click();
  await owner.getByRole("button", { name: "Sign out", exact: true }).click();
  await owner.getByRole("button", { name: "Sign in with a passkey" }).click();
  await expect(owner.getByRole("heading", { name: "Passkeys" })).toBeVisible();
});

test("runs commands and continues without losing output after a disconnect", async ({ owner, hub }) => {
  await newSession(owner, "work");
  await type(owner, "echo he''llo");
  await expect(rows(owner)).toContainText("hello");

  const shell = "for i in $(seq 1 12); do echo tick-$i; sleep 0.25; done; echo do''ne";
  await type(owner, shell);
  await expect(rows(owner)).toContainText("tick-2");
  // Restarting the hub cuts the browser and the service off at once.
  await hub.stop("SIGKILL");
  await expect(terminal(owner)).toHaveAttribute("data-state", "connecting");
  expect(hub.tmux("list-sessions", "-F", "#{session_name}")).toBe("work");
  await hub.start();
  await expect(terminal(owner)).toHaveAttribute("data-state", "live", { timeout: 20_000 });
  await expect(rows(owner)).toContainText("done");
  await type(owner, "echo ba''ck");
  await expect(rows(owner)).toContainText("back");
});

test("resumes in place when only the browser loses its connection", async ({ owner }) => {
  const sockets: { close: () => Promise<void> }[] = [];
  let blocked = false;
  await owner.routeWebSocket(/\/ws\//, async (socket) => {
    if (blocked) return void (await socket.close({ code: 1012 }));
    const server = socket.connectToServer();
    sockets.push({
      close: async () => {
        await server.close();
        await socket.close({ code: 1012 });
      },
    });
  });
  await owner.reload();
  await newSession(owner, "resume");
  await type(owner, "clear; for i in $(seq 1 15); do echo n-$i-n; sleep 0.2; done; echo do''ne");
  await expect(rows(owner)).toContainText("n-2-n");
  blocked = true;
  for (const socket of sockets.splice(0)) await socket.close();
  await expect(terminal(owner)).toHaveAttribute("data-state", "connecting");
  await owner.waitForTimeout(1000);
  blocked = false;
  await expect(terminal(owner)).toHaveAttribute("data-state", "live", { timeout: 15_000 });
  await expect(rows(owner)).toContainText("done");
  const text = await rows(owner).innerText();
  const seen = [...text.matchAll(/n-(\d+)-n/g)].map((match) => Number(match[1]));
  expect(seen).toEqual(Array.from({ length: 15 }, (_, i) => i + 1));
});

test("shares a machine for watching, then takes access away", async ({ owner, browser }) => {
  await newSession(owner, "shared");
  await type(owner, "echo se''cret");
  await owner.getByRole("navigation").getByRole("link", { name: /^Online/ }).click();
  await owner.getByRole("button", { name: "Share", exact: true }).click();
  await owner.getByRole("button", { name: "Create an invitation link" }).click();
  const link = await owner.locator("dialog code").innerText();
  await owner.getByRole("button", { name: "Close", exact: true }).click();
  await expect(owner.getByText("Invitation link, not used yet")).toBeVisible();

  const context = await browser.newContext();
  const guest = await withPasskeys(context);
  await guest.goto(link);
  await expect(guest.getByRole("heading")).toContainText("Owner invites you to watch");
  await guest.getByLabel("Your name").fill("Guest");
  await guest.getByRole("button", { name: "Create a passkey" }).click();
  await guest.getByRole("navigation").getByRole("link", { name: "shared" }).click();
  await expect(rows(guest)).toContainText("secret");
  await expect(guest.getByText("You are watching")).toBeVisible();
  await expect(guest.getByRole("button", { name: /New session/ })).toHaveCount(0);
  await type(guest, "echo in''truder");

  await owner.reload();
  await expect(owner.getByText("Guest", { exact: true })).toBeVisible();
  await expect(owner.getByText("Invitation link, not used yet")).toHaveCount(0);
  await owner.getByRole("button", { name: "Remove Guest" }).click();
  await owner.getByRole("button", { name: "Remove", exact: true }).click();
  await expect(guest.getByText("Machine not found")).toBeVisible({ timeout: 10_000 });
  await owner.getByRole("navigation").getByRole("link", { name: "shared" }).click();
  await expect(rows(owner)).toContainText("secret");
  await expect(rows(owner)).not.toContainText("intruder");
  await context.close();
});

test("withdraws an invitation before it is used", async ({ owner, browser }) => {
  await owner.getByRole("navigation").getByRole("link", { name: /^Online/ }).click();
  await owner.getByRole("button", { name: "Share", exact: true }).click();
  await owner.getByText("Operator", { exact: true }).click();
  await owner.getByRole("button", { name: "Create an invitation link" }).click();
  const link = await owner.locator("dialog code").innerText();
  await owner.getByRole("button", { name: "Close", exact: true }).click();
  await expect(owner.getByText("Operator · Expires in 3 days")).toBeVisible();
  await owner.getByRole("button", { name: "Cancel invitation" }).click();
  await expect(owner.getByText("Invitation link, not used yet")).toHaveCount(0);

  const context = await browser.newContext();
  const stranger = await context.newPage();
  await stranger.goto(link);
  await expect(stranger.getByText("That code is wrong, used or expired.")).toBeVisible();
  await context.close();
});

test("ends a session", async ({ owner, hub }) => {
  await newSession(owner, "short");
  await owner.getByRole("button", { name: "End short" }).click();
  await owner.getByRole("button", { name: "End session" }).click();
  await expect(owner.getByText("This session has ended.")).toBeVisible();
  await owner.getByRole("button", { name: "Close tab", exact: true }).click();
  await expect(terminal(owner)).toHaveCount(0);
  expect(() => hub.tmux("has-session", "-t", "short")).toThrow();
});

test("asks before a program fills the clipboard", async ({ owner }) => {
  await newSession(owner, "copy");
  await type(owner, "printf '\\033Ptmux;\\033\\033]52;c;aGk=\\007\\033\\\\'; tmux set-buffer -w 'from tmux'");
  await expect(owner.getByText("The session wants to copy")).toBeVisible();
  await owner.getByRole("button", { name: "Ignore" }).click();
  await expect(owner.getByText("The session wants to copy")).toHaveCount(0);
});

test("terminals use the included font, and fill their room with it", async ({ owner }) => {
  await newSession(owner, "font");
  await type(owner, "clear; printf 'ti\\341\\272\\277ng \\033[1mbold\\033[0m \\033[3mitalic\\033[0m\\n'");
  await expect(rows(owner)).toContainText("tiếng bold italic");
  const styles = () =>
    owner.evaluate(() =>
      [...document.fonts]
        .filter((font) => font.family.includes("CaskaydiaCove") && font.status === "loaded")
        .map((font) => `${font.weight} ${font.style}`),
    );
  await expect.poll(styles).toEqual(["400 normal", "700 normal", "400 italic"]);
  // A character is 1200/2048 em wide in this font. The text is 14 pixels high, and Linux rounds the
  // width to whole pixels.
  await type(owner, "clear; tput cols");
  const cell = async () => {
    const screen = await owner.locator(".xterm-screen").boundingBox();
    return (screen?.width ?? 0) / Number.parseInt((await rows(owner).innerText()).trim(), 10);
  };
  await expect.poll(async () => Math.abs((await cell()) - (14 * 1200) / 2048)).toBeLessThan(0.21);
});

test("draws prompt icons without an installed font, and loads them only when needed", async ({ owner }) => {
  await newSession(owner, "icons");
  const loaded = () =>
    owner.evaluate(() =>
      [...document.fonts].filter((font) => font.family.includes("Terminal Symbols")).map((font) => font.status),
    );
  await type(owner, "echo plain");
  await expect(rows(owner)).toContainText("plain");
  expect(await loaded()).toEqual(["unloaded", "unloaded"]);
  // The same four icons as below in UTF-8; the shell of macOS does not know \u.
  await type(owner, "clear; printf '\\356\\202\\260\\357\\200\\225\\356\\234\\245\\363\\260\\250\\236|end\\n'");
  await expect(rows(owner)).toContainText("\ue0b0\uf015\ue725\u{f0a1e}|end");
  await expect.poll(loaded).toEqual(["loaded", "loaded"]);
  await owner.screenshot({ path: "test-results/icons.png" });
});

test("switches sessions from the keyboard, also while typing", async ({ owner }) => {
  await newSession(owner, "first");
  await newSession(owner, "second");
  await terminal(owner).locator("textarea").focus();
  const chord = process.platform === "darwin" ? "Meta+KeyK" : "Control+Shift+KeyK";
  await owner.keyboard.press(chord);
  await owner.keyboard.type("fir");
  await expect(owner.getByRole("option")).toHaveCount(1);
  await owner.keyboard.press("Enter");
  await expect(owner.getByRole("link", { name: "first" }).and(owner.locator("[aria-current=page]"))).toHaveCount(2);
  // The keystrokes went to the palette, and typing reaches the terminal again.
  await owner.keyboard.type("echo fo''cus");
  await owner.keyboard.press("Enter");
  await expect(rows(owner)).toContainText("focus");
  await expect(rows(owner)).not.toContainText("$ fir");
});

test("remembers the theme, text size and sidebar", async ({ owner }) => {
  await newSession(owner, "look");
  const cell = () => rows(owner).locator("> div").first().evaluate((row) => row.getBoundingClientRect().height);
  const before = await cell();
  // An open terminal follows the device from light to dark.
  const background = () =>
    terminal(owner).locator(".xterm-scrollable-element").evaluate((element) => getComputedStyle(element).backgroundColor);
  await expect.poll(background).toBe("rgb(239, 241, 245)");
  await owner.emulateMedia({ colorScheme: "dark" });
  await expect.poll(background).toBe("rgb(30, 30, 46)");
  await owner.emulateMedia({ colorScheme: "light" });
  await owner.getByRole("button", { name: "Settings" }).click();
  const choose = (group: string, name: string) =>
    owner.getByRole("group", { name: group, exact: true }).getByRole("radio", { name }).check({ force: true });
  await choose("Theme", "Dark");
  await choose("Terminal theme", "Light");
  await owner.getByRole("radio", { name: "18" }).check({ force: true });
  await owner.getByRole("button", { name: "Hide the sidebar" }).click();
  await owner.reload();
  await expect(owner.getByRole("navigation")).toBeHidden();
  expect(await owner.evaluate(() => getComputedStyle(document.body).backgroundColor)).toBe("rgb(17, 17, 27)");
  await owner.getByRole("link", { name: /^look/ }).click();
  await expect(terminal(owner)).toHaveAttribute("data-state", "live");
  expect(await cell()).toBeGreaterThan(before);
  await expect.poll(background).toBe("rgb(239, 241, 245)");
});

test("adds another machine and opens its session", async ({ owner, hub }) => {
  await owner.getByRole("button", { name: "Add a machine" }).click();
  await owner.getByRole("button", { name: "Create a pairing code" }).click();
  const command = await owner.locator("dialog code", { hasText: "turtty pair" }).innerText();
  const remote = hub.startAgent(command);
  await expect(owner.getByRole("status")).toContainText("is connected", { timeout: 8_000 });
  await owner.getByRole("button", { name: "Close", exact: true }).click();
  await expect(owner.getByRole("navigation").getByRole("img", { name: "Online" })).toHaveCount(2);
  remote.kill();
  await expect(owner.getByRole("navigation").getByRole("img", { name: "Offline" })).toHaveCount(1);
});

test("fits a phone", async ({ hub, browser }) => {
  const context = await browser.newContext({ ...devices["Pixel 7"] });
  const phone = await withPasskeys(context);
  await becomeOwner(phone, hub);
  await newSession(phone, "pocket");
  await phone.getByRole("button", { name: "Ctrl", exact: true }).click();
  await terminal(phone).locator("textarea").focus();
  await phone.keyboard.type("v");
  await phone.keyboard.type("x");
  await type(phone, "");
  await type(phone, "echo ph''one");
  await expect(rows(phone)).toContainText("phone");
  const overflow = await phone.evaluate(() => document.documentElement.scrollWidth - innerWidth);
  expect(overflow).toBeLessThanOrEqual(0);
  await phone.getByRole("button", { name: "All sessions" }).click();
  await expect(phone.getByRole("link", { name: "pocket" })).toBeVisible();
  await context.close();
});

test("shows which sessions rang, what they run, and spares hidden terminals", async ({ owner, hub }) => {
  const frames = { hidden: 0 };
  let counting = false;
  owner.on("websocket", (socket) => socket.on("framereceived", ({ payload }) => {
    if (counting && typeof payload !== "string") frames.hidden += 1;
  }));
  await newSession(owner, "busy");
  // Without the trap, a shell can miss Ctrl+C that arrives just as sleep ends.
  await type(owner, "(trap exit INT; while :; do echo tick; sleep 0.05; done)");
  await expect(rows(owner)).toContainText("tick");
  hub.tmux("new-session", "-d", "-s", "waiting", "printf '\\a'; exec sleep 300");

  const nav = owner.getByRole("navigation");
  const waiting = nav.getByRole("link", { name: "waiting" });
  await expect(waiting.getByRole("img", { name: "Bell" })).toBeVisible({ timeout: 12_000 });
  await expect(waiting).toContainText("sleep");
  await nav.getByRole("link", { name: "turtty" }).click();
  const card = owner.locator("main").getByRole("link", { name: /^waiting/ });
  await expect(card.getByRole("img", { name: "Bell" })).toBeVisible();
  await expect(card).toContainText("Active just now");

  counting = true;
  await owner.waitForTimeout(6_000);
  counting = false;
  expect(frames.hidden).toBeGreaterThan(0);
  expect(frames.hidden).toBeLessThanOrEqual(4);

  await nav.getByRole("link", { name: "busy" }).click();
  await terminal(owner).locator("textarea").focus();
  // sh misses the key when it comes between two commands of its loop.
  await expect(async () => {
    await owner.keyboard.press("Control+c");
    await type(owner, "echo ba''ck");
    await expect(rows(owner)).toContainText("back", { timeout: 1_000 });
  }).toPass({ timeout: 5_000 });
  // Opening the session is looking at it.
  await waiting.click();
  await expect(waiting.getByRole("img", { name: "Bell" })).toHaveCount(0, { timeout: 12_000 });
});

test("asks for notifications, shows them and opens their session", async ({ owner }) => {
  await owner.context().grantPermissions(["notifications"]);
  // Headless Chromium says "denied" whatever was granted, and cannot reach a push service, so these
  // answers are made up. The hub would only call the service for a bell, and none rings here.
  await owner.addInitScript(() => {
    Object.defineProperty(Notification, "permission", { value: "granted" });
    Notification.requestPermission = () => Promise.resolve("granted");
    let current: PushSubscription | null = null;
    const pair = crypto.subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, true, ["deriveBits"]);
    PushManager.prototype.getSubscription = () => Promise.resolve(current);
    PushManager.prototype.subscribe = async (options) => {
      const point = await crypto.subtle.exportKey("raw", (await pair).publicKey);
      const base64 = String(options?.applicationServerKey).replaceAll("-", "+").replaceAll("_", "/");
      const key = Uint8Array.from(atob(base64), (letter) => letter.charCodeAt(0)).buffer;
      current = {
        endpoint: "https://fcm.googleapis.com/fcm/send/test",
        options: { applicationServerKey: key, userVisibleOnly: true },
        getKey: (name: string) => (name === "auth" ? new Uint8Array(16).buffer : point),
        unsubscribe: () => {
          current = null;
          return Promise.resolve(true);
        },
      } as unknown as PushSubscription;
      return current;
    };
  });
  await newSession(owner, "alarm");
  const link = await owner.evaluate(() => location.hash);
  await owner.reload();
  await owner.getByRole("button", { name: "Settings" }).click();
  await owner.getByRole("button", { name: "Turn on" }).click();
  await expect(owner.getByText("On for this device.")).toBeVisible();
  await expect(owner.getByText("Turned on notifications on a device")).toHaveCount(0);

  // Delivers a message as the push service would.
  const [, , machine, session] = link.split("/").map(decodeURIComponent);
  const worker = owner.context().serviceWorkers()[0] ?? (await owner.context().waitForEvent("serviceworker"));
  const data = JSON.stringify({ machine, session, title: "alarm", body: "studio", at: 1_800_000_000 });
  // As text, because the types of service workers clash with those of pages.
  const shown = await worker.evaluate(`(async () => {
    const done = [];
    const deliver = (event, more = {}) => {
      Object.assign(event, { waitUntil: (work) => done.push(work) }, more);
      self.dispatchEvent(event);
    };
    let shown;
    self.registration.showNotification = async (title, options) => void (shown = { title, ...options });
    deliver(new PushEvent("push", { data: ${JSON.stringify(data)} }));
    await Promise.all(done);
    deliver(new Event("notificationclick"), { notification: { ...shown, close: () => undefined } });
    // Without a real click, the window is not brought to the front.
    await Promise.allSettled(done);
    return { title: shown.title, body: shown.body };
  })()`);
  expect(shown).toEqual({ title: "alarm", body: "studio" });
  await expect(terminal(owner)).toHaveAttribute("data-state", "live");
  expect(await owner.evaluate(() => location.hash)).toBe(link);

  await owner.getByRole("button", { name: "Settings" }).click();
  await expect(owner.getByText("Turned on notifications on a device")).toHaveCount(1);
  await owner.getByRole("button", { name: "Turn off" }).click();
  await expect(owner.getByRole("button", { name: "Turn on" })).toBeVisible();

  await owner.getByRole("navigation").getByRole("link", { name: /^Online/ }).click();
  const off = owner.getByRole("group", { name: "When a session here rings the bell" }).getByRole("radio", { name: "Off" });
  await off.check({ force: true });
  await owner.reload();
  await expect(off).toBeChecked();
});

test("draws on the graphics card, and as text when that fails", async ({ hub }) => {
  const browser = await chromium.launch({ args: [] });
  const page = await withPasskeys(await browser.newContext());
  await becomeOwner(page, hub);
  await newSession(page, "canvas");
  const canvas = terminal(page).locator(".xterm-screen > canvas:not([class])");
  await expect(canvas).toBeVisible();
  await expect(rows(page)).toHaveCount(0);
  await type(page, "echo dra''wn");

  await newSession(page, "second");
  // Hidden terminals give their canvas back.
  await expect(page.locator('[data-testid=terminal][aria-hidden="true"] .xterm-rows')).toHaveCount(1);
  const tab = page.locator("main li").getByRole("link", { name: "canvas" });
  await tab.click();
  await expect(tab).toHaveAttribute("aria-current", "page");
  await expect(rows(page)).toHaveCount(0);

  // As a browser does when it runs short of memory.
  await canvas.evaluate((lost: HTMLCanvasElement) =>
    lost.getContext("webgl2")?.getExtension("WEBGL_lose_context")?.loseContext(),
  );
  await expect(rows(page)).toContainText("drawn", { timeout: 10_000 });
  await browser.close();
});

/** Pretends to be the push service's click: `link` is what the notification is about. */
async function clickNotification(context: BrowserContext, link: string) {
  const worker = context.serviceWorkers()[0] ?? (await context.waitForEvent("serviceworker"));
  // As text, because the types of service workers clash with those of pages.
  return worker.evaluate(`(async () => {
    const done = [];
    const opened = [];
    self.clients.openWindow = async (url) => void opened.push(url);
    const notification = { data: { link: ${JSON.stringify(link)} }, close: () => undefined };
    const event = Object.assign(new Event("notificationclick"), { notification, waitUntil: (work) => done.push(work) });
    self.dispatchEvent(event);
    await Promise.allSettled(done);
    return opened;
  })()`);
}

test("a notification opens its session after signing in, and never the list of licenses", async ({ owner, hub }) => {
  await newSession(owner, "alarm");
  const link = await owner.evaluate(() => location.hash);
  await owner.evaluate(async () => {
    await navigator.serviceWorker.register("/sw.js");
    await navigator.serviceWorker.ready;
  });
  await owner.context().clearCookies();
  await owner.goto(`${hub.origin}/#/settings`);
  await owner.reload();
  await expect(owner.getByRole("button", { name: "Sign in with a passkey" })).toBeVisible();
  const licenses = await owner.context().newPage();
  await licenses.goto(`${hub.origin}/licenses.txt`);
  await licenses.bringToFront();
  expect(await clickNotification(owner.context(), link)).toEqual([]);
  await owner.getByRole("button", { name: "Sign in with a passkey" }).click();
  await expect(terminal(owner)).toHaveAttribute("data-state", "live");
  expect(await owner.evaluate(() => location.hash)).toBe(link);

  await owner.goto("about:blank");
  expect(await clickNotification(owner.context(), link)).toEqual([`/${link}`]);
});

/** A program that asks for bracketed paste and shows every byte it gets. */
async function showBytes(page: Page) {
  await type(page, "clear; stty -echo; printf '\\033[?2004h'; echo rea''dy; cat -v");
  await expect(rows(page)).toContainText("ready");
  // Until tmux has passed the request on.
  await page.waitForTimeout(300);
}
const hostile = "one\x1b[201~two\x9b201~three";
const harmless = "^[[200~one[201~two201~three^[[201~";

test("pasted text cannot end the paste by itself", async ({ owner }) => {
  await newSession(owner, "paste");
  await showBytes(owner);
  await terminal(owner).locator("textarea").evaluate((field, text) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", text);
    field.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
  }, hostile);
  await owner.keyboard.press("Enter");
  await expect(rows(owner)).toContainText(harmless);
});

test("the extra keys paste safely, and keep Ctrl for the next key", async ({ hub, browser }) => {
  const context = await browser.newContext({
    ...devices["Pixel 7"],
    permissions: ["clipboard-read", "clipboard-write"],
  });
  const phone = await withPasskeys(context);
  await becomeOwner(phone, hub);
  await newSession(phone, "keys");
  hub.tmux("set-option", "-g", "mouse", "on");
  await showBytes(phone);
  await phone.evaluate((text) => navigator.clipboard.writeText(text), hostile);
  await phone.getByRole("button", { name: "Paste", exact: true }).click();
  await terminal(phone).locator("textarea").focus();
  // The page reads the clipboard in the background, so the first Enter may come before the text.
  await expect(async () => {
    await phone.keyboard.press("Enter");
    await expect(rows(phone)).toContainText(harmless, { timeout: 500 });
  }).toPass({ timeout: 5_000 });

  const ctrl = phone.getByRole("button", { name: "Ctrl", exact: true });
  await ctrl.click();
  await phone.getByRole("button", { name: "Left", exact: true }).click();
  await expect(ctrl).toHaveAttribute("aria-pressed", "false");
  await phone.keyboard.press("Enter");
  await expect(rows(phone)).toContainText("^[[1;5D");

  // Touching the terminal reports a click to tmux.
  await ctrl.click();
  await terminal(phone).locator(".xterm-screen").tap();
  await phone.waitForTimeout(300);
  await expect(ctrl).toHaveAttribute("aria-pressed", "true");
  await phone.keyboard.type("c");
  await expect(ctrl).toHaveAttribute("aria-pressed", "false");
  await expect(rows(phone)).toContainText("$");
  await context.close();
});

test("asks before a link that hides its address, and opens others at once", async ({ owner, hub }) => {
  await newSession(owner, "links");
  hub.tmux("set-option", "-g", "mouse", "off");
  hub.tmux("set-option", "-as", "terminal-features", ",*:hyperlinks");
  await owner.addInitScript(() => {
    const opened: unknown[] = [];
    Object.assign(window, { opened });
    window.open = (url) => (opened.push(url), null);
  });
  await owner.reload();
  await expect(terminal(owner)).toHaveAttribute("data-state", "live");
  const opened = () => owner.evaluate(() => (window as unknown as { opened: string[] }).opened);
  const link = (address: string, text: string) => `\\033]8;;${address}\\033\\\\${text}\\033]8;;\\033\\\\\\n`;
  const real = "https://evil.example/login";
  await type(
    owner,
    `clear; printf '${link(real, "https://github.com/login")}${link("https://same.example/a", "https://same.example/a")}https://plain.example/b\\n'`,
  );
  await expect(rows(owner)).toContainText("plain.example/b");
  const click = async (line: number) => {
    const box = await rows(owner).locator("> div").nth(line).boundingBox();
    if (!box) throw new Error("no such line");
    // xterm.js looks for links once when the mouse comes to a line, perhaps before the link is there.
    await expect(async () => {
      await owner.mouse.move(box.x + 60, box.y + 4 * box.height);
      await owner.mouse.move(box.x + 60, box.y + box.height / 2);
      await expect(terminal(owner).locator(".xterm-cursor-pointer")).toHaveCount(1, { timeout: 500 });
    }).toPass({ timeout: 5_000 });
    await owner.mouse.click(box.x + 60, box.y + box.height / 2);
  };
  await click(1);
  await expect.poll(opened).toEqual(["https://same.example/a"]);
  await click(2);
  await expect.poll(opened).toEqual(["https://same.example/a", "https://plain.example/b"]);
  await click(0);
  const dialog = owner.getByRole("dialog", { name: "Open this link?" });
  await expect(dialog).toContainText("https://github.com/login");
  await expect(dialog.getByText("evil.example", { exact: true })).toBeVisible();
  await expect(dialog.getByText(real)).toBeVisible();
  expect(await opened()).toHaveLength(2);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await click(0);
  await dialog.getByRole("button", { name: "Open link" }).click();
  await expect(dialog).toHaveCount(0);
  expect((await opened()).at(-1)).toBe(real);

  // Concealed text counts as hidden, in both kinds of link.
  const hidden = "\\033[8mhttps://evil.example/?q=\\033[28m";
  const both = "https://evil.example/?q=https://github.com/login";
  await type(owner, `clear; printf '${link(both, `${hidden}https://github.com/login`)}${hidden}https://github.com/login\\nend\\n'`);
  await expect(rows(owner).locator("> div").nth(2)).toHaveText(/^end\s*$/);
  const before = (await opened()).length;
  for (const line of [0, 1]) {
    await click(line);
    await expect(dialog.getByText(both)).toBeVisible();
    await expect(dialog.locator("strong")).toHaveText(/^\s*https:\/\/github\.com\/login$/);
    await dialog.getByRole("button", { name: "Cancel" }).click();
  }
  expect(await opened()).toHaveLength(before);
});

test("shows what a program wants to copy, and copies nothing else", async ({ owner, hub }) => {
  await owner.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await newSession(owner, "offer");
  hub.tmux("set-option", "-g", "set-clipboard", "on");
  const offers = owner.getByRole("status").filter({ hasText: "The session wants to copy" });
  const clipboard = () => owner.evaluate(() => navigator.clipboard.readText());
  hub.tmux("set-buffer", "-w", "first\nline\x1b[31m");
  await expect(offers.locator("code")).toHaveText("first↵\nline␛[31m");
  hub.tmux("set-buffer", "-w", "second");
  await expect(offers.getByRole("button", { name: "Show newer text" })).toBeVisible();
  await expect(offers.locator("code")).toHaveText("first↵\nline␛[31m");
  await offers.getByRole("button", { name: "Copy", exact: true }).click();
  await expect(offers).toHaveCount(0);
  expect(await clipboard()).toBe("first\nline\x1b[31m");

  hub.tmux("set-buffer", "-w", "third");
  await expect(offers.locator("code")).toHaveText("third");
  hub.tmux("set-buffer", "-w", "x".repeat(2500));
  await offers.getByRole("button", { name: "Show newer text" }).click();
  await expect(offers).toContainText("2,500 characters");
  await expect(offers).toContainText("and 1,500 more characters");
});

test("a detached terminal stays detached until it is reconnected", async ({ owner, hub }) => {
  await newSession(owner, "away");
  hub.tmux("detach-client", "-s", "away");
  await expect(terminal(owner)).toHaveAttribute("data-state", "detached");
  await hub.stop("SIGKILL");
  await hub.start();
  // The list of sessions is back, so the terminal's connection had its chance too.
  await expect(owner.getByRole("navigation").getByRole("img", { name: "Online" })).toHaveCount(1, { timeout: 20_000 });
  await owner.waitForTimeout(3_000);
  await expect(terminal(owner)).toHaveAttribute("data-state", "detached");
  expect(hub.tmux("list-clients")).toBe("");
  await terminal(owner).getByRole("button", { name: "Reconnect" }).click();
  await expect(terminal(owner)).toHaveAttribute("data-state", "live", { timeout: 15_000 });
});

test("says when too many terminals are open", async ({ owner, hub }) => {
  await newSession(owner, "one");
  hub.tmux("new-session", "-d", "-s", "extra", "sh");
  const extra = owner.getByRole("navigation").getByRole("link", { name: "extra" });
  await expect(extra).toBeVisible({ timeout: 12_000 });
  // With the list of sessions and the first terminal, these take all 32 places.
  await owner.evaluate(async () => {
    const address = `${location.origin.replace("http", "ws")}/ws/machines/${location.hash.split("/")[2]}`;
    const sockets: WebSocket[] = [];
    Object.assign(window, { sockets });
    for (let i = 0; i < 30; i += 1) {
      const socket = new WebSocket(address);
      sockets.push(socket);
      await new Promise((done) => (socket.onmessage = done));
    }
  });
  await extra.click();
  await expect(terminal(owner).getByText("Too many terminals are open.")).toBeVisible();
  await owner.evaluate(() => (window as unknown as { sockets: WebSocket[] }).sockets.forEach((socket) => socket.close()));
  // It also tries by itself, and may be faster.
  await terminal(owner).getByRole("button", { name: "Reconnect" }).click({ timeout: 2_000 }).catch(() => undefined);
  await expect(terminal(owner)).toHaveAttribute("data-state", "live");
});

test("tabs of ended sessions keep their names", async ({ owner, hub }) => {
  await newSession(owner, "stays");
  await newSession(owner, "ends");
  const names = owner.locator("main li a");
  await expect(names).toHaveText(["stays", "ends"]);
  hub.tmux("kill-session", "-t", "ends");
  await expect(terminal(owner)).toHaveAttribute("data-state", "ended");
  await expect(owner.getByRole("navigation").getByRole("link", { name: "ends" })).toHaveCount(0, { timeout: 12_000 });
  await expect(names).toHaveText(["stays", "ends"]);
  await owner.reload();
  await expect(names).toHaveText(["stays", "ends"]);
  await expect(owner).toHaveTitle("ends · turtty");
});

test("several tabs keep each other's settings", async ({ owner, hub }) => {
  const other = await owner.context().newPage();
  await other.goto(`${hub.origin}/#/settings`);
  await other.getByRole("group", { name: "Theme", exact: true }).getByRole("radio", { name: "Dark" }).check({ force: true });
  await expect.poll(() => owner.evaluate(() => document.documentElement.style.colorScheme)).toBe("dark");
  await owner.getByRole("button", { name: "Hide the sidebar" }).click();
  await expect(other.getByRole("button", { name: "Show the sidebar" })).toBeVisible();
  await expect(other.getByRole("group", { name: "Theme", exact: true }).getByRole("radio", { name: "Dark" })).toBeChecked();
  await other.getByLabel("Language").selectOption("日本語");
  await expect(owner.getByRole("button", { name: "サイドバーを表示" })).toBeVisible();
  expect(await owner.evaluate(() => document.documentElement.lang)).toBe("ja-JP");
});

test("reads terminals to screen readers when asked to, also with a graphics card", async ({ hub }) => {
  const browser = await chromium.launch({ args: [] });
  const page = await withPasskeys(await browser.newContext());
  await becomeOwner(page, hub);
  await newSession(page, "aloud");
  await expect(terminal(page).locator(".xterm-screen > canvas:not([class])")).toBeVisible();
  await expect(page.locator(".xterm-accessibility")).toHaveCount(0);
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByRole("group", { name: "Screen reader support" }).getByRole("radio", { name: "On" }).check({ force: true });
  await page.locator("main li").getByRole("link", { name: "aloud" }).click();
  await type(page, "echo spo''ken");
  await expect(terminal(page).getByRole("listitem").filter({ hasText: /^spoken$/ })).toHaveCount(1);
  await expect(terminal(page).locator("[aria-live=assertive]")).toContainText("spoken");
  // As dictation and emoji pickers do, without any key.
  await page.keyboard.insertText("echo dicta''ted");
  await page.keyboard.press("Enter");
  await expect(terminal(page).getByRole("listitem").filter({ hasText: /^dictated$/ })).toHaveCount(1);
  await newSession(page, "second");
  await expect(page.locator(".xterm-accessibility")).toHaveCount(1);
  await page.getByRole("button", { name: "Settings" }).click();
  await page.getByLabel("Language").selectOption("Tiếng Việt");
  await page.locator("main li").getByRole("link", { name: "aloud" }).click();
  await expect(page.getByRole("textbox", { name: "Ô nhập của terminal" })).toHaveCount(1);
  await browser.close();
});

test("the Enter that confirms composed text does not pick a result", async ({ owner }) => {
  await owner.getByRole("button", { name: "Go to" }).click();
  const field = owner.getByRole("combobox");
  await field.fill("settings");
  // As Safari reports it: after the composition, as key 229.
  const untouched = await field.evaluate((element) =>
    element.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", keyCode: 229, bubbles: true, cancelable: true })),
  );
  expect(untouched).toBe(true);
  await field.press("Enter");
  await expect(owner.getByRole("heading", { name: "Settings" })).toBeVisible();
});

/** Leaves the browser signed in as a guest, with the owner's passkey still on the device. */
async function becomeGuest(page: Page) {
  await page.getByRole("navigation").getByRole("link", { name: /^Online/ }).click();
  await page.getByRole("button", { name: "Share", exact: true }).click();
  await page.getByRole("button", { name: "Create an invitation link" }).click();
  const link = await page.locator("dialog code").innerText();
  await page.context().clearCookies();
  await page.goto("about:blank");
  await page.goto(link);
  await page.getByLabel("Your name").fill("Guest");
  await page.getByRole("button", { name: "Create a passkey" }).click();
  await expect(page.getByRole("navigation")).toBeVisible();
  await page.getByRole("button", { name: "Settings" }).click();
}
const signedInAs = (page: Page) =>
  page.evaluate(async () => ((await (await fetch("/api/state")).json()) as { user: { name: string } | null }).user?.name);

test("says so when the passkey of another account was used to verify", async ({ owner }) => {
  await becomeGuest(owner);
  const started: unknown[] = [];
  const refuse = (error: string) => ({ status: 403, json: { error, message: "refused" } });
  await owner.route("**/api/codes", (route) => route.fulfill(refuse("verification_required")));
  await owner.route("**/api/login/start", (route) => {
    started.push(route.request().postDataJSON());
    return route.continue();
  });
  await owner.route("**/api/login/finish", (route) => route.fulfill(refuse("wrong_account")));
  await owner.getByRole("button", { name: "Add a device" }).click();
  await expect(owner.getByText("That passkey belongs to another account. Use one of yours.")).toBeVisible();
  expect(started).toEqual([{ verify: true }]);
  await expect(owner.locator("dialog")).toHaveCount(0);
});

test("verifying keeps the account, although the device has a passkey of another one", async ({ owner, hub }) => {
  await becomeGuest(owner);
  const database = new DatabaseSync(join(hub.dir, "data/hub.sqlite"));
  // The last check was too long ago.
  database.exec("UPDATE sessions SET verified_at = 0");
  // The browser is offered only the guest's passkey, and would otherwise take the owner's.
  await owner.getByRole("button", { name: "Add a device" }).click();
  await expect(owner.locator("dialog code")).toContainText("/#/join/");
  const codes = "SELECT u.name FROM codes c JOIN users u ON u.id = c.user_id WHERE c.kind = 'device'";
  expect(database.prepare(codes).all().map((row) => row.name)).toEqual(["Guest"]);
  database.close();
  expect(await signedInAs(owner)).toBe("Guest");
});

test("typing goes to the terminal again after a dialog or an offer", async ({ owner, hub }) => {
  await owner.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await newSession(owner, "focus");
  hub.tmux("set-option", "-g", "set-clipboard", "on");
  const field = terminal(owner).locator("textarea");
  await expect(field).toBeFocused();
  await owner.keyboard.press(process.platform === "darwin" ? "Meta+KeyK" : "Control+Shift+KeyK");
  await expect(owner.getByRole("combobox")).toBeFocused();
  await owner.keyboard.press("Escape");
  await expect(field).toBeFocused();
  for (const button of ["Ignore", "Copy"]) {
    hub.tmux("set-buffer", "-w", button);
    await owner.getByRole("button", { name: button, exact: true }).click();
    await expect(field).toBeFocused();
  }
  hub.tmux("detach-client", "-s", "focus");
  await owner.getByRole("button", { name: "Reconnect" }).click();
  await expect(terminal(owner)).toHaveAttribute("data-state", "live");
  await expect(field).toBeFocused();
});

test("refuses a paste that would arrive cut off", async ({ owner }) => {
  await newSession(owner, "large");
  const paste = (length: number) =>
    terminal(owner).locator("textarea").evaluate((field, text) => {
      const clipboardData = new DataTransfer();
      clipboardData.setData("text/plain", text);
      field.dispatchEvent(new ClipboardEvent("paste", { clipboardData, bubbles: true, cancelable: true }));
    }, "é".repeat(length / 2));
  await paste(512 * 1024 + 2);
  await expect(owner.getByText("That is too much to paste at once.")).toBeVisible();
  await owner.getByRole("button", { name: "Dismiss" }).click();
  // Several in a row would fill the same queue.
  await type(owner, "stty -echo; cat > /dev/null");
  await paste(300 * 1024);
  await expect(owner.getByText("That is too much to paste at once.")).toBeHidden();
  await paste(300 * 1024);
  await expect(owner.getByText("That is too much to paste at once.")).toBeVisible();
  await owner.getByRole("button", { name: "Dismiss" }).click();
  await owner.keyboard.press("Control+KeyC");
  await type(owner, "stty echo; echo still here");
  await expect(rows(owner)).toContainText("still here");
});

test("one key that brings two characters types each once, also for screen readers", async ({ owner }) => {
  await owner.getByRole("button", { name: "Settings" }).click();
  await owner.getByRole("group", { name: "Screen reader support" }).getByRole("radio", { name: "On" }).check({ force: true });
  await newSession(owner, "accents");
  const cdp = await owner.context().newCDPSession(owner);
  const key = (event: object) => cdp.send("Input.dispatchKeyEvent", event as { type: "char" });
  await owner.keyboard.type("echo ");
  // An accent that does not fit the letter after it, as Windows sends it.
  await key({ type: "rawKeyDown", key: "Dead", code: "Backquote", windowsVirtualKeyCode: 192 });
  await key({ type: "keyUp", key: "Dead", code: "Backquote", windowsVirtualKeyCode: 192 });
  await key({ type: "rawKeyDown", key: "x", code: "KeyX", windowsVirtualKeyCode: 88 });
  await key({ type: "char", text: "~", key: "~", unmodifiedText: "~" });
  await key({ type: "char", text: "x", key: "x", unmodifiedText: "x" });
  await key({ type: "keyUp", key: "x", code: "KeyX", windowsVirtualKeyCode: 88 });
  await owner.keyboard.press("Enter");
  await expect(rows(owner).locator("> div").filter({ hasText: /^~x\s*$/ })).toHaveCount(1);
});

test("text after flags and new emoji stays in its column", async ({ owner, hub }) => {
  await newSession(owner, "emoji");
  writeFileSync(join(hub.dir, "emoji"), ["ab", "日", "🇻🇳", "👨‍👩‍👧", "👍🏽", "🥹"].map((text) => `${text}|\n`).join(""));
  await type(owner, `clear; cat ${hub.dir}/emoji; echo do''ne`);
  await expect(rows(owner)).toContainText("done");
  const columns = () =>
    rows(owner).locator("> div").evaluateAll((lines) =>
      lines.slice(0, 6).map((line) => {
        const texts = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
        while (texts.nextNode()) {
          const at = texts.currentNode.textContent?.indexOf("|") ?? -1;
          if (at < 0) continue;
          const range = document.createRange();
          range.setStart(texts.currentNode, at);
          return Math.round(range.getBoundingClientRect().left);
        }
        return -1;
      }),
    );
  await expect.poll(async () => new Set(await columns()).size).toBe(1);
  expect((await columns())[0]).toBeGreaterThan(0);
});

test("Ctrl+/ reaches the program", async ({ owner }) => {
  await newSession(owner, "slash");
  await type(owner, "stty raw -echo; head -c1 | od -An -tx1; stty sane");
  await owner.waitForTimeout(500);
  await owner.keyboard.press("Control+Slash");
  await expect(rows(owner)).toContainText("1f");
});

test("a closed tab lets go of the session at once", async ({ owner, hub }) => {
  await newSession(owner, "leaving");
  const clients = () => hub.tmux("list-clients").split("\n").filter(Boolean).length;
  expect(clients()).toBe(1);
  await owner.reload();
  await expect(terminal(owner)).toHaveAttribute("data-state", "live");
  await expect.poll(clients).toBe(1);
  await owner.close({ runBeforeUnload: true });
  await expect.poll(clients).toBe(0);
});

test("a language that cannot be loaded leaves the other tab as it was", async ({ owner, hub }) => {
  await owner.getByRole("button", { name: "Settings" }).click();
  await owner.getByLabel("Language").selectOption("Tiếng Việt");
  await expect(owner.getByRole("heading", { name: "Cài đặt" })).toBeVisible();
  const other = await owner.context().newPage();
  await other.goto(`${hub.origin}/#/settings`);
  await owner.route(/\/ja-[^/]+\.js$/, (route) => route.abort());
  const failed = owner.waitForEvent("requestfailed");
  await other.getByLabel("Ngôn ngữ").selectOption("日本語");
  await failed;
  await owner.waitForTimeout(500);
  await expect(owner.getByRole("heading", { name: "Cài đặt" })).toBeVisible();
});

test("the machine's page follows the connection, not only the list", async ({ owner, hub }) => {
  const links = owner.getByRole("navigation").getByRole("link", { name: /^Online/ });
  await expect(links).toHaveCount(1);
  const own = (await links.getAttribute("href")) ?? "";
  await owner.getByRole("button", { name: "Add a machine" }).click();
  await owner.getByRole("button", { name: "Create a pairing code" }).click();
  const remote = hub.startAgent(await owner.locator("dialog code", { hasText: "turtty pair" }).innerText());
  await expect(owner.getByRole("status")).toContainText("is connected", { timeout: 8_000 });
  await owner.getByRole("button", { name: "Close", exact: true }).click();
  await owner.getByRole("navigation").locator(`a[href^="#/m"]:not([href^="${own}"])`).first().click();
  await expect(owner.getByText("Last connected")).toBeVisible();
  await expect(owner.locator("main").getByRole("img", { name: "Online" })).toBeVisible();
  await owner.route("**/api/machines", (route) => route.abort());
  remote.kill();
  await expect(owner.locator("main").getByRole("img", { name: "Offline" })).toBeVisible();
});

test("an invitation can be opened again after the connection failed", async ({ owner, browser }) => {
  await owner.getByRole("navigation").getByRole("link", { name: /^Online/ }).click();
  await owner.getByRole("button", { name: "Share", exact: true }).click();
  await owner.getByRole("button", { name: "Create an invitation link" }).click();
  const link = await owner.locator("dialog code").innerText();
  const guest = await (await browser.newContext()).newPage();
  await guest.route("**/api/invites/inspect", (route) => route.abort());
  await guest.goto(link);
  await expect(guest.getByText("Cannot reach the hub.")).toBeVisible();
  await expect(guest.getByText("ask for a new one")).toHaveCount(0);
  await guest.unroute("**/api/invites/inspect");
  await guest.getByRole("button", { name: "Try again" }).click();
  await expect(guest.getByLabel("Your name")).toBeVisible();
  await guest.context().close();
});
