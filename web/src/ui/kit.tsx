import {
  type ButtonHTMLAttributes,
  type InputHTMLAttributes,
  type ReactNode,
  type RefObject,
  type TextareaHTMLAttributes,
  useEffect,
  useId,
  useRef,
  useState,
} from "react";
import { messageOf } from "../api";
import { useLocale, useT } from "../i18n";

export type IconName = keyof typeof icons;

const icons = {
  plus: "M12 5v14M5 12h14",
  close: "M6 6l12 12M18 6 6 18",
  back: "M15 5l-7 7 7 7",
  down: "m7 10 5 5 5-5",
  up: "m7 14 5-5 5 5",
  windows: "M4 7h13v12H4zM4 11h13M8 4h12v11",
  attach: "m19 11-7.5 7.5a4.5 4.5 0 0 1-6.4-6.4l8-8a3 3 0 0 1 4.3 4.3l-7.9 7.9a1.5 1.5 0 0 1-2.1-2.1L14.5 7",
  bolt: "M13 3 5 14h6l-1 7 8-11h-6z",
  edit: "M4 20h4L19 9l-4-4L4 16zM13 7l4 4",
  machine: "M4 5h16v11H4zM9 20h6M12 16v4",
  settings: "M4 7h10M18 7h2M4 17h2M10 17h10M14 7a2 2 0 1 0 4 0 2 2 0 1 0-4 0M6 17a2 2 0 1 0 4 0 2 2 0 1 0-4 0",
  copy: "M9 9h11v11H9zM5 15H4V4h11v1",
  check: "M5 12.5 10 17 19 7",
  terminal: "m5 7 5 5-5 5M12 17h7",
  share: "M9 11a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM3 19c0-3 2.7-5 6-5s6 2 6 5M18 8v6M15 11h6",
  trash: "M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13",
  search: "M5 11a6 6 0 1 0 12 0 6 6 0 1 0-12 0M15.5 15.5 20 20",
  sidebar: "M4 5h16v14H4zM9.5 5v14",
  key: "M3.5 16a4.5 4.5 0 1 0 9 0 4.5 4.5 0 1 0-9 0M11.2 12.8 20 4M15 9l3 3M18 6l2.5 2.5",
  history: "M4 12a8 8 0 1 0 2.5-5.8L4 8.5M4 4v4.5h4.5M12 8v4.5l3 1.5",
  link: "M10 14a4 4 0 0 0 5.7 0l3-3A4 4 0 0 0 13 5.3l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3A4 4 0 0 0 11 18.7l1-1",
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
  primary: "bg-accent text-accent-ink hover:bg-accent/90 font-semibold",
  secondary: "border border-line bg-raised font-medium hover:border-field",
  danger: "font-medium text-danger hover:bg-danger/10",
  plain: "text-soft hover:bg-hover hover:text-ink",
};

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: keyof typeof variants;
}

export function Button({ variant = "secondary", className = "", type = "button", ...rest }: ButtonProps) {
  return (
    <button
      type={type}
      className={`inline-flex min-h-11 items-center justify-center gap-2 rounded-lg px-4 text-sm transition-colors disabled:opacity-50 mouse:min-h-9 mouse:px-3 ${variants[variant]} ${className}`}
      {...rest}
    />
  );
}

/** Icon-only button; the label is read out and shown as a tooltip. */
export function IconButton({ label, icon, className = "", ...rest }: ButtonProps & { label: string; icon: keyof typeof icons }) {
  return (
    <Button variant="plain" aria-label={label} title={label} className={`w-11 shrink-0 px-0! mouse:w-9 ${className}`} {...rest}>
      <Icon name={icon} />
    </Button>
  );
}

const fieldStyle =
  "min-h-11 w-full rounded-lg border border-field bg-raised px-3 text-base text-ink mouse:min-h-9 mouse:text-sm";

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

export function TextArea({ label, ...rest }: TextareaHTMLAttributes<HTMLTextAreaElement> & { label: string }) {
  const id = useId();
  return (
    <div className="grid gap-1.5">
      <label htmlFor={id} className="text-sm font-medium">
        {label}
      </label>
      <textarea id={id} className={`${fieldStyle} resize-y py-2 font-mono!`} {...rest} />
    </div>
  );
}

