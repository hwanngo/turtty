import { type BrowserContextOptions, type Page, devices } from "@playwright/test";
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
async function open(page: Page, hub: TestHub, options: BrowserContextOptions) {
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
    for (const element of top.querySelectorAll<HTMLElement>("button, a[href], input:not(.sr-only), summary")) {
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

for (const locale of ["en-US", "vi-VN"]) {
  test(`fits every device in ${locale}`, async ({ owner, hub }) => {
    test.setTimeout(90_000);
    const vi = locale === "vi-VN";
    await newSession(owner, "a-session-with-a-rather-long-name");
    await Promise.all(
      Object.entries(sizes).map(async ([name, options]) => {
        const page = await open(owner, hub, { ...options, locale });
        const check = async (screen: string) => {
          await page.waitForTimeout(250);
          await page.screenshot({ path: `test-results/devices/${locale}/${name}-${screen}.png` });
          expect.soft(await problems(page, options.hasTouch ?? false), `${name}, ${screen}`).toEqual([]);
        };
        await expect(page.getByRole("link", { name: "a-session-with" }).first()).toBeVisible();
        await check("start");
        await page.goto(`${hub.origin}/#/settings`);
        await expect(page.getByRole("heading", { name: vi ? "Cài đặt" : "Settings" })).toBeVisible();
        await check("settings");
        await page.goto(`${hub.origin}/#/`);
        await page.getByRole("button", { name: vi ? /^Phiên mới trên/ : /^New session on/ }).click();
        await check("new-session");
        await page.keyboard.press("Escape");
        await page.getByRole("navigation").getByRole("link", { name: vi ? /^Đang kết nối/ : /^Online/ }).click();
        await expect(page.getByRole("button", { name: vi ? "Chia sẻ" : "Share", exact: true })).toBeVisible();
        await check("machine");
        await page.goto(`${hub.origin}/#/`);
        await page.getByRole("navigation").getByRole("link", { name: "a-session-with" }).click();
        await expect(terminal(page)).toHaveAttribute("data-state", "live");
        await check("terminal");
        await page.context().close();
      }),
    );
  });
}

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
  await owner.getByText("Tiếng Việt").click();
  await expect(owner.getByRole("heading", { name: "Cài đặt" })).toBeVisible();
  await owner.reload();
  await expect(owner.getByRole("heading", { name: "Cài đặt" })).toBeVisible();
  expect(await owner.locator("html").getAttribute("lang")).toBe("vi-VN");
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

  await phone.getByRole("button", { name: "Select text" }).click();
  await expect(phone.locator("dialog pre")).toContainText("199\n200");
  await context.close();
});
