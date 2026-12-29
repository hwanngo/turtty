import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { type IViewportRange, Terminal } from "@xterm/xterm";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { type SavedCommand, messageOf } from "../api";
import type { Directory } from "../directory";
import { translateError, useLocale, useT } from "../i18n";
import { useDarkTerminal, usePrefs } from "../prefs";
import type { Features } from "../protocol";
import { MachineSocket } from "../socket";
import { SavedCommands } from "../ui/SavedCommands";
import { Button, Dialog, Icon, type IconName, IconButton, Problem } from "../ui/kit";
import { Reader } from "./Reader";
import { Windows } from "./Windows";
import { Attachment, type AttachmentState } from "./attachment";
import {
  type Arrow,
  type PageKey,
  arrowKey,
  cleanPaste,
  clipboardOffer,
  isReport,
  MAX_PASTE,
  PASTE_WINDOW,
  pageKey,
  safeLink,
  tellsAddress,
  visible,
  withControl,
} from "./keys";
import * as themes from "./theme";
import { scrollByTouch } from "./touch";
import { filesOf, useUploads } from "./useUploads";
import { matchTmuxWidths } from "./widths";

interface Props {
  machine: string;
  session: string;
  active: boolean;
  onBell: () => void;
  onLeave: () => void;
  directory: Directory | null;
  /** Null until known, and for machines older than version 0.2. */
  features: Features | null;
  /** Where the terminal in front shows its buttons. */
  toolbar: HTMLElement | null;
  refused: (machine: string) => Promise<boolean>;
}

interface Handle {
  terminal: Terminal;
  fit: () => void;
  attachment: Attachment;
  send: (text: string) => void;
  /** Returns false if it was too much. */
  paste: (text: string) => boolean;
}

/** Text a program wants to copy. A newer one waits, or it could slip in just before the click. */
interface Offer {
  text: string;
  newer?: string;
}

/** A link of a program whose text is not its address. */
interface Link {
  text: string;
  address: string;
}

/** Characters of an offer that are shown. */
const PREVIEW = 1000;

interface Status {
  state: AttachmentState;
  viewer: boolean;
}

const FONT = "CaskaydiaCove Nerd Font Mono";
const fontFamily =
  `"${FONT}", "Terminal Symbols", ui-monospace, "SF Mono", Menlo, Consolas, "DejaVu Sans Mono", monospace`;
// Ahead of the first terminal, which would otherwise start in another font and change its size.
void document.fonts.load(`14px "${FONT}"`).catch(() => undefined);

