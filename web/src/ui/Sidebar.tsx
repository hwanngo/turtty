import type { Machine } from "../api";
import type { MachineView } from "../directory";
import { useT } from "../i18n";
import type { SessionInfo } from "../protocol";
import { go, machineLink } from "../route";
import { paletteKeys } from "./Palette";
import { Button, BellDot, Icon, IconButton, Problem, StatusDot } from "./kit";

interface Props {
  machines: Machine[];
  views: ReadonlyMap<string, MachineView>;
  current: string;
  /** Links of open tabs whose terminal rang. */
  ringing: ReadonlySet<string>;
  problem: string | null;
  onAdd: () => void;
  onSearch: () => void;
  onCreate: (machine: Machine) => void;
  onEnd: (machine: Machine, session: SessionInfo) => void;
  onRename: (machine: Machine, session: SessionInfo) => void;
}

export function Sidebar(props: Props) {
  const { machines, views, current, ringing, problem, onAdd, onSearch, onCreate, onEnd, onRename } = props;
  const t = useT();
  return (
    <nav aria-label={t.machines} className="flex h-full flex-col">
      <div className="flex h-14 shrink-0 items-center gap-1 pr-2 pl-3 wide:h-12">
        <a href="#/" className="flex min-h-11 min-w-0 flex-1 items-center gap-2.5 rounded-lg px-1.5 font-semibold mouse:min-h-9">
          <img src="/icon.svg" alt="" className="size-6" />
          <span className="truncate">turtty</span>
        </a>
        <IconButton label={t.settings} icon="settings" onClick={() => go("#/settings")} />
      </div>
      <div className="px-3 pb-2">
        <button
          type="button"
          onClick={onSearch}
          className="flex min-h-11 w-full items-center gap-2 rounded-lg border border-line bg-panel px-2.5 text-sm text-soft transition-colors hover:border-field hover:text-ink mouse:min-h-9"
        >
          <Icon name="search" className="size-4" />
          <span className="flex-1 text-left">{t.goTo}</span>
          <kbd className="hidden font-sans text-xs mouse:block">{paletteKeys}</kbd>
        </button>
      </div>
      <div className="grid min-h-0 flex-1 grid-cols-1 content-start gap-5 overflow-y-auto px-3 pt-2 pb-4">
        <Problem>{problem}</Problem>
        {machines.map((machine) => (
          <MachineSection
            key={machine.id}
            machine={machine}
            view={views.get(machine.id)}
            current={current}
            ringing={ringing}
            onCreate={onCreate}
            onEnd={onEnd}
            onRename={onRename}
          />
        ))}
        <Button variant="plain" className="justify-start px-2!" onClick={onAdd}>
          <Icon name="plus" className="size-4" /> {t.addMachine}
        </Button>
      </div>
    </nav>
  );
}

interface SectionProps extends Pick<Props, "current" | "ringing" | "onCreate" | "onEnd" | "onRename"> {
  machine: Machine;
  view: MachineView | undefined;
}

const item =
  "flex min-h-11 min-w-0 flex-1 items-center gap-2.5 rounded-lg px-2 text-sm transition-colors hover:bg-hover aria-[current=page]:bg-hover aria-[current=page]:text-ink mouse:min-h-8.5";

function MachineSection({ machine, view, current, ringing, onCreate, onEnd, onRename }: SectionProps) {
  const t = useT();
  const online = view?.connected ? view.online : machine.online;
  const operator = view?.role === "operator";
  const link = machineLink(machine.id);
  return (
    <section aria-label={machine.name} className="min-w-0">
      <div className="flex items-center">
        <a href={link} className={item} aria-current={current === link ? "page" : undefined}>
          <span className="grid size-4 place-items-center">
            <StatusDot online={online} />
          </span>
          <span className="truncate font-semibold">{machine.name}</span>
          {machine.role !== "owner" && <span className="truncate text-soft">{machine.owner}</span>}
        </a>
        {online && operator && view.presets.length > 0 && (
          <IconButton label={t.newSessionOn(machine.name)} icon="plus" onClick={() => onCreate(machine)} />
        )}
      </div>
      {online ? (
        <ul className="mt-0.5 grid grid-cols-1 gap-0.5">
          {view?.sessions?.map((session) => {
            const target = machineLink(machine.id, session.id);
            const renames = operator && view.features !== null && session.backend === "tmux";
            const action =
              "absolute! mouse:min-h-8.5! mouse:opacity-0 mouse:group-hover:opacity-100 mouse:focus-visible:opacity-100";
            return (
              <li key={session.id} className="group relative flex items-center">
                <a
                  href={target}
                  title={session.name}
                  className={`${item} text-soft hover:text-ink aria-[current=page]:font-medium ${renames ? "pr-22 mouse:pr-2 mouse:group-hover:pr-19" : operator ? "pr-11" : ""}`}
                  aria-current={current === target ? "page" : undefined}
                >
                  <Icon name="terminal" className="size-4" />
                  <span className="truncate">{session.name}</span>
                  {session.backend !== "tmux" && <span className="text-xs">{session.backend}</span>}
                  {(session.bell || ringing.has(target)) && <BellDot />}
                  {session.command && (
                    <span className="ml-auto max-w-2/5 shrink-0 truncate text-xs">{session.command}</span>
                  )}
                </a>
                {renames && (
                  <IconButton
                    label={t.renameOne(session.name)}
                    icon="edit"
                    className={`${action} right-11 mouse:right-9`}
                    onClick={() => onRename(machine, session)}
                  />
                )}
                {operator && (
                  <IconButton
                    label={t.endSession(session.name)}
                    icon="close"
                    className={`${action} right-0`}
                    onClick={() => onEnd(machine, session)}
                  />
                )}
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="py-1 pl-8.5 text-sm text-soft">{t.offline}</p>
      )}
      {online && view?.sessions?.length === 0 && <p className="py-1 pl-8.5 text-sm text-soft">{t.noSessions}</p>}
      {online && view?.problem && (
        <div className="pl-8.5">
          <Problem>{view.problem}</Problem>
        </div>
      )}
    </section>
  );
}
