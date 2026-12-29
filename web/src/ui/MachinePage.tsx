import { useCallback, useState } from "react";
import { type Machine, type Member, api } from "../api";
import { useT } from "../i18n";
import type { Role } from "../protocol";
import { go } from "../route";
import { OperatorWarning, RoleSelect, ShareMachine } from "./Dialogs";
import { List, Page, Row, Section } from "./Page";
import { Avatar, Button, Choice, Confirm, Dialog, Field, Icon, Problem, StatusDot, When, useAction } from "./kit";
import { PendingInvites } from "./PendingInvites";
import { useLoad } from "./useLoad";

interface Props {
  machine: Machine;
  /** The list of machines is fetched only now and then, the connection knows at once. */
  online: boolean;
  me: string;
  onChanged: () => void;
}

export function MachinePage({ machine, online, me, onChanged }: Props) {
  const t = useT();
  const owner = machine.role === "owner";
  const [leaving, setLeaving] = useState(false);
  const facts: [string, React.ReactNode][] = [
    [t.runsAs, t.userOnHost(machine.os_user, machine.hostname)],
    [t.owner, owner ? t.you : machine.owner],
    [t.yourRole, t.roles[machine.role]],
    [t.lastConnected, machine.last_seen_at ? <When key="seen" at={machine.last_seen_at} /> : t.never],
    [t.key, <code key="key" className="text-xs break-all">{machine.fingerprint}</code>],
  ];
  return (
    <Page
      title={machine.name}
      detail={
        <span className="flex items-center gap-2">
          <StatusDot online={online} />
          <span aria-hidden="true">{online ? t.online : t.offline}</span>
        </span>
      }
    >
      <dl className="grid gap-px overflow-hidden rounded-xl border border-line bg-line text-sm sm:grid-cols-2">
        {facts.map(([name, value]) => (
          <div key={name} className="grid gap-0.5 bg-raised px-4 py-3 last:odd:sm:col-span-2">
            <dt className="text-soft">{name}</dt>
            <dd className="font-medium">{value}</dd>
          </div>
        ))}
      </dl>
      <Alerts machine={machine} onChanged={onChanged} />
      {owner ? (
        <OwnerTools machine={machine} onChanged={onChanged} />
      ) : (
        <Section title={t.access}>
          <p className="text-sm text-soft">{t.sharedWithYou(machine.owner)}</p>
          <div>
            <Button variant="danger" onClick={() => setLeaving(true)}>
              {t.leaveMachine}
            </Button>
          </div>
        </Section>
      )}
      {leaving && (
        <Confirm
          title={t.leaveTitle(machine.name)}
          action={t.leave}
          run={async () => {
            await api.removeMember(machine.id, me);
            go("#/", true);
            onChanged();
          }}
          onClose={() => setLeaving(false)}
        >
          {t.leaveDetail}
        </Confirm>
      )}
    </Page>
  );
}

function Alerts({ machine, onChanged }: { machine: Machine; onChanged: () => void }) {
  const t = useT();
  const [enabled, setEnabled] = useState(machine.alerts);
  const { error, run } = useAction();
  const change = (value: boolean) => {
    setEnabled(value);
    void run(() => api.setAlerts(machine.id, value)).then((ok) => (ok ? onChanged() : setEnabled(!value)));
  };
  return (
    <Section title={t.notifications} detail={t.machineAlertsDetail}>
      <Choice
        compact
        label={t.machineAlerts}
        value={enabled ? 1 : 0}
        options={[
          { value: 1, name: t.on },
          { value: 0, name: t.off },
        ]}
        onChange={(value) => change(value === 1)}
      />
      <Problem>{error}</Problem>
    </Section>
  );
}

