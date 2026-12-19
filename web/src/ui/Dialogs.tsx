import { type FormEvent, useState } from "react";
import { type Machine, type NewCode, api } from "../api";
import type { Directory, MachineView } from "../directory";
import type { Role, SessionInfo } from "../protocol";
import { Button, Choice, CopyText, Dialog, Field, Icon, Problem, useAction } from "./kit";

export const inviteLink = (code: string) => `${location.origin}/#/join/${code}`;

interface NewSessionProps {
  machine: Machine;
  view: MachineView;
  directory: Directory;
  onClose: () => void;
  onCreated: (session: SessionInfo) => void;
}

export function NewSession({ machine, view, directory, onClose, onCreated }: NewSessionProps) {
  const [preset, setPreset] = useState(view.presets[0]?.name ?? "");
  const [name, setName] = useState("");
  const { busy, error, run } = useAction();
  const submit = (event: FormEvent) => {
    event.preventDefault();
    void run(async () => onCreated(await directory.create(machine.id, preset, name.trim())));
  };
  return (
    <Dialog title={`New session on ${machine.name}`} onClose={onClose}>
      <form className="grid gap-4" onSubmit={submit}>
        <Field
          label="Name"
          value={name}
          onChange={(event) => setName(event.target.value)}
          autoFocus
          autoComplete="off"
          autoCapitalize="none"
          spellCheck={false}
          maxLength={64}
          required
        />
        {view.presets.length > 1 && (
          <Choice
            label="Start with"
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
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" disabled={busy || !preset}>
            Create
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

export function AddMachine({ machines, onClose }: { machines: Machine[]; onClose: () => void }) {
  const [before] = useState(() => new Set(machines.map((machine) => machine.id)));
  const added = machines.find((machine) => !before.has(machine.id) && machine.online);
  const [code, setCode] = useState<NewCode | null>(null);
  const { busy, error, run } = useAction();
  return (
    <Dialog title="Add a machine" onClose={onClose}>
      <p className="text-sm">
        Install <code>tmux-browser</code> on a Linux or macOS machine. It connects out to this hub, so the machine
        needs no public address or open port.
      </p>
      {code ? (
        <>
          <p className="text-sm">Then run this there within 10 minutes:</p>
          <CopyText label="Copy command" text={`tmux-browser pair ${location.origin} ${code.code}`} />
          <p className="text-sm">Finally, start the service. The machine then appears in the list by itself.</p>
          <CopyText label="Copy command" text="tmux-browser agent" />
          <p className="text-sm text-soft">
            Whoever runs the pairing command first connects their machine to your account, so keep it to yourself.
          </p>
        </>
      ) : (
        <Button
          variant="primary"
          disabled={busy}
          onClick={() => void run(async () => setCode(await api.createCode({ kind: "pair" })))}
        >
          Create a pairing code
        </Button>
      )}
      <div role="status">
        {added && (
          <p className="flex items-center gap-2 text-sm font-medium">
            <Icon name="check" className="size-4 text-accent" /> {added.name} is connected.
          </p>
        )}
      </div>
      <Problem>{error}</Problem>
    </Dialog>
  );
}

export function RoleSelect({ value, onChange, label }: { value: Role; onChange: (role: Role) => void; label: string }) {
  return (
    <Choice
      label={label}
      value={value}
      onChange={onChange}
      options={[
        { value: "viewer", name: "Viewer", detail: "Watches sessions" },
        { value: "operator", name: "Operator", detail: "Types, creates and ends sessions" },
      ]}
    />
  );
}

export function OperatorWarning({ machine }: { machine: Machine }) {
  return (
    <p className="rounded-lg border border-warn/50 bg-warn/8 px-3 py-2 text-sm">
      Operators can run any command as <strong>{machine.os_user}</strong> on {machine.hostname}. Programs they start
      can keep running after you remove them.
    </p>
  );
}

export function ShareMachine({ machine, onClose }: { machine: Machine; onClose: () => void }) {
  const [role, setRole] = useState<Role>("viewer");
  const [code, setCode] = useState<NewCode | null>(null);
  const { busy, error, run } = useAction();
  return (
    <Dialog title={`Share ${machine.name}`} onClose={onClose}>
      {code ? (
        <>
          <p className="text-sm">
            Send this link to one person. It works once, for 3 days, and lets them create an account if they have
            none.
          </p>
          <CopyText label="Copy link" text={inviteLink(code.code)} />
        </>
      ) : (
        <>
          <RoleSelect label="They become" value={role} onChange={setRole} />
          {role === "operator" ? (
            <OperatorWarning machine={machine} />
          ) : (
            <p className="text-sm text-soft">Viewers see everything shown in every session, including secrets.</p>
          )}
          <Button
            variant="primary"
            disabled={busy}
            onClick={() =>
              void run(async () => setCode(await api.createCode({ kind: "invite", machine_id: machine.id, role })))
            }
          >
            Create an invitation link
          </Button>
        </>
      )}
      <Problem>{error}</Problem>
    </Dialog>
  );
}