interface CheckboxProps {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}

export function Checkbox({ label, checked, onChange }: CheckboxProps) {
  return (
    <label className="flex min-h-11 cursor-pointer items-center gap-3 text-sm mouse:min-h-8">
      <input
        type="checkbox"
        className="size-4 shrink-0 accent-accent"
        checked={checked}
        onChange={(event) => onChange(event.target.checked)}
      />
      {label}
    </label>
  );
}

interface SelectProps<T> {
  label: string;
  value: T;
  options: { value: T; name: string; lang?: string }[];
  onChange: (value: T) => void;
}

/** One of many options. */
export function Select<T extends string>({ label, value, options, onChange }: SelectProps<T>) {
  const id = useId();
  return (
    <div className="grid content-start gap-1.5">
      <label htmlFor={id} className="text-sm font-medium">
        {label}
      </label>
      <div className="relative">
        <select
          id={id}
          className={`${fieldStyle} cursor-pointer appearance-none pr-10`}
          value={value}
          onChange={(event) => onChange(event.target.value as T)}
        >
          {options.map((option) => (
            <option key={option.value} value={option.value} lang={option.lang}>
              {option.name}
            </option>
          ))}
        </select>
        <span className="pointer-events-none absolute inset-y-0 right-2.5 grid place-items-center text-soft">
          <Icon name="down" />
        </span>
      </div>
    </div>
  );
}

interface ChoiceProps<T> {
  label: string;
  value: T;
  options: { value: T; name: string; detail?: string }[];
  onChange: (value: T) => void;
  /** Side by side, for a few short names. */
  compact?: boolean;
}

