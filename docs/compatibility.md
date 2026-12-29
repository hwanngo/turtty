# Configuration and compatibility

The service reads `~/.config/turtty/config.toml`. Without that file it uses your normal tmux server and offers one preset, **Shell**. Unknown settings are errors, so that a typo cannot leave a machine more open than you intended. Restart the service after a change; `turtty status` checks the file.

```toml
# Put before the commands that start sessions; see "Outliving the service" below.
# launcher = []

# The most any browser may do on this machine, whatever the hub says: "viewer" or "operator".
max_role = "operator"

[tmux]
program = "tmux"          # name or full path
# socket_name = "work"    # as in `tmux -L work`

# Files sent from the web app. Operators only.
[uploads]
enabled = true
max_size_mb = 20                    # 1 to 1000
directory = "~/.cache/turtty/uploads"

# The choices in New session. Listing any replaces the default Shell.
[[presets]]
name = "Shell"            # no command: your login shell

[[presets]]
name = "Notes"
command = ["nvim", "."]
directory = "~/notes"     # default: home directory

[[presets]]
name = "Agents"
backend = "herdr"
```

A preset runs in tmux unless it says otherwise. Commands are lists of words, not shell lines; use `["sh", "-c", "..."]` for shell syntax. They can only be defined here, never from the web app.

## tmux

Version 3.2 or later. Existing sessions appear in the web app, and new ones are ordinary tmux sessions that use your own `tmux.conf`.

