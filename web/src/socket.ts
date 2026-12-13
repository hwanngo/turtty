import { type BrowserMessage, CloseCode, type ServiceMessage } from "./protocol";

const PING_EVERY = 25_000;
const FIRST_DELAY = 500;
const LONGEST_DELAY = 30_000;
const STABLE = 60_000;

export interface SocketEvents {
  message(message: ServiceMessage): void;
  data(buffer: ArrayBuffer): void;
  /** The connection dropped and will be retried. */
  lost(): void;
  /** Access was withdrawn or the hub refused the connection. Return true to try again. */
  refused(): Promise<boolean>;
}

/** One WebSocket to a machine that reconnects by itself until closed. */
export class MachineSocket {
  private socket: WebSocket | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private ping: ReturnType<typeof setInterval> | undefined;
  private ceiling = FIRST_DELAY;
  private unanswered = 0;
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
    return this.write(frame);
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
  private readonly hurry = () => {
    if (document.visibilityState !== "visible" || this.stopped) return;
    if (!this.socket) {
      this.ceiling = FIRST_DELAY;
      this.connect();
    } else {
      // A phone may have killed the connection silently while asleep.
      this.write("ping");
    }
  };

  private drop() {
    clearTimeout(this.timer);
    clearInterval(this.ping);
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
    socket.onopen = () => {
      opened = true;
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