export function TerminalPane(props: Props) {
  const { machine, session, active, onBell, onLeave, directory, features, toolbar, refused } = props;
  const container = useRef<HTMLDivElement>(null);
  const handle = useRef<Handle | null>(null);
  const offered = useRef<HTMLDivElement>(null);
  const control = useRef(false);
  const [status, setStatus] = useState<Status>({ state: { kind: "connecting" }, viewer: false });
  const [notice, setNotice] = useState<string | null>(null);
  const [offer, setOffer] = useState<Offer | null>(null);
  const [link, setLink] = useState<Link | null>(null);
  const [controlOn, setControlOn] = useState(false);
  const [screenText, setScreenText] = useState<string | null>(null);
  const [open, setOpen] = useState<"windows" | "commands" | null>(null);
  const [dragging, setDragging] = useState(false);
  const chooser = useRef<HTMLInputElement>(null);
  const [touchHint, setTouchHint] = useState<"unseen" | "shown" | "seen">("unseen");
  const { fontSize, screenReader } = usePrefs();
  const locale = useLocale();
  const t = useT();

  /** Pastes at the prompt, unless nobody can type there now. */
  const insert = (text: string) => {
    const known = handle.current;
    if (!known || known.attachment.viewer || known.attachment.state.kind !== "live") return false;
    return known.paste(text);
  };
  const uploads = useUploads({
    directory,
    machine,
    limit: features?.max_upload ?? 0,
    type: insert,
    say: setNotice,
  });
  const hasWindows = features !== null && session.startsWith("tmux:");
  const swipe = (to: "next" | "previous") => {
    if (!hasWindows || status.viewer) return;
    directory?.selectWindow(machine, session, to).catch((error: unknown) => setNotice(messageOf(error)));
  };
  /** What the terminal calls, which outlives many renders. */
  const latest = useRef({ bell: onBell, files: uploads.send, swipe });

  const holdControl = (on: boolean) => {
    control.current = on;
    setControlOn(on);
  };

  useEffect(() => {
    latest.current = { bell: onBell, files: uploads.send, swipe };
  });

  useEffect(() => {
    const element = container.current;
    if (!element) return;
    /** The text of some columns, without what the program has concealed. */
    const shown = (row: number, from: number, to: number) => {
      const line = terminal.buffer.active.getLine(row - 1);
      let text = "";
      for (let x = from - 1; x < to; x += 1) {
        const cell = line?.getCell(x);
        // The second half of a wide character has no width.
        if (cell && !cell.isInvisible() && cell.getWidth() > 0) text += cell.getChars() || " ";
      }
      return text.trimEnd();
    };
    /** Where the address under the mouse is written. */
    let written: IViewportRange | undefined;
    const terminal = new Terminal({
      allowProposedApi: true,
      cursorBlink: true,
      fontFamily,
      macOptionClickForcesSelection: true,
      // Programs pair colours without knowing this theme; the text gives way where nobody could read it.
      minimumContrastRatio: 4.5,
      // The room kept for the scroll bar. Fingers do not use one, and on a phone it costs a column.
      overviewRuler: { width: matchMedia("(pointer: coarse)").matches ? 1 : 8 },
      scrollback: 5000,
      linkHandler: {
        activate: (_, uri, { start, end }) => {
          const text = shown(start.y, start.x, end.x);
          const address = safeLink(uri);
          if (address && tellsAddress(text, address, end.x >= terminal.cols)) openLink(uri);
          else if (address) setLink({ text, address });
        },
      },
    });
    const fit = new FitAddon();
    terminal.loadAddon(fit);
    const openWritten = (_: MouseEvent, uri: string) => {
      const range = written;
      const rows = range ? Array.from({ length: range.end.y - range.start.y + 1 }, (_, row) => range.start.y + row) : [];
      const text = rows
        .map((row) => shown(row, row === range?.start.y ? range.start.x : 1, row === range?.end.y ? range.end.x : terminal.cols))
        .join("");
      const address = safeLink(uri);
      // Part of it may be concealed.
      if (address === safeLink(text)) openLink(uri);
      else if (address) setLink({ text, address });
    };
    terminal.loadAddon(
      new WebLinksAddon(openWritten, {
        hover: (_, __, range) => {
          written = range;
        },
      }),
    );
    matchTmuxWidths(terminal);
    terminal.open(element);

    const encoder = new TextEncoder();
    const send = (text: string) => attachment.input(encoder.encode(text));
    const attachment: Attachment = new Attachment(
      session,
      {
        size: () => ({ cols: terminal.cols, rows: terminal.rows }),
        write: (bytes, done) => terminal.write(bytes, done),
        // As part of the stream, so that output still waiting to be drawn cannot appear after it.
        reset: (done) => terminal.write("\x1bc", done),
        resize: ({ cols, rows }) => terminal.resize(cols, rows),
      },
      () => socket,
      () => {
        terminal.options.disableStdin = attachment.viewer;
        setStatus({ state: attachment.state, viewer: attachment.viewer });
      },
      (message) => setNotice(translateError(message)),
    );
    const socket: MachineSocket = new MachineSocket(machine, {
      message: (message) => attachment.message(message),
      data: (buffer) => attachment.data(buffer),
      lost: () => attachment.lost(),
      refused: () => refused(machine),
      full: () => attachment.full(),
    });

    terminal.onData((data) => {
      if (!control.current || isReport(data)) return send(data);
      control.current = false;
      setControlOn(false);
      send(withControl(data));
    });
    let pasted = { at: 0, length: 0 };
    const paste = (text: string) => {
      control.current = false;
      setControlOn(false);
      const { length } = encoder.encode(text);
      const recently = Date.now() - pasted.at < PASTE_WINDOW ? pasted.length : 0;
      if (recently + length > MAX_PASTE) {
        setNotice(translateError("That is too much to paste at once. Copy the file to the machine instead."));
        return false;
      }
      pasted = { at: Date.now(), length: recently + length };
      terminal.paste(cleanPaste(text));
      return true;
    };
    // For screen readers, xterm.js ignores text that no key brought, such as from dictation.
    let keyed = false;
    // One key may bring several, such as an accent that does not fit the letter after it.
    const keyEvent = ({ type }: Event) => {
      keyed = type === "keydown";
    };
    const inputEvent = (event: Event) => {
      const { inputType, data } = event as InputEvent;
      if (terminal.options.screenReaderMode && !keyed && inputType === "insertText" && data) terminal.input(data);
    };
    element.addEventListener("keydown", keyEvent, true);
    element.addEventListener("keyup", keyEvent, true);
    element.addEventListener("focusout", keyEvent, true);
    element.addEventListener("input", inputEvent, true);
    // Before xterm.js, which would pass on whatever the clipboard holds.
    const pasteEvent = (event: ClipboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      const text = event.clipboardData?.getData("text/plain") ?? "";
      // Spreadsheets add a picture of the text.
      const files = text === "" ? filesOf(event.clipboardData) : [];
      if (files.length > 0) void latest.current.files(files);
      else paste(text);
    };
    element.addEventListener("paste", pasteEvent, true);
    terminal.onBinary((data) => attachment.input(Uint8Array.from(data, (c) => c.charCodeAt(0))));
    terminal.onResize((size) => attachment.resized(size));
    terminal.onBell(() => {
      if (!attachment.replaying) latest.current.bell();
    });
    terminal.parser.registerOscHandler(52, (data) => {
      const text = attachment.replaying ? null : clipboardOffer(data);
      if (text !== null) setOffer((shown) => (shown && shown.text !== text ? { ...shown, newer: text } : { text }));
      return true;
    });
    terminal.attachCustomKeyEventHandler((event) => {
      // xterm.js has no code for this one. Editors use it to undo or to comment.
      if (event.ctrlKey && !event.altKey && !event.metaKey && event.key === "/") {
        event.preventDefault();
        if (event.type === "keydown") terminal.input("\x1f");
        return false;
      }
      // Ctrl+C has to reach the shell, so copying gets Shift, as in other terminals.
      if (event.ctrlKey && event.shiftKey && event.code === "KeyC" && terminal.hasSelection()) {
        event.preventDefault();
        if (event.type === "keydown") void navigator.clipboard.writeText(terminal.getSelection());
        return false;
      }
      return true;
    });

    const refit = () => {
      if (!attachment.viewer && element.clientWidth > 0 && element.clientHeight > 0) fit.fit();
    };
    const observer = new ResizeObserver(refit);
    observer.observe(element);
    const stopTouch = scrollByTouch(
      element,
      terminal,
      () => setTouchHint((hint) => (hint === "unseen" ? "shown" : hint)),
      (to) => latest.current.swipe(to),
    );
    // xterm.js remembers how wide each character was in the substitute font. Only a changed option clears that.
    const remeasure = ({ fontfaces }: FontFaceSetLoadEvent) => {
      terminal.options.fontFamily = "monospace";
      terminal.options.fontFamily = fontFamily;
      terminal.clearTextureAtlas();
      // Only this font changes the size of the cells, and a new size makes tmux draw everything again.
      if (fontfaces.some((face) => face.family.includes(FONT) && face.weight === "400")) refit();
    };
    document.fonts.addEventListener("loadingdone", remeasure);
    // A page kept for the back button may return, with everything it knew.
    const pageGone = ({ persisted }: PageTransitionEvent) => {
      if (!persisted) attachment.leave();
    };
    addEventListener("pagehide", pageGone);
    handle.current = { terminal, attachment, send, paste, fit: refit };
    return () => {
      handle.current = null;
      observer.disconnect();
      stopTouch();
      element.removeEventListener("paste", pasteEvent, true);
      element.removeEventListener("keydown", keyEvent, true);
      element.removeEventListener("keyup", keyEvent, true);
      element.removeEventListener("focusout", keyEvent, true);
      element.removeEventListener("input", inputEvent, true);
      document.fonts.removeEventListener("loadingdone", remeasure);
      removeEventListener("pagehide", pageGone);
      attachment.leave();
      socket.close();
      attachment.dispose();
      terminal.dispose();
    };
  }, [machine, session, refused]);

  // Runs right after the terminal is created, before it connects and reports its size.
  useEffect(() => {
    if (!handle.current) return;
    handle.current.terminal.options.fontSize = fontSize;
    handle.current.fit();
  }, [fontSize, machine, session, refused]);

  const theme = useDarkTerminal() ? themes.dark : themes.light;
  useEffect(() => {
    if (handle.current) handle.current.terminal.options.theme = theme;
  }, [theme, machine, session, refused]);

  // Only for the terminal in front, since the others have nothing to read out.
  useEffect(() => {
    if (handle.current) handle.current.terminal.options.screenReaderMode = screenReader && active;
  }, [screenReader, active, machine, session, refused]);

  useEffect(() => {
    Terminal.strings.tooMuchOutput = t.tooMuchOutput;
    handle.current?.terminal.textarea?.setAttribute("aria-label", t.terminalInput);
  }, [t, machine, session, refused]);

  // The graphics card draws without the seams between cells that HTML has on many phones. Browsers
  // allow only a few such canvases, so hidden terminals go without, as do browsers that refuse one.
  useEffect(() => {
    if (!active) return;
    let canvas: { dispose: () => void } | undefined;
    let current = true;
    const draw = async () => {
      const { WebglAddon } = await import("@xterm/addon-webgl");
      if (!current || !handle.current) return;
      const addon = new WebglAddon();
      handle.current.terminal.loadAddon(addon);
      canvas = addon;
      addon.onContextLoss(() => {
        canvas = undefined;
        addon.dispose();
      });
      handle.current.fit();
    };
    void draw().catch(() => undefined);
    return () => {
      current = false;
      // A closed terminal has disposed of it already.
      if (handle.current) canvas?.dispose();
    };
  }, [active, machine, session, refused]);

  useEffect(() => {
    const show = () => handle.current?.attachment.show(active && document.visibilityState === "visible");
    show();
    document.addEventListener("visibilitychange", show);
    return () => document.removeEventListener("visibilitychange", show);
  }, [active, machine, session, refused]);

  /** Also after a button that is about to disappear, or typing would go nowhere. */
  const focus = () => {
    // On a phone, focusing would open the keyboard before anybody asked to type.
    if (!matchMedia("(pointer: coarse)").matches) handle.current?.terminal.focus();
  };
  useEffect(() => {
    if (active) focus();
  }, [active]);

  const press = (text: string) => {
    handle.current?.send(control.current ? withControl(text) : text);
    holdControl(false);
    handle.current?.terminal.scrollToBottom();
  };
  const pressArrow = (arrow: Arrow) =>
    press(arrowKey(arrow, handle.current?.terminal.modes.applicationCursorKeysMode ?? false));
  const pressPage = (key: PageKey) =>
    press(pageKey(key, handle.current?.terminal.modes.applicationCursorKeysMode ?? false));
  const showText = () => {
    const terminal = handle.current?.terminal;
    if (!terminal) return;
    const { active: buffer } = terminal.buffer;
    const lines = Array.from({ length: terminal.rows }, (_, row) =>
      buffer.getLine(buffer.viewportY + row)?.translateToString(true),
    );
    setScreenText(lines.join("\n").trimEnd());
  };
  const paste = async () => {
    try {
      const { clipboard } = navigator;
      const items = features?.max_upload && "read" in clipboard ? await clipboard.read() : null;
      const picture = items?.every((item) => !item.types.includes("text/plain"))
        ? items.flatMap((item) => item.types.filter((type) => type.startsWith("image/")).map((type) => ({ item, type })))[0]
        : undefined;
      if (picture) {
        const { item, type } = picture;
        await uploads.send([new File([await item.getType(type)], `image.${type.slice(6).split("+")[0]}`, { type })]);
      } else if (items) {
        const text = items.find((item) => item.types.includes("text/plain"));
        handle.current?.paste(text ? await (await text.getType("text/plain")).text() : "");
      } else {
        handle.current?.paste(await clipboard.readText());
      }
    } catch {
      setNotice(t.noPasting);
    }
  };
  const { state, viewer } = status;
  const pick = (command: SavedCommand) => {
    setOpen(null);
    // A line end would press Enter, whether or not that is wanted.
    if (!insert(command.text.replace(/[\r\n]+$/, ""))) setNotice(t.cannotTypeNow);
    else if (command.enter === 1) press("\r");
  };
  // On a touch screen, operators have them among the extra keys.
  const actions: Action[] = [{ label: t.readTitle, icon: "search" }];
  if (hasWindows && !viewer) actions.push({ label: t.windows, icon: "windows" });
  if (!viewer) actions.push({ label: t.savedCommands, icon: "bolt" });
  if (features?.max_upload && !viewer) actions.push({ label: t.sendFiles, icon: "attach" });
  const act = (icon: IconName) => {
    // Dialogs give the focus back to where it was, so that typing goes on in the terminal.
    focus();
    if (icon === "search") showText();
    else if (icon === "attach") chooser.current?.click();
    else setOpen(icon === "windows" ? "windows" : "commands");
  };

  return (
    <div
      className={`absolute inset-0 flex flex-col ${active ? "" : "invisible"}`}
      style={{ background: theme.background }}
      aria-hidden={!active}
      data-state={state.kind}
      data-testid="terminal"
      onDragOver={(event) => {
        if (viewer || !event.dataTransfer.types.includes("Files")) return;
        event.preventDefault();
        setDragging(true);
      }}
      onDragLeave={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDragging(false);
      }}
      onDrop={(event) => {
        if (!dragging) return;
        event.preventDefault();
        setDragging(false);
        void uploads.send(filesOf(event.dataTransfer));
      }}
    >
      {active && toolbar && (
        <Actions into={toolbar} actions={actions} onPress={act} className={viewer ? "" : "pointer-coarse:hidden!"} />
      )}
      <input
        ref={chooser}
        type="file"
        multiple
        hidden
        aria-label={t.sendFiles}
        onChange={({ currentTarget: input }) => {
          void uploads.send([...(input.files ?? [])]);
          input.value = "";
        }}
      />
      {viewer && <Banner>{t.watching}</Banner>}
      {state.kind === "connecting" && <Banner delayed>{t.connecting}</Banner>}
      {state.kind === "offline" && (
        <Banner>{t.machineOffline}</Banner>
      )}
      {state.kind === "ended" && (
        <Banner action={<Button onClick={onLeave}>{t.closeThisTab}</Button>}>{t.sessionEnded}</Banner>
      )}
      {(state.kind === "detached" || state.kind === "failed") && (
        <Banner action={
            <Button
              onClick={() => {
                focus();
                handle.current?.attachment.reattach();
              }}
            >
              {t.reconnect}
            </Button>
          }>
          {state.kind === "detached" ? t.detached : translateError(state.message)}
        </Banner>
      )}
      {uploads.sending && (
        <Banner action={<Button onClick={uploads.cancel}>{t.cancel}</Button>}>
          <span className="wrap-anywhere">{t.sendingFile(uploads.sending.name)}</span>{" "}
          <span className="text-soft tabular-nums">{uploads.sending.percent}%</span>
        </Banner>
      )}
      {notice && (
        <Banner action={
            <Button
              onClick={() => {
                focus();
                setNotice(null);
              }}
            >
              {t.dismiss}
            </Button>
          }>
          <Problem>{notice}</Problem>
        </Banner>
      )}
      {touchHint === "shown" && (
        <Banner action={<Button onClick={() => setTouchHint("seen")}>{t.dismiss}</Button>}>{t.touchScrollHint}</Banner>
      )}
      <div className="relative isolate min-h-0 flex-1">
        <div className={`h-full p-1.5 wide:py-3 wide:pr-1 wide:pl-3 ${viewer ? "overflow-auto" : "overflow-hidden"}`}>
          <div ref={container} className="isolate h-full" />
        </div>
        {dragging && (
          <div className="pointer-events-none absolute inset-2 grid place-items-center rounded-xl border-2 border-dashed border-accent bg-panel/90 p-4 text-center font-medium">
            {features?.max_upload ? t.dropFiles : t.takesNoFiles}
          </div>
        )}
        {offer && (
          // Above the terminal: taking room from it would change the size of the session for everyone.
          <div
            role="status"
            className="absolute inset-x-0 top-0 flex max-h-full flex-col gap-2 border-b border-line bg-panel px-3 py-1.5 text-sm shadow-lg sm:flex-row"
          >
            <div ref={offered} tabIndex={0} className="max-h-48 min-h-0 min-w-0 flex-1 overflow-y-auto">
              {t.wantsToCopy(offer.text.length.toLocaleString(locale))}
              <code className="mt-1 block rounded-lg border border-line bg-page px-2 py-1 text-xs break-all whitespace-pre-wrap">
                {visible(offer.text.slice(0, PREVIEW))}
              </code>
              {offer.text.length > PREVIEW && (
                <span className="text-soft">
                  {t.moreCharacters((offer.text.length - PREVIEW).toLocaleString(locale))}
                </span>
              )}
            </div>
            <div className="flex shrink-0 flex-wrap gap-2 sm:self-center">
              <Button
                variant="primary"
                onClick={() =>
                  void navigator.clipboard.writeText(offer.text).then(
                    () => {
                      focus();
                      setOffer(null);
                    },
                    () => setNotice(t.noCopying),
                  )
                }
              >
                {t.copy}
              </Button>
              {offer.newer !== undefined && (
                <Button
                  onClick={() => {
                    offered.current?.focus();
                    setOffer({ text: offer.newer ?? "" });
                  }}
                >
                  {t.showNewer}
                </Button>
              )}
              <Button
                onClick={() => {
                  focus();
                  setOffer(null);
                }}
              >
                {t.ignore}
              </Button>
            </div>
          </div>
        )}
      </div>
      {!viewer && (
        <Keys label={t.terminalKeys}>
          <Key onPress={() => press("\x1b")}>Esc</Key>
          <Key onPress={() => press("\t")}>Tab</Key>
          <Key onPress={() => holdControl(!control.current)} pressed={controlOn}>
            Ctrl
          </Key>
          <Key onPress={() => pressArrow("up")} label={t.arrows.up} repeat>
            ↑
          </Key>
          <Key onPress={() => pressArrow("down")} label={t.arrows.down} repeat>
            ↓
          </Key>
          <Key onPress={() => pressArrow("left")} label={t.arrows.left} repeat>
            ←
          </Key>
          <Key onPress={() => pressArrow("right")} label={t.arrows.right} repeat>
            →
          </Key>
          <Key onPress={() => press("\x03")}>^C</Key>
          <Key onPress={() => void paste()}>{t.paste}</Key>
          {actions.map(({ label, icon }) => (
            <Key key={icon} onPress={() => act(icon)} label={label}>
              <Icon name={icon} className="size-4.5" />
            </Key>
          ))}
          <Key onPress={() => press("\x1b[Z")}>⇧Tab</Key>
          {["|", "~", "/", "-"].map((key) => (
            <Key key={key} onPress={() => press(key)}>
              {key}
            </Key>
          ))}
          <Key onPress={() => pressPage("pageUp")} repeat>
            PgUp
          </Key>
          <Key onPress={() => pressPage("pageDown")} repeat>
            PgDn
          </Key>
          <Key onPress={() => pressPage("home")}>Home</Key>
          <Key onPress={() => pressPage("end")}>End</Key>
        </Keys>
      )}
      {link && (
        <Dialog title={t.openLinkTitle} onClose={() => setLink(null)}>
          <p className="text-sm">{t.openLinkDetail(<strong className="wrap-anywhere">{visible(link.text)}</strong>)}</p>
          <div className="rounded-lg border border-line bg-page px-3 py-2">
            <p className="text-lg font-semibold break-all">{new URL(link.address).host}</p>
            <p className="max-h-32 overflow-y-auto text-sm break-all text-soft">{link.address}</p>
          </div>
          <div className="flex justify-end gap-2">
            <Button onClick={() => setLink(null)}>{t.cancel}</Button>
            <Button
              variant="primary"
              onClick={() => {
                openLink(link.address);
                setLink(null);
              }}
            >
              {t.openLink}
            </Button>
          </div>
        </Dialog>
      )}
      {screenText !== null && (
        <Reader
          screen={screenText}
          read={hasWindows && !viewer && directory ? (before) => directory.history(machine, session, before) : null}
          onClose={() => setScreenText(null)}
        />
      )}
      {open === "windows" && directory && (
        <Windows
          load={() => directory.windows(machine, session)}
          select={(window) => directory.selectWindow(machine, session, window)}
          onClose={() => setOpen(null)}
        />
      )}
      {open === "commands" && <SavedCommands onPick={pick} onClose={() => setOpen(null)} />}
    </div>
  );
}

