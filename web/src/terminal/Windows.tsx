import { useEffect, useState } from "react";
import { messageOf } from "../api";
import { useT } from "../i18n";
import type { WindowInfo } from "../protocol";
import { BellDot, Dialog, Icon, Problem } from "../ui/kit";

interface Props {
  load: () => Promise<WindowInfo[]>;
  select: (window: string) => Promise<void>;
  onClose: () => void;
}

/** The tmux windows of a session, to go to one of them. */
export function Windows({ load, select, onClose }: Props) {
  const t = useT();
  const [windows, setWindows] = useState<WindowInfo[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [first] = useState(() => load);
  useEffect(() => {
    first().then(setWindows, (failure: unknown) => setError(messageOf(failure)));
  }, [first]);
  const pick = (window: string) => select(window).then(onClose, (failure: unknown) => setError(messageOf(failure)));
  return (
    <Dialog title={t.windows} onClose={onClose}>
      {!windows && !error && <div className="loading h-22 rounded-lg bg-hover" role="img" aria-label={t.loadingWindows} />}
      {windows && (
        <ul className="grid grid-cols-1 gap-1">
          {windows.map((window) => (
            <li key={window.id}>
              <button
                type="button"
                aria-current={window.active}
                onClick={() => void pick(window.id)}
                className="flex min-h-11 w-full min-w-0 items-center gap-3 rounded-lg px-3 text-left text-sm transition-colors hover:bg-hover aria-[current=true]:bg-hover"
              >
                <span className="min-w-4 text-soft tabular-nums">{window.index}</span>
                <span className="truncate font-medium">{window.name}</span>
                {window.bell && <BellDot />}
                {window.active && <Icon name="check" className="ml-auto size-4 text-accent" />}
              </button>
            </li>
          ))}
        </ul>
      )}
      <Problem>{error}</Problem>
      <p className="hidden text-sm text-soft pointer-coarse:block">{t.swipeHint}</p>
    </Dialog>
  );
}
