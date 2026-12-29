// Mirrors crates/protocol. The shapes are pinned by tests on both sides.

export type Role = "viewer" | "operator";
export interface TermSize {
  cols: number;
  rows: number;
}
export interface Resume {
  epoch: string;
  offset: number;
}
export interface SessionInfo {
  id: string;
  name: string;
  backend: string;
  created_at: number | null;
  attached: number;
  /** Older services leave out the rest. */
  bell?: boolean;
  command?: string | null;
  active_at?: number | null;
}
/** What a machine offers since version 0.2. */
export interface Features {
  /** Largest file it takes, in bytes, or 0. */
  max_upload: number;
}
export interface WindowInfo {
  id: string;
  index: number;
  name: string;
  active: boolean;
  bell: boolean;
}
export interface PresetInfo {
  name: string;
  backend: string;
}

export type BrowserMessage =
  | { type: "list_sessions"; request_id: number }
  | { type: "create_session"; request_id: number; preset: string; name: string }
  | { type: "close_session"; request_id: number; session: string }
  | { type: "rename_session"; request_id: number; session: string; name: string }
  | { type: "list_windows"; request_id: number; session: string }
  | { type: "select_window"; request_id: number; session: string; window: string }
  | { type: "read_history"; request_id: number; session: string; before: number | null }
  | { type: "upload"; request_id: number; name: string; size: number }
  | { type: "cancel_upload" }
  | { type: "attach"; request_id: number; session: string; size: TermSize; resume: Resume | null }
  | { type: "detach" }
  | { type: "leave" }
  | { type: "resize"; size: TermSize }
  | { type: "ack"; offset: number }
  | { type: "set_visible"; visible: boolean };

export type ErrorCode =
  | "forbidden"
  | "not_found"
  | "already_exists"
  | "invalid"
  | "machine_offline"
  | "input_overflow"
  | "backend";

export type ServiceMessage =
  | {
      type: "sessions";
      request_id: number;
      sessions: SessionInfo[];
      presets: PresetInfo[];
      /** Older machines leave it out, and older hubs do too. */
      features?: Features | null;
    }
  | { type: "renamed"; request_id: number }
  | { type: "windows"; request_id: number; windows: WindowInfo[] }
  | { type: "history"; request_id: number; text: string; before: number | null }
  | { type: "upload_progress"; request_id: number; received: number }
  | { type: "uploaded"; request_id: number; path: string }
  | { type: "created"; request_id: number; session: SessionInfo }
  | { type: "closed"; request_id: number }
  | {
      type: "attached";
      request_id: number;
      epoch: string;
      offset: number;
      live_from: number;
      reset: boolean;
      size: TermSize;
    }
  | { type: "resized"; size: TermSize }
  | { type: "detached" }
  | { type: "session_ended" }
  | { type: "machine_status"; online: boolean; role: Role }
  | { type: "error"; request_id: number | null; code: ErrorCode; message: string };

export const CloseCode = { revoked: 4001, protocol: 4003, tooSlow: 4008 } as const;
export const MAX_PAYLOAD = 16 * 1024;
/** Bytes of a file that may be sent beyond what the machine has stored. */
export const UPLOAD_WINDOW = 256 * 1024;

const HEADER = 14;
const VERSION = 1;
const OUTPUT = 1;
const INPUT = 2;
const UPLOAD = 3;

export interface OutputFrame {
  offset: number;
  payload: Uint8Array;
}

/** Returns null for anything that is not terminal output this version understands. */
export function decodeOutput(buffer: ArrayBuffer): OutputFrame | null {
  if (buffer.byteLength < HEADER) return null;
  const view = new DataView(buffer);
  if (view.getUint8(0) !== VERSION || view.getUint8(1) !== OUTPUT) return null;
  // 2^53 bytes of output is not a practical limit.
  return { offset: Number(view.getBigUint64(6)), payload: new Uint8Array(buffer, HEADER) };
}

/** Splits input into frames. The hub fills in the channel. */
export function encodeInput(input: Uint8Array): Uint8Array<ArrayBuffer>[] {
  const frames: Uint8Array<ArrayBuffer>[] = [];
  for (let at = 0; at < input.length; at += MAX_PAYLOAD) {
    const part = input.subarray(at, at + MAX_PAYLOAD);
    const frame = new Uint8Array(HEADER + part.length);
    frame[0] = VERSION;
    frame[1] = INPUT;
    frame.set(part, HEADER);
    frames.push(frame);
  }
  return frames;
}

/** One part of a file, at most `MAX_PAYLOAD` bytes. */
export function encodeUpload(offset: number, part: Uint8Array): Uint8Array<ArrayBuffer> {
  const frame = new Uint8Array(HEADER + part.length);
  frame[0] = VERSION;
  frame[1] = UPLOAD;
  new DataView(frame.buffer).setBigUint64(6, BigInt(offset));
  frame.set(part, HEADER);
  return frame;
}
