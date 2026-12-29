import { type ReactNode, useEffect, useState } from "react";
import { ApiError, type CodeDetails, type HubState, api, messageOf, register, signIn } from "../api";
import { useT } from "../i18n";
import { go } from "../route";
import { Button, Field, Icon, Problem, useAction } from "./kit";

function Card({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="grid min-h-dvh bg-page wide:grid-cols-[minmax(24rem,2fr)_3fr] wide:p-3">
      <main className="grid content-between gap-8 p-6 wide:p-8">
        <div className="flex items-center gap-2.5">
          <img src="/icon.svg" alt="" className="size-7" />
          <span className="font-semibold">turtty</span>
        </div>
        <div className="mx-auto grid w-full max-w-sm gap-5">
          <h1 className="text-3xl leading-tight font-semibold tracking-tight text-balance">{title}</h1>
          {children}
        </div>
        <p className="text-sm text-soft">{location.host}</p>
      </main>
      <Stage />
    </div>
  );
}

/** What the product is, set like the thing it shows: a terminal with tmux's status line. */
function Stage() {
  const t = useT();
  return (
    <div
      aria-hidden="true"
      className="hidden flex-col overflow-hidden rounded-xl border border-line bg-stage font-mono text-ink wide:flex"
    >
      <p className="flex flex-1 items-center p-10 text-3xl leading-snug lg:p-16 lg:text-5xl lg:leading-snug">
        <span>
          {t.tagline[0]}
          <br />
          {t.tagline[1]}
          <span className="cursor ml-3 inline-block h-[1.05em] w-[0.6em] translate-y-[0.18em] bg-accent" />
        </span>
      </p>
      <p className="flex justify-between gap-4 bg-accent px-3 py-1 text-sm text-accent-ink">
        <span>[hub] 0:sign-in*</span>
        <span className="truncate">{location.hostname}</span>
      </p>
    </div>
  );
}

export function SignIn({ setup, onDone }: { setup: boolean; onDone: () => void }) {
  const t = useT();
  const { busy, error, run } = useAction();
  if (setup) {
    return (
      <Card title={t.noOwner}>
        <p className="text-sm text-soft">
          {t.noOwnerDetail}
        </p>
        <code className="rounded-lg border border-line bg-panel px-3 py-2 text-sm">turtty setup-code</code>
        <p className="text-sm text-soft">{t.noOwnerCloudflare}</p>
        <EnterCode />
      </Card>
    );
  }
  return (
    <Card title={t.signInTitle}>
      <Button variant="primary" disabled={busy} onClick={() => void run(() => signIn()).then((ok) => ok && onDone())}>
        <Icon name="key" className="size-4.5" /> {t.signIn}
      </Button>
      <Problem>{error}</Problem>
      <details className="text-sm text-soft">
        <summary className="py-2">{t.newHere}</summary>
        <div className="grid gap-3 pt-2">
          <p>
            {t.newHereDetail}
          </p>
          <EnterCode />
        </div>
      </details>
    </Card>
  );
}

function EnterCode() {
  const t = useT();
  const [code, setCode] = useState("");
  return (
    <form
      className="grid gap-3"
      onSubmit={(event) => {
        event.preventDefault();
        go(`#/join/${encodeURIComponent(code.trim().split("/").at(-1) ?? "")}`);
      }}
    >
      <Field
        label={t.linkOrCode}
        value={code}
        onChange={(event) => setCode(event.target.value)}
        autoComplete="off"
        autoCapitalize="none"
        spellCheck={false}
        required
      />
      <Button type="submit">{t.continue}</Button>
    </form>
  );
}

export function Join({ code, state, onDone }: { code: string; state: HubState; onDone: () => void }) {
  const t = useT();
  const [details, setDetails] = useState<CodeDetails | null>(null);
  const [problem, setProblem] = useState<{ message: string; passing: boolean } | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [name, setName] = useState("");
  const { busy, error, run } = useAction();

  useEffect(() => {
    let current = true;
    api.inspect(code).then(
      (found) => current && setDetails(found),
      (failure: unknown) => {
        // Without a connection, too soon, or a fault of the hub: none says anything about the link.
        const { status } = failure instanceof ApiError ? failure : { status: 0 };
        const passing = status === 0 || status === 429 || status >= 500;
        if (current) setProblem({ message: messageOf(failure), passing });
      },
    );
    return () => {
      current = false;
    };
  }, [code, attempt]);

  const finish = (action: () => Promise<unknown>) =>
    void run(action).then((ok) => {
      if (!ok) return;
      go("#/", true);
      onDone();
    });

  if (problem?.passing) {
    return (
      <Card title={t.checkingLink}>
        <Problem>{problem.message}</Problem>
        <Button
          variant="primary"
          onClick={() => {
            setProblem(null);
            setAttempt(attempt + 1);
          }}
        >
          {t.tryAgain}
        </Button>
      </Card>
    );
  }
  if (problem) {
    return (
      <Card title={t.badLink}>
        <p className="text-sm text-soft">{problem.message} {t.badLinkDetail}</p>
        <Button onClick={() => go("#/", true)}>{t.toStart}</Button>
      </Card>
    );
  }
  if (!details) return <Card title={t.checkingLink}>{null}</Card>;
  if (details.kind === "pair") {
    return (
      <Card title={t.pairTitle}>
        <p className="text-sm text-soft">{t.pairDetail}</p>
        <code className="rounded-lg border border-line bg-panel px-3 py-2 text-sm break-all">
          turtty pair {location.origin} {code}
        </code>
      </Card>
    );
  }

  const invited = details.kind === "invite";
  const invitation =
    details.machine && t.invites(details.inviter ?? "", details.role ?? "viewer", details.machine);
  if (invited && invitation && state.user) {
    return (
      <Card title={invitation}>
        <p className="text-sm text-soft">{t.signedInAs(state.user.name)}</p>
        <Button variant="primary" disabled={busy} onClick={() => finish(() => api.acceptInvite(code))}>
          {t.accept}
        </Button>
        <Problem>{error}</Problem>
        <Button onClick={() => go("#/", true)}>{t.notNow}</Button>
      </Card>
    );
  }

  const newAccount = invited || state.setup_required;
  let title = t.addThisDevice;
  if (details.kind === "setup") title = state.setup_required ? t.createOwner : t.restoreOwner;
  else if (invitation) title = invitation;
  else if (invited) title = t.invitesHub(details.inviter ?? "");
  return (
    <Card title={title}>
      <form
        className="grid gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          finish(() => register(code, newAccount ? name : undefined));
        }}
      >
        {newAccount && (
          <Field
            label={t.yourName}
            hint={t.yourNameHint}
            value={name}
            onChange={(event) => setName(event.target.value)}
            autoComplete="name"
            maxLength={64}
            required
          />
        )}
        <Button type="submit" variant="primary" disabled={busy}>
          <Icon name="key" className="size-4.5" /> {t.createPasskey}
        </Button>
        <Problem>{error}</Problem>
      </form>
      <p className="text-sm text-soft">
        {t.passkeyDetail}
      </p>
      {details.kind === "setup" && !state.setup_required && (
        <p className="text-sm text-warn">{t.restoreWarning}</p>
      )}
      {invited && details.machine && (
        <Button disabled={busy} onClick={() => void run(() => signIn()).then((ok) => ok && onDone())}>
          {t.haveAccount}
        </Button>
      )}
    </Card>
  );
}
