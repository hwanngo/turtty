import type { ReactNode } from "react";
import { useT } from "../i18n";
import { go } from "../route";
import { IconButton } from "./kit";

interface PageProps {
  title: ReactNode;
  detail?: ReactNode;
  action?: ReactNode;
  wide?: boolean;
  children: ReactNode;
}

export function Page({ title, detail, action, wide, children }: PageProps) {
  const t = useT();
  return (
    <div className="h-full overflow-y-auto">
      <div
        className={`mx-auto grid grid-cols-1 gap-10 px-4 pt-4 pb-16 wide:px-10 wide:pt-10 ${wide ? "max-w-5xl" : "max-w-3xl"}`}
      >
        <header className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-3">
          <IconButton label={t.back} icon="back" className="-mr-2 -ml-2 wide:hidden" onClick={() => go("#/")} />
          <div className="min-w-0 flex-1">
            <h1 className="truncate text-2xl font-semibold tracking-tight">{title}</h1>
            {detail && <div className="mt-1 text-sm text-soft">{detail}</div>}
          </div>
          {action}
        </header>
        {children}
      </div>
    </div>
  );
}

interface SectionProps {
  title: string;
  detail?: ReactNode;
  action?: ReactNode;
  children: ReactNode;
}

export function Section({ title, detail, action, children }: SectionProps) {
  return (
    <section className="grid grid-cols-1 gap-4">
      <div className="flex min-h-9 items-end justify-between gap-4">
        <div>
          <h2 className="text-base font-semibold">{title}</h2>
          {detail && <p className="mt-0.5 text-sm text-pretty text-soft">{detail}</p>}
        </div>
        {action && <div className="shrink-0">{action}</div>}
      </div>
      {children}
    </section>
  );
}

/** Rows that belong together. */
export function List({ children }: { children: ReactNode }) {
  return (
    <ul className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-raised empty:hidden">
      {children}
    </ul>
  );
}

export function Row({ children }: { children: ReactNode }) {
  return <li className="flex min-h-14 flex-wrap items-center gap-x-3 gap-y-1 px-4 py-2.5 text-sm">{children}</li>;
}
