import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@fontsource-variable/hanken-grotesk/wght.css";
import "@xterm/xterm/css/xterm.css";
import "./index.css";
import { App } from "./App";
import { currentLocale, loadLocale, wantedLocale } from "./i18n";
import { followPrefs, usePrefs } from "./prefs";
import { followNotifications } from "./push";

const applyPrefs = () => {
  const { theme } = usePrefs.getState();
  const page = document.documentElement;
  // Every colour is defined for both schemes, so choosing one is enough.
  page.style.colorScheme = theme === "system" ? "" : theme;
  page.lang = currentLocale();
  // The browser's own bars follow the page; each tag was written for one of the two schemes.
  const [light, dark] = document.querySelectorAll<HTMLMetaElement>('meta[name="theme-color"]');
  if (light && dark) {
    light.media = theme === "system" ? "(prefers-color-scheme: light)" : theme === "light" ? "all" : "not all";
    dark.media = theme === "system" ? "(prefers-color-scheme: dark)" : theme === "dark" ? "all" : "not all";
  }
};
usePrefs.subscribe(applyPrefs);
followPrefs((next) => loadLocale(wantedLocale(next)));
followNotifications();

const root = document.getElementById("root");
if (root) {
  // First, so that nothing appears in English for a moment. If it fails, English it is.
  await loadLocale(wantedLocale()).catch(() => undefined);
  applyPrefs();
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
