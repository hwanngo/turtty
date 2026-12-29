/** Turns one typed character or arrow into its Ctrl combination, as a hardware keyboard would. */
export function withControl(text: string): string {
  // eslint-disable-next-line no-control-regex -- it is an escape sequence
  const arrow = /^\x1b[[O]([A-D])$/.exec(text)?.[1];
  if (arrow) return `\x1b[1;5${arrow}`;
  // Some keyboards add a space to what they take for a word.
  if (/^\S\s+$/.test(text)) return withControl(text.charAt(0)) + text.slice(1);
  if (text.length !== 1) return text;
  if (text === " " || text === "@") return "\0";
  if (text === "?") return "\x7f";
  const code = text.toUpperCase().charCodeAt(0);
  return code >= 0x41 && code <= 0x5f ? String.fromCharCode(code & 0x1f) : text;
}

/** What the terminal says by itself: mouse and focus reports, and answers to a program's questions. */
export const isReport = (data: string) => data.length > 1 && data.startsWith("\x1b") && withControl(data) === data;

/** Without control characters: an escape sequence in copied text could end the paste and type a command. */
export const cleanPaste = (text: string) => text.replace(/(?![\t\r\n])\p{Cc}/gu, "");

/** Hubs close a connection with more than 1 MiB on its way to the machine, which would cut the paste in two. */
export const MAX_PASTE = 512 * 1024;

/**
 * The text of a link from column `start` to `end` of a line. Where it touches the edge, it goes on in
 * the neighbouring lines as far as there is no space, whoever broke the line.
 */
export function linkText(text: string, touches: { start: boolean; end: boolean }, near: (offset: number) => string | undefined) {
  let whole = text;
  const extend = (step: 1 | -1) => {
    for (let offset = step; whole.length < 8192; offset += step) {
      const line = near(offset);
      const part = line && (step === 1 ? /^\S+/ : /\S+$/).exec(line)?.[0];
      if (!part) return;
      whole = step === 1 ? whole + part : part + whole;
      if (part.length < line.length) return;
    }
  };
  if (touches.start) extend(-1);
  if (touches.end) extend(1);
  return whole;
}

/** Shows what would otherwise go unseen: control characters, line ends and marks that reorder text. */
export function visible(text: string): string {
  return text.replace(/(?!\t)[\p{Cc}\p{Cf}\u2028\u2029]/gu, (mark) => {
    const code = mark.codePointAt(0) ?? 0;
    if (mark === "\n") return "↵\n";
    if (code < 0x20) return String.fromCodePoint(0x2400 + code);
    return code === 0x7f ? "␡" : `<U+${code.toString(16).toUpperCase().padStart(4, "0")}>`;
  });
}

export type Arrow = "up" | "down" | "left" | "right";

export function arrowKey(arrow: Arrow, applicationMode: boolean): string {
  const letter = { up: "A", down: "B", right: "C", left: "D" }[arrow];
  return `\x1b${applicationMode ? "O" : "["}${letter}`;
}

export type PageKey = "pageUp" | "pageDown" | "home" | "end";

export function pageKey(key: PageKey, applicationMode: boolean): string {
  if (key === "pageUp") return "\x1b[5~";
  if (key === "pageDown") return "\x1b[6~";
  return `\x1b${applicationMode ? "O" : "["}${key === "home" ? "H" : "F"}`;
}

/** Text from an OSC 52 sequence, or null if it asks to read the clipboard or is malformed. */
export function clipboardOffer(data: string): string | null {
  const encoded = data.slice(data.indexOf(";") + 1);
  if (encoded === "" || encoded === "?" || encoded.length > 1_400_000) return null;
  try {
    const bytes = Uint8Array.from(atob(encoded), (c) => c.charCodeAt(0));
    return new TextDecoder().decode(bytes) || null;
  } catch {
    return null;
  }
}

/** Output decides what is a link, so anything that could run code is refused. */
export function safeLink(uri: string): string | null {
  try {
    const url = new URL(uri);
    return url.protocol === "https:" || url.protocol === "http:" ? url.href : null;
  } catch {
    return null;
  }
}
