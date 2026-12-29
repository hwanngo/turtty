import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ApiError, type HubState, type Machine, type User, api, messageOf, whenSignedOut } from "./api";
import { useDirectory } from "./directory";
import { useT } from "./i18n";
import { setPrefs, usePrefs } from "./prefs";
import type { SessionInfo } from "./protocol";
import { renewPush } from "./push";
import { go, machineLink, parseRoute, useHash } from "./route";
import { TerminalPane } from "./terminal/TerminalPane";
import { AddMachine, NewSession, RenameSession } from "./ui/Dialogs";
import { MachinePage } from "./ui/MachinePage";
import { Overview } from "./ui/Overview";
import { Page } from "./ui/Page";
import { Palette, usePaletteKey } from "./ui/Palette";
import { Settings } from "./ui/Settings";
import { Sidebar } from "./ui/Sidebar";
import { Join, SignIn } from "./ui/Welcome";
import type { Command } from "./ui/commands";
import { BellDot, Button, Confirm, IconButton, Problem } from "./ui/kit";

/** Only for newly shared machines; whether one is online arrives over its connection. */
const MACHINES_EVERY = 60_000;
/** While somebody is waiting for a machine to appear. */
const MACHINES_SOON = 2_000;

export function App() {
  const [state, setState] = useState<HubState | null>(null);
  const t = useT();
  const [error, setError] = useState<string | null>(null);
  const route = parseRoute(useHash());

  const load = useCallback(() => {
    api.state().then(
      (loaded) => {
        setState(loaded);
        setError(null);
      },
      (failure: unknown) => setError(messageOf(failure)),
    );
  }, []);

  useEffect(() => {
    load();
    whenSignedOut(() => setState((current) => current && { ...current, user: null }));
  }, [load]);

  if (!state) {
    if (!error) return null;
    return (
      <main className="grid min-h-dvh place-content-center gap-4 p-4 text-center">
        <Problem>{error}</Problem>
        <Button onClick={load}>{t.tryAgain}</Button>
      </main>
    );
  }
  if (route.page === "join") return <Join key={route.code} code={route.code} state={state} onDone={load} />;
  if (!state.user) return <SignIn setup={state.setup_required} onDone={load} />;
  return <Workspace key={state.user.id} user={state.user} version={state.version} onSignedOut={load} />;
}

interface Tab {
  machine: string;
  session: string;
  /** The last one known, since an ended session is no longer listed. */
  name?: string;
}

const keyOf = (tab: Tab) => machineLink(tab.machine, tab.session);