/** One of a few options, all visible at once. */
export function Choice<T extends string | number>({ label, value, options, onChange, compact }: ChoiceProps<T>) {
  const group = useId();
  return (
    <fieldset>
      <legend className="mb-1.5 text-sm font-medium">{label}</legend>
      <div className={compact ? "inline-flex max-w-full gap-1 overflow-x-auto rounded-lg bg-page p-1" : "grid gap-2"}>
        {options.map((option) => (
          <label
            key={option.value}
            className={`cursor-pointer text-sm outline-offset-2 outline-accent transition-colors has-focus-visible:outline-2 ${
              compact
                ? "grid min-h-10 min-w-11 place-items-center rounded-md px-3 text-soft hover:text-ink has-checked:bg-raised has-checked:font-medium has-checked:text-ink has-checked:shadow-sm mouse:min-h-8"
                : "flex min-h-11 items-center gap-3 rounded-lg border border-line bg-raised px-3 py-2 hover:border-field has-checked:border-accent has-checked:bg-accent/8"
            }`}
          >
            <input
              type="radio"
              name={group}
              className={compact ? "sr-only" : "size-4 shrink-0 accent-accent outline-none"}
              checked={option.value === value}
              onChange={() => onChange(option.value)}
            />
            <span>
              <span className={compact ? "" : "font-medium"}>{option.name}</span>
              {option.detail && <span className="block text-soft">{option.detail}</span>}
            </span>
          </label>
        ))}
      </div>
    </fieldset>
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

/** Opens a dialog while it is shown, at its `data-first` field. Afterwards, typing goes where it went before. */
export function useModal(ref: RefObject<HTMLDialogElement | null>) {
  useEffect(() => {
    const before = document.activeElement;
    const dialog = ref.current;
    dialog?.showModal();
    // It would start at the first button. On a phone, a field would open the keyboard at once.
    if (!matchMedia("(pointer: coarse)").matches) dialog?.querySelector<HTMLElement>("[data-first]")?.focus();
    return () => {
      dialog?.close();
      // The browser cannot do this for a dialog that has left the page already.
      if (before instanceof HTMLElement && before.isConnected) before.focus();
    };
  }, [ref]);
}

interface DialogProps {
  title: string;
  onClose: () => void;
  children: ReactNode;
  /** As large as the screen allows, for things to read. */
  large?: boolean;
}

export function Dialog({ title, onClose, children, large }: DialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const id = useId();
  const t = useT();
  useModal(ref);
  return (
    <dialog
      ref={ref}
      aria-labelledby={id}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      className={`w-full max-w-none rounded-t-2xl border border-line bg-panel pb-[env(safe-area-inset-bottom)] text-ink shadow-2xl wide:rounded-2xl ${
        large
          ? "h-[calc(var(--visible-height,100dvh)-1.5rem)] max-h-none flex-col overflow-hidden open:flex wide:max-w-5xl"
          : "max-h-[90dvh] overflow-y-auto wide:max-w-md"
      }`}
    >
      <div className="flex items-center justify-between gap-2 pt-3 pr-3 pb-2 pl-5">
        <h2 id={id} className="min-w-0 text-lg font-semibold wrap-anywhere">
          {title}
        </h2>
        <IconButton label={t.close} icon="close" onClick={onClose} />
      </div>
      <div className={`gap-4 px-5 pb-5 ${large ? "flex min-h-0 flex-1 flex-col" : "grid grid-cols-1"}`}>{children}</div>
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
  const t = useT();
  return (
    <Dialog title={title} onClose={onClose}>
      <div className="text-sm">{children}</div>
      <Problem>{error}</Problem>
      <div className="flex justify-end gap-2">
        <Button onClick={onClose}>{t.cancel}</Button>
        <Button
          className="bg-danger! text-panel! hover:opacity-90"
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
  const t = useT();
  const copy = async () => {
    await navigator.clipboard.writeText(text);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };
  return (
    <div className="flex items-center gap-1 rounded-lg border border-line bg-page py-1 pr-1 pl-3">
      <code className="min-w-0 flex-1 overflow-x-auto py-1 text-sm whitespace-nowrap select-all">{text}</code>
      <IconButton
        label={copied ? t.copied : label}
        icon={copied ? "check" : "copy"}
        onClick={() => void copy().catch(() => undefined)}
      />
    </div>
  );
}

/** `at` is in seconds. `past` hides that a machine's clock is ahead of this one. */
export function When({ at, past = false }: { at: number; past?: boolean }) {
  const [now, setNow] = useState(() => Date.now() / 1000);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now() / 1000), 30_000);
    return () => clearInterval(timer);
  }, []);
  const locale = useLocale();
  const t = useT();
  const seconds = past ? Math.min(at - now, 0) : at - now;
  const units: [Intl.RelativeTimeFormatUnit, number][] = [
    ["day", 86_400],
    ["hour", 3_600],
    ["minute", 60],
  ];
  const unit = units.find(([, length]) => Math.abs(seconds) >= length);
  const text = unit
    ? new Intl.RelativeTimeFormat(locale, { numeric: "auto" }).format(Math.round(seconds / unit[1]), unit[0])
    : t.justNow;
  return <time title={new Date(at * 1000).toLocaleString(locale)}>{text}</time>;
}

export function BellDot() {
  const t = useT();
  return <span className="size-2 shrink-0 rounded-full bg-warn" role="img" aria-label={t.bell} />;
}

export function StatusDot({ online }: { online: boolean }) {
  const t = useT();
  return (
    <span
      className={`size-2 shrink-0 rounded-full ${online ? "bg-accent ring-3 ring-accent/20" : "border border-field"}`}
      role="img"
      aria-label={online ? t.online : t.offline}
    />
  );
}

export function Avatar({ name }: { name: string }) {
  return (
    <span
      aria-hidden="true"
      className="grid size-9 shrink-0 place-items-center rounded-full bg-accent/12 text-sm font-semibold text-accent uppercase"
    >
      {[...name.trim()][0]}
    </span>
  );
}

/** A quiet square behind the icon that starts a row or card. */
export function Badge({ icon }: { icon: IconName }) {
  return (
    <span className="grid size-9 shrink-0 place-items-center rounded-lg bg-page text-soft">
      <Icon name={icon} className="size-4.5" />
    </span>
  );
}