- **Window size** follows tmux's own `window-size` option. With the default, `latest`, a window takes the size of the client used last, so your desktop terminal may shrink while you type on a phone.
- **Viewers** never change the size and cannot type. They do see everything in the session.
- **Mouse:** `set -g mouse on` lets you scroll and select panes. Hold Shift to select text in the browser instead, or Option on macOS.
- **Session list:** shows the program in the front pane, the last output of the current window, and a dot when a window rang the bell. tmux clears the dot once somebody looks at that window. While a session is open anywhere, a bell in the window on screen leaves no dot, as it was seen; open tabs keep their own. The list refreshes every 10 seconds.
- **Clipboard:** text copied inside tmux reaches the browser with `set -g set-clipboard on`. The page shows the text and asks before it touches your clipboard. Programs can never read it. Pasted text loses its control characters, except tabs and line ends, so that it cannot act as if you had typed it.
- **Emoji and flags** take the room that current versions of tmux give them. Before tmux 3.6, text after some of them can be a column off.
- **Alt on a Mac:** Option types characters such as `∫`, as in other apps. For a shortcut with Alt, press Esc first, then the key.
- **Links:** a program can give a link a text that is not its address. The page then shows the address and asks before it opens it.
- **Keyboard:** ⌘K on macOS, or Ctrl+Shift+K elsewhere, opens a search for sessions, machines and actions, also while you type in a terminal.
- **Text size**, theme and language are in the settings and kept per browser. Everything, terminals included, uses the colours of [Catppuccin](https://catppuccin.com): Latte when light, Mocha when dark. Terminals follow the app unless they are given a theme of their own. Text that would be hard to read on its background is made lighter or darker.
- **Screen readers:** turn on *Screen reader support* in the settings. New output is then announced, and the lines on screen can be read one by one. It is off by default, because it gives the browser more to do. It is tested for what it hands to the browser, not yet with a screen reader.
- **Font:** terminals use CaskaydiaCove Nerd Font Mono. It is included with its icons, so nothing has to be installed on the device you browse from. Ligatures are left out.
- **Scrollback** belongs to tmux. **Read and search** fetches it, up to the latest 50,000 lines or 2 MiB of the pane in front, and shows it as plain text to search, select and copy. How much there is depends on tmux's `history-limit`, which is 2,000 lines unless you change it. Viewers get only what is on their screen, because the rest may be from before you shared the machine.
- **Windows:** the button lists the session's windows. On touch devices, a quick swipe sideways over the terminal goes to the next or previous one. As in tmux, this changes the window for everyone attached to the session.
- **Renaming** a session in the list renames it in tmux.

### Files and images

Drop files on a terminal, paste a screenshot, or use **Send files**. They are stored on the machine, and their paths are typed at the prompt, without Enter. Programs such as coding agents read an image from its path.

Files are kept in `~/.cache/turtty/uploads`, which only your user can open, under names that start with a random part. Each new one removes those older than 7 days, so move what you want to keep. Set `enabled = false` to take none.

### Saved commands

What you type often can be saved once and typed on all your devices with a press, with or without Enter. Saved commands belong to your account, not to a machine, and nobody else sees them. The hub stores them as plain text: leave out passwords. You can keep 100.

### Other tmux servers

The service talks to one tmux server, by default the one that plain `tmux` uses. If your sessions are missing:

- For a server started with `tmux -L work`, set `socket_name = "work"`.
- If your shell sets `TMUX_TMPDIR`, or `XDG_CONFIG_HOME` where your `tmux.conf` is, the service needs the same value. `turtty service install` takes it from the shell it runs in, so repeat that command after a change.

With `destroy-unattached on`, tmux ends a new session before the browser can open it. **New session** needs that option off.

### Outliving the service

systemd ends everything a service started when the service stops. So that sessions created in the browser survive a restart of turtty, it starts them in a scope of their own when it runs under systemd:

```toml
launcher = ["systemd-run", "--user", "--scope", "--quiet", "--collect", "--"]
```

From systemd 254 it also adds `--expand-environment=no`, because newer versions would otherwise replace `${...}` in your commands. This is the default there; elsewhere, nothing is put before the command. Set `launcher` to a list of words to use something else, for example to add `--slice=work.slice`, or to `[]` to start sessions directly. It goes at the top of the file, before the first `[section]`, and applies to tmux and herdr.

## Notifications

Turn them on in Settings, separately on each device. When a tmux session rings the bell and you are not looking at it, the device shows the session's and the machine's name, and tapping opens the session. Many programs ring when they need you; for any other command, add the bell yourself:

```sh
make; printf '\a'
```

Or say what happened. Inside tmux, on a machine that runs the service:

```sh
make && turtty notify "Build is ready" || turtty notify "Build failed"
```

The words become the notification's text. Add `--session NAME` to use it outside tmux, for example from cron. It reaches the same people as a bell, but also when nobody has looked at the session since the last one.

- **Which machines:** your own from the start, those shared with you only if you ask for it. The switch is on each machine's page.
- **How soon:** within about 5 seconds. A session's bell notifies at most once a minute and `turtty notify` 15 times an hour, a machine 30 times an hour in all. Of several notices within 5 seconds, the last one counts.
- **Not noticed:** a bell in a window that is on screen in another terminal, because tmux counts it as seen, and bells in herdr.
- **iPhone and iPad:** iOS 16.4 or later, and only after you add the page to the home screen and open it from there.
- **Until when:** signing out ends them on that device. A sign-in that merely expires does not.
- The device has to reach the hub by `https://`, except on the hub's own machine.

## herdr

Set `backend = "herdr"` on a preset to create native [herdr](https://github.com/herdrdev/herdr) sessions. Running herdr sessions are then listed beside those from tmux. Set `program` under `[herdr]` if it is not on the service's `PATH`:

```toml
[herdr]
program = "/opt/homebrew/bin/herdr"
```

- Written for herdr 0.9.5, from its source, and tested against a stand-in that mimics its command line, not yet against herdr itself.
- Names may contain letters, digits, `.`, `_` and `-`.
- herdr cannot ignore a client's size, so a viewer's window can influence the layout until somebody interacts with it.
- Stopped sessions are not listed. herdr remembers their layout, but their programs are gone.

## DSH

DeepSeek Harness (`dsh`) has no terminal interface of its own: its releases contain web, headless and SDK profiles. If you have installed a terminal profile, run it in tmux:

```toml
[[presets]]
name = "DSH"
command = ["dsh", "--profile", "tui"]
```

The sessions then behave like any other tmux session.

## Windows

There is no version for Windows. A browser on Windows works like any other. To reach a Windows machine, WSL2 should work: install the Linux version inside it, with systemd turned on, which current versions do by themselves. Nobody has tested this yet. Keep in mind that Windows stops a WSL2 distribution when nothing uses it, and the service with it.

## Browsers

Current versions of Chrome, Edge, Firefox and Safari. Passkey support requires Chrome or Edge 129, Firefox 120, or Safari 18.4. The automated tests run in Chromium only.

On touch devices:

- A row of keys adds Esc, Tab, Ctrl, arrows, Paste, Page Up and more. Swipe it sideways for the rest. Tap Ctrl, then a letter or an arrow; hold an arrow to repeat it.
- Swipe the terminal to scroll. This needs the mouse to be on in tmux, which recent versions do by themselves.
- **Read and search** shows the terminal's text, to copy with the device's own selection.
- A quick swipe sideways goes to another tmux window. Start it away from the edge, where phones go back a page.
- Add the page to the home screen to use the whole display.

## Languages

The web app speaks English, Spanish, Portuguese (Brazil), Vietnamese, Chinese (Simplified) and Japanese. It follows the browser until you choose one in the settings. Browsers set to Traditional Chinese get their next language, or English. Messages from tmux, herdr and the command line stay in English.

No native speaker has checked the Spanish, Portuguese, Chinese and Japanese texts yet. Corrections are welcome in `web/src/i18n/`.

To add a language, copy `web/src/i18n/vi.tsx` and translate it, add its tag to `LOCALES` (`web/src/prefs.ts`), and its name and file to `web/src/i18n/index.ts`. Add it to the lists in `i18n.test.ts` and `web/e2e/devices.spec.ts` too. The build or the tests fail while a text is missing. Error messages are matched by their English text; those without a translation appear in English. Browsers load only the language they show.

## Limits

| | |
| --- | --- |
| Interruption after which a terminal continues where it stopped | 2 minutes. After that the screen is redrawn instead |
| Output held for a browser that is slow or away | 512 KiB per terminal. Then its tmux client waits; nothing is lost |
| Output of a terminal nobody can see, in another tab or a hidden window | 16 KiB every 5 seconds. The rest follows when you return |
| Input waiting for a program that is not reading | 1 MiB per terminal. Beyond it the terminal is disconnected |
| Connections per machine | 100, of which 32 per person. Every open terminal is one |
| Terminals per machine | 500, of which 64 per person, including those waiting to be resumed |
| Requests at once per connection | 4 |
| Files | 20 MB each unless configured otherwise, one at a time per open tab |
| Saved commands | 100 per person, 2,000 characters each |
| Message size | 4 KiB from a browser, 256 KiB from a machine. Input and files travel separately, in pieces of 16 KiB |
