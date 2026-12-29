import { useState } from "react";
import { type Account, type NewCode, type Passkey, type User, api } from "../api";
import { LANGUAGES, loadLocale, useLocale, useT } from "../i18n";
import { FONT_SIZES, LOCALES, type TerminalTheme, type Theme, setPrefs, usePrefs } from "../prefs";
import { type PushState, forgetPush, pushState, turnOffPush, turnOnPush } from "../push";
import { inviteLink } from "./Dialogs";
import { List, Page, Row, Section } from "./Page";
import { Avatar, Badge, Button, Choice, Confirm, CopyText, Dialog, Problem, Select, When, useAction } from "./kit";
import { activityDetail } from "./activity";
import { PendingInvites } from "./PendingInvites";
import { useLoad } from "./useLoad";

export function Settings({ user, version, onSignedOut }: { user: User; version: string; onSignedOut: () => void }) {
  const t = useT();
  const { error, run } = useAction();
  const signOut = (everywhere: boolean) =>
    void run(async () => {
      await api.signOut(everywhere);
      await forgetPush().catch(() => undefined);
    }).then((ok) => ok && onSignedOut());
  return (
    <Page title={t.settings}>
      <div className="grid gap-2">
        <List>
          <Row>
            <Avatar name={user.name} />
            <span className="min-w-40 flex-1 truncate">
              <span className="font-medium">{user.name}</span>
              <span className="block text-soft">{user.is_admin ? t.hubOwner : t.member}</span>
            </span>
            <span className="flex flex-wrap gap-2">
              <Button onClick={() => signOut(false)}>{t.signOut}</Button>
              <Button variant="plain" onClick={() => signOut(true)}>
                {t.signOutEverywhere}
              </Button>
            </span>
          </Row>
        </List>
        <Problem>{error}</Problem>
      </div>
      <Appearance />
      <Notifications />
      <Passkeys />
      {user.is_admin && <People me={user.id} />}
      <Activity />
      <p className="text-sm text-soft">
        turtty {version} ·{" "}
        <a className="inline-block min-w-11 py-3 underline hover:text-ink mouse:py-1" href="/licenses.txt" target="_blank">
          {t.licenses}
        </a>
      </p>
    </Page>
  );
}

function Appearance() {
  const t = useT();
  const locale = useLocale();
  const { theme, terminalTheme, fontSize, screenReader } = usePrefs();
  const { error, run } = useAction();
  return (
    <Section title={t.appearance} detail={t.appearanceDetail}>
      <div className="flex flex-wrap gap-x-10 gap-y-4">
        <Select
          label={t.languageLabel}
          value={locale}
          options={LOCALES.map((tag) => ({ value: tag, name: LANGUAGES[tag], lang: tag }))}
          onChange={(value) =>
            void run(async () => {
              await loadLocale(value);
              setPrefs({ locale: value });
            })
          }
        />
        <Choice<Theme>
          compact
          label={t.theme}
          value={theme}
          options={[
            { value: "system", name: t.themes.system },
            { value: "light", name: t.themes.light },
            { value: "dark", name: t.themes.dark },
          ]}
          onChange={(value) => setPrefs({ theme: value })}
        />
        <Choice<TerminalTheme>
          compact
          label={t.terminalTheme}
          value={terminalTheme}
          options={[
            { value: "app", name: t.sameAsApp },
            { value: "light", name: t.themes.light },
            { value: "dark", name: t.themes.dark },
          ]}
          onChange={(value) => setPrefs({ terminalTheme: value })}
        />
        <Choice
          compact
          label={t.textSize}
          value={fontSize}
          options={FONT_SIZES.map((size) => ({ value: size, name: String(size) }))}
          onChange={(value) => setPrefs({ fontSize: value })}
        />
        <Choice
          compact
          label={t.screenReader}
          value={screenReader ? 1 : 0}
          options={[
            { value: 1, name: t.on },
            { value: 0, name: t.off },
          ]}
          onChange={(value) => setPrefs({ screenReader: value === 1 })}
        />
      </div>
      <Problem>{error}</Problem>
    </Section>
  );
}

function Notifications() {
  const t = useT();
  const { data: state, error, reload } = useLoad<PushState>(pushState);
  const action = useAction();
  const change = (run: () => Promise<void>) => void action.run(run).then(reload);
  const problems = { blocked: t.pushBlocked, install: t.pushInstall, unsupported: t.pushUnsupported };
  return (
    <Section
      title={t.notifications}
      detail={state && state in problems ? problems[state as keyof typeof problems] : t.pushDetail}
      action={
        state === "on" ? (
          <Button disabled={action.busy} onClick={() => change(turnOffPush)}>
            {t.turnOff}
          </Button>
        ) : (
          state === "off" && (
            <Button disabled={action.busy} onClick={() => change(turnOnPush)}>
              {t.turnOn}
            </Button>
          )
        )
      }
    >
      <Problem>{error ?? action.error}</Problem>
      {state === "on" && <p className="text-sm">{t.pushOn(<code>printf &apos;\a&apos;</code>)}</p>}
    </Section>
  );
}

