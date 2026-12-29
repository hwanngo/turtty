import { type BrowserContextOptions, type Page, devices } from "@playwright/test";
import type { Dictionary } from "../src/i18n/en";
import { en } from "../src/i18n/en";
import { es } from "../src/i18n/es";
import { ja } from "../src/i18n/ja";
import { pt } from "../src/i18n/pt";
import { vi } from "../src/i18n/vi";
import { zh } from "../src/i18n/zh";
import { type TestHub, becomeOwner, expect, newSession, rows, terminal, test, type, withPasskeys } from "./hub";

const touch = { isMobile: true, hasTouch: true, deviceScaleFactor: 2 };
const sizes: Record<string, BrowserContextOptions> = {
  "small phone": { ...touch, viewport: { width: 320, height: 568 } },
  phone: { ...devices["Pixel 7"] },
  "phone on its side": { ...devices["Pixel 7 landscape"] },
  foldable: { ...touch, viewport: { width: 673, height: 841 } },
  "tablet upright": { ...touch, viewport: { width: 768, height: 1024 } },
  tablet: { ...touch, viewport: { width: 1180, height: 820 } },
  laptop: { viewport: { width: 1280, height: 720 } },
  "narrow window": { viewport: { width: 420, height: 700 } },
  "large monitor": { viewport: { width: 2560, height: 1440 } },
};

/** Signs a second kind of device in with the owner's cookies. */
async function openDevice(page: Page, hub: TestHub, options: BrowserContextOptions) {
  const browser = page.context().browser();
  if (!browser) throw new Error("no browser");
  const context = await browser.newContext(options);
  await context.addCookies(await page.context().cookies());
  const device = await context.newPage();
  await device.goto(hub.origin);
  await expect(device.locator("aside, main").first()).toBeAttached();
  return device;
}

/** Everything that can be pressed is on screen sideways, big enough, and not hidden until hovered. */
async function problems(page: Page, isTouch: boolean) {
  return page.evaluate((smallest) => {
    const found: string[] = [];
    if (document.documentElement.scrollWidth > innerWidth) found.push("the page scrolls sideways");
    const top = document.querySelector("dialog[open]") ?? document;
    for (const element of top.querySelectorAll<HTMLElement>("button, a[href], input:not(.sr-only), select, summary")) {
      const box = element.getBoundingClientRect();
      if (box.width === 0 || !element.checkVisibility({ visibilityProperty: true })) continue;
      const name = element.getAttribute("aria-label") ?? element.textContent;
      const target = element.closest("label")?.getBoundingClientRect() ?? box;
      if (target.height < smallest || target.width < smallest) {
        found.push(`${name} is ${Math.round(target.width)}x${Math.round(target.height)}`);
      }
      if (smallest > 24 && getComputedStyle(element).opacity === "0") found.push(`${name} is invisible`);
      if (!element.closest(".overflow-x-auto") && (box.left < 0 || box.right > innerWidth + 0.5)) {
        found.push(`${name} is cut off`);
      }
      // The point is on screen, yet something else is there: covered, or clipped by its container.
      const [x, y] = [box.right - 6, box.top + box.height / 2];
      if (!element.closest(".overflow-x-auto") && y > 0 && y < innerHeight && element.matches("button, a")) {
        const hit = document.elementFromPoint(x, y);
        const scrolledAway = [...document.querySelectorAll(".overflow-y-auto, dialog")].some((area) => {
          const edge = area.getBoundingClientRect();
          return area.contains(element) && (y < edge.top || y > edge.bottom);
        });
        if (!scrolledAway && !(hit && (element.contains(hit) || hit.closest("li")?.contains(element)))) {
          found.push(`${name} is covered by ${hit?.tagName} ${hit?.className}`);
        }
      }
    }
    return found;
  }, isTouch ? 44 : 24);
}

