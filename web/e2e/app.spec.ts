import { chromium, devices } from "@playwright/test";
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
  const command = await owner.locator("dialog code").nth(1).innerText();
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
  await owner.keyboard.press("Control+c");
  await type(owner, "echo ba''ck");
  await expect(rows(owner)).toContainText("back", { timeout: 3_000 });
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
  await owner.getByRole("radio", { name: "Off", exact: true }).check({ force: true });
  await owner.reload();
  await expect(owner.getByRole("radio", { name: "Off", exact: true })).toBeChecked();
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
