import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { MachineSocket } from "./socket";

class FakeSocket {
  static readonly OPEN = 1;
  static all: FakeSocket[] = [];
  readyState = 0;
  sent: unknown[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: ((event: { code: number }) => void) | null = null;
  constructor() {
    FakeSocket.all.push(this);
  }
  send(data: unknown) {
    this.sent.push(data);
  }
  close() {
    this.readyState = 3;
  }
  open() {
    this.readyState = 1;
    this.onopen?.();
  }
}

let page: EventTarget;
let lost: number;
let full: number;
let socket: MachineSocket;
const latest = () => FakeSocket.all.at(-1) as FakeSocket;

beforeEach(() => {
  vi.useFakeTimers();
  FakeSocket.all = [];
  lost = full = 0;
  page = Object.assign(new EventTarget(), { visibilityState: "visible" });
  vi.stubGlobal("document", page);
  vi.stubGlobal("location", { origin: "https://hub.example" });
  vi.stubGlobal("WebSocket", FakeSocket);
  vi.stubGlobal("addEventListener", page.addEventListener.bind(page));
  vi.stubGlobal("removeEventListener", page.removeEventListener.bind(page));
  socket = new MachineSocket("m", {
    message: () => undefined,
    data: () => undefined,
    lost: () => (lost += 1),
    refused: () => Promise.resolve(true),
    full: () => (full += 1),
  });
});
afterEach(() => {
  socket.close();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

test("replaces a connection that died while the page was in the background", () => {
  latest().open();
  page.dispatchEvent(new Event("visibilitychange"));
  expect(latest().sent).toEqual(["ping"]);
  vi.advanceTimersByTime(3_000);
  expect(FakeSocket.all).toHaveLength(2);
  expect(lost).toBe(1);
});

test("keeps a connection that answers", () => {
  latest().open();
  page.dispatchEvent(new Event("visibilitychange"));
  latest().onmessage?.({ data: "pong" });
  vi.advanceTimersByTime(10_000);
  expect(FakeSocket.all).toHaveLength(1);
});

test("gives up on an attempt that hangs, and at once when the network returns", () => {
  vi.advanceTimersByTime(11_000);
  expect(FakeSocket.all).toHaveLength(2);
  page.dispatchEvent(new Event("online"));
  expect(FakeSocket.all).toHaveLength(3);
});

test("does not restart an attempt just because the page was shown", () => {
  page.dispatchEvent(new Event("visibilitychange"));
  expect(FakeSocket.all).toHaveLength(1);
});

test("tells a hub without room from one that found this browser too slow", () => {
  latest().open();
  latest().onclose?.({ code: 4008 });
  expect([full, lost]).toEqual([1, 1]);
  vi.advanceTimersByTime(500);
  expect(FakeSocket.all).toHaveLength(2);
  latest().open();
  latest().onmessage?.({ data: '{"type":"machine_status","online":true,"role":"operator"}' });
  latest().onclose?.({ code: 4008 });
  expect([full, lost]).toEqual([1, 2]);
});

test("typing on a silent connection asks whether it still works", () => {
  latest().open();
  const key = new Uint8Array([1]);
  socket.sendBinary(key);
  vi.advanceTimersByTime(6_000);
  socket.sendBinary(key);
  socket.sendBinary(key);
  expect(latest().sent).toEqual([key, key, "ping", key]);
  latest().onmessage?.({ data: "pong" });
  vi.advanceTimersByTime(4_000);
  socket.sendBinary(key);
  vi.advanceTimersByTime(2_000);
  expect(latest().sent).toHaveLength(5);
  socket.sendBinary(key);
  vi.advanceTimersByTime(8_000);
  expect(FakeSocket.all).toHaveLength(2);
  expect(lost).toBe(1);
});