interface Action {
  label: string;
  icon: IconName;
}

interface ActionsProps {
  into: HTMLElement;
  actions: Action[];
  onPress: (icon: IconName) => void;
  className: string;
}

/** The buttons of the terminal in front, beside the tabs. */
function Actions({ into, actions, onPress, className }: ActionsProps) {
  const buttons = actions.map(({ label, icon }) => (
    <IconButton key={icon} label={label} icon={icon} className={className} onClick={() => onPress(icon)} />
  ));
  return createPortal(buttons, into);
}

function openLink(uri: string) {
  const link = safeLink(uri);
  if (link) window.open(link, "_blank", "noopener,noreferrer");
}

interface BannerProps {
  children: ReactNode;
  action?: ReactNode;
  delayed?: boolean;
}

function Banner({ children, action, delayed }: BannerProps) {
  return (
    <div
      role="status"
      className={`flex min-h-11 flex-wrap items-center gap-2 border-b border-line bg-panel px-3 py-1.5 text-sm mouse:min-h-9 ${delayed ? "appear-late" : ""}`}
    >
      <div className="min-w-0 flex-1">{children}</div>
      {action}
    </div>
  );
}

/** One row that scrolls sideways. It fades out where more keys follow. */
function Keys({ label, children }: { label: string; children: ReactNode }) {
  const row = useRef<HTMLDivElement>(null);
  const [more, setMore] = useState({ before: false, after: false });
  const look = () => {
    const element = row.current;
    if (!element) return;
    const before = element.scrollLeft > 4;
    const after = element.scrollLeft + element.clientWidth < element.scrollWidth - 4;
    setMore((known) => (known.before === before && known.after === after ? known : { before, after }));
  };
  useEffect(() => {
    if (!row.current) return;
    const observer = new ResizeObserver(look);
    observer.observe(row.current);
    return () => observer.disconnect();
  }, []);
  return (
    <div className="hidden border-t border-line bg-page pointer-coarse:block">
      <div
        ref={row}
        role="toolbar"
        aria-label={label}
        onScroll={look}
        className={`flex gap-1.5 overflow-x-auto p-1.5 pb-[max(0.25rem,env(safe-area-inset-bottom))] ${more.before ? "mask-l-from-[calc(100%-3rem)]" : ""} ${more.after ? "mask-r-from-[calc(100%-3rem)]" : ""}`}
      >
        {children}
      </div>
    </div>
  );
}

