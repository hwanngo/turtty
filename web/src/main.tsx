import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@fontsource-variable/hanken-grotesk/wght.css";
import "@xterm/xterm/css/xterm.css";
import "./index.css";
import { App } from "./App";
import { currentLocale } from "./i18n";
import { usePrefs } from "./prefs";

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
applyPrefs();
usePrefs.subscribe(applyPrefs);

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
