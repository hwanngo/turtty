import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { messageOf } from "./api";
import type {
  BrowserMessage,
  Features,
  PresetInfo,
  Role,
  ServiceMessage,
  SessionInfo,
  WindowInfo,
} from "./protocol";
import { MachineSocket } from "./socket";
import { Upload } from "./upload";

const REFRESH_EVERY = 10_000;
const REPLY_WITHIN = 25_000;

export interface MachineView {
  connected: boolean;
  online: boolean;
  role: Role;
  /** Null until the first answer. */
  sessions: SessionInfo[] | null;
  presets: PresetInfo[];
  /** Null for machines older than version 0.2. */
  features: Features | null;
  problem: string | null;
}

const unknown: MachineView = {
  connected: false,
  online: false,
  role: "viewer",
  sessions: null,
  presets: [],
  features: null,
  problem: null,
};

type Request = Exclude<Extract<BrowserMessage, { request_id: number }>, { type: "attach" | "upload" }>;
type WithoutId<T> = T extends unknown ? Omit<T, "request_id"> : never;

interface Pending {
  resolve(message: ServiceMessage): void;
  reject(error: Error): void;
  timer: ReturnType<typeof setTimeout>;
}

interface Entry {
  socket: MachineSocket;
  pending: Map<number, Pending>;
  upload: { id: number; file: Upload } | null;
}

/** Puts "build-2" before "build-10". */
const byName = new Intl.Collator(undefined, { numeric: true });

/** Follows which sessions exist on every machine, over one connection each. */
export class Directory {
  private readonly entries = new Map<string, Entry>();
  private views: ReadonlyMap<string, MachineView> = new Map();
  private readonly listeners = new Set<() => void>();
  private readonly timer: ReturnType<typeof setInterval>;
  private readonly refused: (machine: string) => Promise<boolean>;
  private lastId = 0;

  constructor(refused: (machine: string) => Promise<boolean>) {
    this.refused = refused;
    this.timer = setInterval(() => {
      if (document.visibilityState !== "visible") return;
      for (const id of this.entries.keys()) this.refresh(id);
    }, REFRESH_EVERY);
  }

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  readonly snapshot = () => this.views;

  sync(machines: string[]) {
    for (const id of [...this.entries.keys()].filter((id) => !machines.includes(id))) this.remove(id);
    for (const id of machines) if (!this.entries.has(id)) this.add(id);
  }

  dispose() {
    clearInterval(this.timer);
    this.sync([]);
  }

  async create(machine: string, preset: string, name: string): Promise<SessionInfo> {
    const reply = await this.request(machine, { type: "create_session", preset, name });
    if (reply.type !== "created") throw new Error("Unexpected answer from the machine.");
    this.refresh(machine);
    return reply.session;
  }

  async close(machine: string, session: string) {
    await this.request(machine, { type: "close_session", session });
    this.refresh(machine);
  }

  async rename(machine: string, session: string, name: string) {
    await this.request(machine, { type: "rename_session", session, name });
    this.refresh(machine);
  }

  async windows(machine: string, session: string): Promise<WindowInfo[]> {
    const reply = await this.request(machine, { type: "list_windows", session });
    if (reply.type !== "windows") throw new Error("Unexpected answer from the machine.");
    return reply.windows;
  }

  /** `window` is an ID, `next` or `previous`. */
  async selectWindow(machine: string, session: string, window: string) {
    await this.request(machine, { type: "select_window", session, window });
  }

  /** One page of the text in the session's pane, from its end if `before` is null. */
  async history(machine: string, session: string, before: number | null) {
    const reply = await this.request(machine, { type: "read_history", session, before });
    if (reply.type !== "history") throw new Error("Unexpected answer from the machine.");
    return reply;
  }

  /** Sends a file and returns its path there. The machine takes one at a time. */
  async upload(machine: string, file: File, progress: (stored: number) => void, signal: AbortSignal) {
    const entry = this.entries.get(machine);
    if (!entry) throw new Error("Not connected. Try again in a moment.");
    if (entry.upload) throw new Error("Another file is still on its way to this machine.");
    const id = ++this.lastId;
    const upload = new Upload(entry.socket, id, file, progress);
    entry.upload = { id, file: upload };
    const cancel = () => upload.cancel("Cancelled");
    signal.addEventListener("abort", cancel);
    try {
      return await upload.path;
    } finally {
      signal.removeEventListener("abort", cancel);
      if (entry.upload?.id === id) entry.upload = null;
    }
  }

