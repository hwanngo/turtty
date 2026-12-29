import { MAX_PAYLOAD, type ServiceMessage, UPLOAD_WINDOW, encodeUpload } from "./protocol";
import type { MachineSocket } from "./socket";

const STALLED = 30_000;

type Link = Pick<MachineSocket, "send" | "sendBinary">;

/** Sends one file, no faster than the machine stores it. */
export class Upload {
  /** Where the machine stored it. */
  readonly path: Promise<string>;
  private resolve!: (path: string) => void;
  private reject!: (error: Error) => void;
  private sent = 0;
  private stored = 0;
  private busy = false;
  private over = false;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private readonly link: Link;
  private readonly file: File;
  private readonly progress: (stored: number) => void;

  constructor(link: Link, request_id: number, file: File, progress: (stored: number) => void) {
    this.link = link;
    this.file = file;
    this.progress = progress;
    this.path = new Promise((resolve, reject) => {
      this.resolve = resolve;
      this.reject = reject;
    });
    this.wait();
    if (!link.send({ type: "upload", request_id, name: file.name, size: file.size })) {
      this.fail("Not connected. Try again in a moment.");
    }
  }

  message(message: ServiceMessage) {
    if (this.over) return;
    if (message.type === "upload_progress") {
      this.stored = message.received;
      this.progress(message.received);
      this.wait();
      void this.pump();
    } else if (message.type === "uploaded") {
      this.end();
      this.resolve(message.path);
    } else if (message.type === "error") this.fail(message.message);
  }

  fail(reason: string) {
    if (this.over) return;
    this.end();
    this.reject(new Error(reason));
  }

  /** Gives up, and lets the machine forget what it has. */
  cancel(reason: string) {
    if (!this.over) this.link.send({ type: "cancel_upload" });
    this.fail(reason);
  }

  private end() {
    this.over = true;
    clearTimeout(this.timer);
  }

  private wait() {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.cancel("The machine did not answer in time."), STALLED);
  }

  private async pump() {
    if (this.busy) return;
    this.busy = true;
    try {
      while (!this.over && this.sent < this.file.size && this.sent - this.stored <= UPLOAD_WINDOW - MAX_PAYLOAD) {
        const part = new Uint8Array(await this.file.slice(this.sent, this.sent + MAX_PAYLOAD).arrayBuffer());
        // Cancelled meanwhile: these bytes could end up in the next file.
        if (this.over) return;
        if (!this.link.sendBinary(encodeUpload(this.sent, part))) return this.fail("The connection was lost.");
        this.sent += part.length;
      }
    } catch {
      this.cancel("The browser could not read this file.");
    } finally {
      this.busy = false;
    }
  }
}

/** The path as a shell takes it. Programs that accept dropped files understand it too. */
export function quotePath(path: string): string {
  return /^[\p{L}\p{N}_./~+@%:,-]+$/u.test(path) ? path : `'${path.replaceAll("'", "'\\''")}'`;
}
