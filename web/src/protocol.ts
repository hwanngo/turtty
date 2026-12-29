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
export interface PresetInfo {
  name: string;
  backend: string;
}

export type BrowserMessage =
  | { type: "list_sessions"; request_id: number }
  | { type: "create_session"; request_id: number; preset: string; name: string }
  | { type: "close_session"; request_id: number; session: string }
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
  | { type: "sessions"; request_id: number; sessions: SessionInfo[]; presets: PresetInfo[] }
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

const HEADER = 14;
const VERSION = 1;
const OUTPUT = 1;
const INPUT = 2;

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
