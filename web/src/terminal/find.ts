/** Where in a text the matches are, as pairs of start and end. */
export type Match = [page: number, start: number, end: number];

/** Beyond this many, nobody goes through them one by one. */
export const MOST_MATCHES = 2000;

/** Finds `query` in every page, whatever its case. Keeps the last ones, which are the newest. */
export function find(pages: readonly string[], query: string): Match[] {
  if (query === "") return [];
  const pattern = new RegExp(query.replace(/[\\^$.*+?()[\]{}|/]/g, String.raw`\$&`), "giu");
  const found: Match[][] = [];
  let count = 0;
  for (let page = pages.length - 1; page >= 0 && count < MOST_MATCHES; page -= 1) {
    const matches = Array.from((pages[page] ?? "").matchAll(pattern), ({ index, 0: text }): Match => [
      page,
      index,
      index + text.length,
    ]);
    found.unshift(matches);
    count += matches.length;
  }
  return found.flat().slice(-MOST_MATCHES);
}