function OwnerTools({ machine, onChanged }: { machine: Machine; onChanged: () => void }) {
  const t = useT();
  const load = useCallback(() => api.members(machine.id), [machine.id]);
  const { data: members, error, reload } = useLoad(load);
  const invites = useLoad(api.invites);
  const [dialog, setDialog] = useState<"share" | "rename" | "remove" | null>(null);
  const [changing, setChanging] = useState<Member | null>(null);
  const [removing, setRemoving] = useState<Member | null>(null);
  const refresh = () => {
    reload();
    invites.reload();
  };
  const close = () => {
    setDialog(null);
    setChanging(null);
    setRemoving(null);
    refresh();
  };
  return (
    <>
      <Section
        title={t.sharedWith}
        action={
          <Button onClick={() => setDialog("share")}>
            <Icon name="share" className="size-4" /> {t.share}
          </Button>
        }
      >
        <Problem>{error ?? invites.error}</Problem>
        {members?.length === 0 && <p className="text-sm text-soft">{t.onlyYou}</p>}
        <List>
          {members?.map((member) => (
            <Row key={member.id}>
              <Avatar name={member.name} />
              <span className="min-w-0 flex-1 truncate font-medium">{member.name}</span>
              <Button onClick={() => setChanging(member)} aria-label={t.changeRoleOf(member.name)}>
                {t.roles[member.role]}
              </Button>
              <Button variant="danger" onClick={() => setRemoving(member)} aria-label={t.removeOne(member.name)}>
                {t.remove}
              </Button>
            </Row>
          ))}
        </List>
        <PendingInvites
          invites={invites.data?.filter((invite) => invite.machine_id === machine.id) ?? []}
          onChanged={refresh}
        />
      </Section>
      <Section title={t.machine}>
        <div className="flex flex-wrap gap-2">
          <Button onClick={() => setDialog("rename")}>{t.rename}</Button>
          <Button variant="danger" onClick={() => setDialog("remove")}>
            {t.removeMachine}
          </Button>
        </div>
      </Section>
      {dialog === "share" && <ShareMachine machine={machine} onClose={close} />}
      {dialog === "rename" && <Rename machine={machine} onClose={close} onChanged={onChanged} />}
      {changing && <ChangeRole machine={machine} member={changing} onClose={close} />}
      {removing && (
        <Confirm
          title={t.removeTitle(removing.name)}
          action={t.remove}
          run={() => api.removeMember(machine.id, removing.id)}
          onClose={close}
        >
          {t.removeMemberDetail}
        </Confirm>
      )}
      {dialog === "remove" && (
        <Confirm
          title={t.removeTitle(machine.name)}
          action={t.removeMachine}
          run={async () => {
            await api.removeMachine(machine.id);
            go("#/", true);
            onChanged();
          }}
          onClose={close}
        >
          <p>{t.removeMachineDetail}</p>
          <p className="mt-2">
            {t.removeMachineKey(<code>turtty unpair {location.origin}</code>)}
          </p>
        </Confirm>
      )}
    </>
  );
}

function Rename({ machine, onClose, onChanged }: { machine: Machine; onClose: () => void; onChanged: () => void }) {
  const t = useT();
  const [name, setName] = useState(machine.name);
  const { busy, error, run } = useAction();
  return (
    <Dialog title={t.renameMachine} onClose={onClose}>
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
        <Field label={t.name} value={name} onChange={(event) => setName(event.target.value)} maxLength={64} required />
        <Problem>{error}</Problem>
        <Button type="submit" variant="primary" disabled={busy}>
          {t.save}
        </Button>
      </form>
    </Dialog>
  );
}

function ChangeRole({ machine, member, onClose }: { machine: Machine; member: Member; onClose: () => void }) {
  const t = useT();
  const [role, setRole] = useState<Role>(member.role);
  const { busy, error, run } = useAction();
  return (
    <Dialog title={t.roleOf(member.name)} onClose={onClose}>
      <RoleSelect label={t.role} value={role} onChange={setRole} />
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
        {t.save}
      </Button>
    </Dialog>
  );
}
