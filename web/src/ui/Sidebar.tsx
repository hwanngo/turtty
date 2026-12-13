import { useState } from "react";
import type { Machine } from "../api";
import type { Directory, MachineView } from "../directory";
import type { SessionInfo } from "../protocol";
import { go, machineLink } from "../route";
import { NewSession } from "./Dialogs";
import { Button, Confirm, Icon, IconButton, Problem, StatusDot } from "./kit";

interface Props {
  machines: Machine[];
  views: ReadonlyMap<string, MachineView>;
  directory: Directory | null;
  current: string;
  problem: string | null;
  onAdd: () => void;
}

export function Sidebar({ machines, views, directory, current, problem, onAdd }: Props) {
  return (
    <nav aria-label="Machines" className="flex h-full flex-col">
      <div className="flex items-center gap-2 border-b border-line py-1.5 pr-1.5 pl-4">
        <img src="/icon.svg" alt="" className="size-6" />
        <span className="flex-1 font-semibold">tmux-browser</span>
        <IconButton label="Settings" icon="settings" onClick={() => go("#/settings")} />
      </div>
      <div className="grid min-h-0 flex-1 content-start gap-3 overflow-y-auto p-2">
        <Problem>{problem}</Problem>
        {machines.map((machine) => (
          <MachineSection
            key={machine.id}
            machine={machine}
            view={views.get(machine.id)}
            directory={directory}
            current={current}
          />
        ))}
        <Button variant="plain" className="justify-start px-2!" onClick={onAdd}>
          <Icon name="plus" className="size-4" /> Add a machine
        </Button>
      </div>
    </nav>
  );
}

interface SectionProps {
  machine: Machine;
  view: MachineView | undefined;
  directory: Directory | null;
  current: string;
}

const item =
  "flex min-h-11 min-w-0 flex-1 items-center gap-2.5 rounded-md px-2 text-sm hover:bg-hover aria-[current=page]:bg-hover aria-[current=page]:font-medium md:min-h-9";

function MachineSection({ machine, view, directory, current }: SectionProps) {
  const [creating, setCreating] = useState(false);
  const [closing, setClosing] = useState<SessionInfo | null>(null);
  const online = view?.connected ? view.online : machine.online;
  const operator = view?.role === "operator";
  const link = machineLink(machine.id);
  return (
    <section aria-label={machine.name}>
      <div className="flex items-center">
        <a href={link} className={item} aria-current={current === link ? "page" : undefined}>
          <StatusDot online={online} />
          <span className="truncate font-medium">{machine.name}</span>
          {machine.role !== "owner" && <span className="truncate text-soft">{machine.owner}</span>}
        </a>
        {online && operator && view.presets.length > 0 && (
          <IconButton label={`New session on ${machine.name}`} icon="plus" onClick={() => setCreating(true)} />
        )}
      </div>
      {online ? (
        <ul>
          {view?.sessions?.map((session) => {
            const target = machineLink(machine.id, session.id);
            return (
              <li key={session.id} className="group flex items-center">
                <a href={target} className={`${item} pl-4`} aria-current={current === target ? "page" : undefined}>
                  <Icon name="terminal" className="size-4 text-soft" />
                  <span className="truncate">{session.name}</span>
                  {session.backend !== "tmux" && <span className="text-soft">{session.backend}</span>}
                </a>
                {operator && (
                  <IconButton
                    label={`End ${session.name}`}
                    icon="close"
                    className="md:opacity-0 md:group-hover:opacity-100 md:focus-visible:opacity-100"
                    onClick={() => setClosing(session)}
                  />
                )}
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="px-2 pb-1 pl-6.5 text-sm text-soft">Offline</p>
      )}
      {online && view?.sessions?.length === 0 && (
        <p className="px-2 pb-1 pl-6.5 text-sm text-soft">No sessions</p>
      )}
      {online && view?.problem && (
        <div className="px-2 pl-6.5">
          <Problem>{view.problem}</Problem>
        </div>
      )}
      {creating && view && directory && (
        <NewSession
          machine={machine}
          view={view}
          directory={directory}
          onClose={() => setCreating(false)}
          onCreated={(session) => {
            setCreating(false);
            go(machineLink(machine.id, session.id));
          }}
        />
      )}
      {closing && directory && (
        <Confirm
          title={`End ${closing.name}?`}
          action="End session"
          run={() => directory.close(machine.id, closing.id)}
          onClose={() => setClosing(null)}
        >
          This stops every program running in it on {machine.name}, for everyone.
        </Confirm>
      )}
    </section>
  );
}
