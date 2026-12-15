import { type ChildProcess, spawn } from "node:child_process";
import { join, resolve } from "node:path";
import { expect } from "@playwright/test";
import { TestHub, freePort } from "./hub";

const root = resolve(import.meta.dirname, "../..");
const setupCode = "PLAYWRIGHTPLAYWRIGHT2345";

/** The Cloudflare hub in wrangler's local runtime, with this machine paired as a separate service. */
export class WorkerHub extends TestHub {
  private worker: ChildProcess | undefined;

  override async start() {
    this.port ||= await freePort();
    this.origin = `http://localhost:${this.port}`;
    this.worker = spawn(
      join(root, "scripts/worker-dev"),
      [String(this.port), join(this.dir, "state"), setupCode],
      { stdio: "ignore", detached: true },
    );
    await expect
      .poll(async () => (await fetch(`${this.origin}/healthz`).catch(() => null))?.ok, { timeout: 60_000 })
      .toBe(true);
  }

  override async stop() {
    const worker = this.worker;
    if (!worker?.pid || worker.exitCode !== null) return;
    const exited = new Promise((done) => worker.once("exit", done));
    process.kill(-worker.pid, "SIGTERM");
    await exited;
  }

  override setupLink() {
    return Promise.resolve(`${this.origin}/#/join/${setupCode}`);
  }
}