const languages: Record<string, Dictionary> = {
  "en-US": en,
  "es-ES": es,
  "pt-BR": pt,
  "vi-VN": vi,
  "zh-CN": zh,
  "ja-JP": ja,
};

/** A text with something in it, whatever that is. */
const template = (text: (name: string) => string) =>
  new RegExp(text("\0").split("\0").map((part) => part.replace(/[?.()]/g, "\\$&")).join(".+"));

/** Waits until nothing moves any more. A blinking cursor never ends, so only finite animations count. */
async function settled(page: Page) {
  await page.waitForTimeout(250);
  await page.waitForFunction(() =>
    document.getAnimations().every((a) => a.playState !== "running" || a.effect?.getComputedTiming().endTime === Infinity),
  );
}

for (const [locale, t] of Object.entries(languages)) {
  test(`fits every device in ${locale}`, async ({ owner, hub }) => {
    test.setTimeout(90_000);
    await newSession(owner, "a-session-with-a-rather-long-name");
    await owner.evaluate(async () => {
      const name = "Restart the development server and follow its log";
      const body = JSON.stringify({ name, text: `docker compose restart web && docker compose logs -f web`, enter: true });
      const answer = await fetch("/api/commands", { method: "POST", body, headers: { "content-type": "application/json" } });
      if (!answer.ok) throw new Error(await answer.text());
    });
    await Promise.all(
      Object.entries(sizes).map(async ([name, options]) => {
        const page = await openDevice(owner, hub, { ...options, locale });
        const check = async (screen: string) => {
          await settled(page);
          await page.screenshot({ path: `test-results/devices/${locale}/${name}-${screen}.png` });
          expect.soft(await problems(page, options.hasTouch ?? false), `${name}, ${screen}`).toEqual([]);
        };
        await expect(page.getByRole("link", { name: "a-session-with" }).first()).toBeVisible();
        await check("start");
        await page.goto(`${hub.origin}/#/settings`);
        await expect(page.getByRole("heading", { name: t.settings })).toBeVisible();
        await check("settings");
        await page.goto(`${hub.origin}/#/`);
        await page.getByRole("button", { name: template(t.newSessionOn) }).click();
        await check("new-session");
        await page.keyboard.press("Escape");
        await page.getByRole("button", { name: t.addMachine }).click();
        await page.getByRole("button", { name: t.createPairCode }).click();
        await expect(page.locator("dialog code", { hasText: "turtty pair" })).toBeAttached();
        await check("add");
        await page.keyboard.press("Escape");
        await page.getByRole("navigation").getByRole("link", { name: new RegExp(`^${t.online}`) }).click();
        await expect(page.getByRole("button", { name: t.share, exact: true })).toBeVisible();
        await check("machine");
        await page.goto(`${hub.origin}/#/`);
        await page.getByRole("navigation").getByRole("link", { name: "a-session-with" }).click();
        await expect(terminal(page)).toHaveAttribute("data-state", "live");
        await check("terminal");
        const press = (name: string) => page.getByRole("button", { name, exact: true }).click();
        await press(t.readTitle);
        await expect(page.getByRole("dialog").getByRole("document")).toHaveAttribute("aria-busy", "false");
        await page.getByLabel(t.searchText).fill("a");
        await check("read");
        await press(t.close);
        await press(t.windows);
        await expect(page.getByRole("dialog").getByRole("listitem")).toHaveCount(1);
        await check("windows");
        await press(t.close);
        await press(t.savedCommands);
        await expect(page.getByRole("dialog").getByRole("listitem")).toHaveCount(1);
        await check("commands");
        await press(t.addCommand);
        await check("add-command");
        await page.context().close();
      }),
    );
  });
}

