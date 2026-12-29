import { translateError } from "./i18n";
import type { Role } from "./protocol";

export interface User {
  id: string;
  name: string;
  is_admin: boolean;
}
export interface HubState {
  setup_required: boolean;
  user: User | null;
  version: string;
}
export interface Machine {
  id: string;
  name: string;
  hostname: string;
  os_user: string;
  fingerprint: string;
  created_at: number;
  last_seen_at: number | null;
  owner: string;
  role: Role | "owner";
  online: boolean;
  /** Whether this person wants notifications from it. */
  alerts: boolean;
}
export interface Passkey {
  id: string;
  name: string;
  created_at: number;
  last_used_at: number | null;
}
export interface Member {
  id: string;
  name: string;
  role: Role;
}
export interface Account {
  id: string;
  name: string;
  is_admin: number;
  machines: number;
}
export interface AuditEntry {
  at: number;
  action: string;
  detail: string;
  user: string | null;
  machine: string | null;
}
export interface Invite {
  id: string;
  /** Null for an invitation to the hub alone. */
  machine_id: string | null;
  role: Role | null;
  created_at: number;
  expires_at: number;
}
export interface CodeDetails {
  kind: "setup" | "device" | "invite" | "pair";
  inviter?: string;
  machine?: string | null;
  role?: Role | null;
}
export interface SavedCommand {
  id: string;
  name: string;
  text: string;
  /** 1 to press Enter after it. */
  enter: number;
}
export interface NewCode {
  code: string;
  expires_at: number;
}

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  constructor(status: number, code: string, message: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

let onSignedOut: () => void = () => undefined;
export function whenSignedOut(callback: () => void) {
  onSignedOut = callback;
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  let response: Response;
  try {
    response = await fetch(`/api/${path}`, {
      method,
      ...(body === undefined ? {} : { body: JSON.stringify(body), headers: { "content-type": "application/json" } }),
    });
  } catch {
    throw new ApiError(0, "network", "Cannot reach the hub. Check your connection.");
  }
  const reply: unknown = await response.json().catch(() => null);
  if (response.ok) return reply as T;
  const failure = reply as { error?: string; message?: string } | null;
  const message = failure?.message ?? `The hub answered with status ${response.status}.`;
  if (response.status === 401) onSignedOut();
  throw new ApiError(response.status, failure?.error ?? "unknown", message);
}

/** Runs a change, asking for this account's passkey first if the last check is too old. */
async function verified<T>(run: () => Promise<T>): Promise<T> {
  try {
    return await run();
  } catch (error) {
    if (!(error instanceof ApiError) || error.code !== "verification_required") throw error;
    await signIn(true).catch((failure: unknown) => {
      if (!(failure instanceof ApiError) || failure.code !== "wrong_account") throw failure;
      throw new ApiError(failure.status, failure.code, "That passkey belongs to another account. Use one of yours.");
    });
    return run();
  }
}

async function ceremony<T>(run: () => Promise<T>): Promise<T> {
  if (!("PublicKeyCredential" in window) || !("parseCreationOptionsFromJSON" in PublicKeyCredential)) {
    throw new ApiError(0, "unsupported", "This browser is too old for passkeys. Update it and try again.");
  }
  try {
    return await run();
  } catch (error) {
    if (error instanceof DOMException) {
      const message =
        error.name === "InvalidStateError"
          ? "This device already has a passkey for this account."
          : "The passkey request was cancelled or timed out.";
      throw new ApiError(0, "cancelled", message);
    }
    throw error;
  }
}

/** `verify` only checks that the signed-in person is there; it never changes the account. */
export function signIn(verify = false): Promise<void> {
  return ceremony(async () => {
    const options = await request<{ publicKey: PublicKeyCredentialRequestOptionsJSON }>("POST", "login/start", {
      ...(verify && { verify }),
    });
    const publicKey = PublicKeyCredential.parseRequestOptionsFromJSON(options.publicKey);
    const credential = (await navigator.credentials.get({ publicKey })) as PublicKeyCredential;
    await request("POST", "login/finish", credential.toJSON());
  });
}

export function register(code: string, name: string | undefined): Promise<void> {
  return ceremony(async () => {
    const options = await request<{ publicKey: PublicKeyCredentialCreationOptionsJSON }>("POST", "register/start", {
      code,
      name,
    });
    const publicKey = PublicKeyCredential.parseCreationOptionsFromJSON(options.publicKey);
    const credential = (await navigator.credentials.create({ publicKey })) as PublicKeyCredential;
    await request("POST", "register/finish", { credential: credential.toJSON(), passkey_name: deviceName() });
  });
}

/** A recognisable default for the list of passkeys. */
function deviceName(): string {
  const agent = navigator.userAgent;
  const devices: [RegExp, string][] = [
    [/iPhone/, "iPhone"],
    [/iPad/, "iPad"],
    [/Android/, "Android"],
    [/Macintosh/, "Mac"],
    [/Windows/, "Windows"],
    [/Linux/, "Linux"],
  ];
  return devices.find(([pattern]) => pattern.test(agent))?.[1] ?? "Passkey";
}

const id = encodeURIComponent;

export const api = {
  state: () => request<HubState>("GET", "state"),
  signOut: (everywhere: boolean) => request("POST", everywhere ? "logout/all" : "logout", {}),
  account: () => request<{ passkeys: Passkey[]; current_passkey: string }>("GET", "account"),
  removePasskey: (key: string) => verified(() => request("DELETE", `passkeys/${id(key)}`)),
  machines: () => request<Machine[]>("GET", "machines"),
  renameMachine: (machine: string, name: string) => request("PATCH", `machines/${id(machine)}`, { name }),
  setAlerts: (machine: string, enabled: boolean) => request("PATCH", `machines/${id(machine)}/alerts`, { enabled }),
  removeMachine: (machine: string) => verified(() => request("DELETE", `machines/${id(machine)}`)),
  members: (machine: string) => request<Member[]>("GET", `machines/${id(machine)}/members`),
  setRole: (machine: string, user: string, role: Role) =>
    verified(() => request("PATCH", `machines/${id(machine)}/members/${id(user)}`, { role })),
  removeMember: (machine: string, user: string) =>
    verified(() => request("DELETE", `machines/${id(machine)}/members/${id(user)}`)),
  createCode: (body: { kind: "device" | "pair" | "invite"; machine_id?: string; role?: Role }) =>
    verified(() => request<NewCode>("POST", "codes", body)),
  inspect: (code: string) => request<CodeDetails>("POST", "invites/inspect", { code }),
  acceptInvite: (code: string) => request("POST", "invites/accept", { code }),
  invites: () => request<Invite[]>("GET", "invites"),
  cancelInvite: (invite: string) => request("DELETE", `invites/${id(invite)}`),
  users: () => request<Account[]>("GET", "users"),
  removeUser: (user: string) => verified(() => request("DELETE", `users/${id(user)}`)),
  commands: () => request<SavedCommand[]>("GET", "commands"),
  saveCommand: (command: string | null, body: { name: string; text: string; enter: boolean }) =>
    command === null ? request("POST", "commands", body) : request("PATCH", `commands/${id(command)}`, body),
  removeCommand: (command: string) => request("DELETE", `commands/${id(command)}`),
  pushKey: () => request<{ public_key: string }>("GET", "push"),
  subscribe: (body: { endpoint: string; public_key: string; auth: string }) => request("POST", "push", body),
  unsubscribe: (endpoint: string) => request("DELETE", "push", { endpoint }),
  audit: () => request<AuditEntry[]>("GET", "audit"),
};

export function messageOf(error: unknown): string {
  return translateError(error instanceof Error ? error.message : "");
}
