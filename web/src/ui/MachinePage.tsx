import { useCallback, useState } from "react";
import { type Machine, type Member, api } from "../api";
import type { Role } from "../protocol";
import { go } from "../route";
import { OperatorWarning, RoleSelect, ShareMachine } from "./Dialogs";
import { Page, Row, Section } from "./Page";
import { Button, Confirm, Dialog, Field, Icon, Problem, When, useAction } from "./kit";
import { useLoad } from "./useLoad";

export function MachinePage({ machine, me, onChanged }: { machine: Machine; me: string; onChanged: () => void }) {
  const owner = machine.role === "owner";
  const [leaving, setLeaving] = useState(false);
  const facts: [string, React.ReactNode][] = [
    ["Status", machine.online ? "Online" : "Offline"],
    ["Runs as", `${machine.os_user} on ${machine.hostname}`],
    ["Owner", owner ? "You" : machine.owner],
    ["Your role", machine.role],
    ["Last seen", machine.last_seen_at ? <When key="seen" at={machine.last_seen_at} /> : "Never"],
    ["Key", <code key="key" className="break-all">{machine.fingerprint}</code>],
  ];
  return (
    <Page title={machine.name}>
      <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">
        {facts.map(([name, value]) => (
          <div key={name} className="contents">
            <dt className="text-soft">{name}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
      {owner ? (
        <OwnerTools machine={machine} onChanged={onChanged} />
      ) : (
        <Section title="Access">
          <p className="text-sm text-soft">{machine.owner} shared this machine with you.</p>
          <div>
            <Button variant="danger" onClick={() => setLeaving(true)}>
              Leave this machine
            </Button>
          </div>
        </Section>
      )}
      {leaving && (
        <Confirm
          title={`Leave ${machine.name}?`}
          action="Leave"
          run={async () => {
            await api.removeMember(machine.id, me);
            go("#/", true);
            onChanged();
          }}
          onClose={() => setLeaving(false)}
        >
          You need a new invitation to come back.
        </Confirm>
      )}
    </Page>
  );
}

function OwnerTools({ machine, onChanged }: { machine: Machine; onChanged: () => void }) {
  const load = useCallback(() => api.members(machine.id), [machine.id]);
  const { data: members, error, reload } = useLoad(load);
  const [dialog, setDialog] = useState<"share" | "rename" | "remove" | null>(null);
  const [changing, setChanging] = useState<Member | null>(null);
  const [removing, setRemoving] = useState<Member | null>(null);
  const close = () => {
    setDialog(null);
    setChanging(null);
    setRemoving(null);
    reload();
  };
  return (
    <>
      <Section
        title="Shared with"
        action={
          <Button onClick={() => setDialog("share")}>
            <Icon name="share" className="size-4" /> Share
          </Button>
        }
      >
        <Problem>{error}</Problem>
        {members?.length === 0 && <p className="text-sm text-soft">Only you can reach this machine.</p>}
        <ul className="divide-y divide-line">
          {members?.map((member) => (
            <Row key={member.id}>
              <span className="min-w-0 flex-1 truncate">{member.name}</span>
              <Button onClick={() => setChanging(member)} aria-label={`Change role of ${member.name}`}>
                {member.role === "viewer" ? "Viewer" : "Operator"}
              </Button>
              <Button variant="danger" onClick={() => setRemoving(member)} aria-label={`Remove ${member.name}`}>
                Remove
              </Button>
            </Row>
          ))}
        </ul>
      </Section>
      <Section title="Machine">
        <div className="flex flex-wrap gap-2">
          <Button onClick={() => setDialog("rename")}>Rename</Button>
          <Button variant="danger" onClick={() => setDialog("remove")}>
            Remove machine
          </Button>
        </div>
      </Section>
      {dialog === "share" && <ShareMachine machine={machine} onClose={close} />}
      {dialog === "rename" && <Rename machine={machine} onClose={close} onChanged={onChanged} />}
      {changing && <ChangeRole machine={machine} member={changing} onClose={close} />}
      {removing && (
        <Confirm
          title={`Remove ${removing.name}?`}
          action="Remove"
          run={() => api.removeMember(machine.id, removing.id)}
          onClose={close}
        >
          They are disconnected at once. Programs they started keep running, so check the sessions if you no longer
          trust them.
        </Confirm>
      )}
      {dialog === "remove" && (
        <Confirm
          title={`Remove ${machine.name}?`}
          action="Remove machine"
          run={async () => {
            await api.removeMachine(machine.id);
            go("#/", true);
            onChanged();
          }}
          onClose={close}
        >
          <p>Everyone is disconnected. Sessions on the machine keep running.</p>
          <p className="mt-2">
            Run <code>tmux-browser unpair {location.origin}</code> there to delete its key too.
          </p>
        </Confirm>
      )}
    </>
  );
}

function Rename({ machine, onClose, onChanged }: { machine: Machine; onClose: () => void; onChanged: () => void }) {
  const [name, setName] = useState(machine.name);
  const { busy, error, run } = useAction();
  return (
    <Dialog title="Rename machine" onClose={onClose}>
      <form
        className="grid gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          void run(async () => {
            await api.renameMachine(machine.id, name);
            onChanged();
            onClose();
          });
        }}
      >
        <Field label="Name" value={name} onChange={(event) => setName(event.target.value)} maxLength={64} required />
        <Problem>{error}</Problem>
        <Button type="submit" variant="primary" disabled={busy}>
          Save
        </Button>
      </form>
    </Dialog>
  );
}

function ChangeRole({ machine, member, onClose }: { machine: Machine; member: Member; onClose: () => void }) {
  const [role, setRole] = useState<Role>(member.role);
  const { busy, error, run } = useAction();
  return (
    <Dialog title={`Role of ${member.name}`} onClose={onClose}>
      <RoleSelect label="Role" value={role} onChange={setRole} />
      {role === "operator" && <OperatorWarning machine={machine} />}
      <Problem>{error}</Problem>
      <Button
        variant="primary"
        disabled={busy || role === member.role}
        onClick={() =>
          void run(async () => {
            await api.setRole(machine.id, member.id, role);
            onClose();
          })
        }
      >
        Save
      </Button>
    </Dialog>
  );
}
