import { useState } from "react";
import { type Account, type NewCode, type Passkey, type User, api } from "../api";
import { FONT_SIZES, type Theme, setPrefs, usePrefs } from "../prefs";
import { inviteLink } from "./Dialogs";
import { List, Page, Row, Section } from "./Page";
import { Avatar, Badge, Button, Choice, Confirm, CopyText, Dialog, Problem, When, useAction } from "./kit";
import { useLoad } from "./useLoad";

export function Settings({ user, version, onSignedOut }: { user: User; version: string; onSignedOut: () => void }) {
  const { error, run } = useAction();
  const signOut = (everywhere: boolean) =>
    void run(() => api.signOut(everywhere)).then((ok) => ok && onSignedOut());
  return (
    <Page title="Settings">
      <div className="grid gap-2">
        <List>
          <Row>
            <Avatar name={user.name} />
            <span className="min-w-40 flex-1 truncate">
              <span className="font-medium">{user.name}</span>
              <span className="block text-soft">{user.is_admin ? "Owner of this hub" : "Member"}</span>
            </span>
            <span className="flex flex-wrap gap-2">
              <Button onClick={() => signOut(false)}>Sign out</Button>
              <Button variant="plain" onClick={() => signOut(true)}>
                Sign out everywhere
              </Button>
            </span>
          </Row>
        </List>
        <Problem>{error}</Problem>
      </div>
      <Appearance />
      <Passkeys />
      {user.is_admin && <People me={user.id} />}
      <Activity />
      <p className="text-sm text-soft">tmux-browser {version}</p>
    </Page>
  );
}

const themes: { value: Theme; name: string }[] = [
  { value: "system", name: "System" },
  { value: "light", name: "Light" },
  { value: "dark", name: "Dark" },
];

function Appearance() {
  const { theme, fontSize } = usePrefs();
  return (
    <Section title="Appearance" detail="Kept in this browser.">
      <div className="flex flex-wrap gap-x-10 gap-y-4">
        <Choice compact label="Theme" value={theme} options={themes} onChange={(value) => setPrefs({ theme: value })} />
        <Choice
          compact
          label="Terminal text size"
          value={fontSize}
          options={FONT_SIZES.map((size) => ({ value: size, name: String(size) }))}
          onChange={(value) => setPrefs({ fontSize: value })}
        />
      </div>
    </Section>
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
      detail={
        data?.passkeys.length === 1 && "Add a second device so that losing this one does not lock you out."
      }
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
      <List>
        {data?.passkeys.map((passkey) => (
          <Row key={passkey.id}>
            <Badge icon="key" />
            <span className="min-w-0 flex-1">
              <span className="font-medium">{passkey.name}</span>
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
      </List>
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
      <List>
        {data?.map((account) => (
          <Row key={account.id}>
            <Avatar name={account.name} />
            <span className="min-w-0 flex-1 truncate">
              <span className="font-medium">{account.name}</span>
              <span className="block text-soft">
                {account.is_admin ? "Owner of this hub, " : ""}
                {account.machines} {account.machines === 1 ? "machine" : "machines"}
              </span>
            </span>
            {account.id !== me && (
              <Button variant="danger" onClick={() => setRemoving(account)} aria-label={`Remove ${account.name}`}>
                Remove
              </Button>
            )}
          </Row>
        ))}
      </List>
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
    <Section title="Activity" detail="The last 90 days.">
      <Problem>{error}</Problem>
      <List>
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
      </List>
      {!all && (data?.length ?? 0) > 10 && (
        <div>
          <Button onClick={() => setAll(true)}>Show all</Button>
        </div>
      )}
    </Section>
  );
}
