import type { IconName } from "./kit";

export interface Command {
  id: string;
  name: string;
  detail?: string;
  icon: IconName;
  run: () => void;
}

/** Commands containing every typed word, those whose name starts with the text first. */
export function matching(commands: Command[], query: string): Command[] {
  const text = fold(query.trim());
  const words = text.split(/\s+/);
  return commands
    .filter((command) => {
      const all = fold(`${command.name} ${command.detail ?? ""}`);
      return words.every((word) => all.includes(word));
    })
    .sort((a, b) => Number(fold(b.name).startsWith(text)) - Number(fold(a.name).startsWith(text)));
}

/** Without case and accents, so that "may" finds "Máy". */
function fold(text: string): string {
  return text.normalize("NFD").replace(/\p{M}/gu, "").replace(/đ/gi, "d").toLowerCase();
}
