import { UnicodeGraphemesAddon } from "@xterm/addon-unicode-graphemes";
import type { IUnicodeVersionProvider, Terminal } from "@xterm/xterm";

/** Emoji newer than the addon's tables, as first and last. */
const NEWER_EMOJI = [
  [0x1f6d8, 0x1f6d8],
  [0x1f6dc, 0x1f6df],
  [0x1f7f0, 0x1f7f0],
  [0x1f979, 0x1f979],
  [0x1f9cc, 0x1f9cc],
  [0x1fa70, 0x1faff],
] as const;
const EMOJI = 0x1f600;

/** A character that the addon treats as tmux treats this one. */
function alike(code: number): number {
  // The Thai and Lao vowel AM takes a column, unlike other marks.
  if (code === 0x0e33 || code === 0x0eb3) return code - 1;
  if (code < 0x1f6d8 || code > 0x1faff) return code;
  return NEWER_EMOJI.some(([first, last]) => first <= code && code <= last) ? EMOJI : code;
}

/**
 * Makes characters as wide as tmux does, including flags and emoji of several parts. Where the two
 * disagree, the rest of the line is drawn in the wrong place.
 */
export function matchTmuxWidths(terminal: Pick<Terminal, "unicode">) {
  const register = (provider: IUnicodeVersionProvider) =>
    terminal.unicode.register({
      version: provider.version,
      wcwidth: (code) => provider.wcwidth(alike(code)),
      charProperties: (code, before) => provider.charProperties(alike(code), before),
    });
  const unicode = {
    register,
    versions: [],
    get activeVersion() {
      return terminal.unicode.activeVersion;
    },
    set activeVersion(version: string) {
      terminal.unicode.activeVersion = version;
    },
  };
  new UnicodeGraphemesAddon().activate({ unicode } as unknown as Terminal);
}
