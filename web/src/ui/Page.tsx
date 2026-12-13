import type { ReactNode } from "react";
import { IconButton } from "./kit";
import { go } from "../route";

export function Page({ title, children }: { title: ReactNode; children: ReactNode }) {
  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto grid max-w-2xl gap-8 px-4 py-4 pb-12 md:px-8 md:py-8">
        <header className="flex min-w-0 items-center gap-1">
          <IconButton label="Back" icon="back" className="-ml-2 md:hidden" onClick={() => go("#/")} />
          <h1 className="min-w-0 flex-1 truncate text-xl font-semibold">{title}</h1>
        </header>
        {children}
      </div>
    </div>
  );
}

export function Section({ title, action, children }: { title: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="grid gap-3">
      <div className="flex min-h-11 items-center justify-between gap-3 border-b border-line pb-2">
        <h2 className="font-semibold">{title}</h2>
        {action}
      </div>
      {children}
    </section>
  );
}

export function Row({ children }: { children: ReactNode }) {
  return <li className="flex min-h-11 flex-wrap items-center gap-x-3 gap-y-1 py-1.5 text-sm">{children}</li>;
}
