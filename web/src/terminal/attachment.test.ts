import { beforeEach, expect, test, vi } from "vitest";
import type { BrowserMessage, ServiceMessage } from "../protocol";
import { Attachment } from "./attachment";

const size = { cols: 80, rows: 24 };
let sent: BrowserMessage[];
let typed: string[];
let screen: string;
let draws: (() => void)[];
let restarts: number;
let connected = true;
let slowReset = false;
let shown = size;
let attachment: Attachment;

function output(offset: number, text: string): ArrayBuffer {
  const payload = new TextEncoder().encode(text);
  const bytes = new Uint8Array(14 + payload.length);
  bytes.set([1, 1]);
  new DataView(bytes.buffer).setBigUint64(6, BigInt(offset));
  bytes.set(payload, 14);
  return bytes.buffer;
}

const online = (role: "viewer" | "operator" = "operator"): ServiceMessage => ({
  type: "machine_status",
  online: true,
  role,
});

function attached(extra: Partial<Extract<ServiceMessage, { type: "attached" }>> = {}): ServiceMessage {
  const request_id = lastAttach().request_id;
  return { type: "attached", request_id, epoch: "e1", offset: 0, live_from: 0, reset: true, size, ...extra };
}

function lastAttach() {
  const message = sent.findLast((m) => m.type === "attach");
  if (message?.type !== "attach") throw new Error("nothing attached");
  return message;
}

const draw = () => draws.splice(0).forEach((done) => done());
const type = (text: string) => attachment.input(new TextEncoder().encode(text));

beforeEach(() => {
  vi.useFakeTimers();
  slowReset = false;
  connected = true;
  shown = size;
  [sent, typed, screen, draws, restarts] = [[], [], "", [], 0];
  attachment = new Attachment(
    "tmux:$1@1",
    {
      size: () => shown,
      write: (bytes, done) => {
        screen += new TextDecoder().decode(bytes);
        draws.push(done);
      },
      reset: (done) => {
        screen = "";
        if (slowReset) draws.push(done);
        else done();
      },
      resize: (size) => (shown = size),
    },
    () => ({
      send: (m) => connected && sent.push(m) > 0,
      sendBinary: (f) => typed.push(new TextDecoder().decode(f.subarray(14))) > 0,
      restart: () => (restarts += 1),
    }),
    () => undefined,
    () => undefined,
  );
});

test("resumes from the last byte received, even if it was not drawn yet", () => {
  attachment.message(online());
  expect(lastAttach().resume).toBeNull();
  attachment.message(attached());
  attachment.data(output(0, "hello"));
  attachment.lost();
  attachment.message(online());
  expect(lastAttach().resume).toEqual({ epoch: "e1", offset: 5 });
  attachment.message(attached({ offset: 5, live_from: 8, reset: false }));
  attachment.data(output(5, " you"));
  expect(screen).toBe("hello you");
});

test("a reset clears the screen and starts the new stream", () => {
  attachment.message(online());
  attachment.message(attached());
  attachment.data(output(0, "old"));
  attachment.lost();
  attachment.message(online());
  attachment.message(attached({ epoch: "e2" }));
  draw(); // Drawing of the old stream finishes late and must not count for the new one.
  attachment.data(output(0, "new"));
  expect(screen).toBe("new");
  vi.advanceTimersByTime(1000);
  expect(sent.some((m) => m.type === "ack")).toBe(false);
  draw();
  vi.advanceTimersByTime(1000);
  expect(sent.at(-1)).toEqual({ type: "ack", offset: 3 });
});

test("reconnects instead of showing a stream with a gap", () => {
  attachment.message(online());
  attachment.message(attached());
  attachment.data(output(7, "later"));
  expect([screen, restarts]).toEqual(["", 1]);
});

test("acknowledges drawn output, promptly when there is a lot", () => {
  attachment.message(online());
  attachment.message(attached());
  attachment.data(output(0, "x".repeat(33_000)));
  expect(sent.some((m) => m.type === "ack")).toBe(false);
  draw();
  expect(sent.at(-1)).toEqual({ type: "ack", offset: 33_000 });
});