function Workspace({ user, version, onSignedOut }: { user: User; version: string; onSignedOut: () => void }) {
  const route = parseRoute(useHash());
  const t = useT();
  const [machines, setMachines] = useState<Machine[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [creating, setCreating] = useState<Machine | null>(null);
  const [ending, setEnding] = useState<{ machine: Machine; session: SessionInfo } | null>(null);
  const [renaming, setRenaming] = useState<{ machine: Machine; session: SessionInfo } | null>(null);
  const [searching, setSearching] = useState(false);
  /** Where the terminal in front puts its buttons. */
  const [toolbar, setToolbar] = useState<HTMLElement | null>(null);
  const { sidebar } = usePrefs();
  const [ringing, setRinging] = useState<ReadonlySet<string>>(new Set());

  const reload = useCallback(async () => {
    try {
      const loaded = await api.machines();
      setMachines(loaded);
      setProblem(null);
      return loaded;
    } catch (failure) {
      setProblem(messageOf(failure));
      throw failure;
    }
  }, []);
  const refresh = useCallback(() => void reload().catch(() => undefined), [reload]);

  /** A machine turned us away: find out whether trying again makes sense. */
  const refused = useCallback(
    async (machine: string) => {
      try {
        return (await reload()).some((known) => known.id === machine);
      } catch (failure) {
        return !(failure instanceof ApiError && failure.status === 401);
      }
    },
    [reload],
  );

  const waiting = adding || machines?.length === 0;
  useEffect(() => {
    // eslint-disable-next-line react-hooks/set-state-in-effect -- sets state only once loaded
    refresh();
    const every = waiting ? MACHINES_SOON : MACHINES_EVERY;
    const timer = setInterval(() => document.visibilityState === "visible" && refresh(), every);
    return () => clearInterval(timer);
  }, [refresh, waiting]);

  useEffect(() => {
    void renewPush().catch(() => undefined);
  }, []);

  const ids = useMemo(() => machines?.map((machine) => machine.id) ?? [], [machines]);
  const { directory, views } = useDirectory(ids, refused);
  const listedName = (tab: Tab) =>
    views.get(tab.machine)?.sessions?.find((session) => session.id === tab.session)?.name;
  const { tabs, close } = useTabs(route.page === "machine" ? route : null, machines, listedName);

  // Rebuilt rather than taken from the address bar, where the same link can be spelled differently.
  const here = route.page === "machine" ? machineLink(route.machine, route.session ?? undefined) : "";
  const active = route.page === "machine" && route.session !== null ? here : null;
  if (active && ringing.has(active)) setRinging(without(ringing, active));

  const nameOf = (tab: Tab) => tab.name ?? t.session;
  const activeTab = tabs.find((tab) => keyOf(tab) === active);
  const title = activeTab ? nameOf(activeTab) : null;
  useEffect(() => {
    document.title = title ? `${title} · turtty` : "turtty";
  }, [title]);
  const tabList = useRevealed(`${active} ${tabs.map(nameOf).join(" ")}`);
  useKeyboardInset();
  usePaletteKey(useCallback(() => setSearching(true), []));

  if (!machines) {
    return problem ? (
      <main className="grid min-h-dvh place-content-center gap-4 p-4 text-center">
        <Problem>{problem}</Problem>
        <Button onClick={refresh}>{t.tryAgain}</Button>
      </main>
    ) : null;
  }

  const machine = route.page === "machine" ? machines.find((known) => known.id === route.machine) : undefined;
  const machineView = machine && views.get(machine.id);
  const home = route.page === "home";
  const creatingView = creating && views.get(creating.id);
  const commands: Command[] = searching
    ? [
        ...machines.flatMap((known) => {
          const view = views.get(known.id);
          if (!view?.online) return [];
          return (view.sessions ?? []).map((session): Command => ({
            id: machineLink(known.id, session.id),
            name: session.name,
            detail: known.name,
            icon: "terminal",
            run: () => go(machineLink(known.id, session.id)),
          }));
        }),
        ...machines
          .filter((known) => views.get(known.id)?.online && views.get(known.id)?.role === "operator")
          .map((known): Command => ({
            id: `new ${known.id}`,
            name: t.newSession,
            detail: known.name,
            icon: "plus",
            run: () => setCreating(known),
          })),
        ...machines.map((known): Command => ({
          id: known.id,
          name: known.name,
          detail: t.machine,
          icon: "machine",
          run: () => go(machineLink(known.id)),
        })),
        { id: "add", name: t.addMachine, icon: "plus", run: () => setAdding(true) },
        { id: "settings", name: t.settings, icon: "settings", run: () => go("#/settings") },
      ]
    : [];
  return (
    <div className="flex h-(--visible-height,100dvh) bg-page pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pl-[env(safe-area-inset-left)]">
      <aside className={`${home ? "w-full" : "hidden"} ${sidebar ? "wide:block" : "wide:hidden"} wide:w-64 wide:shrink-0 lg:w-68`}>
        <Sidebar
          machines={machines}
          views={views}
          current={here}
          ringing={ringing}
          problem={problem}
          onAdd={() => setAdding(true)}
          onSearch={() => setSearching(true)}
          onCreate={setCreating}
          onEnd={(on, session) => setEnding({ machine: on, session })}
          onRename={(on, session) => setRenaming({ machine: on, session })}
        />
      </aside>
      <main
        className={`${home ? "hidden wide:flex" : "flex"} min-w-0 flex-1 flex-col wide:pr-2 wide:pb-2 ${sidebar ? "" : "wide:pl-2"}`}
      >
        <div className={`${active ? "flex" : "hidden wide:flex"} h-12 shrink-0 items-center gap-1 px-1 wide:px-0`}>
          <IconButton label={t.allSessions} icon="back" className="wide:hidden" onClick={() => go("#/")} />
          <IconButton
            label={sidebar ? t.hideSidebar : t.showSidebar}
            icon="sidebar"
            className="hidden! wide:inline-flex!"
            onClick={() => setPrefs({ sidebar: !sidebar })}
          />
          <ul ref={tabList} className="flex min-w-0 flex-1 gap-1 overflow-x-auto">
            {tabs.map((tab) => {
              const key = keyOf(tab);
              const name = nameOf(tab);
              const where = machines.find((known) => known.id === tab.machine)?.name;
              return (
                <li
                  key={key}
                  className={`group flex max-w-full shrink-0 items-center rounded-lg transition-colors ${key === active ? "bg-raised shadow-sm" : "text-soft hover:bg-hover hover:text-ink"}`}
                >
                  <a
                    href={key}
                    aria-current={key === active ? "page" : undefined}
                    className="flex h-11 max-w-60 min-w-11 items-center gap-2 rounded-lg pl-3 text-sm mouse:h-8.5"
                    title={t.sessionOn(name, where ?? "")}
                  >
                    <span className="truncate font-medium">{name}</span>
                    {machines.length > 1 && <span className="hidden truncate text-soft wide:block">{where}</span>}
                    {ringing.has(key) && key !== active && (
                      <BellDot />
                    )}
                  </a>
                  <IconButton
                    label={t.closeTab(name)}
                    icon="close"
                    className="mouse:min-h-8.5! mouse:w-8!"
                    onClick={() => close(tab)}
                  />
                </li>
              );
            })}
          </ul>
          <div ref={setToolbar} className="flex shrink-0" />
        </div>
        <div className="relative min-h-0 flex-1 overflow-hidden wide:rounded-xl wide:border wide:border-line">
          {tabs.map((tab) => {
            const key = keyOf(tab);
            return (
              <OnceShown key={key} shown={key === active}>
                <TerminalPane
                  machine={tab.machine}
                  session={tab.session}
                  active={key === active}
                  directory={directory}
                  features={views.get(tab.machine)?.features ?? null}
                  toolbar={toolbar}
                  onBell={() => setRinging((current) => new Set(current).add(key))}
                  onLeave={() => close(tab)}
                  refused={refused}
                />
              </OnceShown>
            );
          })}
          {!active && (
            <div className="relative h-full bg-panel">
              {route.page === "settings" && <Settings user={user} version={version} onSignedOut={onSignedOut} />}
              {route.page === "machine" &&
                (machine ? (
                  <MachinePage
                    key={machine.id}
                    machine={machine}
                    online={machineView?.connected ? machineView.online : machine.online}
                    me={user.id}
                    onChanged={refresh}
                  />
                ) : (
                  <Page title={t.machineMissing}>
                    <p className="text-sm text-soft">{t.machineMissingDetail}</p>
                  </Page>
                ))}
              {home && (
                <Overview
                  machines={machines}
                  views={views}
                  ringing={ringing}
                  onAdd={() => setAdding(true)}
                  onCreate={setCreating}
                />
              )}
            </div>
          )}
          {active && !machine && (
            <div className="absolute inset-0 bg-panel">
              <Page title={t.machineMissing}>
                <p className="text-sm text-soft">{t.machineMissingDetail}</p>
              </Page>
            </div>
          )}
        </div>
      </main>
      {searching && <Palette commands={commands} onClose={() => setSearching(false)} />}
      {adding && <AddMachine machines={machines} onClose={() => setAdding(false)} />}
      {creating && creatingView && directory && (
        <NewSession
          machine={creating}
          view={creatingView}
          directory={directory}
          onClose={() => setCreating(null)}
          onCreated={(session) => {
            setCreating(null);
            go(machineLink(creating.id, session.id));
          }}
        />
      )}
      {renaming && directory && (
        <RenameSession {...renaming} directory={directory} onClose={() => setRenaming(null)} />
      )}
      {ending && directory && (
        <Confirm
          title={t.endTitle(ending.session.name)}
          action={t.endAction}
          run={() => directory.close(ending.machine.id, ending.session.id)}
          onClose={() => setEnding(null)}
        >
          {t.endDetail(ending.machine.name)}
        </Confirm>
      )}
    </div>
  );
}

/** Keeps the tab in front in view when there are more than fit, also as names load and windows turn. */
function useRevealed(contents: string) {
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => {
    const reveal = () =>
      list.current
        ?.querySelector("[aria-current=page]")
        ?.parentElement?.scrollIntoView({ block: "nearest", inline: "nearest" });
    reveal();
    addEventListener("resize", reveal);
    return () => removeEventListener("resize", reveal);
  }, [contents]);
  return list;
}

