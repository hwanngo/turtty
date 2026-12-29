import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { messageOf } from "./api";
import type { BrowserMessage, PresetInfo, Role, ServiceMessage, SessionInfo } from "./protocol";
import { MachineSocket } from "./socket";

const REFRESH_EVERY = 10_000;
const REPLY_WITHIN = 25_000;

export interface MachineView {
  connected: boolean;
  online: boolean;
  role: Role;
  /** Null until the first answer. */
  sessions: SessionInfo[] | null;
  presets: PresetInfo[];
  problem: string | null;
}

const unknown: MachineView = {
  connected: false,
  online: false,
  role: "viewer",
  sessions: null,
  presets: [],
  problem: null,
};

type Request = Extract<BrowserMessage, { type: "list_sessions" | "create_session" | "close_session" }>;
type WithoutId<T> = T extends unknown ? Omit<T, "request_id"> : never;

interface Pending {
  resolve(message: ServiceMessage): void;
  reject(error: Error): void;
  timer: ReturnType<typeof setTimeout>;
}

interface Entry {
  socket: MachineSocket;
  pending: Map<number, Pending>;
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

  private refresh(machine: string) {
    if (!this.views.get(machine)?.online) return;
    this.request(machine, { type: "list_sessions" }).then(
      (reply) => {
        if (reply.type !== "sessions") return;
        const { presets } = reply;
        const sessions = reply.sessions.toSorted((a, b) => byName.compare(a.name, b.name));
        this.update(machine, { sessions, presets, problem: null });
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
    const socket = new MachineSocket(id, {
      message: (message) => this.receive(id, pending, message),
      data: () => undefined,
      lost: () => {
        failAll(pending, "The connection was lost.");
        this.update(id, { connected: false });
      },
      refused: () => this.refused(id),
      full: () =>
        this.update(id, {
          problem: messageOf(new Error("Too many terminals are open. Close some, also on your other devices.")),
        }),
    });
    this.entries.set(id, { socket, pending });
    this.update(id, {});
  }

  private remove(id: string) {
    const entry = this.entries.get(id);
    this.entries.delete(id);
    entry?.socket.close();
    if (entry) failAll(entry.pending, "The machine is no longer available.");
    this.views = new Map([...this.views].filter(([other]) => other !== id));
    this.emit();
  }

  private receive(id: string, pending: Map<number, Pending>, message: ServiceMessage) {
    if (message.type === "machine_status") {
      this.update(id, { connected: true, online: message.online, role: message.role });
      if (message.online) this.refresh(id);
      else failAll(pending, "The machine went offline.");
      return;
    }
    if (!("request_id" in message) || message.request_id === null) return;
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
