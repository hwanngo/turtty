import { type ReactNode, useEffect, useState } from "react";
import { type CodeDetails, type HubState, api, messageOf, register, signIn } from "../api";
import { go } from "../route";
import { Button, Field, Problem, useAction } from "./kit";

function Card({ title, children }: { title: string; children: ReactNode }) {
  return (
    <main className="grid min-h-dvh place-items-center p-4">
      <div className="grid w-full max-w-sm gap-5">
        <div className="flex items-center gap-2.5">
          <img src="/icon.svg" alt="" className="size-8" />
          <span className="font-semibold">tmux-browser</span>
        </div>
        <h1 className="text-xl font-semibold text-balance">{title}</h1>
        {children}
      </div>
    </main>
  );
}

export function SignIn({ setup, onDone }: { setup: boolean; onDone: () => void }) {
  const { busy, error, run } = useAction();
  if (setup) {
    return (
      <Card title="This hub has no owner yet">
        <p className="text-sm text-soft">
          Open the setup link printed when the hub started. To get a new one, run this on the hub's machine:
        </p>
        <code className="rounded-md border border-line bg-panel px-3 py-2 text-sm">tmux-browser setup-code</code>
        <p className="text-sm text-soft">On Cloudflare, use the setup code you chose when deploying.</p>
        <EnterCode />
      </Card>
    );
  }
  return (
    <Card title="Sign in to reach your terminals">
      <Button variant="primary" disabled={busy} onClick={() => void run(signIn).then((ok) => ok && onDone())}>
        Sign in with a passkey
      </Button>
      <Problem>{error}</Problem>
      <details className="text-sm text-soft">
        <summary className="py-2">New here, or on a new device?</summary>
        <div className="grid gap-3 pt-2">
          <p>
            Open the invitation you were sent. For a new device, choose “Add a device” in the settings of a browser
            that is already signed in.
          </p>
          <EnterCode />
        </div>
      </details>
    </Card>
  );
}

function EnterCode() {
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
        label="Link or code"
        value={code}
        onChange={(event) => setCode(event.target.value)}
        autoComplete="off"
        autoCapitalize="none"
        spellCheck={false}
        required
      />
      <Button type="submit">Continue</Button>
    </form>
  );
}

export function Join({ code, state, onDone }: { code: string; state: HubState; onDone: () => void }) {
  const [details, setDetails] = useState<CodeDetails | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [name, setName] = useState("");
  const { busy, error, run } = useAction();

  useEffect(() => {
    let current = true;
    api.inspect(code).then(
      (found) => current && setDetails(found),
      (failure: unknown) => current && setProblem(messageOf(failure)),
    );
    return () => {
      current = false;
    };
  }, [code]);

  const finish = (action: () => Promise<unknown>) =>
    void run(action).then((ok) => {
      if (!ok) return;
      go("#/", true);
      onDone();
    });

  if (problem) {
    return (
      <Card title="This link does not work">
        <p className="text-sm text-soft">{problem} Links work once and expire, so ask for a new one.</p>
        <Button onClick={() => go("#/", true)}>Go to the start page</Button>
      </Card>
    );
  }
  if (!details) return <Card title="Checking the link…">{null}</Card>;
  if (details.kind === "pair") {
    return (
      <Card title="This code connects a machine">
        <p className="text-sm text-soft">Run this on the machine you want to add:</p>
        <code className="rounded-md border border-line bg-panel px-3 py-2 text-sm break-all">
          tmux-browser pair {location.origin} {code}
        </code>
      </Card>
    );
  }

  const invited = details.kind === "invite";
  const access = details.role === "operator" ? "control" : "watch";
  if (invited && details.machine && state.user) {
    return (
      <Card title={`${details.inviter} invites you to ${access} ${details.machine}`}>
        <p className="text-sm text-soft">You are signed in as {state.user.name}.</p>
        <Button variant="primary" disabled={busy} onClick={() => finish(() => api.acceptInvite(code))}>
          Accept
        </Button>
        <Problem>{error}</Problem>
        <Button onClick={() => go("#/", true)}>Not now</Button>
      </Card>
    );
  }

  const newAccount = invited || state.setup_required;
  let title = "Add this device to your account";
  if (details.kind === "setup") title = state.setup_required ? "Create the owner account" : "Restore the owner account";
  else if (details.machine) title = `${details.inviter} invites you to ${access} ${details.machine}`;
  else if (invited) title = `${details.inviter} invites you to this hub`;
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
            label="Your name"
            hint="People you share machines with see this name."
            value={name}
            onChange={(event) => setName(event.target.value)}
            autoComplete="name"
            maxLength={64}
            required
          />
        )}
        <Button type="submit" variant="primary" disabled={busy}>
          Create a passkey
        </Button>
        <Problem>{error}</Problem>
      </form>
      <p className="text-sm text-soft">
        A passkey replaces a password. Your device keeps it and asks for your fingerprint, face or PIN.
      </p>
      {details.kind === "setup" && !state.setup_required && (
        <p className="text-sm text-warn">This signs the owner out of every other browser.</p>
      )}
      {invited && details.machine && (
        <Button disabled={busy} onClick={() => void run(signIn).then((ok) => ok && onDone())}>
          I already have an account
        </Button>
      )}
    </Card>
  );
}
