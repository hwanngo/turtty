import { type KeyboardEvent, useEffect, useId, useRef, useState } from "react";
import { useT } from "../i18n";
import { type Command, matching } from "./commands";
import { Icon } from "./kit";

const mac = /Mac|iPhone|iPad/.test(navigator.platform);
/** Ctrl+K alone belongs to the shell. */
export const paletteKeys = mac ? "⌘K" : "Ctrl Shift K";

/** Opens the palette from anywhere, also while typing in a terminal. */
export function usePaletteKey(onOpen: () => void) {
  useEffect(() => {
    const listen = (event: globalThis.KeyboardEvent) => {
      const chord = mac ? event.metaKey && !event.shiftKey && !event.ctrlKey : event.ctrlKey && event.shiftKey;
      if (!chord || event.altKey || event.code !== "KeyK") return;
      event.preventDefault();
      event.stopPropagation();
      // A dialog that is already open keeps the page.
      if (!document.querySelector("dialog[open]")) onOpen();
    };
    addEventListener("keydown", listen, true);
    return () => removeEventListener("keydown", listen, true);
  }, [onOpen]);
}

export function Palette({ commands, onClose }: { commands: Command[]; onClose: () => void }) {
  const t = useT();
  const dialog = useRef<HTMLDialogElement>(null);
  const id = useId();
  const [query, setQuery] = useState("");
  const [picked, setPicked] = useState(0);
  const found = matching(commands, query);
  const index = Math.min(picked, found.length - 1);

  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => element?.close();
  }, []);

  const run = (command: Command | undefined) => {
    if (!command) return;
    onClose();
    command.run();
  };
  const move = (event: KeyboardEvent) => {
    // Safari ends the composition before it reports the Enter that confirmed it, as key 229.
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key === "Enter") run(found[index]);
    else if (event.key === "ArrowDown") setPicked((index + 1) % Math.max(found.length, 1));
    else if (event.key === "ArrowUp") setPicked((index - 1 + found.length) % Math.max(found.length, 1));
    else return;
    event.preventDefault();
  };

  return (
    <dialog
      ref={dialog}
      aria-label={t.goTo}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      onClick={(event) => event.target === dialog.current && onClose()}
      className="palette w-full max-w-none overflow-hidden rounded-t-2xl border border-line bg-panel text-ink shadow-2xl wide:max-w-xl wide:rounded-2xl"
    >
      <div className="flex items-center gap-3 border-b border-line px-4">
        <Icon name="search" className="size-4.5 text-soft" />
        <input
          autoFocus
          role="combobox"
          aria-label={t.searchPlaceholder}
          aria-expanded="true"
          aria-controls={id}
          aria-activedescendant={found[index] ? `${id}-${index}` : undefined}
          placeholder={t.searchPlaceholder}
          value={query}
          onChange={(event) => {
            setQuery(event.target.value);
            setPicked(0);
          }}
          onKeyDown={move}
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          className="h-13 min-w-0 flex-1 bg-transparent text-base outline-none placeholder:text-soft"
        />
      </div>
      <ul id={id} role="listbox" aria-label={t.results} className="max-h-[50dvh] overflow-y-auto p-2">
        {found.map((command, position) => (
          <li
            key={command.id}
            id={`${id}-${position}`}
            role="option"
            aria-selected={position === index}
            ref={(element) => {
              if (position === index) element?.scrollIntoView({ block: "nearest" });
            }}
            onPointerMove={() => setPicked(position)}
            onClick={() => run(command)}
            className="flex min-h-11 cursor-pointer items-center gap-3 rounded-lg px-3 text-sm aria-selected:bg-hover"
          >
            <Icon name={command.icon} className="size-4 text-soft" />
            <span className="flex min-w-0 flex-1 flex-col py-1.5 wide:flex-row wide:gap-3">
              <span className="truncate font-medium">{command.name}</span>
              {command.detail && <span className="truncate text-soft wide:ml-auto">{command.detail}</span>}
            </span>
          </li>
        ))}
      </ul>
      {found.length === 0 && <p className="px-5 pb-5 text-sm text-soft">{t.nothingMatches(query)}</p>}
    </dialog>
  );
}
