import type { Machine } from "../api";
import type { MachineView } from "../directory";
import { useT } from "../i18n";
import { machineLink } from "../route";
import { Page } from "./Page";
import { BellDot, Button, Icon, Problem, StatusDot, When } from "./kit";

interface Props {
  machines: Machine[];
  views: ReadonlyMap<string, MachineView>;
  /** Links of open tabs whose terminal rang. */
  ringing: ReadonlySet<string>;
  onAdd: () => void;
  onCreate: (machine: Machine) => void;
}

/** The start page on larger screens. Phones start with the list of machines itself. */
export function Overview({ machines, views, ringing, onAdd, onCreate }: Props) {
  const t = useT();
  if (machines.length === 0) return <Welcome onAdd={onAdd} />;
  const running = [...views.values()].reduce((sum, view) => sum + (view.online ? (view.sessions?.length ?? 0) : 0), 0);
  return (
    <Page title={t.sessions} detail={t.running(running)} wide>
      {machines.map((machine) => (
        <MachineGroup key={machine.id} machine={machine} view={views.get(machine.id)} ringing={ringing} onCreate={onCreate} />
      ))}
    </Page>
  );
}

const card = "flex min-h-24 rounded-xl border p-4 text-left transition-colors";

interface GroupProps extends Pick<Props, "ringing" | "onCreate"> {
  machine: Machine;
  view: MachineView | undefined;
}

function MachineGroup({ machine, view, ringing, onCreate }: GroupProps) {
  const t = useT();
  const online = view?.connected ? view.online : machine.online;
  const sessions = view?.sessions;
  return (
    <section className="grid grid-cols-1 gap-3">
      <h2 className="flex min-w-0 items-center gap-2.5 text-sm">
        <StatusDot online={online} />
        <a href={machineLink(machine.id)} className="flex min-h-11 min-w-0 items-center font-semibold hover:underline mouse:min-h-7">
          <span className="truncate">{machine.name}</span>
        </a>
        <span className="truncate text-soft">
          {machine.role === "owner" ? machine.os_user : t.sharedBy(machine.owner)}
        </span>
      </h2>
      {!online && (
        <p className="text-sm text-soft">
          {t.offlineDetail(machine.last_seen_at && <When at={machine.last_seen_at} />)}
        </p>
      )}
      <Problem>{online && view?.problem}</Problem>
      {online && !sessions && !view?.problem && (
        <div className="loading h-24 rounded-xl bg-hover" role="img" aria-label={t.loadingSessions} />
      )}
      {online && sessions && (
        <ul className="grid grid-cols-[repeat(auto-fill,minmax(min(14rem,100%),1fr))] gap-3">
          {sessions.map((session) => (
            <li key={session.id} className="grid grid-cols-1">
              <a
                href={machineLink(machine.id, session.id)}
                className={`${card} flex-col justify-between gap-3 border-line bg-raised hover:border-accent`}
              >
                <span className="flex min-w-0 items-center gap-2">
                  <Icon name="terminal" className="size-4 text-accent" />
                  <span className="line-clamp-2 font-semibold wrap-anywhere">{session.name}</span>
                  {(session.bell || ringing.has(machineLink(machine.id, session.id))) && <BellDot />}
                  {session.backend !== "tmux" && <span className="ml-auto text-xs text-soft">{session.backend}</span>}
                </span>
                <span className="flex flex-wrap justify-between gap-x-2 text-sm text-soft">
                  {session.command && <span className="w-full truncate">{session.command}</span>}
                  <span>
                    {session.active_at
                      ? t.active(<When at={session.active_at} past />)
                      : session.created_at
                        ? t.started(<When at={session.created_at} />)
                        : t.runningNow}
                  </span>
                  {session.attached > 0 && <span className="shrink-0">{t.attached(session.attached)}</span>}
                </span>
              </a>
            </li>
          ))}
          {view.role === "operator" && view.presets.length > 0 && (
            <li className="grid grid-cols-1">
              <button
                type="button"
                onClick={() => onCreate(machine)}
                className={`${card} items-center justify-center gap-2 border-dashed border-field/60 text-sm font-medium text-soft hover:border-accent hover:text-ink`}
              >
                <Icon name="plus" className="size-4" /> {t.newSession}
              </button>
            </li>
          )}
          {view.role === "viewer" && sessions.length === 0 && <li className="text-sm text-soft">{t.noSessions}</li>}
        </ul>
      )}
    </section>
  );
}

function Welcome({ onAdd }: { onAdd: () => void }) {
  const t = useT();
  return (
    <div className="grid h-full place-content-center justify-items-center gap-6 p-8 text-center">
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">{t.firstMachine}</h1>
        <p className="mt-2 max-w-md text-pretty text-soft">
          {t.firstMachineDetail}
        </p>
      </div>
      <Button variant="primary" onClick={onAdd}>
        <Icon name="plus" className="size-4" /> {t.addFirstMachine}
      </Button>
    </div>
  );
}
