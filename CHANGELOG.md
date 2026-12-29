# Changelog

## Unreleased

New

- Send files and images: drop them, paste a screenshot, or choose them. They are stored on the machine and their paths typed at the prompt
- Read and search what has scrolled away, and select and copy from it
- Switch between tmux windows with a button, or by swiping sideways
- `turtty notify "text"` sends a notification with your own words
- Save commands, and type them on any device with a press
- Rename sessions

Machines need this version for all but saved commands. Hubs need it too, and get a new table when they are upgraded.

Fixed

- Dialogs with a text field start in that field, not at their close button, where a space closed them

## 0.1.1 (2026-12-29)

Security

- Pasted text can no longer act as if it was typed: control characters are removed
- Before a program's text is copied, or a link opened that hides its address, the page shows what it really is. Concealed text in a link counts as hidden
- Confirming with a passkey never switches to another account
- A direct hub disconnects whoever stops reading for 30 seconds, so strangers cannot fill its memory
- Codes are stored only as hashes, also while a registration is in progress

New

- Terminals use CaskaydiaCove Nerd Font Mono on every device, without installing it. Lines are high enough for stacked accents, as in Vietnamese
- A machine that runs a hub also serves the other hubs it is paired with, and one that another process still serves is taken over when it becomes free
- Support for screen readers, in Settings
- `--client-address-header` gives everyone behind a proxy limits of their own
- Activity shows who changed or removed a role

Fixed

- Signing in with Safari on `http://localhost`. Browsers that are signed in there have to sign in once more
- `turtty service install agent` no longer replaces a hub without `--replace`
- `turtty pair` no longer uses up a code when the address is wrong; hub and machine both need this version
- A machine with an empty or very long host name can be paired
- A machine connects although its network's IPv6 leads nowhere
- On Cloudflare, a browser that vanished no longer counts as watching, which held back notifications
- `turtty agent` is no longer held to 256 open files on macOS, which limited the number of terminals
- The file with the link for creating the owner account is deleted after use
- A notification opens its session also after signing in
- A detached terminal stays detached, and the page says when too many are open
- Ctrl on phones works with the arrows and is not lost when the terminal is touched
- Settings no longer get lost with several tabs, and tabs of ended sessions keep their names
- After a dialog or a question of the terminal, typing goes to the terminal again
- Flags and newer emoji no longer shift the rest of their line
- Commands of presets arrive unchanged on Linux with systemd 258 or later, which replaced `${...}` in them
- A closed terminal lets go of its tmux window at once instead of after two minutes
- Typing on a dead connection is noticed within seconds instead of a minute
- Ctrl+/ reaches the program
- Without tmux, the message says so, and `turtty status` checks its version
- A paste of more than 512 KiB within 10 seconds is refused instead of arriving cut off
- An invitation can be tried again when the connection failed, instead of being called invalid
- A refused removal of a passkey no longer voids invitations and codes
- The limits on sign-ins and codes recover after the hub's clock was wrong
- The log on macOS no longer grows without limit
- `turtty service install` passes on `TMUX_TMPDIR` and `XDG_CONFIG_HOME`

The setup guide now covers backups more precisely, and how to go back to an earlier version.

## 0.1.0 (2026-12-28)

First version.

- Hub on Cloudflare, or as a single binary with SQLite
- Service for Linux and macOS that connects out to one or more hubs, set up with `turtty service install`
- tmux and herdr sessions in the browser, continuing without lost output after an interruption
- A session list that shows what runs, when it was last active, and which sessions rang the bell
- Notifications on phones and computers when a session rings the bell
- Passkeys, additional devices, and recovery of the owner's account
- Sharing a machine to watch or to control, with invitations that can be cancelled
- Phones, tablets and desktops, in English, Spanish, Brazilian Portuguese, Vietnamese, Simplified Chinese and Japanese
