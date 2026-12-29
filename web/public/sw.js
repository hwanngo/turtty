// Shows notifications and nothing else: the app is always loaded from the hub.

const text = (value) => (typeof value === "string" ? value : "");

/** Browsers withdraw the permission if a message shows nothing, so this never fails. */
function read(event) {
  try {
    return event.data.json() ?? {};
  } catch {
    return {};
  }
}

self.addEventListener("install", () => self.skipWaiting());

self.addEventListener("push", (event) => {
  const { machine, session, title, body, at } = read(event);
  const link = machine && session ? `#/m/${encodeURIComponent(machine)}/${encodeURIComponent(session)}` : "#/";
  event.waitUntil(
    self.registration.showNotification(text(title) || "turtty", {
      body: text(body),
      icon: "/icon-192.png",
      // A newer bell of the same session replaces the older one, with a sound.
      tag: link,
      renotify: true,
      timestamp: Number.isFinite(at) ? at * 1000 : Date.now(),
      data: { link },
    }),
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const link = event.notification.data?.link ?? "#/";
  const open = async () => {
    const all = await self.clients.matchAll({ type: "window", includeUncontrolled: true });
    // The list of licenses is a window of ours too.
    const windows = all.filter((client) => new URL(client.url).pathname === "/");
    const app = windows.find((client) => client.focused) ?? windows[0];
    if (!app) return self.clients.openWindow(`/${link}`);
    // Loading the page again would drop its terminals.
    app.postMessage({ open: link });
    return app.focus();
  };
  event.waitUntil(open());
});