function Passkeys() {
  const t = useT();
  const { data, error, reload } = useLoad(api.account);
  const [link, setLink] = useState<NewCode | null>(null);
  const [removing, setRemoving] = useState<Passkey | null>(null);
  const action = useAction();
  return (
    <Section
      title={t.passkeys}
      detail={
        data?.passkeys.length === 1 && t.secondDevice
      }
      action={
        <Button
          disabled={action.busy}
          onClick={() => void action.run(async () => setLink(await api.createCode({ kind: "device" })))}
        >
          {t.addDevice}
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
              {passkey.id === data.current_passkey && <span className="text-soft"> {t.thisSignIn}</span>}
              <span className="block text-soft">
                {passkey.last_used_at
                  ? t.lastUsed(<When at={passkey.last_used_at} />)
                  : t.added(<When at={passkey.created_at} />)}
              </span>
            </span>
            {data.passkeys.length > 1 && (
              <Button variant="danger" onClick={() => setRemoving(passkey)} aria-label={t.removeOne(passkey.name)}>
                {t.remove}
              </Button>
            )}
          </Row>
        ))}
      </List>
      {link && (
        <Dialog
          title={t.addDevice}
          onClose={() => {
            setLink(null);
            reload();
          }}
        >
          <p className="text-sm">
            {t.deviceLinkDetail}
          </p>
          <CopyText label={t.copyLink} text={inviteLink(link.code)} />
        </Dialog>
      )}
      {removing && (
        <Confirm
          title={t.removeTitle(removing.name)}
          action={t.remove}
          run={() => api.removePasskey(removing.id)}
          onClose={() => {
            setRemoving(null);
            reload();
          }}
        >
          {t.removePasskeyDetail}
        </Confirm>
      )}
    </Section>
  );
}

function People({ me }: { me: string }) {
  const t = useT();
  const { data, error, reload } = useLoad(api.users);
  const invites = useLoad(api.invites);
  const refresh = () => {
    reload();
    invites.reload();
  };
  const [link, setLink] = useState<NewCode | null>(null);
  const [removing, setRemoving] = useState<Account | null>(null);
  const action = useAction();
  return (
    <Section
      title={t.people}
      action={
        <Button
          disabled={action.busy}
          onClick={() => void action.run(async () => setLink(await api.createCode({ kind: "invite" })))}
        >
          {t.invite}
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
                {account.is_admin && `${t.hubOwner}, `}
                {t.machineCount(account.machines)}
              </span>
            </span>
            {account.id !== me && (
              <Button variant="danger" onClick={() => setRemoving(account)} aria-label={t.removeOne(account.name)}>
                {t.remove}
              </Button>
            )}
          </Row>
        ))}
      </List>
      <PendingInvites
        invites={invites.data?.filter((invite) => invite.machine_id === null) ?? []}
        onChanged={refresh}
      />
      {link && (
        <Dialog
          title={t.invite}
          onClose={() => {
            setLink(null);
            refresh();
          }}
        >
          <p className="text-sm">
            {t.inviteDetail}
          </p>
          <CopyText label={t.copyLink} text={inviteLink(link.code)} />
        </Dialog>
      )}
      {removing && (
        <Confirm
          title={t.removeTitle(removing.name)}
          action={t.remove}
          run={() => api.removeUser(removing.id)}
          onClose={() => {
            setRemoving(null);
            refresh();
          }}
        >
          {t.removeUserDetail}
        </Confirm>
      )}
    </Section>
  );
}

function Activity() {
  const t = useT();
  const { data, error } = useLoad(api.audit);
  const [all, setAll] = useState(false);
  const entries = all ? data : data?.slice(0, 10);
  return (
    <Section title={t.activity} detail={t.activityDetail}>
      <Problem>{error}</Problem>
      <List>
        {entries?.map((entry, index) => (
          <Row key={index}>
            <span className="min-w-0 flex-1">
              {t.actions[entry.action] ?? entry.action}
              <span className="text-soft">
                {[activityDetail(entry, t), entry.machine, entry.user].filter(Boolean).map((part) => ` · ${part}`)}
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
          <Button onClick={() => setAll(true)}>{t.showAll}</Button>
        </div>
      )}
    </Section>
  );
}
