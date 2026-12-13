import {
  type ButtonHTMLAttributes,
  type InputHTMLAttributes,
  type ReactNode,
  type SelectHTMLAttributes,
  useEffect,
  useId,
  useRef,
  useState,
} from "react";
import { messageOf } from "../api";

const icons = {
  plus: "M12 5v14M5 12h14",
  close: "M6 6l12 12M18 6 6 18",
  back: "M15 5l-7 7 7 7",
  machine: "M4 5h16v11H4zM9 20h6M12 16v4",
  settings: "M4 7h10M18 7h2M4 17h2M10 17h10M14 7a2 2 0 1 0 4 0 2 2 0 1 0-4 0M6 17a2 2 0 1 0 4 0 2 2 0 1 0-4 0",
  copy: "M9 9h11v11H9zM5 15H4V4h11v1",
  check: "M5 12.5 10 17 19 7",
  terminal: "m5 7 5 5-5 5M12 17h7",
  share: "M9 11a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM3 19c0-3 2.7-5 6-5s6 2 6 5M18 8v6M15 11h6",
  trash: "M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13",
} as const;

export function Icon({ name, className = "size-5" }: { name: keyof typeof icons; className?: string }) {
  return (
    <svg
      viewBox="0 0 24 24"
      className={`${className} shrink-0`}
      fill="none"
      stroke="currentColor"
      strokeWidth="1.75"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={icons[name]} />
    </svg>
  );
}

const variants = {
  primary: "bg-accent text-accent-ink hover:opacity-90 font-medium",
  secondary: "border border-line bg-panel hover:bg-hover",
  danger: "border border-danger text-danger hover:bg-hover",
  plain: "text-soft hover:bg-hover hover:text-ink",
};

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: keyof typeof variants;
}

export function Button({ variant = "secondary", className = "", type = "button", ...rest }: ButtonProps) {
  return (
    <button
      type={type}
      className={`inline-flex min-h-11 items-center justify-center gap-2 rounded-md px-4 text-sm transition-colors disabled:opacity-50 md:min-h-9 md:px-3 ${variants[variant]} ${className}`}
      {...rest}
    />
  );
}

/** Icon-only button; the label is read out and shown as a tooltip. */
export function IconButton({ label, icon, className = "", ...rest }: ButtonProps & { label: string; icon: keyof typeof icons }) {
  return (
    <Button variant="plain" aria-label={label} title={label} className={`w-11 px-0! md:w-9 ${className}`} {...rest}>
      <Icon name={icon} />
    </Button>
  );
}

const fieldStyle =
  "min-h-11 w-full rounded-md border border-field bg-panel px-3 text-base text-ink md:min-h-9 md:text-sm";

export function Field({ label, hint, ...rest }: InputHTMLAttributes<HTMLInputElement> & { label: string; hint?: string }) {
  const id = useId();
  return (
    <div className="grid gap-1.5">
      <label htmlFor={id} className="text-sm font-medium">
        {label}
      </label>
      <input id={id} aria-describedby={hint ? `${id}-hint` : undefined} className={fieldStyle} {...rest} />
      {hint && (
        <p id={`${id}-hint`} className="text-sm text-soft">
          {hint}
        </p>
      )}
    </div>
  );
}

export function Select({ label, children, ...rest }: SelectHTMLAttributes<HTMLSelectElement> & { label: string }) {
  const id = useId();
  return (
    <div className="grid gap-1.5">
      <label htmlFor={id} className="text-sm font-medium">
        {label}
      </label>
      <select id={id} className={fieldStyle} {...rest}>
        {children}
      </select>
    </div>
  );
}

export function Problem({ children }: { children: ReactNode }) {
  if (!children) return null;
  return (
    <p role="alert" className="text-sm text-danger">
      {children}
    </p>
  );
}

/** Runs one action at a time and keeps its error for display. */
export function useAction() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
      return true;
    } catch (failure) {
      setError(messageOf(failure));
      return false;
    } finally {
      setBusy(false);
    }
  };
  return { busy, error, run };
}

export function Dialog({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  const id = useId();
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);
  return (
    <dialog
      ref={ref}
      aria-labelledby={id}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      className="max-h-[90dvh] w-[calc(100%-2rem)] max-w-lg overflow-y-auto rounded-lg border border-line bg-panel text-ink"
    >
      <div className="flex items-center justify-between gap-2 py-2 pr-2 pl-5">
        <h2 id={id} className="truncate font-semibold">
          {title}
        </h2>
        <IconButton label="Close" icon="close" onClick={onClose} />
      </div>
      <div className="grid gap-4 px-5 pb-5">{children}</div>
    </dialog>
  );
}

interface ConfirmProps {
  title: string;
  action: string;
  run: () => Promise<unknown>;
  onClose: () => void;
  children: ReactNode;
}

export function Confirm({ title, action, run, onClose, children }: ConfirmProps) {
  const { busy, error, run: start } = useAction();
  return (
    <Dialog title={title} onClose={onClose}>
      <div className="text-sm">{children}</div>
      <Problem>{error}</Problem>
      <div className="flex justify-end gap-2">
        <Button onClick={onClose}>Cancel</Button>
        <Button
          variant="danger"
          disabled={busy}
          onClick={async () => {
            if (await start(run)) onClose();
          }}
        >
          {action}
        </Button>
      </div>
    </Dialog>
  );
}

export function CopyText({ label, text }: { label: string; text: string }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    await navigator.clipboard.writeText(text);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };
  return (
    <div className="flex items-center gap-1 rounded-md border border-line bg-page py-1 pr-1 pl-3">
      <code className="min-w-0 flex-1 overflow-x-auto py-1 text-sm whitespace-nowrap select-all">{text}</code>
      <IconButton
        label={copied ? "Copied" : label}
        icon={copied ? "check" : "copy"}
        onClick={() => void copy().catch(() => undefined)}
      />
    </div>
  );
}

const relative = new Intl.RelativeTimeFormat("en", { numeric: "auto" });

/** `at` is in seconds. */
export function When({ at }: { at: number }) {
  const [now] = useState(() => Date.now() / 1000);
  const seconds = at - now;
  const units: [Intl.RelativeTimeFormatUnit, number][] = [
    ["day", 86_400],
    ["hour", 3_600],
    ["minute", 60],
  ];
  const unit = units.find(([, length]) => Math.abs(seconds) >= length);
  const text = unit ? relative.format(Math.round(seconds / unit[1]), unit[0]) : "just now";
  return <time title={new Date(at * 1000).toLocaleString()}>{text}</time>;
}

export function StatusDot({ online }: { online: boolean }) {
  return (
    <span
      className={`size-2 shrink-0 rounded-full ${online ? "bg-accent" : "border border-field"}`}
      role="img"
      aria-label={online ? "Online" : "Offline"}
    />
  );
}
