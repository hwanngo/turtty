import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { type BrowserContext, type Page, test as base, expect } from "@playwright/test";

const binary = process.env.TURTTY ?? resolve(import.meta.dirname, "../../target/debug/turtty");

/** A hub with its own data and its own tmux server, away from yours. */
export class TestHub {
  readonly dir = mkdtempSync("/tmp/tb-e2e-");
  // tmux keeps its sockets here, so nothing can reach the server you work in.
  private readonly env = {
    ...process.env,
    TMUX_TMPDIR: this.dir,
    PS1: "$ ",
    // As the installed service has it. Without it, sh takes accented letters for commands.
    LANG: process.platform === "darwin" ? "en_US.UTF-8" : "C.UTF-8",
  };
  private child: ChildProcess | undefined;
  private readonly agents: ChildProcess[] = [];
  private log = "";
  origin = "";
  protected port = 0;

  async start() {
    if (!this.port) {
      this.port = await freePort();
      this.origin = `http://localhost:${this.port}`;
      mkdirSync(join(this.dir, "config"));
      writeFileSync(
        join(this.dir, "config/config.toml"),
        `[tmux]\nprogram = "${this.tmuxProgram()}"\n\n[[presets]]\nname = "Shell"\ncommand = ["sh"]\n\n[uploads]\ndirectory = "${join(this.dir, "uploads")}"\n`,
      );
    }
    this.child = spawn(
      binary,
      ["serve", "--public-url", this.origin, "--listen", `127.0.0.1:${this.port}`, "--data-dir", join(this.dir, "data")],
      { env: { ...this.env, TURTTY_CONFIG_DIR: join(this.dir, "config") } },
    );
    this.child.stderr?.on("data", (chunk) => (this.log += chunk));
    await expect
      .poll(async () => (await fetch(`${this.origin}/healthz`).catch(() => null))?.ok, { message: this.log })
      .toBe(true);
  }

  async stop(signal: NodeJS.Signals = "SIGTERM") {
    const child = this.child;
    if (!child || child.exitCode !== null) return;
    const exited = new Promise((done) => child.once("exit", done));
    child.kill(signal);
    await exited;
  }

  async setupLink(): Promise<string> {
    const file = join(this.dir, "data/setup-link");
    await expect.poll(() => existsSync(file)).toBe(true);
    return readFileSync(file, "utf8").trim();
  }

  /** Pairs and runs a second machine, as its user would. */
  startAgent(pairCommand: string): ChildProcess {
    const config = join(this.dir, "second");
    mkdirSync(config);
    writeFileSync(join(config, "config.toml"), `[tmux]\nprogram = "${this.tmuxProgram()}"\n\n[uploads]\nenabled = false\n`);
    const env = { ...this.env, TURTTY_CONFIG_DIR: config };
    execFileSync(binary, pairCommand.split(" ").slice(1), { env, stdio: "pipe" });
    const agent = spawn(binary, ["agent"], { env, stdio: "ignore" });
    this.agents.push(agent);
    return agent;
  }

  /** tmux without your personal configuration and its plugins. */
  private tmuxProgram(): string {
    const path = join(this.dir, "tmux");
    writeFileSync(path, '#!/bin/sh\nexec tmux -f /dev/null "$@"\n', { mode: 0o755 });
    return path;
  }

  tmux(...args: string[]): string {
    return execFileSync("tmux", args, { env: this.env, encoding: "utf8", stdio: "pipe" }).trim();
  }

  async dispose() {
    for (const agent of this.agents) agent.kill();
    await this.stop();
    try {
      this.tmux("kill-server");
    } catch {
      // No session was ever created.
    }
    rmSync(this.dir, { recursive: true, force: true });
  }
}

export function freePort(): Promise<number> {
  return new Promise((done) => {
    const server = createServer().listen(0, "127.0.0.1", () => {
      const address = server.address();
      server.close(() => done(typeof address === "object" && address ? address.port : 0));
    });
  });
}

/** Gives a browser a built-in passkey device that approves every request. */
export async function withPasskeys(context: BrowserContext): Promise<Page> {
  const page = await context.newPage();
  const cdp = await context.newCDPSession(page);
  await cdp.send("WebAuthn.enable");
  await cdp.send("WebAuthn.addVirtualAuthenticator", {
    options: {
      protocol: "ctap2",
      transport: "internal",
      hasResidentKey: true,
      hasUserVerification: true,
      isUserVerified: true,
      automaticPresenceSimulation: true,
    },
  });
  return page;
}

export async function becomeOwner(page: Page, hub: TestHub) {
  await page.goto(await hub.setupLink());
  await page.getByLabel("Your name").fill("Owner");
  await page.getByRole("button", { name: "Create a passkey" }).click();
  await expect(page.getByText("Choose a session").or(page.getByRole("navigation"))).not.toHaveCount(0);
}

export async function newSession(page: Page, name: string) {
  // The hub's own machine joins a moment after the owner account exists.
  await page.getByRole("button", { name: /^New session on/ }).click({ timeout: 8_000 });
  await page.getByLabel("Name", { exact: true }).fill(name);
  await page.getByRole("button", { name: "Create" }).click();
  // Until the new tab is in front, the previous terminal would answer the next check.
  await expect(page.locator("main li").getByRole("link", { name, exact: true })).toHaveAttribute("aria-current", "page");
  await expect(terminal(page)).toHaveAttribute("data-state", "live");
}

export const terminal = (page: Page) => page.locator('[data-testid=terminal][aria-hidden="false"]');
export const rows = (page: Page) => terminal(page).locator(".xterm-rows");

export async function type(page: Page, text: string) {
  await terminal(page).locator("textarea").focus();
  await page.keyboard.type(text);
  await page.keyboard.press("Enter");
}

export const test = base.extend<{ hub: TestHub; owner: Page }>({
  // eslint-disable-next-line no-empty-pattern
  hub: async ({}, provide) => {
    const hub = new TestHub();
    await hub.start();
    await provide(hub);
    await hub.dispose();
  },
  owner: async ({ browser, hub }, provide) => {
    const context = await browser.newContext();
    const page = await withPasskeys(context);
    const problems: string[] = [];
    page.on("pageerror", (error) => problems.push(error.message));
    page.on("console", (message) => {
      if (/Content Security Policy/i.test(message.text())) problems.push(message.text());
    });
    await becomeOwner(page, hub);
    await provide(page);
    expect(problems).toEqual([]);
    await context.close();
  },
});

export { expect };
