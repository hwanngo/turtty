# Configuration and compatibility

The service reads `~/.config/tmux-browser/config.toml`. Without that file it uses your normal tmux server and offers one preset, **Shell**. Unknown settings are errors, so that a typo cannot leave a machine more open than you intended. Restart the service after a change; `tmux-browser status` checks the file.

```toml
# The most any browser may do on this machine, whatever the hub says: "viewer" or "operator".
max_role = "operator"

[tmux]
program = "tmux"          # name or full path
# socket_name = "work"    # as in `tmux -L work`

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
- **Clipboard:** text copied inside tmux reaches the browser with `set -g set-clipboard on`. The page asks before it touches your clipboard. Programs can never read it.
- **Keyboard:** ⌘K on macOS, or Ctrl+Shift+K elsewhere, opens a search for sessions, machines and actions, also while you type in a terminal.
- **Text size** and theme are in the settings and kept per browser. The terminal itself is always dark.
- **Icons** from Nerd Fonts are included, so nothing has to be installed on the device you browse from.
- **Scrollback** belongs to tmux. The browser keeps only what it received since the terminal was opened.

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

## Browsers

Current versions of Chrome, Edge, Firefox and Safari. Passkey support requires Chrome or Edge 129, Firefox 120, or Safari 18.4. The automated tests run in Chromium only.

On touch devices a row of keys adds Esc, Tab, Ctrl, arrows and Paste. Tap Ctrl, then a letter.

## Limits

| | |
| --- | --- |
| Interruption covered by replay | 1 MiB of output per open terminal, kept for 2 minutes. After that the screen is redrawn instead |
| Connections per machine | 100 |
| Message size | 256 KiB; larger input is split |
