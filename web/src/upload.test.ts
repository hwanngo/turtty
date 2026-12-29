import { beforeEach, expect, test, vi } from "vitest";
import { type BrowserMessage, MAX_PAYLOAD, UPLOAD_WINDOW } from "./protocol";
import { Upload, quotePath } from "./upload";

let sent: BrowserMessage[];
let parts: Uint8Array[];
const link = {
  send: (message: BrowserMessage) => sent.push(message) > 0,
  sendBinary: (frame: Uint8Array<ArrayBuffer>) => parts.push(frame) > 0,
};
const settle = () => vi.waitFor(() => new Promise((done) => setTimeout(done)));

beforeEach(() => {
  [sent, parts] = [[], []];
});

test("sends a file in order, and no further ahead than the machine allows", async () => {
  const content = new Uint8Array(UPLOAD_WINDOW + 3 * MAX_PAYLOAD + 5).map((_, index) => index % 251);
  const upload = new Upload(link, 7, new File([content], "a.bin"), () => undefined);
  expect(sent).toEqual([{ type: "upload", request_id: 7, name: "a.bin", size: content.length }]);
  await settle();
  expect(parts).toHaveLength(0);
  upload.message({ type: "upload_progress", request_id: 7, received: 0 });
  await vi.waitFor(() => expect(parts).toHaveLength(UPLOAD_WINDOW / MAX_PAYLOAD));
  await settle();
  expect(parts).toHaveLength(UPLOAD_WINDOW / MAX_PAYLOAD);
  upload.message({ type: "upload_progress", request_id: 7, received: UPLOAD_WINDOW });
  await vi.waitFor(() => expect(parts).toHaveLength(UPLOAD_WINDOW / MAX_PAYLOAD + 4));
  let offset = 0;
  for (const frame of parts) {
    expect([frame[0], frame[1]]).toEqual([1, 3]);
    expect(Number(new DataView(frame.buffer).getBigUint64(6))).toBe(offset);
    expect(frame.subarray(14)).toEqual(content.subarray(offset, offset + MAX_PAYLOAD));
    offset += frame.length - 14;
  }
  expect(offset).toBe(content.length);
  upload.message({ type: "uploaded", request_id: 7, path: "/x/a.bin" });
  expect(await upload.path).toBe("/x/a.bin");
});

test("stops when it is cancelled, and tells the machine", async () => {
  const upload = new Upload(link, 1, new File(["hello"], "a"), () => undefined);
  upload.message({ type: "upload_progress", request_id: 1, received: 0 });
  upload.cancel("Cancelled");
  await expect(upload.path).rejects.toThrow("Cancelled");
  await settle();
  expect(parts).toHaveLength(0);
  expect(sent.at(-1)).toEqual({ type: "cancel_upload" });
});

test("passes on why the machine refused", async () => {
  const upload = new Upload(link, 1, new File(["hello"], "a"), () => undefined);
  upload.message({ type: "error", request_id: 1, code: "invalid", message: "too large" });
  await expect(upload.path).rejects.toThrow("too large");
  expect(sent).toHaveLength(1);
});

test("quotes a path only where a shell needs it", () => {
  expect(quotePath("/home/an/.cache/turtty/uploads/1a-ảnh.png")).toBe("/home/an/.cache/turtty/uploads/1a-ảnh.png");
  expect(quotePath("/Users/my name/a.png")).toBe("'/Users/my name/a.png'");
  expect(quotePath("/a'b$(id)")).toBe(`'/a'\\''b$(id)'`);
});
