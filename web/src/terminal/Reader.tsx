import { type KeyboardEvent, useDeferredValue, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { messageOf } from "../api";
import { useLocale, useT } from "../i18n";
import { Dialog, IconButton, Problem } from "../ui/kit";
import { type Match, MOST_MATCHES, find } from "./find";

interface Props {
  /** What is on the screen, shown until there is more. */
  screen: string;
  /** Reads a page of the history, or null if this machine or role has none. */
  read: ((before: number | null) => Promise<{ text: string; before: number | null }>) | null;
  onClose: () => void;
}

/** The terminal's text on a page of its own, to search, select and copy. */
export function Reader({ screen, read, onClose }: Props) {
  const t = useT();
  const locale = useLocale();
  const [pages, setPages] = useState([screen]);
  const [loading, setLoading] = useState(read !== null);
  const [problem, setProblem] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [chosen, setChosen] = useState<number | null>(null);
  const box = useRef<HTMLDivElement>(null);
  /** Kept while earlier text arrives above. */
  const fromEnd = useRef(0);
  const reader = useRef(read);

  useEffect(() => {
    let current = true;
    const load = async () => {
      const next = reader.current;
      if (!next) return;
      const loaded: string[] = [];
      let before: number | null = null;
      try {
        do {
          const page = await next(before);
          if (!current) return;
          loaded.unshift(page.text);
          setPages([...loaded]);
          before = page.before;
        } while (before !== null);
      } catch (error) {
        if (current) setProblem(messageOf(error));
      }
      if (current) setLoading(false);
    };
    void load();
    return () => {
      current = false;
    };
  }, []);

  useLayoutEffect(() => {
    const element = box.current;
    if (element) element.scrollTop = element.scrollHeight - element.clientHeight - fromEnd.current;
  }, [pages]);

  const wanted = useDeferredValue(query);
  const matches = useMemo(() => find(pages, wanted), [pages, wanted]);
  // Counted from the end, so that a match keeps its place while earlier ones are added.
  const index = Math.max(matches.length - 1 - (chosen ?? 0), 0);
  const match = matches[index];
  const place = match && `${match[0] - pages.length} ${match[1]} ${wanted}`;

  useEffect(() => {
    const range = (one: Match) => {
      const text = box.current?.children[one[0]]?.firstChild;
      if (!text || one[2] > (text.nodeValue?.length ?? 0)) return null;
      const marked = document.createRange();
      marked.setStart(text, one[1]);
      marked.setEnd(text, one[2]);
      return marked;
    };
    const current = match && range(match);
    if (!("highlights" in CSS)) {
      const selection = getSelection();
      if (current) {
        selection?.removeAllRanges();
        selection?.addRange(current);
      }
      return;
    }
    CSS.highlights.set("found", new Highlight(...matches.flatMap((one) => range(one) ?? [])));
    CSS.highlights.set("found-current", new Highlight(...(current ? [current] : [])));
    return () => {
      CSS.highlights.delete("found");
      CSS.highlights.delete("found-current");
    };
  }, [matches, match]);

  // Only when another match is chosen, not whenever text arrives.
  useEffect(() => {
    const element = box.current;
    if (!element || !match || !place) return;
    const text = element.children[match[0]]?.firstChild;
    if (!text) return;
    const range = document.createRange();
    range.setStart(text, match[1]);
    const [at, frame] = [range.getBoundingClientRect(), element.getBoundingClientRect()];
    if (at.top < frame.top || at.bottom > frame.bottom) {
      element.scrollTop += at.top - frame.top - frame.height / 2;
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `place` stands for `match`
  }, [place]);

  const step = (by: number) =>
    setChosen((matches.length - 1 - index + by + matches.length) % Math.max(matches.length, 1));
  const keys = (event: KeyboardEvent) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229 || event.key !== "Enter") return;
    event.preventDefault();
    if (matches.length > 0) step(event.shiftKey ? -1 : 1);
  };
  const count = (number: number) => number.toLocaleString(locale);
  return (
    <Dialog title={t.readTitle} onClose={onClose} large>
      <div className="flex items-center gap-1">
        <input
          type="search"
          aria-label={t.searchText}
          placeholder={t.searchText}
          value={query}
          data-first
          onChange={(event) => {
            setQuery(event.target.value);
            setChosen(null);
          }}
          onKeyDown={keys}
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          className="min-h-11 min-w-0 flex-1 rounded-lg border border-field bg-raised px-3 text-base text-ink [&::-webkit-search-cancel-button]:grayscale mouse:min-h-9 mouse:text-sm"
        />
        <span role="status" className="min-w-14 px-1 text-center text-sm text-soft tabular-nums">
          {wanted && `${count(matches.length && index + 1)}/${count(matches.length)}${matches.length === MOST_MATCHES ? "+" : ""}`}
        </span>
        <IconButton label={t.earlierMatch} icon="up" disabled={matches.length === 0} onClick={() => step(1)} />
        <IconButton label={t.laterMatch} icon="down" disabled={matches.length === 0} onClick={() => step(-1)} />
      </div>
      <Problem>{problem}</Problem>
      <div
        ref={box}
        role="document"
        aria-label={t.readTitle}
        aria-busy={loading}
        tabIndex={0}
        onScroll={({ currentTarget: at }) => {
          fromEnd.current = at.scrollHeight - at.clientHeight - at.scrollTop;
        }}
        className="min-h-0 flex-1 overflow-y-auto rounded-lg border border-line bg-page p-3 font-mono text-xs leading-normal wrap-anywhere whitespace-pre-wrap select-text"
      >
        {pages.map((page, position) => (
          // From the end, because pages are added at the start.
          <div key={position - pages.length}>{page}</div>
        ))}
      </div>
    </Dialog>
  );
}