const asking: Record<string, BrowserContextOptions> = {
  "small phone": { ...touch, viewport: { width: 320, height: 568 } },
  "phone on its side, dark": { ...touch, viewport: { width: 844, height: 390 }, colorScheme: "dark" },
  "phone with its keyboard open": { ...touch, viewport: { width: 375, height: 330 } },
  "phone on its side with its keyboard open": { ...touch, viewport: { width: 667, height: 190 } },
  "tablet upright, dark": { ...touch, viewport: { width: 820, height: 1180 }, colorScheme: "dark" },
  laptop: { viewport: { width: 1280, height: 720 } },
};

for (const [locale, t] of Object.entries(languages)) {
  test(`what terminals ask fits every device in ${locale}`, async ({ owner, hub }) => {
    test.setTimeout(90_000);
    await newSession(owner, "asks");
    hub.tmux("set-option", "-g", "mouse", "off");
    hub.tmux("set-option", "-g", "set-clipboard", "on");
    hub.tmux("set-option", "-as", "terminal-features", ",*:hyperlinks:clipboard");
    const link = await owner.evaluate(() => location.hash);
    await owner.goto("about:blank");
    const text = `rm -rf ./build && make\n${"a long line of text ".repeat(120)}`;
    for (const [name, options] of Object.entries(asking)) {
      const page = await openDevice(owner, hub, { ...options, locale });
      const check = async (screen: string) => {
        await settled(page);
        await page.screenshot({ path: `test-results/devices/${locale}/${name}-${screen}.png` });
        expect.soft(await problems(page, options.hasTouch ?? false), `${name}, ${screen}`).toEqual([]);
      };
      await page.goto(`${hub.origin}/${link}`);
      await expect(terminal(page)).toHaveAttribute("data-state", "live");
      const address = "https://login.evil.example/a/rather/long/path/that/goes/on?and=on&and=on";
      await type(page, `clear; printf '\\033]8;;${address}\\033\\\\https://github.com\\033]8;;\\033\\\\\\n'`);
      await expect(rows(page).locator("> div").first()).toHaveText(/^https:\/\/github\.com\s*$/);
      const box = await rows(page).locator("> div").first().boundingBox();
      if (!box) throw new Error("no first line");
      // xterm.js looks for links once when the mouse comes to a line, perhaps before the link is there.
      await expect(async () => {
        await page.mouse.move(box.x + 50, box.y + 4 * box.height);
        await page.mouse.move(box.x + 50, box.y + box.height / 2);
        await expect(terminal(page).locator(".xterm-cursor-pointer")).toHaveCount(1, { timeout: 500 });
      }).toPass();
      await page.mouse.click(box.x + 50, box.y + box.height / 2);
      await expect(page.getByRole("dialog", { name: t.openLinkTitle })).toBeVisible();
      await check("link");
      await page.keyboard.press("Escape");
      const size = () => hub.tmux("display-message", "-p", "-t", "asks", "#{window_width}x#{window_height}");
      const before = size();
      hub.tmux("set-buffer", "-w", text);
      await expect(page.getByRole("button", { name: t.ignore })).toBeVisible();
      hub.tmux("set-buffer", "-w", "newer");
      await expect(page.getByRole("button", { name: t.showNewer })).toBeVisible();
      await check("offer");
      expect.soft(size(), `${name}: an offer leaves the session its size`).toBe(before);
      const spills = await page.getByRole("status").locator("[tabindex]").evaluate((element) => {
        const around = element.parentElement?.getBoundingClientRect();
        return element.getBoundingClientRect().bottom - (around?.bottom ?? 0);
      });
      expect.soft(spills, `${name}: the offer keeps to its place`).toBeLessThanOrEqual(0);
      // Every button can be pressed, however little room there is.
      await page.getByRole("button", { name: t.showNewer }).click();
      await page.getByRole("button", { name: t.ignore }).click();
      await expect(page.getByRole("button", { name: t.ignore })).toHaveCount(0);
      await page.context().close();
    }
  });
}

