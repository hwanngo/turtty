import { type ServiceMessage, type TermSize, decodeOutput, encodeInput } from "../protocol";
import type { MachineSocket } from "../socket";

const ACK_BYTES = 32 * 1024;
const ACK_DELAY = 250;

export type AttachmentState =
  | { kind: "connecting" }
  | { kind: "offline" }
  | { kind: "live" }
  | { kind: "detached" }
  | { kind: "ended" }
  | { kind: "failed"; message: string };

/** What the attachment needs from a terminal; xterm.js in the app, a fake in tests. */
export interface Screen {
  size(): TermSize;
  /** Calls `done` once the bytes have been drawn. */
  write(bytes: Uint8Array, done: () => void): void;
  /** Empties the screen, after everything written before. */
  reset(done: () => void): void;
  resize(size: TermSize): void;
}

type Link = Pick<MachineSocket, "send" | "sendBinary" | "restart">;

/** Sizes come from the machine; a huge one would only cost this browser memory. */
const sane = ({ cols, rows }: TermSize): TermSize => ({
  cols: Math.min(Math.max(cols, 2), 1000),
  rows: Math.min(Math.max(rows, 2), 1000),
});

/**
 * Follows one session through reconnects. It counts every byte received, so after a break it can
 * ask the service to continue exactly where it stopped.
 */
export class Attachment {
  state: AttachmentState = { kind: "connecting" };
  viewer = false;
  private epoch: string | null = null;
  private received = 0;
  private rendered = 0;
  private acknowledged = 0;
  private liveFrom = 0;
  private request = 0;
  private attached = false;
  private resetting = false;
  private visible = true;
  private ackTimer: ReturnType<typeof setTimeout> | undefined;
  private readonly session: string;
  private readonly screen: Screen;
  private readonly link: () => Link;
  private readonly changed: () => void;
  private readonly notify: (message: string) => void;

  constructor(
    session: string,
    screen: Screen,
    link: () => Link,
    changed: () => void,
    notify: (message: string) => void,
  ) {
    this.session = session;
    this.screen = screen;
    this.link = link;
    this.changed = changed;
    this.notify = notify;
  }

  /** Whether output from before this attachment is still being drawn. */
  get replaying(): boolean {
    return this.resetting || this.rendered < this.liveFrom;
  }

  message(message: ServiceMessage) {
    switch (message.type) {
      case "machine_status":
        this.viewer = message.role === "viewer";
        this.attached = false;
        // Somebody detached this terminal on purpose, or it is over. Only a click brings it back.
        if (this.state.kind === "detached" || this.state.kind === "ended") this.set(this.state);
        else if (message.online) this.attach();
        else this.set({ kind: "offline" });
        break;
      case "attached":
        if (message.request_id !== this.request) return;
        if (message.reset) {
          const { epoch } = message;
          this.epoch = epoch;
          this.resetting = true;
          this.screen.reset(() => {
            if (epoch === this.epoch) this.resetting = false;
          });
          this.received = this.rendered = message.offset;
        }
        this.acknowledged = message.offset;
        this.liveFrom = message.live_from;
        this.attached = true;
        if (this.viewer) this.screen.resize(sane(message.size));
        this.set({ kind: "live" });
        this.matchSize(message.size);
        if (!this.visible) this.link().send({ type: "set_visible", visible: false });
        break;
      case "resized":
        if (this.viewer) this.screen.resize(sane(message.size));
        break;
      case "detached":
        this.end({ kind: "detached" });
        break;
      case "session_ended":
        this.end({ kind: "ended" });
        break;
      case "error":
        if (message.request_id === null) this.notify(message.message);
        else if (message.request_id !== this.request) return;
        else if (message.code === "not_found") this.end({ kind: "ended" });
        else if (message.code === "machine_offline") this.set({ kind: "offline" });
        else this.end({ kind: "failed", message: message.message });
        break;
    }
  }

  data(buffer: ArrayBuffer) {
    const frame = decodeOutput(buffer);
    if (!frame || !this.attached) return;
    if (frame.offset !== this.received) {
      // Never show a stream with a gap; resume from what is known to be right.
      this.link().restart();
      return;
    }
    this.received += frame.payload.length;
    const { epoch, received } = this;
    this.screen.write(frame.payload, () => {
      if (epoch !== this.epoch) return;
      this.rendered = received;
      this.acknowledge();
    });
  }

  /** Sends what the terminal emitted. Returns false if it was dropped. */
  input(bytes: Uint8Array): boolean {
    // While old output is replayed, xterm.js answers old queries; those answers would reach the
    // shell as if typed.
    if (this.viewer || !this.attached || this.replaying) return false;
    return encodeInput(bytes).every((frame) => this.link().sendBinary(frame));
  }

  resized(size: TermSize) {
    if (!this.viewer && this.attached) this.link().send({ type: "resize", size });
  }

  /** Output nobody can see arrives rarely, which spares batteries and the hub. */
  show(visible: boolean) {
    if (visible === this.visible) return;
    this.visible = visible;
    if (this.attached) this.link().send({ type: "set_visible", visible });
  }

  lost() {
    this.attached = false;
    clearTimeout(this.ackTimer);
    this.ackTimer = undefined;
    if (this.state.kind === "live" || this.state.kind === "offline") this.set({ kind: "connecting" });
  }

  /** The hub has no room for this connection, which is tried again. */
  full() {
    if (this.state.kind === "connecting") {
      this.set({ kind: "failed", message: "Too many terminals are open. Close some, also on your other devices." });
    }
  }

  /** Starts over after the client was detached or failed. */
  reattach() {
    this.epoch = null;
    if (!this.attach()) this.link().restart();
  }

  /** Nobody comes back to this terminal, so its client need not wait for that. */
  leave() {
    if (this.attached) this.link().send({ type: "leave" });
  }

  dispose() {
    clearTimeout(this.ackTimer);
  }

  /** Returns false without a connection. The next one attaches by itself. */
  private attach(): boolean {
    this.request += 1;
    this.set({ kind: "connecting" });
    return this.link().send({
      type: "attach",
      request_id: this.request,
      session: this.session,
      size: this.screen.size(),
      resume: this.epoch === null ? null : { epoch: this.epoch, offset: this.received },
    });
  }

  /** The window may have changed while the request was on its way. */
  private matchSize(told: TermSize) {
    const size = this.screen.size();
    if (size.cols !== told.cols || size.rows !== told.rows) this.resized(size);
  }

  private end(state: AttachmentState) {
    this.attached = false;
    this.epoch = null;
    this.set(state);
  }

  private acknowledge() {
    const pending = this.rendered - this.acknowledged;
    if (!this.attached || pending <= 0) return;
    if (pending >= ACK_BYTES) this.sendAck();
    else this.ackTimer ??= setTimeout(() => this.sendAck(), ACK_DELAY);
  }

  private sendAck() {
    clearTimeout(this.ackTimer);
    this.ackTimer = undefined;
    if (!this.attached || this.rendered <= this.acknowledged) return;
    this.acknowledged = this.rendered;
    this.link().send({ type: "ack", offset: this.rendered });
  }

  private set(state: AttachmentState) {
    this.state = state;
    this.changed();
  }
}

