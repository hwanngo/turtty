import type { Machine } from "../api";
import type { MachineView } from "../directory";
import { machineLink } from "../route";
import { Page } from "./Page";
import { Button, Icon, Problem, StatusDot, When } from "./kit";

interface Props {
  machines: Machine[];
  views: ReadonlyMap<string, MachineView>;
  onAdd: () => void;
  onCreate: (machine: Machine) => void;
}

/** The start page on larger screens. Phones start with the list of machines itself. */
export function Overview({ machines, views, onAdd, onCreate }: Props) {
  if (machines.length === 0) return <Welcome onAdd={onAdd} />;
  const running = [...views.values()].reduce((sum, view) => sum + (view.online ? (view.sessions?.length ?? 0) : 0), 0);
  return (
    <Page title="Sessions" detail={running === 0 ? "Nothing is running." : `${running} running`} wide>
      {machines.map((machine) => (
        <MachineGroup key={machine.id} machine={machine} view={views.get(machine.id)} onCreate={onCreate} />
      ))}
    </Page>
  );
}

const card = "flex min-h-24 rounded-xl border p-4 text-left transition-colors";

function MachineGroup({ machine, view, onCreate }: { machine: Machine; view?: MachineView } & Pick<Props, "onCreate">) {
  const online = view?.connected ? view.online : machine.online;
  const sessions = view?.sessions;
  return (
    <section className="grid gap-3">
      <h2 className="flex min-w-0 items-center gap-2.5 text-sm">
        <StatusDot online={online} />
        <a href={machineLink(machine.id)} className="truncate font-semibold hover:underline">
          {machine.name}
        </a>
        <span className="truncate text-soft">
          {machine.role === "owner" ? machine.os_user : `shared by ${machine.owner}`}
        </span>
      </h2>
      {!online && (
        <p className="text-sm text-soft">
          Offline
          {machine.last_seen_at && (
            <>
              , last seen <When at={machine.last_seen_at} />
            </>
          )}
          . Its sessions keep running and return when it reconnects.
        </p>
      )}
      <Problem>{online && view?.problem}</Problem>
      {online && !sessions && !view?.problem && (
        <div className="loading h-24 rounded-xl bg-hover" role="img" aria-label="Loading sessions" />
      )}
      {online && sessions && (
        <ul className="grid grid-cols-[repeat(auto-fill,minmax(14rem,1fr))] gap-3">
          {sessions.map((session) => (
            <li key={session.id} className="grid">
              <a
                href={machineLink(machine.id, session.id)}
                className={`${card} flex-col justify-between gap-3 border-line bg-raised hover:border-accent`}
              >
                <span className="flex min-w-0 items-center gap-2">
                  <Icon name="terminal" className="size-4 text-accent" />
                  <span className="truncate font-semibold">{session.name}</span>
                  {session.backend !== "tmux" && <span className="ml-auto text-xs text-soft">{session.backend}</span>}
                </span>
                <span className="flex justify-between gap-2 text-sm text-soft">
                  <span className="truncate">
                    {session.created_at ? (
                      <>
                        Started <When at={session.created_at} />
                      </>
                    ) : (
                      "Running"
                    )}
                  </span>
                  {session.attached > 0 && <span className="shrink-0">{session.attached} attached</span>}
                </span>
              </a>
            </li>
          ))}
          {view.role === "operator" && view.presets.length > 0 && (
            <li className="grid">
              <button
                type="button"
                onClick={() => onCreate(machine)}
                className={`${card} items-center justify-center gap-2 border-dashed border-field/60 text-sm font-medium text-soft hover:border-accent hover:text-ink`}
              >
                <Icon name="plus" className="size-4" /> New session
              </button>
            </li>
          )}
          {view.role === "viewer" && sessions.length === 0 && <li className="text-sm text-soft">No sessions</li>}
        </ul>
      )}
    </section>
  );
}

function Welcome({ onAdd }: { onAdd: () => void }) {
  return (
    <div className="grid h-full place-content-center justify-items-center gap-6 p-8 text-center">
      <div>
        <h1 className="text-2xl font-semibold tracking-tight">Connect your first machine</h1>
        <p className="mt-2 max-w-md text-pretty text-soft">
          Run a small service on a Linux or macOS machine, and its tmux sessions appear here. It only connects out, so
          there is no port to open.
        </p>
      </div>
      <Button variant="primary" onClick={onAdd}>
        <Icon name="plus" className="size-4" /> Add your first machine
      </Button>
    </div>
  );
}