const crowded: Record<string, BrowserContextOptions> = {
  "small phone": { ...touch, viewport: { width: 320, height: 568 } },
  "phone, dark": { ...devices["Pixel 7"], colorScheme: "dark" },
  "phone with its keyboard open": { ...touch, viewport: { width: 390, height: 420 } },
  "phone on its side": { ...touch, viewport: { width: 844, height: 390 } },
  "tablet upright, dark": { ...touch, viewport: { width: 820, height: 1180 }, colorScheme: "dark" },
  tablet: { ...touch, viewport: { width: 1180, height: 820 } },
  laptop: { viewport: { width: 1280, height: 720 } },
  "laptop at 200%": { viewport: { width: 640, height: 360 } },
  "laptop at 400%": { viewport: { width: 320, height: 256 } },
  "wide monitor, dark": { viewport: { width: 1920, height: 1080 }, colorScheme: "dark" },
};

test("stays usable on every device with much to show", async ({ owner, hub }) => {
  test.setTimeout(120_000);
  await newSession(owner, "first");
  for (let i = 1; i <= 24; i += 1) hub.tmux("new-session", "-d", "-s", `project-${i}-with-a-long-name-for-its-session`, "sh");
  await owner.getByRole("button", { name: "Add a machine" }).click();
  await owner.getByRole("button", { name: "Create a pairing code" }).click();
  const remote = hub.startAgent(await owner.locator("dialog code", { hasText: "turtty pair" }).innerText());
  await expect(owner.getByRole("status")).toContainText("is connected", { timeout: 8_000 });
  await owner.getByRole("button", { name: "Close", exact: true }).click();
  remote.kill();
  await expect(owner.getByRole("navigation").getByRole("img", { name: "Offline" })).toHaveCount(1);
  const links = owner.getByRole("navigation").getByRole("link", { name: /project-/ });
  // Sessions made outside the browser show up when the list is next refreshed, every 10 seconds.
  await expect(links).toHaveCount(24, { timeout: 12_000 });
  const open = await links.evaluateAll((all) =>
    all.slice(0, 10).map((link) => {
      const [, , machine, session] = (link.getAttribute("href") ?? "").split("/").map(decodeURIComponent);
      return { machine, session, href: link.getAttribute("href") };
    }),
  );

  const inspect = async (name: string, options: BrowserContextOptions) => {
    const page = await openDevice(owner, hub, options);
    const check = async (screen: string) => {
      await settled(page);
      await page.screenshot({ path: `test-results/devices/crowded/${name}-${screen}.png` });
      expect.soft(await problems(page, options.hasTouch ?? false), `${name}, ${screen}`).toEqual([]);
    };
    await expect(page.getByRole("link", { name: /project-24/ }).first()).toBeAttached();
    await check("start");
    await page.getByRole("button", { name: "Go to" }).click();
    await expect(page.getByRole("option").first()).toBeVisible();
    await check("search");
    await page.keyboard.press("Escape");
    await page.getByRole("button", { name: "Add a machine" }).click();
    await page.getByRole("button", { name: "Create a pairing code" }).click();
    await expect(page.locator("dialog code")).toHaveCount(5);
    await check("add");
    await page.keyboard.press("Escape");
    await page.getByRole("navigation").getByRole("link", { name: /^Online/ }).first().click();
    await page.getByRole("button", { name: "Share", exact: true }).click();
    await page.getByText("Types, creates and ends sessions").click();
    await check("share");
    await page.keyboard.press("Escape");

    await page.evaluate((tabs) => {
      sessionStorage.setItem("tabs", JSON.stringify(tabs));
      history.replaceState(null, "", tabs.at(-1)?.href);
      location.reload();
    }, open);
    await expect(page.locator("main li")).toHaveCount(open.length);
    await expect(terminal(page)).toHaveAttribute("data-state", "live");
    // The other tabs connect when they are opened.
    await expect(page.getByTestId("terminal")).toHaveCount(1);
    await check("terminal");
    const front = page.locator("main li a[aria-current=page]");
    await expect.soft(front, `${name}, tab in front`).toBeInViewport({ ratio: 0.9 });
    const size = page.viewportSize();
    if (options.hasTouch && size) {
      await page.setViewportSize({ width: size.height, height: size.width });
      await check("turned");
      await expect.soft(front, `${name}, tab in front, turned`).toBeInViewport({ ratio: 0.9 });
      const gap = await terminal(page).evaluate((element) => {
        const screen = element.querySelector(".xterm-screen")?.getBoundingClientRect();
        const around = element.getBoundingClientRect();
        return screen ? [around.right - screen.right, around.bottom - screen.bottom] : [-1, -1];
      });
      expect.soft(Math.min(...gap), `${name}, turned`).toBeGreaterThanOrEqual(0);
      expect.soft(gap[0], `${name}, turned`).toBeLessThan(40);
    }
    await page.context().close();
  };
  const waiting = Object.entries(crowded);
  const work = async () => {
    for (let next = waiting.shift(); next; next = waiting.shift()) await inspect(...next);
  };
  await Promise.all([work(), work(), work()]);
});

