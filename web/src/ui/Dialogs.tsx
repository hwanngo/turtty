import { type FormEvent, useState } from "react";
import { type Machine, type NewCode, api } from "../api";
import type { Directory, MachineView } from "../directory";
import { useT } from "../i18n";
import type { Role, SessionInfo } from "../protocol";
import { Button, Choice, CopyText, Dialog, Field, Icon, Problem, useAction } from "./kit";

export const inviteLink = (code: string) => `${location.origin}/#/join/${code}`;

const GUIDE = "https://github.com/hwanngo/turtty/blob/main/docs/setup.md";

interface NewSessionProps {
  machine: Machine;
  view: MachineView;
  directory: Directory;
  onClose: () => void;
  onCreated: (session: SessionInfo) => void;
}

export function NewSession({ machine, view, directory, onClose, onCreated }: NewSessionProps) {
  const t = useT();
  const [preset, setPreset] = useState(view.presets[0]?.name ?? "");
  const [name, setName] = useState("");
  const { busy, error, run } = useAction();
  const submit = (event: FormEvent) => {
    event.preventDefault();
    void run(async () => onCreated(await directory.create(machine.id, preset, name.trim())));
  };
  return (
    <Dialog title={t.newSessionOn(machine.name)} onClose={onClose}>
      <form className="grid gap-4" onSubmit={submit}>
        <Field
          label={t.name}
          value={name}
          onChange={(event) => setName(event.target.value)}
          data-first
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          maxLength={64}
          required
        />
        {view.presets.length > 1 && (
          <Choice
            label={t.startWith}
            value={preset}
            onChange={setPreset}
            options={view.presets.map((option) => ({
              value: option.name,
              name: option.name,
              detail: option.backend === "tmux" ? undefined : option.backend,
            }))}
          />
        )}
        <Problem>{error}</Problem>
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t.cancel}</Button>
          <Button type="submit" variant="primary" disabled={busy || !preset}>
            {t.create}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

interface RenameSessionProps {
  machine: Machine;
  session: SessionInfo;
  directory: Directory;
  onClose: () => void;
}

export function RenameSession({ machine, session, directory, onClose }: RenameSessionProps) {
  const t = useT();
  const [name, setName] = useState(session.name);
  const { busy, error, run } = useAction();
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const unchanged = name.trim() === session.name;
    if (unchanged || (await run(() => directory.rename(machine.id, session.id, name.trim())))) onClose();
  };
  return (
    <Dialog title={t.renameOne(session.name)} onClose={onClose}>
      <form className="grid gap-4" onSubmit={(event) => void submit(event)}>
        <Field
          label={t.name}
          value={name}
          onChange={(event) => setName(event.target.value)}
          onFocus={(event) => event.target.select()}
          data-first
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          maxLength={64}
          required
        />
        <Problem>{error}</Problem>
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t.cancel}</Button>
          <Button type="submit" variant="primary" disabled={busy}>
            {t.save}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

export function AddMachine({ machines, onClose }: { machines: Machine[]; onClose: () => void }) {
  const [before] = useState(() => new Set(machines.map((machine) => machine.id)));
  const added = machines.find((machine) => !before.has(machine.id) && machine.online);
  const t = useT();
  const [code, setCode] = useState<NewCode | null>(null);
  const { busy, error, run } = useAction();
  return (
    <Dialog title={t.addMachine} onClose={onClose}>
      <p className="text-sm">
        {t.installDetail(<code>turtty</code>)}
      </p>
      <div className="grid grid-cols-1 gap-1">
        <CopyText label={t.copyCommand} text="brew install hwanngo/tap/turtty" />
        <a
          href={GUIDE}
          target="_blank"
          rel="noreferrer"
          className="flex min-h-11 items-center justify-self-start text-sm underline mouse:min-h-9"
        >
          {t.installGuide}
        </a>
      </div>
      {code ? (
        <>
          <p className="text-sm">{t.runWithin}</p>
          <CopyText label={t.copyCommand} text={`turtty pair ${location.origin} ${code.code}`} />
          <p className="text-sm">{t.startService}</p>
          <CopyText label={t.copyCommand} text="turtty service install agent" />
          <p className="text-sm text-soft">{t.startServiceHub(<code>turtty service restart</code>)}</p>
          <p className="text-sm text-soft">
            {t.pairWarning}
          </p>
        </>
      ) : (
        <Button
          variant="primary"
          disabled={busy}
          onClick={() => void run(async () => setCode(await api.createCode({ kind: "pair" })))}
        >
          {t.createPairCode}
        </Button>
      )}
      <div role="status">
        {added && (
          <p className="flex items-center gap-2 text-sm font-medium">
            <Icon name="check" className="size-4 text-accent" /> {t.isConnected(added.name)}
          </p>
        )}
      </div>
      <Problem>{error}</Problem>
    </Dialog>
  );
}

export function RoleSelect({ value, onChange, label }: { value: Role; onChange: (role: Role) => void; label: string }) {
  const t = useT();
  return (
    <Choice
      label={label}
      value={value}
      onChange={onChange}
      options={[
        { value: "viewer", name: t.roles.viewer, detail: t.roleDetails.viewer },
        { value: "operator", name: t.roles.operator, detail: t.roleDetails.operator },
      ]}
    />
  );
}

export function OperatorWarning({ machine }: { machine: Machine }) {
  const t = useT();
  return (
    <p className="rounded-lg border border-warn/50 bg-warn/8 px-3 py-2 text-sm">
      {t.operatorWarning(<strong>{machine.os_user}</strong>, machine.hostname)}
    </p>
  );
}

export function ShareMachine({ machine, onClose }: { machine: Machine; onClose: () => void }) {
  const [role, setRole] = useState<Role>("viewer");
  const t = useT();
  const [code, setCode] = useState<NewCode | null>(null);
  const { busy, error, run } = useAction();
  return (
    <Dialog title={t.shareTitle(machine.name)} onClose={onClose}>
      {code ? (
        <>
          <p className="text-sm">
            {t.shareLinkDetail}
          </p>
          <CopyText label={t.copyLink} text={inviteLink(code.code)} />
        </>
      ) : (
        <>
          <RoleSelect label={t.theyBecome} value={role} onChange={setRole} />
          {role === "operator" ? (
            <OperatorWarning machine={machine} />
          ) : (
            <p className="text-sm text-soft">{t.viewerWarning}</p>
          )}
          <Button
            variant="primary"
            disabled={busy}
            onClick={() =>
              void run(async () => setCode(await api.createCode({ kind: "invite", machine_id: machine.id, role })))
            }
          >
            {t.createInvite}
          </Button>
        </>
      )}
      <Problem>{error}</Problem>
    </Dialog>
  );
}