/** Nothing until it is first shown: every terminal needs a connection, and a machine allows only so many. */
function OnceShown({ shown, children }: { shown: boolean; children: ReactNode }) {
  const [seen, setSeen] = useState(shown);
  if (shown && !seen) setSeen(true);
  return seen || shown ? children : null;
}

const STORAGE = "tabs";

/** Open terminals, remembered for this browser tab only. */
function useTabs(
  route: { machine: string; session: string | null } | null,
  machines: Machine[] | null,
  listedName: (tab: Tab) => string | undefined,
) {
  const [stored, setStored] = useState<Tab[]>(() => {
    try {
      return (JSON.parse(sessionStorage.getItem(STORAGE) ?? "[]") as Tab[]).filter((t) => t.machine && t.session);
    } catch {
      return [];
    }
  });
  const current = route?.session ? { machine: route.machine, session: route.session } : null;
  const known = current && stored.some((tab) => keyOf(tab) === keyOf(current));
  // Adjusting state while rendering avoids a frame without the new terminal.
  if (current && !known && machines?.some((machine) => machine.id === current.machine)) {
    setStored([...stored, current]);
  } else if (stored.some((tab) => (listedName(tab) ?? tab.name) !== tab.name)) {
    setStored(stored.map((tab) => ({ ...tab, name: listedName(tab) ?? tab.name })));
  }
  const tabs = stored.filter((tab) => machines?.some((machine) => machine.id === tab.machine));
  const latest = useRef(tabs);
  useEffect(() => {
    latest.current = tabs;
    if (machines) sessionStorage.setItem(STORAGE, JSON.stringify(tabs));
  });
  const close = useCallback((tab: Tab) => {
    const index = latest.current.findIndex((other) => keyOf(other) === keyOf(tab));
    const rest = latest.current.filter((other) => keyOf(other) !== keyOf(tab));
    const open = parseRoute(location.hash);
    if (open.page === "machine" && open.machine === tab.machine && open.session === tab.session) {
      const next = rest[Math.min(index, rest.length - 1)];
      history.replaceState(null, "", next ? keyOf(next) : "#/");
      dispatchEvent(new HashChangeEvent("hashchange"));
    }
    setStored(rest);
  }, []);
  return { tabs, close };
}

/** iOS lays the keyboard over the page; keep the prompt above it. */
function useKeyboardInset() {
  useEffect(() => {
    const viewport = window.visualViewport;
    if (!viewport) return;
    const update = () => {
      // Zooming in shrinks the viewport too, but must not squeeze the page.
      const height = Math.round(viewport.height * viewport.scale);
      document.documentElement.style.setProperty("--visible-height", `${height}px`);
      // Safari also scrolls the page to reveal the field, which now fits anyway.
      if (viewport.scale === 1) scrollTo(0, 0);
    };
    update();
    viewport.addEventListener("resize", update);
    return () => viewport.removeEventListener("resize", update);
  }, []);
}

function without(set: ReadonlySet<string>, key: string): ReadonlySet<string> {
  const copy = new Set(set);
  copy.delete(key);
  return copy;
}