test("drops answers to replayed queries, then accepts typing", () => {
  attachment.message(online());
  attachment.message(attached({ live_from: 4 }));
  expect(type("\x1b[?1;2c")).toBe(false);
  attachment.data(output(0, "past"));
  draw();
  expect(type("ls\r")).toBe(true);
  expect(typed).toEqual(["ls\r"]);
});

test("viewers send nothing, and nobody types into a dead connection", () => {
  attachment.message(online("viewer"));
  attachment.message(attached());
  expect(type("x")).toBe(false);
  attachment.message(online());
  expect(type("x")).toBe(false);
  attachment.message(attached());
  expect(type("x")).toBe(true);
  attachment.lost();
  expect(type("x")).toBe(false);
});

test("an ended session stays ended across reconnects", () => {
  attachment.message(online());
  attachment.message(attached());
  attachment.message({ type: "session_ended" });
  attachment.lost();
  const before = sent.length;
  attachment.message(online());
  expect([attachment.state.kind, sent.length]).toEqual(["ended", before]);
});

test("ignores replies to an earlier attach", () => {
  attachment.message(online());
  const stale = attached();
  attachment.message(online());
  attachment.message(stale);
  expect(attachment.state.kind).toBe("connecting");
});

test("answers to the previous client's output do not reach the next one", () => {
  slowReset = true;
  attachment.message(online());
  attachment.message(attached());
  expect(type("stale answer")).toBe(false);
  draw();
  expect(type("a")).toBe(true);
  expect(typed).toEqual(["a"]);
});

test("reports a size that changed while attaching", () => {
  attachment.message(online());
  shown = { cols: 80, rows: 30 };
  attachment.resized(shown);
  expect(sent.filter((m) => m.type === "resize")).toEqual([]);
  attachment.message(attached());
  expect(sent.filter((m) => m.type === "resize")).toEqual([{ type: "resize", size: shown }]);
});

test("a viewer follows the size of the session, within reason", () => {
  attachment.message(online("viewer"));
  attachment.message(attached());
  attachment.message({ type: "resized", size: { cols: 65_535, rows: 0 } });
  expect(shown).toEqual({ cols: 1000, rows: 2 });
});

test("says when nobody can see it, also after reconnecting", () => {
  const visibility = () => sent.filter((m) => m.type === "set_visible").map((m) => m.visible);
  attachment.message(online());
  attachment.show(false);
  expect(visibility()).toEqual([]);
  attachment.message(attached());
  expect(visibility()).toEqual([false]);
  attachment.show(false);
  attachment.lost();
  attachment.message(online());
  attachment.message(attached({ reset: false }));
  expect(visibility()).toEqual([false, false]);
  attachment.show(true);
  expect(visibility()).toEqual([false, false, true]);
});

test("a detached terminal waits for a click, whatever happens to the connection", () => {
  attachment.message(online());
  attachment.message(attached());
  attachment.message({ type: "detached" });
  const before = sent.length;
  attachment.lost();
  attachment.message({ type: "machine_status", online: false, role: "operator" });
  attachment.message(online());
  expect([attachment.state.kind, sent.length]).toEqual(["detached", before]);
  attachment.reattach();
  expect([attachment.state.kind, lastAttach().resume]).toEqual(["connecting", null]);
  attachment.message(attached());
  expect(attachment.state.kind).toBe("live");
});

test("a failed terminal is tried again with the next connection", () => {
  attachment.message(online());
  const { request_id } = lastAttach();
  attachment.message({ type: "error", request_id, code: "backend", message: "no" });
  expect(attachment.state.kind).toBe("failed");
  attachment.lost();
  attachment.message(online());
  attachment.message(attached());
  expect(attachment.state.kind).toBe("live");
});

test("says that the hub has no room, and connects anew on request", () => {
  attachment.full();
  expect(attachment.state).toMatchObject({ kind: "failed", message: expect.stringContaining("Too many") });
  connected = false;
  attachment.reattach();
  expect([attachment.state.kind, restarts]).toEqual(["connecting", 1]);
});

test("says that the machine is offline when asked to reconnect", () => {
  attachment.message(online());
  attachment.message(attached());
  attachment.message({ type: "detached" });
  attachment.reattach();
  const { request_id } = lastAttach();
  attachment.message({ type: "error", request_id, code: "machine_offline", message: "the machine is offline" });
  expect(attachment.state.kind).toBe("offline");
});