  private refresh(machine: string) {
    if (!this.views.get(machine)?.online) return;
    this.request(machine, { type: "list_sessions" }).then(
      (reply) => {
        if (reply.type !== "sessions") return;
        const { presets } = reply;
        const sessions = reply.sessions.toSorted((a, b) => byName.compare(a.name, b.name));
        this.update(machine, { sessions, presets, features: reply.features ?? null, problem: null });
      },
      (error: Error) => this.update(machine, { problem: messageOf(error) }),
    );
  }

  private request(machine: string, request: WithoutId<Request>): Promise<ServiceMessage> {
    const entry = this.entries.get(machine);
    const request_id = ++this.lastId;
    return new Promise((resolve, reject) => {
      if (!entry?.socket.send({ ...request, request_id } as Request)) {
        reject(new Error("Not connected. Try again in a moment."));
        return;
      }
      const timer = setTimeout(() => {
        entry.pending.delete(request_id);
        reject(new Error("The machine did not answer in time."));
      }, REPLY_WITHIN);
      entry.pending.set(request_id, { resolve, reject, timer });
    });
  }

  private add(id: string) {
    const pending = new Map<number, Pending>();
    const fail = (reason: string) => {
      failAll(pending, reason);
      this.entries.get(id)?.upload?.file.fail(reason);
    };
    const socket = new MachineSocket(id, {
      message: (message) => this.receive(id, pending, fail, message),
      data: () => undefined,
      lost: () => {
        fail("The connection was lost.");
        this.update(id, { connected: false });
      },
      refused: () => this.refused(id),
      full: () =>
        this.update(id, {
          problem: messageOf(new Error("Too many terminals are open. Close some, also on your other devices.")),
        }),
    });
    this.entries.set(id, { socket, pending, upload: null });
    this.update(id, {});
  }

  private remove(id: string) {
    const entry = this.entries.get(id);
    this.entries.delete(id);
    entry?.socket.close();
    if (entry) {
      failAll(entry.pending, "The machine is no longer available.");
      entry.upload?.file.fail("The machine is no longer available.");
    }
    this.views = new Map([...this.views].filter(([other]) => other !== id));
    this.emit();
  }

  private receive(
    id: string,
    pending: Map<number, Pending>,
    fail: (reason: string) => void,
    message: ServiceMessage,
  ) {
    if (message.type === "machine_status") {
      this.update(id, { connected: true, online: message.online, role: message.role });
      if (message.online) this.refresh(id);
      else fail("The machine went offline.");
      return;
    }
    if (!("request_id" in message) || message.request_id === null) return;
    const upload = this.entries.get(id)?.upload;
    if (upload?.id === message.request_id) return upload.file.message(message);
    const waiting = pending.get(message.request_id);
    if (!waiting) return;
    pending.delete(message.request_id);
    clearTimeout(waiting.timer);
    if (message.type === "error") waiting.reject(new Error(message.message));
    else waiting.resolve(message);
  }

  private update(id: string, change: Partial<MachineView>) {
    if (!this.entries.has(id)) return;
    this.views = new Map(this.views).set(id, { ...(this.views.get(id) ?? unknown), ...change });
    this.emit();
  }

  private emit() {
    for (const listener of this.listeners) listener();
  }
}

function failAll(pending: Map<number, Pending>, reason: string) {
  for (const { reject, timer } of pending.values()) {
    clearTimeout(timer);
    reject(new Error(reason));
  }
  pending.clear();
}

const none: ReadonlyMap<string, MachineView> = new Map();

export function useDirectory(machines: string[], refused: (machine: string) => Promise<boolean>) {
  const [directory, setDirectory] = useState<Directory | null>(null);
  useEffect(() => {
    const created = new Directory(refused);
    // eslint-disable-next-line react-hooks/set-state-in-effect -- the sockets must be closed on unmount
    setDirectory(created);
    return () => created.dispose();
  }, [refused]);
  const key = machines.join(" ");
  useEffect(() => directory?.sync(key === "" ? [] : key.split(" ")), [directory, key]);
  const subscribe = useCallback(
    (listener: () => void) => directory?.subscribe(listener) ?? (() => undefined),
    [directory],
  );
  const views = useSyncExternalStore(subscribe, () => directory?.snapshot() ?? none);
  return { directory, views };
}
