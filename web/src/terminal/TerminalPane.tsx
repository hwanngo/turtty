import { FitAddon } from "@xterm/addon-fit";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { Terminal } from "@xterm/xterm";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { MachineSocket } from "../socket";
import { Button, Problem } from "../ui/kit";
import { Attachment, type AttachmentState } from "./attachment";
import { type Arrow, arrowKey, clipboardOffer, safeLink, withControl } from "./keys";

interface Props {
  machine: string;
  session: string;
  active: boolean;
  onBell: () => void;
  onLeave: () => void;
  refused: (machine: string) => Promise<boolean>;
}

interface Handle {
  terminal: Terminal;
  attachment: Attachment;
  send: (text: string) => void;
}

interface Status {
  state: AttachmentState;
  viewer: boolean;
}

const theme = {
  background: "#111315",
  foreground: "#e4e7ea",
  cursor: "#4ade80",
  cursorAccent: "#111315",
  selectionBackground: "#3f5a4a",
};

const fontFamily =
  'ui-monospace, "SF Mono", Menlo, Consolas, "DejaVu Sans Mono", "Terminal Symbols", monospace';

export function TerminalPane({ machine, session, active, onBell, onLeave, refused }: Props) {
  const container = useRef<HTMLDivElement>(null);
  const handle = useRef<Handle | null>(null);
  const bell = useRef(onBell);
  const control = useRef(false);
  const [status, setStatus] = useState<Status>({ state: { kind: "connecting" }, viewer: false });
  const [notice, setNotice] = useState<string | null>(null);
  const [offer, setOffer] = useState<string | null>(null);
  const [controlOn, setControlOn] = useState(false);

  const holdControl = (on: boolean) => {
    control.current = on;
    setControlOn(on);
  };

  useEffect(() => {
    bell.current = onBell;
  });

  useEffect(() => {
    const element = container.current;
    if (!element) return;
    const terminal = new Terminal({
      allowProposedApi: true,
      cursorBlink: true,
      fontFamily,
      fontSize: 14,
      macOptionClickForcesSelection: true,
      scrollback: 5000,
      theme,
      linkHandler: { activate: (_, uri) => openLink(uri) },
    });
    const fit = new FitAddon();
    terminal.loadAddon(fit);
    terminal.loadAddon(new WebLinksAddon((_, uri) => openLink(uri)));
    terminal.loadAddon(new Unicode11Addon());
    terminal.unicode.activeVersion = "11";
    terminal.open(element);
    fit.fit();

    const encoder = new TextEncoder();
    const send = (text: string) => attachment.input(encoder.encode(text));
    const attachment: Attachment = new Attachment(
      session,
      {
        size: () => ({ cols: terminal.cols, rows: terminal.rows }),
        write: (bytes, done) => terminal.write(bytes, done),
        // As part of the stream, so that output still waiting to be drawn cannot appear after it.
        reset: () => terminal.write("\x1bc"),
        resize: ({ cols, rows }) => terminal.resize(cols, rows),
      },
      () => socket,
      () => {
        terminal.options.disableStdin = attachment.viewer;
        setStatus({ state: attachment.state, viewer: attachment.viewer });
      },
      setNotice,
    );
    const socket: MachineSocket = new MachineSocket(machine, {
      message: (message) => attachment.message(message),
      data: (buffer) => attachment.data(buffer),
      lost: () => attachment.lost(),
      refused: () => refused(machine),
    });

    terminal.onData((data) => {
      const text = control.current ? withControl(data) : data;
      if (control.current) {
        control.current = false;
        setControlOn(false);
      }
      send(text);
    });
    terminal.onBinary((data) => attachment.input(Uint8Array.from(data, (c) => c.charCodeAt(0))));
    terminal.onResize((size) => attachment.resized(size));
    terminal.onBell(() => {
      if (!attachment.replaying) bell.current();
    });
    terminal.parser.registerOscHandler(52, (data) => {
      if (!attachment.replaying) setOffer((current) => clipboardOffer(data) ?? current);
      return true;
    });
    terminal.attachCustomKeyEventHandler((event) => {
      // Ctrl+C has to reach the shell, so copying gets Shift, as in other terminals.
      if (event.ctrlKey && event.shiftKey && event.code === "KeyC" && terminal.hasSelection()) {
        event.preventDefault();
        if (event.type === "keydown") void navigator.clipboard.writeText(terminal.getSelection());
        return false;
      }
      return true;
    });

    const observer = new ResizeObserver(() => {
      if (!attachment.viewer && element.clientWidth > 0 && element.clientHeight > 0) fit.fit();
    });
    observer.observe(element);
    // xterm.js remembers how wide each character was in the substitute font. Only a changed option clears that.
    const remeasure = () => {
      terminal.options.fontFamily = "monospace";
      terminal.options.fontFamily = fontFamily;
    };
    document.fonts.addEventListener("loadingdone", remeasure);
    handle.current = { terminal, attachment, send };
    return () => {
      handle.current = null;
      observer.disconnect();
      document.fonts.removeEventListener("loadingdone", remeasure);
      socket.close();
      attachment.dispose();
      terminal.dispose();
    };
  }, [machine, session, refused]);

  useEffect(() => {
    // On a phone, focusing would open the keyboard before anybody asked to type.
    if (active && !matchMedia("(pointer: coarse)").matches) handle.current?.terminal.focus();
  }, [active]);

  const press = (text: string) => {
    handle.current?.send(text);
    handle.current?.terminal.scrollToBottom();
  };
  const pressArrow = (arrow: Arrow) =>
    press(arrowKey(arrow, handle.current?.terminal.modes.applicationCursorKeysMode ?? false));
  const paste = async () => {
    try {
      handle.current?.terminal.paste(await navigator.clipboard.readText());
    } catch {
      setNotice("The browser did not allow reading the clipboard.");
    }
  };
  const { state, viewer } = status;

  return (
    <div
      className={`absolute inset-0 flex flex-col bg-[#111315] ${active ? "" : "invisible"}`}
      aria-hidden={!active}
      data-state={state.kind}
      data-testid="terminal"
    >
      {viewer && <Banner>You are watching. Only operators can type.</Banner>}
      {state.kind === "connecting" && <Banner delayed>Connecting… Typing is paused.</Banner>}
      {state.kind === "offline" && (
        <Banner>This machine is offline. The session continues here when it is back.</Banner>
      )}
      {state.kind === "ended" && (
        <Banner action={<Button onClick={onLeave}>Close tab</Button>}>This session has ended.</Banner>
      )}
      {(state.kind === "detached" || state.kind === "failed") && (
        <Banner action={<Button onClick={() => handle.current?.attachment.reattach()}>Reconnect</Button>}>
          {state.kind === "detached" ? "Detached. The session is still running." : state.message}
        </Banner>
      )}
      {notice && (
        <Banner action={<Button onClick={() => setNotice(null)}>Dismiss</Button>}>
          <Problem>{notice}</Problem>
        </Banner>
      )}
      {offer !== null && (
        <Banner
          action={
            <>
              <Button
                variant="primary"
                onClick={() =>
                  void navigator.clipboard.writeText(offer).then(
                    () => setOffer(null),
                    () => setNotice("The browser did not allow copying."),
                  )
                }
              >
                Copy
              </Button>
              <Button onClick={() => setOffer(null)}>Ignore</Button>
            </>
          }
        >
          The session wants to copy {offer.length.toLocaleString()} characters to your clipboard.
        </Banner>
      )}
      <div className={`min-h-0 flex-1 p-1.5 ${viewer ? "overflow-auto" : "overflow-hidden"}`}>
        <div ref={container} className="h-full" />
      </div>
      {!viewer && (
        <div
          className="hidden gap-1 overflow-x-auto border-t border-line bg-panel p-1 pb-[max(0.25rem,env(safe-area-inset-bottom))] pointer-coarse:flex"
          role="toolbar"
          aria-label="Terminal keys"
        >
          <Key onPress={() => press("\x1b")}>Esc</Key>
          <Key onPress={() => press("\t")}>Tab</Key>
          <Key onPress={() => holdControl(!control.current)} pressed={controlOn}>
            Ctrl
          </Key>
          <Key onPress={() => press("\x03")}>^C</Key>
          <Key onPress={() => pressArrow("up")} label="Up">
            ↑
          </Key>
          <Key onPress={() => pressArrow("down")} label="Down">
            ↓
          </Key>
          <Key onPress={() => pressArrow("left")} label="Left">
            ←
          </Key>
          <Key onPress={() => pressArrow("right")} label="Right">
            →
          </Key>
          {["|", "~", "/", "-"].map((key) => (
            <Key key={key} onPress={() => press(key)}>
              {key}
            </Key>
          ))}
          <Key onPress={() => void paste()}>Paste</Key>
        </div>
      )}
    </div>
  );
}

function openLink(uri: string) {
  const link = safeLink(uri);
  if (link) window.open(link, "_blank", "noopener,noreferrer");
}

function Banner({ children, action, delayed }: { children: ReactNode; action?: ReactNode; delayed?: boolean }) {
  return (
    <div
      role="status"
      className={`flex min-h-11 flex-wrap items-center gap-2 border-b border-line bg-panel px-3 py-1.5 text-sm md:min-h-9 ${delayed ? "appear-late" : ""}`}
    >
      <span className="min-w-0 flex-1">{children}</span>
      {action}
    </div>
  );
}

interface KeyProps {
  children: ReactNode;
  onPress: () => void;
  pressed?: boolean;
  label?: string;
}

function Key({ children, onPress, pressed, label }: KeyProps) {
  return (
    <button
      type="button"
      aria-label={label}
      aria-pressed={pressed}
      // Keeps the terminal focused, and with it the on-screen keyboard.
      onPointerDown={(event) => event.preventDefault()}
      onClick={onPress}
      className={`h-11 min-w-11 shrink-0 rounded-md border px-2 font-mono text-sm ${pressed ? "border-accent bg-accent text-accent-ink" : "border-line bg-page"}`}
    >
      {children}
    </button>
  );
}
