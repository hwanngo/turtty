import { useState } from "react";
import { type Account, type NewCode, type Passkey, type User, api } from "../api";
import { inviteLink } from "./Dialogs";
import { Page, Row, Section } from "./Page";
import { Button, Confirm, CopyText, Dialog, Problem, When, useAction } from "./kit";
import { useLoad } from "./useLoad";

export function Settings({ user, version, onSignedOut }: { user: User; version: string; onSignedOut: () => void }) {
  const { error, run } = useAction();
  const signOut = (everywhere: boolean) =>
    void run(() => api.signOut(everywhere)).then((ok) => ok && onSignedOut());
  return (
    <Page title="Settings">
      <Section title={user.name}>
        <div className="flex flex-wrap gap-2">
          <Button onClick={() => signOut(false)}>Sign out</Button>
          <Button onClick={() => signOut(true)}>Sign out everywhere</Button>
        </div>
        <Problem>{error}</Problem>
      </Section>
      <Passkeys />
      {user.is_admin && <People me={user.id} />}
      <Activity />
      <p className="text-sm text-soft">tmux-browser {version}</p>
    </Page>
  );
}

function Passkeys() {
  const { data, error, reload } = useLoad(api.account);
  const [link, setLink] = useState<NewCode | null>(null);
  const [removing, setRemoving] = useState<Passkey | null>(null);
  const action = useAction();
  return (
    <Section
      title="Passkeys"
      action={
        <Button
          disabled={action.busy}
          onClick={() => void action.run(async () => setLink(await api.createCode({ kind: "device" })))}
        >
          Add a device
        </Button>
      }
    >
      <Problem>{error ?? action.error}</Problem>
      <ul className="divide-y divide-line">
        {data?.passkeys.map((passkey) => (
          <Row key={passkey.id}>
            <span className="min-w-0 flex-1">
              {passkey.name}
              {passkey.id === data.current_passkey && <span className="text-soft"> (this sign-in)</span>}
              <span className="block text-soft">
                {passkey.last_used_at ? (
                  <>
                    Last used <When at={passkey.last_used_at} />
                  </>
                ) : (
                  <>
                    Added <When at={passkey.created_at} />
                  </>
                )}
              </span>
            </span>
            {data.passkeys.length > 1 && (
              <Button variant="danger" onClick={() => setRemoving(passkey)} aria-label={`Remove ${passkey.name}`}>
                Remove
              </Button>
            )}
          </Row>
        ))}
      </ul>
      {data?.passkeys.length === 1 && (
        <p className="text-sm text-soft">Add a second device so that losing this one does not lock you out.</p>
      )}
      {link && (
        <Dialog
          title="Add a device"
          onClose={() => {
            setLink(null);
            reload();
          }}
        >
          <p className="text-sm">
            Open this link on your other device within 10 minutes. It gives full access to your account, so do not
            share it.
          </p>
          <CopyText label="Copy link" text={inviteLink(link.code)} />
        </Dialog>
      )}
      {removing && (
        <Confirm
          title={`Remove ${removing.name}?`}
          action="Remove"
          run={() => api.removePasskey(removing.id)}
          onClose={() => {
            setRemoving(null);
            reload();
          }}
        >
          Browsers signed in with this passkey are signed out.
        </Confirm>
      )}
    </Section>
  );
}

function People({ me }: { me: string }) {
  const { data, error, reload } = useLoad(api.users);
  const [link, setLink] = useState<NewCode | null>(null);
  const [removing, setRemoving] = useState<Account | null>(null);
  const action = useAction();
  return (
    <Section
      title="People"
      action={
        <Button
          disabled={action.busy}
          onClick={() => void action.run(async () => setLink(await api.createCode({ kind: "invite" })))}
        >
          Invite someone
        </Button>
      }
    >
      <Problem>{error ?? action.error}</Problem>
      <ul className="divide-y divide-line">
        {data?.map((account) => (
          <Row key={account.id}>
            <span className="min-w-0 flex-1 truncate">
              {account.name}
              <span className="text-soft">
                {account.is_admin ? " · owner of this hub" : ""} · {account.machines}{" "}
                {account.machines === 1 ? "machine" : "machines"}
              </span>
            </span>
            {account.id !== me && (
              <Button variant="danger" onClick={() => setRemoving(account)} aria-label={`Remove ${account.name}`}>
                Remove
              </Button>
            )}
          </Row>
        ))}
      </ul>
      {link && (
        <Dialog title="Invite someone" onClose={() => setLink(null)}>
          <p className="text-sm">
            This link creates one account on your hub. It works once, for 3 days. They cannot see your machines unless
            you share one.
          </p>
          <CopyText label="Copy link" text={inviteLink(link.code)} />
        </Dialog>
      )}
      {removing && (
        <Confirm
          title={`Remove ${removing.name}?`}
          action="Remove"
          run={() => api.removeUser(removing.id)}
          onClose={() => {
            setRemoving(null);
            reload();
          }}
        >
          Their account and their {removing.machines === 1 ? "machine is" : "machines are"} removed from this hub.
        </Confirm>
      )}
    </Section>
  );
}

const actions: Record<string, string> = {
  add_passkey: "Added a passkey",
  change_role: "Changed a role",
  connect: "Machine connected",
  create_code: "Created a link",
  join: "Joined a machine",
  leave: "Lost access to a machine",
  open: "Opened a machine",
  pair: "Added a machine",
  recover: "Restored the owner account",
  remove_machine: "Removed a machine",
  remove_passkey: "Removed a passkey",
  remove_user: "Removed a person",
  sign_in: "Signed in",
  sign_out: "Signed out",
};

function Activity() {
  const { data, error } = useLoad(api.audit);
  const [all, setAll] = useState(false);
  const entries = all ? data : data?.slice(0, 10);
  return (
    <Section title="Activity">
      <Problem>{error}</Problem>
      <ul className="divide-y divide-line">
        {entries?.map((entry, index) => (
          <Row key={index}>
            <span className="min-w-0 flex-1">
              {actions[entry.action] ?? entry.action}
              <span className="text-soft">
                {[entry.detail, entry.machine, entry.user].filter(Boolean).map((part) => ` · ${part}`)}
              </span>
            </span>
            <span className="text-soft">
              <When at={entry.at} />
            </span>
          </Row>
        ))}
      </ul>
      {!all && (data?.length ?? 0) > 10 && (
        <div>
          <Button onClick={() => setAll(true)}>Show all</Button>
        </div>
      )}
    </Section>
  );
}
