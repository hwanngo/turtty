import { type BrowserMessage, CloseCode, type ServiceMessage } from "./protocol";

const PING_EVERY = 25_000;
const FIRST_DELAY = 500;
const LONGEST_DELAY = 30_000;
const STABLE = 60_000;
const CONNECT_WITHIN = 10_000;
const PONG_WITHIN = 3_000;
/** Typing into silence this long asks whether the connection still works. */
const QUIET = 5_000;
const PONG_WHILE_TYPING = 8_000;

export interface SocketEvents {
  message(message: ServiceMessage): void;
  data(buffer: ArrayBuffer): void;
  /** The connection dropped and will be retried. */
  lost(): void;
  /** Access was withdrawn or the hub refused the connection. Return true to try again. */
  refused(): Promise<boolean>;
  /** The hub has no room for another connection. It will be retried. */
  full(): void;
}

/** One WebSocket to a machine that reconnects by itself until closed. */
export class MachineSocket {
  private socket: WebSocket | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private ping: ReturnType<typeof setInterval> | undefined;
  private ceiling = FIRST_DELAY;
  private deadline: ReturnType<typeof setTimeout> | undefined;
  private unanswered = 0;
  private heard = 0;
  private stopped = false;
  private readonly url: string;
  private readonly events: SocketEvents;

  constructor(machineId: string, events: SocketEvents) {
    const origin = location.origin.replace(/^http/, "ws");
    this.url = `${origin}/ws/machines/${encodeURIComponent(machineId)}`;
    this.events = events;
    addEventListener("online", this.hurry);
    document.addEventListener("visibilitychange", this.hurry);
    this.connect();
  }

  send(message: BrowserMessage): boolean {
    return this.write(JSON.stringify(message));
  }

  sendBinary(frame: Uint8Array<ArrayBuffer>): boolean {
    const sent = this.write(frame);
    // Otherwise what is typed on a dead network would vanish for a minute.
    if (sent && this.deadline === undefined && Date.now() - this.heard > QUIET) this.ask(PONG_WHILE_TYPING);
    return sent;
  }

  /** Reconnects and lets the caller attach afresh. */
  restart() {
    this.drop();
    this.events.lost();
    this.connect();
  }

  close() {
    this.stopped = true;
    removeEventListener("online", this.hurry);
    document.removeEventListener("visibilitychange", this.hurry);
    this.drop();
  }

  private write(data: string | Uint8Array<ArrayBuffer>): boolean {
    if (this.socket?.readyState !== WebSocket.OPEN) return false;
    this.socket.send(data);
    return true;
  }

  /** Coming back online or to the foreground should not wait for a backoff timer. */
  private readonly hurry = (event: Event) => {
    if (document.visibilityState !== "visible" || this.stopped) return;
    // A phone may have killed the connection silently while asleep.
    if (this.ask(PONG_WITHIN)) return;
    if (!this.socket || event.type === "online") {
      this.ceiling = FIRST_DELAY;
      this.connect();
    }
  };

  /** Starts over unless the hub answers in time. */
  private ask(within: number): boolean {
    if (!this.write("ping")) return false;
    this.answered();
    this.deadline = setTimeout(() => this.restart(), within);
    return true;
  }

  private answered() {
    clearTimeout(this.deadline);
    this.deadline = undefined;
  }

  private drop() {
    clearTimeout(this.timer);
    clearInterval(this.ping);
    this.answered();
    const socket = this.socket;
    this.socket = null;
    if (socket) {
      socket.onopen = socket.onmessage = socket.onclose = null;
      socket.close();
    }
  }

  private connect() {
    this.drop();
    if (this.stopped) return;
    const socket = new WebSocket(this.url);
    socket.binaryType = "arraybuffer";
    this.socket = socket;
    this.unanswered = 0;
    const started = Date.now();
    let opened = false;
    let greeted = false;
    this.deadline = setTimeout(() => {
      this.drop();
      this.retry();
    }, CONNECT_WITHIN);
    socket.onopen = () => {
      opened = true;
      this.answered();
      this.heard = Date.now();
      this.ping = setInterval(() => {
        if (this.unanswered >= 2) {
          this.drop();
          this.retry();
          return;
        }
        this.unanswered += 1;
        this.write("ping");
      }, PING_EVERY);
    };
    socket.onmessage = ({ data }: MessageEvent<string | ArrayBuffer>) => {
      this.unanswered = 0;
      greeted = true;
      this.answered();
      this.heard = Date.now();
      if (typeof data !== "string") this.events.data(data);
      else if (data !== "pong") this.events.message(JSON.parse(data) as ServiceMessage);
    };
    socket.onclose = ({ code }) => {
      this.drop();
      if (Date.now() - started > STABLE) this.ceiling = FIRST_DELAY;
      // A browser hides the HTTP status of a refused upgrade, so ask the API what is wrong.
      if (!opened || code === CloseCode.revoked || code === CloseCode.protocol) {
        this.events.lost();
        void this.events.refused().then((again) => {
          if (again && !this.stopped && !this.socket) this.schedule();
        });
      } else {
        this.retry();
        // Later, the same code means that this browser did not keep up.
        if (code === CloseCode.tooSlow && !greeted) this.events.full();
      }
    };
  }

  private retry() {
    this.events.lost();
    this.schedule();
  }

  private schedule() {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.connect(), Math.random() * this.ceiling);
    this.ceiling = Math.min(this.ceiling * 2, LONGEST_DELAY);
  }
}
