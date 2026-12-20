/** Turns one typed character into its Ctrl combination, as a hardware keyboard would. */
export function withControl(text: string): string {
  if (text.length !== 1) return text;
  if (text === " " || text === "@") return "\0";
  if (text === "?") return "\x7f";
  const code = text.toUpperCase().charCodeAt(0);
  return code >= 0x41 && code <= 0x5f ? String.fromCharCode(code & 0x1f) : text;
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