interface KeyProps {
  children: ReactNode;
  onPress: () => void;
  pressed?: boolean;
  label?: string;
  /** Presses again and again while held, like a real key. */
  repeat?: boolean;
}

const REPEAT_AFTER = 400;
const REPEAT_EVERY = 60;

function Key({ children, onPress, pressed, label, repeat }: KeyProps) {
  const latest = useRef(onPress);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const repeated = useRef(false);
  useEffect(() => {
    latest.current = onPress;
  });
  useEffect(() => () => clearTimeout(timer.current), []);
  const again = () => {
    repeated.current = true;
    latest.current();
    timer.current = setTimeout(again, REPEAT_EVERY);
  };
  const release = () => clearTimeout(timer.current);
  return (
    <button
      type="button"
      aria-label={label}
      aria-pressed={pressed}
      // Keeps the terminal focused, and with it the on-screen keyboard.
      onPointerDown={(event) => {
        event.preventDefault();
        repeated.current = false;
        if (repeat) timer.current = setTimeout(again, REPEAT_AFTER);
      }}
      onPointerUp={release}
      onPointerCancel={release}
      onPointerLeave={release}
      onContextMenu={(event) => event.preventDefault()}
      onClick={() => {
        if (!repeated.current) onPress();
        repeated.current = false;
      }}
      className={`grid h-11 min-w-11 shrink-0 touch-manipulation place-items-center rounded-lg px-3 select-none text-sm font-medium transition-colors ${pressed ? "bg-accent text-accent-ink" : "bg-raised active:bg-hover"}`}
    >
      {children}
    </button>
  );
}