test("signing in fits every device", async ({ hub, browser }) => {
  const link = await hub.setupLink();
  for (const [name, options] of Object.entries(sizes)) {
    const context = await browser.newContext(options);
    const page = await context.newPage();
    await page.goto(link);
    await expect(page.getByLabel("Your name")).toBeVisible();
    await page.screenshot({ path: `test-results/devices/${name}-join.png` });
    expect.soft(await problems(page, options.hasTouch ?? false), name).toEqual([]);
    await context.close();
  }
});

test("changes the language at once and remembers it", async ({ owner }) => {
  await owner.getByRole("button", { name: "Settings" }).click();
  const requested: string[] = [];
  owner.on("request", (request) => requested.push(new URL(request.url()).pathname));
  await owner.getByLabel("Language").selectOption("Tiếng Việt");
  await expect(owner.getByRole("heading", { name: "Cài đặt" })).toBeVisible();
  await owner.reload();
  await expect(owner.getByRole("heading", { name: "Cài đặt" })).toBeVisible();
  expect(await owner.locator("html").getAttribute("lang")).toBe("vi-VN");
  // Only the language in use is fetched.
  expect(requested.some((path) => /\/vi-[^/]+\.js$/.test(path))).toBe(true);
  expect(requested.filter((path) => /\/(es|ja|pt|zh)-[^/]+\.js$/.test(path))).toEqual([]);
});

test("scrolls tmux by touch and types with the extra keys", async ({ hub, browser }) => {
  const context = await browser.newContext(devices["Pixel 7"]);
  const phone = await withPasskeys(context);
  await becomeOwner(phone, hub);
  await newSession(phone, "touch");
  // Newer tmux versions turn the mouse on by themselves.
  hub.tmux("set-option", "-g", "mouse", "off");
  await type(phone, "seq 1 200");
  await expect(rows(phone)).toContainText("200");

  const cdp = await context.newCDPSession(phone);
  const swipe = async () => {
    const at = (y: number) => [{ x: 200, y }];
    await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: at(300) });
    for (let y = 320; y <= 600; y += 20) {
      await cdp.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: at(y) });
    }
    await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  };
  await swipe();
  await expect(phone.getByText("set -g mouse on")).toBeVisible();
  await phone.getByRole("button", { name: "Dismiss" }).click();

  hub.tmux("set-option", "-g", "mouse", "on");
  await phone.waitForTimeout(500);
  await swipe();
  await expect(rows(phone)).not.toContainText("200");
  await phone.getByRole("button", { name: "Esc", exact: true }).click();
  await phone.keyboard.type("q");
  await expect(rows(phone)).toContainText("200");

  await phone.getByRole("button", { name: "Read and search" }).click();
  await expect(phone.getByRole("dialog").getByRole("document")).toContainText("199\n200");
  await context.close();
});
