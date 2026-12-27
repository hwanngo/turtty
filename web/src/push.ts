import { api } from "./api";
import { go } from "./route";

export type PushState =
  | "on"
  | "off"
  /** The person refused, or the browser did for them. Only its settings can undo that. */
  | "blocked"
  /** iOS allows notifications only for apps on the home screen. */
  | "install"
  | "unsupported";

const isApple = () =>
  /iPhone|iPad/.test(navigator.userAgent) || (/Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1);

const isSupported = () => "serviceWorker" in navigator && "PushManager" in window && "Notification" in window;

async function subscription(): Promise<PushSubscription | null> {
  const registration = await navigator.serviceWorker.getRegistration();
  return (await registration?.pushManager.getSubscription()) ?? null;
}

export async function pushState(): Promise<PushState> {
  if (!isSupported()) return isApple() ? "install" : "unsupported";
  if (Notification.permission === "denied") return "blocked";
  return Notification.permission === "granted" && (await subscription()) ? "on" : "off";
}

export function toBase64Url(bytes: ArrayBuffer): string {
  const text = btoa(String.fromCharCode(...new Uint8Array(bytes)));
  return text.replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
}

async function register(created: PushSubscription) {
  const [key, auth] = [created.getKey("p256dh"), created.getKey("auth")];
  if (!key || !auth) throw new Error("This browser does not support notifications.");
  await api.subscribe({ endpoint: created.endpoint, public_key: toBase64Url(key), auth: toBase64Url(auth) });
}

async function subscribe() {
  const { public_key } = await api.pushKey();
  const registration = await navigator.serviceWorker.register("/sw.js");
  await navigator.serviceWorker.ready;
  let current = await registration.pushManager.getSubscription();
  const key = current?.options.applicationServerKey;
  // Made for another hub at this address, so ours could not use it.
  if (current && (!key || toBase64Url(key) !== public_key)) {
    await current.unsubscribe();
    current = null;
  }
  try {
    current ??= await registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: public_key });
  } catch (cause) {
    throw new Error("The browser could not reach its notification service.", { cause });
  }
  await register(current);
}

/** Call it from a click, or browsers will not ask. */
export async function turnOnPush() {
  // First, because Safari forgets the click once something else was awaited.
  if ((await Notification.requestPermission()) !== "granted") return;
  await subscribe();
}

export async function turnOffPush() {
  const current = await subscription();
  if (!current) return;
  await api.unsubscribe(current.endpoint);
  await current.unsubscribe();
}

/** After signing out, when the hub has forgotten the subscription already. */
export async function forgetPush() {
  if (isSupported()) await (await subscription())?.unsubscribe();
}

/** Ties an existing subscription to the current sign-in, so that signing out ends it. */
export async function renewPush() {
  if ((await pushState()) === "on") await subscribe();
}

/** Opens what a clicked notification is about. */
export function followNotifications(): () => void {
  if (!("serviceWorker" in navigator)) return () => undefined;
  const follow = (event: MessageEvent<{ open?: unknown } | null>) => {
    const link = event.data?.open;
    if (typeof link === "string" && link.startsWith("#/")) go(link);
  };
  navigator.serviceWorker.addEventListener("message", follow);
  return () => navigator.serviceWorker.removeEventListener("message", follow);
}
