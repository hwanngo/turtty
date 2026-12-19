import type { Machine } from "../api";
import type { MachineView } from "../directory";
import type { SessionInfo } from "../protocol";
import { go, machineLink } from "../route";
import { paletteKeys } from "./Palette";
import { Button, Icon, IconButton, Problem, StatusDot } from "./kit";

interface Props {
  machines: Machine[];
  views: ReadonlyMap<string, MachineView>;
  current: string;
  problem: string | null;
  onAdd: () => void;
  onSearch: () => void;
  onCreate: (machine: Machine) => void;
  onEnd: (machine: Machine, session: SessionInfo) => void;
}

export function Sidebar({ machines, views, current, problem, onAdd, onSearch, onCreate, onEnd }: Props) {
  return (
    <nav aria-label="Machines" className="flex h-full flex-col">
      <div className="flex h-14 shrink-0 items-center gap-1 pr-2 pl-3 md:h-12">
        <a href="#/" className="flex min-h-9 min-w-0 flex-1 items-center gap-2.5 rounded-lg px-1.5 font-semibold">
          <img src="/icon.svg" alt="" className="size-6" />
          <span className="truncate">tmux-browser</span>
        </a>
        <IconButton label="Settings" icon="settings" onClick={() => go("#/settings")} />
      </div>
      <div className="px-3 pb-2">
        <button
          type="button"
          onClick={onSearch}
          className="flex min-h-11 w-full items-center gap-2 rounded-lg border border-line bg-panel px-2.5 text-sm text-soft transition-colors hover:border-field hover:text-ink md:min-h-9"
        >
          <Icon name="search" className="size-4" />
          <span className="flex-1 text-left">Go to…</span>
          <kbd className="font-sans text-xs pointer-coarse:hidden">{paletteKeys}</kbd>
        </button>
      </div>
      <div className="grid min-h-0 flex-1 content-start gap-5 overflow-y-auto px-3 pt-2 pb-4">
        <Problem>{problem}</Problem>
        {machines.map((machine) => (
          <MachineSection
            key={machine.id}
            machine={machine}
            view={views.get(machine.id)}
            current={current}
            onCreate={onCreate}
            onEnd={onEnd}
          />
        ))}
        <Button variant="plain" className="justify-start px-2!" onClick={onAdd}>
          <Icon name="plus" className="size-4" /> Add a machine
        </Button>
      </div>
    </nav>
  );
}

interface SectionProps extends Pick<Props, "current" | "onCreate" | "onEnd"> {
  machine: Machine;
  view: MachineView | undefined;
}

const item =
  "flex min-h-11 min-w-0 flex-1 items-center gap-2.5 rounded-lg px-2 text-sm transition-colors hover:bg-hover aria-[current=page]:bg-hover aria-[current=page]:text-ink md:min-h-8.5";

function MachineSection({ machine, view, current, onCreate, onEnd }: SectionProps) {
  const online = view?.connected ? view.online : machine.online;
  const operator = view?.role === "operator";
  const link = machineLink(machine.id);
  return (
    <section aria-label={machine.name}>
      <div className="flex items-center">
        <a href={link} className={item} aria-current={current === link ? "page" : undefined}>
          <span className="grid size-4 place-items-center">
            <StatusDot online={online} />
          </span>
          <span className="truncate font-semibold">{machine.name}</span>
          {machine.role !== "owner" && <span className="truncate text-soft">{machine.owner}</span>}
        </a>
        {online && operator && view.presets.length > 0 && (
          <IconButton label={`New session on ${machine.name}`} icon="plus" onClick={() => onCreate(machine)} />
        )}
      </div>
      {online ? (
        <ul className="mt-0.5 grid gap-0.5">
          {view?.sessions?.map((session) => {
            const target = machineLink(machine.id, session.id);
            return (
              <li key={session.id} className="group relative flex items-center">
                <a
                  href={target}
                  className={`${item} text-soft hover:text-ink aria-[current=page]:font-medium ${operator ? "pr-11" : ""}`}
                  aria-current={current === target ? "page" : undefined}
                >
                  <Icon name="terminal" className="size-4" />
                  <span className="truncate">{session.name}</span>
                  {session.backend !== "tmux" && <span className="text-xs">{session.backend}</span>}
                </a>
                {operator && (
                  <IconButton
                    label={`End ${session.name}`}
                    icon="close"
                    className="absolute! right-0 md:min-h-8.5! md:opacity-0 md:group-hover:opacity-100 md:focus-visible:opacity-100"
                    onClick={() => onEnd(machine, session)}
                  />
                )}
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="py-1 pl-8.5 text-sm text-soft">Offline</p>
      )}
      {online && view?.sessions?.length === 0 && <p className="py-1 pl-8.5 text-sm text-soft">No sessions</p>}
      {online && view?.problem && (
        <div className="pl-8.5">
          <Problem>{view.problem}</Problem>
        </div>
      )}
    </section>
  );
}
